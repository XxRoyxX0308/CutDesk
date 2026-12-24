//! The main window: puts the parts together and carries out what the user asks for.

use crate::export::{Export, Outcome};
use crate::ffmpeg::Tools;
use crate::inspector::{self, Inspector, Request};
use crate::job::{Failure, Job, Phase};
use crate::lang::{Lang, Text};
use crate::model::{
    Content, Edge, History, Kind, Media, NEW_STILL, Project, TextStyle, limit_short_side,
};
use crate::player::Player;
use crate::previews::Previews;
use crate::speech::{self, Line, Speech, Task};
use crate::stage::{self, Stage};
use crate::store::{Settings, Store};
use crate::theme::{self, named};
use crate::timeline::{self, Action, Timeline};
use crate::voice::{Voice, Voices};
use crate::voice_dialog::{Reply, Spoken, Target, VoiceDialog};
use eframe::egui::{
    self, Align, Align2, Button, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const INSTALL_COMMAND: &str = "winget install Gyan.FFmpeg.Essentials --version 9.0.2";
const VIDEO_TYPES: &[&str] = &[
    "mp4", "mov", "mkv", "avi", "webm", "m4v", "wmv", "flv", "mts", "m2ts", "ts", "mpg", "mpeg",
    "3gp",
];
const IMAGE_TYPES: &[&str] =
    &["jpg", "jpeg", "png", "webp", "bmp", "gif", "tif", "tiff", "heic", "avif"];
const SOUND_TYPES: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "opus", "wma"];

/// Where new files go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The end of the main lane. Sound files still go to a sound lane.
    Main,
    OnTop,
    Sound,
}

/// Results from background threads.
enum Message {
    Picked(Place, Option<Vec<PathBuf>>),
    Probed(Place, Vec<(PathBuf, Option<Media>)>),
    SaveTo(Option<PathBuf>, (u32, u32)),
}

enum Dialog {
    None,
    ExportSetup { size: (u32, u32) },
    Exporting(Export),
    ExportDone(PathBuf),
    ExportFailed(String),
    SubtitleSetup { clip: u64 },
    Subtitling { clip: u64, job: Job<Vec<Line>> },
    Voice(VoiceDialog),
}

struct Toast {
    text: String,
    alert: bool,
    until: Instant,
}

pub struct QuickCut {
    ctx: egui::Context,
    tools: Option<Tools>,
    speech: Option<Speech>,
    voice_dir: Option<PathBuf>,
    with_sound: bool,
    store: Option<Store>,
    settings: Settings,
    project: Project,
    history: History,
    selected: Option<u64>,
    player: Player,
    previews: Option<Previews>,
    timeline: Timeline,
    stage: Stage,
    inspector: Inspector,
    /// The project before a drag began, so the whole drag becomes one undo step.
    before_trim: Option<Project>,
    /// The same for sliders, typing, and moving clips in the picture.
    before_change: Option<Project>,
    /// Continue playing once the playhead or slider is let go.
    resume: bool,
    missing: HashSet<PathBuf>,
    dialog: Dialog,
    toast: Option<Toast>,
    file_dialog_open: bool,
    importing: usize,
    messages: (Sender<Message>, Receiver<Message>),
}

impl QuickCut {
    pub fn new(
        ctx: &egui::Context,
        tools: Option<Tools>,
        store: Option<Store>,
        with_sound: bool,
    ) -> QuickCut {
        theme::apply(ctx);
        let settings = store.as_ref().map(Store::load_settings).unwrap_or_default();
        let project = store.as_ref().map(Store::load_project).unwrap_or_default();
        if let Some(store) = &store {
            store.remove_unused_voices(&project);
        }
        let mut app = QuickCut {
            ctx: ctx.clone(),
            player: Player::new(ctx, tools.clone(), with_sound),
            previews: tools.clone().map(|t| Previews::new(ctx, t)),
            tools,
            speech: Speech::default_dir().map(Speech::new),
            voice_dir: Voices::default_dir(),
            with_sound,
            store,
            settings,
            project,
            history: History::default(),
            selected: None,
            timeline: Timeline::default(),
            stage: Stage::default(),
            inspector: Inspector::default(),
            before_trim: None,
            before_change: None,
            resume: false,
            missing: HashSet::new(),
            dialog: Dialog::None,
            toast: None,
            file_dialog_open: false,
            importing: 0,
            messages: channel(),
        };
        app.check_missing();
        app.player.seek(&app.project, 0.0);
        app
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn selected(&self) -> Option<u64> {
        self.selected
    }

    pub fn player(&self) -> &Player {
        &self.player
    }

    /// Where the picture is on screen.
    pub fn frame(&self) -> Rect {
        self.stage.frame
    }

    /// True when all pictures on screen are ready. Used by tests.
    pub fn is_idle(&self) -> bool {
        self.importing == 0
            && self.player.is_idle()
            && self.previews.as_ref().is_none_or(Previews::is_idle)
    }

    fn text(&self) -> &'static Text {
        self.settings.lang.text()
    }

    pub fn set_language(&mut self, lang: Lang) {
        self.settings.lang = lang;
        self.save_settings();
    }

    fn save_settings(&self) {
        if let Some(store) = &self.store {
            let _ = store.save_settings(&self.settings);
        }
    }

    // ---- Changing the project ----

    /// Makes a change that can be undone.
    fn edit(&mut self, change: impl FnOnce(&mut Project)) {
        self.finish_change();
        let before = self.project.clone();
        change(&mut self.project);
        self.finish_edit(before);
    }

    /// Call after something may have changed the project directly. A row of small changes, such
    /// as moving a slider, becomes one undo step when [`Self::finish_change`] is called.
    fn note_change(&mut self, before: Project) {
        if before == self.project {
            return;
        }
        self.resume |= self.player.is_playing();
        self.player.refresh(&self.project);
        self.before_change.get_or_insert(before);
    }

    fn finish_change(&mut self) {
        if let Some(before) = self.before_change.take() {
            self.finish_edit(before);
            if std::mem::take(&mut self.resume) {
                self.player.play(&self.project);
            }
        }
    }

    fn finish_edit(&mut self, before: Project) {
        if before != self.project {
            self.history.record(before);
            self.project_changed();
        }
    }

    fn project_changed(&mut self) {
        if self.selected.is_some_and(|id| self.project.get(id).is_none()) {
            self.selected = None;
        }
        self.check_missing();
        let playing = self.player.is_playing();
        self.player.seek(&self.project, self.player.position());
        if playing {
            self.player.play(&self.project);
        }
        if let Some(Err(error)) = self.store.as_ref().map(|s| s.save_project(&self.project)) {
            self.alert(self.text().cannot_save.replace("{error}", &error.to_string()));
        }
    }

    fn check_missing(&mut self) {
        let paths: HashSet<PathBuf> =
            self.project.clips().filter_map(|c| c.media()).map(|m| m.path.clone()).collect();
        self.missing = paths.into_iter().filter(|p| !p.is_file()).collect();
    }

    fn undo(&mut self) {
        self.finish_change();
        if self.history.undo(&mut self.project) {
            self.project_changed();
        }
    }

    fn redo(&mut self) {
        if self.history.redo(&mut self.project) {
            self.project_changed();
        }
    }

    fn cut(&mut self) {
        let time = self.player.position();
        let Some(target) = self.project.cut_target(self.selected, time) else { return };
        let mut right = None;
        self.edit(|p| right = p.split(target, time));
        if right.is_some() {
            self.selected = right;
        }
    }

    fn copy_selected(&mut self) {
        if let Some(id) = self.selected {
            let mut copy = None;
            self.edit(|p| copy = p.duplicate(id));
            self.selected = copy.or(self.selected);
        }
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected.take() else { return };
        // Keep the picture steady: stay at the same moment of what remains.
        if let Some((crate::model::Lane::Main, index)) = self.project.spot(id) {
            let start = self.project.main_start(index);
            let length = self.project.main[index].len();
            let position = self.player.position();
            if position > start {
                let target = if position < start + length { start } else { position - length };
                self.player.seek(&self.project, target);
            }
        }
        self.edit(|p| p.remove(id));
    }

    fn start_over(&mut self) {
        self.player.pause();
        self.edit(|p| {
            p.main.clear();
            p.over.clear();
            p.sound.clear();
        });
        self.notify(self.text().cleared.to_owned());
    }

    /// Where something new begins: at the playhead, unless that is the very end.
    fn insert_time(&self) -> f64 {
        let (position, total) = (self.player.position(), self.project.total());
        if position > total - 0.2 { (total - NEW_STILL).max(0.0) } else { position }
    }

    fn add_text(&mut self) {
        self.player.pause();
        let (at, text) = (self.insert_time(), self.text().new_text);
        let mut id = 0;
        self.edit(|p| id = p.add_over(Content::Text(TextStyle::new(text)), at));
        self.selected = Some(id);
        self.inspector.edit_text();
        self.player.seek(&self.project, at);
    }

    fn toggle_play(&mut self) {
        if self.player.is_playing() {
            self.player.pause();
        } else {
            self.player.play(&self.project);
        }
    }

    fn step_frames(&mut self, frames: f64) {
        let frame = 1.0 / self.project.fps().value();
        self.player.seek(&self.project, self.player.position() + frames * frame);
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Seek(time) => {
                self.resume |= self.player.is_playing();
                self.player.seek(&self.project, time);
            }
            Action::SeekDone => {
                if std::mem::take(&mut self.resume) {
                    self.player.play(&self.project);
                }
            }
            Action::Select(id) => self.selected = id,
            Action::TrimStarted => {
                self.finish_change();
                self.player.pause();
                self.before_trim = Some(self.project.clone());
            }
            Action::Trim { id, edge, source_time } => {
                // Always start from the state before the drag, so dragging back undoes it all.
                if let Some(before) = &self.before_trim {
                    self.project = before.clone();
                }
                self.project.trim(id, edge, source_time);
                if let Some(clip) = self.project.get(id).filter(|c| !c.is_sound()) {
                    let time = if edge == Edge::Start { clip.start } else { clip.end };
                    let last_frame = clip.end - clip.speed / Self::frame_rate(clip);
                    self.player.show_source_frame(&self.project, id, time.min(last_frame));
                }
            }
            Action::TrimDone { id, edge } => {
                if let Some(before) = self.before_trim.take() {
                    self.finish_edit(before);
                }
                // Leave the playhead at the edge that was just adjusted.
                if let (Some(start), Some(clip)) = (self.project.start_of(id), self.project.get(id))
                    && !clip.is_sound()
                {
                    let last_frame = clip.len() - 1.0 / Self::frame_rate(clip);
                    let inside = if edge == Edge::Start { 0.0 } else { last_frame };
                    self.player.seek(&self.project, start + inside);
                }
            }
            Action::Move { id, target } => self.edit(|p| p.move_clip(id, target)),
            Action::EditText(_) => self.inspector.edit_text(),
            Action::AddOnTop => self.pick_files(Place::OnTop),
            Action::AddSound => self.pick_files(Place::Sound),
        }
    }

    fn frame_rate(clip: &crate::model::Clip) -> f64 {
        clip.media().map_or(30.0, |m| m.fps.value())
    }

    // ---- Subtitles ----

    /// Asks for the language, for the selected clip or else the main clip at the playhead.
    fn open_subtitles(&mut self) {
        let here = self.project.main_at(self.player.position()).map(|(i, _)| self.project.main[i].id);
        let has_sound = |id: &u64| self.project.get(*id).is_some_and(|c| c.has_sound());
        let Some(clip) = self.selected.or(here).filter(has_sound) else {
            self.alert(self.text().subtitles_need_sound.to_owned());
            return;
        };
        self.finish_change();
        self.player.pause();
        self.selected = Some(clip);
        self.dialog = Dialog::SubtitleSetup { clip };
    }

    fn start_subtitles(&mut self, id: u64) {
        let (Some(speech), Some(tools)) = (self.speech.clone(), self.tools.clone()) else { return };
        let Some(clip) = self.project.get(id) else { return };
        let Some(media) = clip.media().cloned() else { return };
        let task = Task {
            media,
            start: clip.start,
            end: clip.end,
            spoken: self.settings.spoken,
            traditional: self.settings.lang == Lang::TraditionalChinese
                || speech::prefers_traditional(),
        };
        self.dialog = Dialog::Subtitling { clip: id, job: speech.start(tools, task) };
    }

    pub fn finish_subtitles(&mut self, clip: u64, result: Result<Vec<Line>, Failure>) {
        let t = self.text();
        match result {
            Ok(lines) => {
                let mut first = None;
                self.edit(|p| first = p.add_subtitles(clip, &lines));
                let Some(first) = first else { return };
                self.inspector.show_text();
                self.show_clip(first);
                let count = self.project.sister_subtitles(first).len();
                self.notify(t.subtitles_added.replace("{count}", &count.to_string()));
            }
            Err(failure) => self.report(failure, t.no_speech, t.subtitles_failed),
        }
    }

    /// Shows why something in the background did not work out.
    fn report(&mut self, failure: Failure, nothing: &str, other: &str) {
        match failure {
            Failure::Cancelled => {}
            Failure::NoSpeech => self.alert(nothing.to_owned()),
            Failure::Download(error) => {
                self.alert(self.text().download_failed.replace("{error}", &error));
            }
            Failure::Other(error) => self.alert(other.replace("{error}", &error)),
        }
    }

    // ---- Text to speech ----

    fn open_voice(&mut self, target: Target) {
        self.finish_change();
        self.player.pause();
        let Some(voices) = self.voice_dir.clone().map(Voices::new) else { return };
        let words = |id: &u64| {
            let clip = self.project.get(*id)?;
            let voice = clip.voice.as_ref().map(|voice| &voice.text);
            voice.or(clip.text().map(|style| &style.text)).cloned()
        };
        let (text, subtitles) = match &target {
            Target::New => (String::new(), Vec::new()),
            Target::Change(id) => (words(id).unwrap_or_default(), Vec::new()),
            Target::Read(id) => {
                let all = self.project.sister_subtitles(*id);
                let all = all.iter().filter_map(|id| Some((*id, words(id)?))).collect();
                (words(id).unwrap_or_default(), all)
            }
        };
        let last = match &target {
            Target::Change(id) => self.project.get(*id).and_then(|clip| clip.voice.clone()),
            _ => None,
        };
        let folder = self.store.as_ref().map_or_else(std::env::temp_dir, Store::voice_folder);
        let (sound, lang) = (self.with_sound, self.settings.lang);
        let dialog = VoiceDialog::new(target, text, subtitles, voices, folder, sound, lang);
        let known = last.as_ref().map(|voice| &voice.speaker).or(self.settings.speaker.as_ref());
        self.settings.speaker = Some(dialog.first_choice(known));
        if let Some(voice) = last {
            self.settings.voice_speed = voice.speed;
        }
        self.dialog = Dialog::Voice(dialog);
    }

    fn add_voices(&mut self, spoken: Spoken) {
        let Some(speaker) = self.settings.speaker.clone() else { return };
        let speed = self.settings.voice_speed;
        let mut voices = spoken.voices;
        let count = voices.len();
        let mut added = None;
        match spoken.target {
            Target::Read(_) => {
                let voices = voices
                    .into_iter()
                    .filter_map(|(id, text, media)| {
                        Some((id?, media, Voice { text, speaker: speaker.clone(), speed, reads: id }))
                    })
                    .collect();
                self.edit(|p| added = p.read_aloud(voices));
            }
            Target::New | Target::Change(_) => {
                let Some((_, text, media)) = voices.pop() else { return };
                let mut voice = Voice { text, speaker, speed, reads: None };
                if let Target::Change(id) = spoken.target {
                    let old = self.project.get(id).and_then(|clip| clip.voice.as_ref());
                    voice.reads = old.and_then(|voice| voice.reads);
                    self.edit(|p| p.change_voice(id, media, voice));
                    added = Some(id);
                } else {
                    let at = self.insert_time();
                    self.edit(|p| added = Some(p.add_voice(media, at, voice)));
                }
            }
        }
        if count > 1 {
            self.notify(self.text().voices_added.replace("{count}", &count.to_string()));
        }
        // Go to its beginning, so pressing play is all it takes to hear it.
        if let Some(start) = added.and_then(|id| self.project.start_of(id)) {
            self.selected = added;
            self.player.seek(&self.project, start);
        }
    }

    /// Selects a clip and moves the playhead to it.
    fn show_clip(&mut self, id: u64) {
        self.selected = Some(id);
        if let (Some(start), Some(clip)) = (self.project.start_of(id), self.project.get(id)) {
            self.player.seek(&self.project, start + (clip.len() / 2.0).min(0.2));
        }
    }

    // ---- Files ----

    fn pick_files(&mut self, place: Place) {
        if self.file_dialog_open {
            return;
        }
        self.file_dialog_open = true;
        let types = match place {
            Place::Main => [VIDEO_TYPES, IMAGE_TYPES, SOUND_TYPES].concat(),
            Place::OnTop => [VIDEO_TYPES, IMAGE_TYPES].concat(),
            Place::Sound => [SOUND_TYPES, VIDEO_TYPES].concat(),
        };
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new().add_filter("Media", &types).pick_files();
            let _ = tx.send(Message::Picked(place, files));
            ctx.request_repaint();
        });
    }

    pub fn import(&mut self, paths: Vec<PathBuf>, place: Place) {
        let Some(tools) = self.tools.clone() else { return };
        if paths.is_empty() {
            return;
        }
        self.importing += 1;
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let probed = paths
                .into_iter()
                .map(|path| {
                    let media = tools.probe(&path);
                    (path, media)
                })
                .collect();
            let _ = tx.send(Message::Probed(place, probed));
            ctx.request_repaint();
        });
    }

    fn pick_export_path(&mut self, size: (u32, u32)) {
        if self.file_dialog_open {
            return;
        }
        self.file_dialog_open = true;
        let first = self.project.clips().find_map(|c| c.media());
        let name = first.map_or_else(|| "movie".to_owned(), |m| m.name());
        let mut dialog = rfd::FileDialog::new()
            .add_filter("MP4", &["mp4"])
            .set_file_name(format!("{name}_edited.mp4"));
        if let Some(folder) = first.and_then(|m| m.path.parent()) {
            dialog = dialog.set_directory(folder);
        }
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Message::SaveTo(dialog.save_file(), size));
            ctx.request_repaint();
        });
    }

    pub fn export_to(&mut self, path: PathBuf, size: (u32, u32)) {
        let Some(tools) = self.tools.clone() else { return };
        let path = if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
            path
        } else {
            let mut name = path.into_os_string();
            name.push(".mp4");
            name.into()
        };
        // Exporting over a video that is on the timeline would destroy the original.
        let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        };
        if self.project.clips().filter_map(|c| c.media()).any(|m| same(&m.path, &path)) {
            self.alert(self.text().cannot_replace_source.to_owned());
            return;
        }
        self.player.pause();
        self.dialog = Dialog::Exporting(Export::start(tools, self.project.clone(), size, path));
    }

    fn receive_messages(&mut self) {
        while let Ok(message) = self.messages.1.try_recv() {
            match message {
                Message::Picked(place, files) => {
                    self.file_dialog_open = false;
                    self.import(files.unwrap_or_default(), place);
                }
                Message::Probed(place, probed) => {
                    self.importing -= 1;
                    self.add_probed(probed, place);
                }
                Message::SaveTo(path, size) => {
                    self.file_dialog_open = false;
                    if let Some(path) = path {
                        self.export_to(path, size);
                    }
                }
            }
        }
    }

    fn add_probed(&mut self, probed: Vec<(PathBuf, Option<Media>)>, place: Place) {
        let mut rejected = Vec::new();
        let mut added = Vec::new();
        for (path, media) in probed {
            match media {
                Some(media) if place != Place::Sound || media.has_audio => added.push(media),
                _ => rejected.push(file_name(&path)),
            }
        }
        if !added.is_empty() {
            let was_empty = self.project.is_empty();
            let at = self.insert_time();
            let mut last = None;
            self.edit(|p| {
                let mut sound_at = at;
                for mut media in added {
                    if place == Place::Sound {
                        media.kind = Kind::Sound;
                    }
                    last = Some(if media.kind == Kind::Sound {
                        // Several songs play one after the other.
                        let start = sound_at;
                        sound_at += media.duration;
                        p.add_sound(media, start)
                    } else if place == Place::OnTop {
                        p.add_over(Content::Media(media.into()), at)
                    } else {
                        p.append(media)
                    });
                }
            });
            if place != Place::Main {
                self.selected = last;
            }
            if was_empty || place == Place::Main {
                self.timeline.show_all();
            }
            self.player.seek(&self.project, if was_empty { 0.0 } else { self.player.position() });
        }
        if !rejected.is_empty() {
            self.alert(self.text().not_a_video.replace("{name}", &rejected.join(", ")));
        }
    }

    fn notify(&mut self, text: String) {
        self.toast = Some(Toast { text, alert: false, until: Instant::now() + Duration::from_secs(5) });
    }

    fn alert(&mut self, text: String) {
        self.toast = Some(Toast { text, alert: true, until: Instant::now() + Duration::from_secs(8) });
    }

    // ---- The window ----

    pub fn draw(&mut self, ui: &mut egui::Ui) {
        self.receive_messages();
        if self.player.lost_sound() {
            // Start again on whatever sound device is there now.
            self.player.play(&self.project);
        }
        self.player.update(&self.ctx);
        if let Some(previews) = &mut self.previews {
            previews.update();
        }

        if self.tools.is_none() {
            self.ffmpeg_screen(ui);
        } else {
            if matches!(self.dialog, Dialog::None) {
                self.shortcuts(ui);
                let dropped: Vec<PathBuf> = ui.input(|i| {
                    i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect()
                });
                self.import(dropped, Place::Main);
            }
            if self.project.is_empty() {
                self.welcome_screen(ui);
            } else {
                self.editor(ui);
            }
            if ui.input(|i| !i.raw.hovered_files.is_empty()) {
                self.drop_overlay(ui);
            }
            self.dialogs(ui);
            // Letting go of the mouse or leaving a text box completes a change.
            let busy = ui.input(|i| i.pointer.any_down()) || ui.ctx().text_edit_focused();
            if !busy {
                self.finish_change();
            }
        }
        self.show_toast(ui);
        self.guard_close(ui);
    }

    fn shortcuts(&mut self, ui: &egui::Ui) {
        if ui.ctx().text_edit_focused() {
            return;
        }
        const REDO: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::O) {
            self.pick_files(Place::Main);
        }
        if pressed(REDO, Key::Z) || pressed(Modifiers::COMMAND, Key::Y) {
            self.redo();
        }
        if pressed(Modifiers::COMMAND, Key::Z) {
            self.undo();
        }
        if self.project.is_empty() {
            return;
        }
        if pressed(Modifiers::COMMAND, Key::E) {
            self.open_export();
        }
        if pressed(Modifiers::COMMAND, Key::D) {
            self.copy_selected();
        }
        if pressed(Modifiers::NONE, Key::T) {
            self.add_text();
        }
        if pressed(Modifiers::NONE, Key::Escape) {
            self.selected = None;
        }
        if pressed(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        }
        if pressed(Modifiers::NONE, Key::S) {
            self.cut();
        }
        if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
            self.delete_selected();
        }
        if pressed(Modifiers::NONE, Key::ArrowLeft) {
            self.step_frames(-1.0);
        }
        if pressed(Modifiers::NONE, Key::ArrowRight) {
            self.step_frames(1.0);
        }
        if pressed(Modifiers::NONE, Key::Home) {
            self.player.seek(&self.project, 0.0);
        }
        if pressed(Modifiers::NONE, Key::End) {
            self.player.seek(&self.project, self.project.total());
        }
    }

    fn open_export(&mut self) {
        self.finish_change();
        self.player.pause();
        self.check_missing();
        if self.missing.is_empty() {
            self.dialog = Dialog::ExportSetup { size: self.project.canvas() };
        } else {
            self.alert(self.text().missing_files.to_owned());
        }
    }

    fn language_menu(&mut self, ui: &mut egui::Ui) {
        let label = format!("{}  {}", icon::GLOBE, self.settings.lang.name());
        let mut chosen = self.settings.lang;
        egui::ComboBox::from_id_salt("language")
            .selected_text(label)
            .width(60.0)
            .show_ui(ui, |ui| {
                for lang in Lang::ALL {
                    ui.selectable_value(&mut chosen, lang, lang.name());
                }
            })
            .response
            .on_hover_text(self.text().language);
        if chosen != self.settings.lang {
            self.set_language(chosen);
        }
    }

    fn welcome_screen(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let area = ui.max_rect();
        theme::paint_mat(ui.painter(), area, area.center(), 48.0);
        let mut corner = ui.new_child(
            UiBuilder::new()
                .max_rect(area.shrink(14.0))
                .layout(Layout::right_to_left(Align::Min)),
        );
        self.language_menu(&mut corner);
        if self.history.can_undo() {
            let undo = format!("{}  {}", icon::ARROW_U_UP_LEFT, t.undo);
            if corner.button(undo).on_hover_text("Ctrl+Z").clicked() {
                self.undo();
            }
        }

        let sheet = Rect::from_center_size(area.center(), vec2(540.0, 260.0));
        ui.painter().rect_filled(sheet, 12, theme::DESK);
        let edge = sheet.shrink(12.0);
        let dashes = egui::Shape::dashed_line(
            &[
                edge.left_top(),
                edge.right_top(),
                edge.right_bottom(),
                edge.left_bottom(),
                edge.left_top(),
            ],
            Stroke::new(1.5, theme::INK_SOFT.gamma_multiply(0.6)),
            7.0,
            6.0,
        );
        ui.painter().extend(dashes);
        let mut ui = ui.new_child(
            UiBuilder::new()
                .max_rect(sheet.shrink2(vec2(40.0, 60.0)))
                .layout(Layout::top_down(Align::Center)),
        );
        ui.label(RichText::new(t.welcome).font(theme::bold(28.0)).color(theme::INK));
        ui.label(RichText::new(t.welcome_hint).color(theme::INK_SOFT));
        ui.add_space(18.0);
        if self.importing > 0 {
            ui.spinner();
            ui.label(t.reading);
        } else if theme::primary_button(&mut ui, format!("{}  {}", icon::PLUS, t.choose_videos))
            .on_hover_text("Ctrl+O")
            .clicked()
        {
            self.pick_files(Place::Main);
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let bar = |x, y| egui::Frame::new().fill(theme::DESK).inner_margin(egui::Margin::symmetric(x, y));
        egui::Panel::top("top").frame(bar(14, 9)).show(ui, |ui| self.top_bar(ui));
        egui::Panel::right("inspector")
            .frame(bar(14, 12))
            .show_separator_line(false)
            .resizable(false)
            .exact_size(inspector::WIDTH)
            .show(ui, |ui| self.inspector(ui));
        // Every lane stays visible as long as there is room for it.
        let height = timeline::full_height(&self.project).min(ui.available_height() * 0.5);
        egui::Panel::bottom("timeline")
            .frame(egui::Frame::new().fill(theme::MAT))
            .show_separator_line(false)
            .resizable(false)
            .exact_size(height)
            .show(ui, |ui| self.timeline(ui));
        egui::Panel::bottom("controls")
            .frame(bar(14, 8))
            .show_separator_line(false)
            .show(ui, |ui| self.controls(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::SHADE))
            .show(ui, |ui| self.preview(ui));
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 10.0;
            ui.label(RichText::new(t.add).color(theme::INK_SOFT));
            let clip = ui.button(format!("{}  {}", icon::FILM_STRIP, t.add_clip));
            if clip.on_hover_text("Ctrl+O").clicked() {
                self.pick_files(Place::Main);
            }
            let on_top = ui.button(format!("{}  {}", icon::PICTURE_IN_PICTURE, t.add_on_top));
            if on_top.on_hover_text(t.add_on_top_hint).clicked() {
                self.pick_files(Place::OnTop);
            }
            let text = ui.button(format!("{}  {}", icon::TEXT_T, t.add_text));
            if text.on_hover_text("T").clicked() {
                self.add_text();
            }
            if ui.button(format!("{}  {}", icon::MUSIC_NOTES, t.add_sound)).clicked() {
                self.pick_files(Place::Sound);
            }
            let subtitles = ui.button(format!("{}  {}", icon::SUBTITLES, t.subtitles));
            if subtitles.on_hover_text(t.make_subtitles_hint).clicked() {
                self.open_subtitles();
            }
            let voice = ui.button(format!("{}  {}", icon::USER_SOUND, t.voice));
            if voice.on_hover_text(t.text_to_speech_hint).clicked() {
                let is_text = |id: &u64| self.project.get(*id).is_some_and(|c| c.text().is_some());
                self.open_voice(self.selected.filter(is_text).map_or(Target::New, Target::Read));
            }
            ui.add_space(8.0);
            let undo = Button::new(icon::ARROW_U_UP_LEFT).min_size(vec2(36.0, 0.0));
            let can_undo = self.history.can_undo() || self.before_change.is_some();
            let hint = format!("{}  (Ctrl+Z)", t.undo);
            if named(ui.add_enabled(can_undo, undo), t.undo, &hint).clicked() {
                self.undo();
            }
            let redo = Button::new(icon::ARROW_U_UP_RIGHT).min_size(vec2(36.0, 0.0));
            let hint = format!("{}  (Ctrl+Y)", t.redo);
            if named(ui.add_enabled(self.history.can_redo(), redo), t.redo, &hint).clicked() {
                self.redo();
            }
            if ui.button(t.start_over).on_hover_text(t.start_over_hint).clicked() {
                self.start_over();
            }
            if self.importing > 0 {
                ui.spinner().on_hover_text(t.reading);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let export = format!("{}  {}", icon::EXPORT, t.export);
                if theme::primary_button(ui, export).on_hover_text("Ctrl+E").clicked() {
                    self.open_export();
                }
                self.language_menu(ui);
            });
        });
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let time = self.player.position();
        let texture = self.player.texture().map(|t| t.id());
        let actions = self.stage.show(ui, &self.project, self.selected, time, texture);
        let lost = self
            .project
            .visible_at(time)
            .iter()
            .any(|c| c.media().is_some_and(|m| self.missing.contains(&m.path)));
        if lost {
            ui.painter().text(
                self.stage.frame.center(),
                Align2::CENTER_CENTER,
                format!("{}  {}", icon::WARNING, self.text().file_missing),
                theme::regular(17.0),
                theme::ALERT,
            );
        }
        for action in actions {
            match action {
                stage::Action::Select(id) => self.selected = id,
                stage::Action::Change { id, look } => {
                    self.player.pause();
                    let before = self.project.clone();
                    if let Some(clip) = self.project.get_mut(id) {
                        clip.look = look;
                    }
                    self.share_subtitle_look(id);
                    self.note_change(before);
                }
            }
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        let before = self.project.clone();
        let t = self.text();
        let request = self.inspector.show(ui, &mut self.project, &mut self.selected, t);
        if let Some(id) = self.selected.filter(|_| before != self.project) {
            self.share_subtitle_look(id);
        }
        self.note_change(before);
        match request {
            Some(Request::MakeSubtitles(id)) => {
                self.selected = Some(id);
                self.open_subtitles();
            }
            Some(Request::ReadAloud(id)) => self.open_voice(Target::Read(id)),
            Some(Request::ChangeVoice(id)) => self.open_voice(Target::Change(id)),
            Some(Request::Show(id)) => self.show_clip(id),
            None => {}
        }
    }

    fn share_subtitle_look(&mut self, id: u64) {
        if self.project.get(id).is_some_and(|c| self.inspector.changes_all_subtitles(c)) {
            self.project.share_subtitle_look(id);
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let mut part = |rect: Rect, layout: Layout| {
            ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
        };
        let mut left = part(bar, Layout::left_to_right(Align::Center));
        self.clip_controls(&mut left);
        // In the middle, unless the window is too narrow for that.
        let start = (bar.center().x - 107.0).max(left.min_rect().right() + 16.0);
        let middle = Rect::from_min_size(pos2(start, bar.top()), vec2(232.0, bar.height()));
        let right = bar.with_min_x(middle.right());
        let mut middle = part(middle, Layout::left_to_right(Align::Center));
        let mut right = part(right, Layout::right_to_left(Align::Center));
        self.play_controls(&mut middle);
        self.zoom_controls(&mut right);
    }

    fn clip_controls(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let cut = Button::new(format!("{}  {}", icon::SCISSORS, t.cut));
        let can_cut = self.project.cut_target(self.selected, self.player.position()).is_some();
        if ui
            .add_enabled(can_cut, cut)
            .on_hover_text(format!("{}  (S)", t.cut_hint))
            .on_disabled_hover_text(t.cut_not_here)
            .clicked()
        {
            self.cut();
        }
        let copy = Button::new(format!("{}  {}", icon::COPY, t.copy));
        if ui
            .add_enabled(self.selected.is_some(), copy)
            .on_hover_text(format!("{}  (Ctrl+D)", t.copy_hint))
            .on_disabled_hover_text(t.select_first)
            .clicked()
        {
            self.copy_selected();
        }
        let delete = Button::new(format!("{}  {}", icon::TRASH, t.delete));
        if ui
            .add_enabled(self.selected.is_some(), delete)
            .on_hover_text(format!("{}  (Delete)", t.delete_hint))
            .on_disabled_hover_text(t.select_first)
            .clicked()
        {
            self.delete_selected();
        }
    }

    fn play_controls(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let to_start = ui.button(RichText::new(icon::SKIP_BACK).size(17.0));
        if named(to_start, t.to_start, &format!("{}  (Home)", t.to_start)).clicked() {
            self.player.seek(&self.project, 0.0);
        }
        let (symbol, name) =
            if self.player.is_playing() { (icon::PAUSE, t.pause) } else { (icon::PLAY, t.play) };
        let button = Button::new(RichText::new(symbol).size(20.0)).min_size(vec2(54.0, 38.0));
        if named(ui.add(button), name, &format!("{name}  (Space)")).clicked() {
            self.toggle_play();
        }
        let position = theme::time_label(self.player.position());
        ui.label(RichText::new(position).font(theme::bold(15.0)).color(theme::INK));
        let total = format!("/  {}", theme::time_label(self.project.total()));
        ui.label(RichText::new(total).color(theme::INK_SOFT));
    }

    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let playhead = self.player.position();
        if ui.button(t.show_all).clicked() {
            self.timeline.show_all();
        }
        let size = 17.0;
        let zoom_in = ui.button(RichText::new(icon::MAGNIFYING_GLASS_PLUS).size(size));
        if named(zoom_in, t.zoom_in, t.zoom_in).clicked() {
            self.timeline.zoom_by(1.5, playhead);
        }
        let zoom_out = ui.button(RichText::new(icon::MAGNIFYING_GLASS_MINUS).size(size));
        if named(zoom_out, t.zoom_out, t.zoom_out).clicked() {
            self.timeline.zoom_by(1.0 / 1.5, playhead);
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui) {
        let Some(previews) = &mut self.previews else { return };
        let view = timeline::View {
            project: &self.project,
            selected: self.selected,
            playhead: self.player.position(),
            playing: self.player.is_playing(),
            missing: &self.missing,
            text: self.settings.lang.text(),
        };
        for action in self.timeline.show(ui, &view, previews) {
            self.act(action);
        }
    }

    fn drop_overlay(&self, ui: &egui::Ui) {
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop overlay"),
        ));
        let area = ui.max_rect();
        painter.rect_filled(area, 0, Color32::from_black_alpha(170));
        painter.rect_stroke(area.shrink(10.0), 10, Stroke::new(3.0, theme::BLADE), StrokeKind::Inside);
        let text = self.text().drop_to_add;
        painter.text(area.center(), Align2::CENTER_CENTER, text, theme::bold(28.0), theme::BLADE);
    }

    fn show_toast(&mut self, ui: &egui::Ui) {
        let Some(toast) = &self.toast else { return };
        let left = toast.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            self.toast = None;
            return;
        }
        ui.ctx().request_repaint_after(left);
        let (symbol, color) =
            if toast.alert { (icon::WARNING, theme::ALERT) } else { (icon::INFO, theme::BLADE) };
        let response = egui::Area::new(egui::Id::unique("toast"))
            .order(egui::Order::Tooltip)
            .sense(Sense::click())
            .anchor(Align2::CENTER_TOP, vec2(0.0, 66.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::new()
                    .fill(theme::RAISED)
                    .stroke(Stroke::new(1.0, color))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::symmetric(16, 11))
                    .show(ui, |ui| {
                        ui.set_max_width(620.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(symbol).size(18.0).color(color));
                            ui.label(RichText::new(&toast.text).color(theme::INK));
                        });
                    });
            })
            .response;
        if response.clicked() {
            self.toast = None;
        }
    }

    // ---- Dialogs ----

    fn dialogs(&mut self, ui: &egui::Ui) {
        if let Dialog::Exporting(export) = &self.dialog {
            match export.outcome() {
                Some(Outcome::Done) => self.dialog = Dialog::ExportDone(export.path.clone()),
                Some(Outcome::Cancelled) => self.dialog = Dialog::None,
                Some(Outcome::Failed(error)) => self.dialog = Dialog::ExportFailed(error),
                None => ui.ctx().request_repaint_after(Duration::from_millis(100)),
            }
        }
        if let Dialog::Subtitling { clip, job } = &self.dialog {
            match job.take_outcome() {
                Some(result) => {
                    let clip = *clip;
                    self.dialog = Dialog::None;
                    self.finish_subtitles(clip, result);
                }
                None => ui.ctx().request_repaint_after(Duration::from_millis(100)),
            }
        }
        if matches!(self.dialog, Dialog::None) {
            return;
        }
        let t = self.text();
        let frame = egui::Frame::new()
            .fill(theme::DESK)
            .stroke(Stroke::new(1.0, theme::LINE))
            .corner_radius(12)
            .inner_margin(26);
        let modal = egui::Modal::new(egui::Id::unique("dialog"))
            .frame(frame)
            .backdrop_color(Color32::from_black_alpha(150));
        // Take the dialog out while drawing it; `next` is what it becomes.
        let mut dialog = std::mem::replace(&mut self.dialog, Dialog::None);
        let mut close = false;
        let mut pick = None;
        let mut subtitle = None;
        let mut settings = self.settings.clone();
        let mut reply = None;
        let needs_download = self.speech.as_ref().is_some_and(|s| !s.is_installed());
        let response = modal.show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.spacing_mut().item_spacing.y = 12.0;
            match &mut dialog {
                Dialog::None => {}
                Dialog::ExportSetup { size } => {
                    ui.heading(t.export_title);
                    for (option, name) in export_sizes(&self.project, t) {
                        let chosen = *size == option;
                        let mark = if chosen { icon::RADIO_BUTTON } else { icon::CIRCLE };
                        let label = format!("{mark}  {name}");
                        let edge = if chosen { theme::BLADE } else { theme::RAISED };
                        let row = Button::new(label)
                            .right_text(
                                RichText::new(format!("{} x {}", option.0, option.1))
                                    .color(theme::INK_SOFT),
                            )
                            .stroke(Stroke::new(1.5, edge))
                            .min_size(vec2(ui.available_width(), 44.0));
                        if ui.add(row).clicked() {
                            *size = option;
                        }
                    }
                    ui.add_space(4.0);
                    theme::buttons(ui, |ui| {
                        if theme::primary_button(ui, t.choose_place).clicked() {
                            pick = Some(*size);
                        }
                        close |= ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Exporting(export) => {
                    ui.heading(t.exporting);
                    ui.label(RichText::new(file_name(&export.path)).color(theme::INK_SOFT));
                    theme::progress_bar(ui, export.progress(), |ui| {
                        if let Some(seconds) = export.seconds_left() {
                            let time = theme::time_label(seconds.ceil());
                            let time = time.trim_end_matches(".0");
                            let text = t.time_left.replace("{time}", time);
                            ui.label(RichText::new(text).color(theme::INK_SOFT));
                        }
                    });
                    theme::buttons(ui, |ui| {
                        if ui.button(t.cancel).clicked() {
                            export.cancel();
                        }
                    });
                }
                Dialog::ExportDone(path) => {
                    ui.heading(format!("{}  {}", icon::CHECK_CIRCLE, t.export_done));
                    let place = path.to_string_lossy();
                    ui.add(egui::Label::new(RichText::new(place).color(theme::INK_SOFT)).wrap());
                    theme::buttons(ui, |ui| {
                        if theme::primary_button(ui, t.open_video).clicked() {
                            open_file(path);
                        }
                        if ui.button(t.open_folder).clicked() {
                            reveal_file(path);
                        }
                        close |= ui.button(t.close).clicked();
                    });
                }
                Dialog::SubtitleSetup { clip } => {
                    ui.heading(t.make_subtitles);
                    if let Some(clip) = self.project.get(*clip) {
                        let source = t
                            .subtitles_from
                            .replace("{name}", &inspector::describe(clip).1)
                            .replace("{time}", &theme::time_label(clip.len()));
                        ui.label(RichText::new(source).color(theme::INK_SOFT));
                    }
                    ui.horizontal(|ui| {
                        ui.label(t.spoken_language);
                        egui::ComboBox::from_id_salt("spoken")
                            .selected_text(t.spoken(settings.spoken))
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                for option in speech::Spoken::ALL {
                                    ui.selectable_value(&mut settings.spoken, option, t.spoken(option));
                                }
                            });
                    });
                    if needs_download {
                        let size = self.speech.as_ref().map_or(0, Speech::megabytes).to_string();
                        let note = t.first_download.replace("{size}", &size);
                        ui.add(egui::Label::new(RichText::new(note).color(theme::INK_SOFT)).wrap());
                    }
                    ui.add_space(4.0);
                    let start = if needs_download { t.download_and_start } else { t.start };
                    theme::buttons(ui, |ui| {
                        if theme::primary_button(ui, start).clicked() {
                            subtitle = Some(*clip);
                        }
                        close |= ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Subtitling { job, .. } => {
                    let is_download = job.phase() == Phase::Downloading;
                    ui.heading(if is_download { t.downloading } else { t.listening });
                    // The numbers can stand still for a while.
                    theme::progress_bar(ui, job.progress(), |ui| {
                        ui.add(egui::Spinner::new().size(16.0).color(theme::INK_SOFT));
                    });
                    // Does not wait for an answer from the internet. Dropping the job stops it.
                    theme::buttons(ui, |ui| close |= ui.button(t.cancel).clicked());
                }
                Dialog::Voice(dialog) => {
                    let speed = &mut settings.voice_speed;
                    if let Some(speaker) = &mut settings.speaker {
                        reply = dialog.show(ui, speaker, speed, t);
                    }
                }
                Dialog::ExportFailed(error) => {
                    ui.heading(RichText::new(t.export_failed).color(theme::ALERT));
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        ui.add(egui::Label::new(error.as_str()).selectable(true).wrap());
                    });
                    theme::buttons(ui, |ui| close |= theme::primary_button(ui, t.back).clicked());
                }
            }
        });
        // Escape or a click outside closes everything, unless that would lose something.
        let is_working = match &dialog {
            Dialog::Exporting(_) | Dialog::Subtitling { .. } => true,
            Dialog::Voice(dialog) => dialog.is_in_use(),
            _ => false,
        };
        close |= response.should_close() && !is_working;
        close |= matches!(reply, Some(Reply::Close | Reply::Add(_)));
        if !close {
            self.dialog = dialog;
        }
        if let Some(size) = pick {
            self.pick_export_path(size);
        }
        if settings != self.settings {
            self.settings = settings;
            self.save_settings();
        }
        match reply {
            Some(Reply::Add(spoken)) => self.add_voices(spoken),
            Some(Reply::Failed(failure)) => {
                self.report(failure, t.nothing_to_say, t.voice_failed);
            }
            Some(Reply::Close) | None => {}
        }
        if let Some(clip) = subtitle {
            self.start_subtitles(clip);
        }
    }

    fn guard_close(&mut self, ui: &egui::Ui) {
        let closing = ui.input(|i| i.viewport().close_requested());
        if closing && matches!(self.dialog, Dialog::Exporting(_)) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.alert(self.text().busy_exporting.to_owned());
        }
    }

    fn ffmpeg_screen(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let area = ui.max_rect();
        theme::paint_mat(ui.painter(), area, area.center(), 48.0);
        let mut corner = ui.new_child(
            UiBuilder::new().max_rect(area.shrink(14.0)).layout(Layout::right_to_left(Align::Min)),
        );
        self.language_menu(&mut corner);
        let sheet = Rect::from_center_size(area.center(), vec2(600.0, 254.0));
        ui.painter().rect_filled(sheet, 12, theme::DESK);
        let mut ui = ui.new_child(
            UiBuilder::new().max_rect(sheet.shrink(34.0)).layout(Layout::top_down(Align::Min)),
        );
        ui.spacing_mut().item_spacing.y = 14.0;
        ui.heading(t.ffmpeg_title);
        ui.label(RichText::new(t.ffmpeg_body).color(theme::INK_SOFT));
        egui::Frame::new().fill(theme::SHADE).corner_radius(6).inner_margin(12).show(&mut ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(INSTALL_COMMAND).monospace()).selectable(true));
        });
        ui.horizontal(|ui| {
            if theme::primary_button(ui, format!("{}  {}", icon::COPY, t.copy_command)).clicked() {
                ui.ctx().copy_text(INSTALL_COMMAND.to_owned());
                self.notify(t.copied.to_owned());
            }
            if ui.button(t.check_again).clicked() {
                match Tools::find() {
                    Some(tools) => {
                        self.previews = Some(Previews::new(&self.ctx, tools.clone()));
                        self.player.set_tools(&self.ctx, Some(tools.clone()));
                        self.tools = Some(tools);
                        self.player.seek(&self.project, self.player.position());
                    }
                    None => self.alert(t.still_missing.to_owned()),
                }
            }
        });
    }
}

impl eframe::App for QuickCut {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        // Stops a running export and removes its unfinished file.
        self.dialog = Dialog::None;
    }
}

/// The original size, plus the common smaller ones.
fn export_sizes(project: &Project, t: &Text) -> Vec<((u32, u32), &'static str)> {
    let full = project.canvas();
    let mut sizes = vec![(full, t.size_original)];
    for limit in [1080, 720] {
        let size = limit_short_side(full, limit);
        if size != full {
            sizes.push((size, t.size_smaller));
        }
    }
    sizes
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn open_file(path: &Path) {
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

fn reveal_file(path: &Path) {
    let mut cmd = std::process::Command::new("explorer");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    }
    #[cfg(not(windows))]
    cmd.arg(path);
    let _ = cmd.spawn();
}

/// Draws the app icon: a knife blade on a cutting mat.
pub fn icon(size: u32) -> egui::IconData {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    let blend = |a: Color32, b: Color32, t: f32| a.lerp_to_gamma(b, t.clamp(0.0, 1.0));
    for y in 0..size {
        for x in 0..size {
            // Position in units of the icon, with its center at zero.
            let p = (vec2(x as f32, y as f32) + Vec2::splat(0.5)) / size as f32 - Vec2::splat(0.5);
            let pixel = 1.0 / size as f32;
            let corner = 0.2;
            let q = (p.abs() - Vec2::splat(0.5 - corner)).max(Vec2::ZERO);
            let alpha = ((corner - q.length()) / pixel + 0.5).clamp(0.0, 1.0);
            let grid = |v: f32| ((v + 0.5) * 5.0).rem_euclid(1.0) < 5.0 * pixel.max(0.02);
            let mut color = if grid(p.x) || grid(p.y) { theme::MAT_LINE } else { theme::MAT };
            // Blade: a vertical strip with a slanted lower end.
            let slant = 0.34 - (p.x + 0.13) * 1.3;
            let edges = [p.x + 0.13, 0.13 - p.x, p.y + 0.34, (slant - p.y) / 1.64];
            let inside = edges.into_iter().fold(f32::MAX, f32::min);
            color = blend(color, theme::BLADE, inside / pixel + 0.5);
            let snap = [-0.14_f32, 0.08]
                .iter()
                .any(|line| (p.y - (line - p.x * 1.3)).abs() < 0.02 && inside > 0.0);
            if snap {
                color = theme::ON_BLADE;
            }
            rgba.extend([color.r(), color.g(), color.b(), (alpha * 255.0) as u8]);
        }
    }
    egui::IconData { rgba, width: size, height: size }
}
