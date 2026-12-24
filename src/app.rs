//! The main window: puts the parts together and carries out what the user asks for.

use crate::export::{Export, Outcome};
use crate::ffmpeg::Tools;
use crate::lang::{Lang, Text};
use crate::model::{Aspect, Edge, History, Media, Project, limit_short_side};
use crate::player::Player;
use crate::previews::Previews;
use crate::store::{Settings, Store};
use crate::theme;
use crate::timeline::{self, Action, Timeline};
use eframe::egui::{
    self, Align, Align2, Color32, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};
use egui_phosphor::regular as icon;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

const INSTALL_COMMAND: &str = "winget install Gyan.FFmpeg.Essentials --version 9.0.2";
const VIDEO_TYPES: [&str; 14] = [
    "mp4", "mov", "mkv", "avi", "webm", "m4v", "wmv", "flv", "mts", "m2ts", "ts", "mpg", "mpeg",
    "3gp",
];

/// Results from background threads.
enum Message {
    Picked(Option<Vec<PathBuf>>),
    Probed(Vec<(PathBuf, Option<Media>)>),
    SaveTo(Option<PathBuf>, (u32, u32)),
}

enum Dialog {
    None,
    ExportSetup { size: (u32, u32) },
    Exporting(Export),
    ExportDone(PathBuf),
    ExportFailed(String),
}

struct Toast {
    text: String,
    alert: bool,
    until: Instant,
}

pub struct CutDesk {
    ctx: egui::Context,
    tools: Option<Tools>,
    store: Option<Store>,
    settings: Settings,
    project: Project,
    history: History,
    selected: Option<u64>,
    player: Player,
    previews: Option<Previews>,
    timeline: Timeline,
    /// The project before a drag began, so the whole drag becomes one undo step.
    before_trim: Option<Project>,
    before_volume: Option<Project>,
    /// Continue playing once the playhead is let go.
    resume: bool,
    missing: HashSet<PathBuf>,
    dialog: Dialog,
    toast: Option<Toast>,
    file_dialog_open: bool,
    importing: usize,
    messages: (Sender<Message>, Receiver<Message>),
}

impl CutDesk {
    pub fn new(
        ctx: &egui::Context,
        tools: Option<Tools>,
        store: Option<Store>,
        with_sound: bool,
    ) -> CutDesk {
        theme::apply(ctx);
        let settings = store.as_ref().map(Store::load_settings).unwrap_or_default();
        let project = store.as_ref().map(Store::load_project).unwrap_or_default();
        let mut app = CutDesk {
            ctx: ctx.clone(),
            player: Player::new(ctx, tools.clone(), with_sound),
            previews: tools.clone().map(|t| Previews::new(ctx, t)),
            tools,
            store,
            settings,
            project,
            history: History::default(),
            selected: None,
            timeline: Timeline::default(),
            before_trim: None,
            before_volume: None,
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

    pub fn player(&self) -> &Player {
        &self.player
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
        if let Some(store) = &self.store {
            let _ = store.save_settings(&self.settings);
        }
    }

    // ---- Changing the project ----

    /// Makes a change that can be undone.
    fn edit(&mut self, change: impl FnOnce(&mut Project)) {
        let before = self.project.clone();
        change(&mut self.project);
        self.finish_edit(before);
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
        let paths: HashSet<&PathBuf> = self.project.clips.iter().map(|c| &c.media.path).collect();
        self.missing = paths.into_iter().filter(|p| !p.is_file()).cloned().collect();
    }

    fn undo(&mut self) {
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
        let mut right = None;
        self.edit(|p| right = p.split(time));
        if right.is_some() {
            self.selected = right;
        }
    }

    fn delete_selected(&mut self) {
        if let Some(id) = self.selected.take() {
            // Keep the picture steady: go to where the deleted clip began if we were inside it.
            if let Some(index) = self.project.index_of(id) {
                let start = self.project.start_of(index);
                let length = self.project.clips[index].len();
                let position = self.player.position();
                if position > start {
                    let target = if position < start + length { start } else { position - length };
                    self.player.seek(&self.project, target);
                }
            }
            self.edit(|p| p.remove(id));
        }
    }

    fn start_over(&mut self) {
        self.player.pause();
        self.edit(|p| p.clips.clear());
        self.notify(self.text().cleared.to_owned());
    }

    fn toggle_play(&mut self) {
        if self.player.is_playing() {
            self.player.pause();
        } else {
            self.player.play(&self.project);
        }
    }

    fn step_frames(&mut self, frames: f64) {
        let position = self.player.position();
        if let Some((i, _)) = self.project.locate(position) {
            let frame = 1.0 / self.project.clips[i].media.fps.value();
            self.player.seek(&self.project, position + frames * frame);
        }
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
                self.player.pause();
                self.before_trim = Some(self.project.clone());
            }
            Action::Trim { id, edge, source_time } => {
                self.project.trim(id, edge, source_time);
                if let Some(clip) = self.project.get(id) {
                    let frame = 1.0 / clip.media.fps.value();
                    let time = if edge == Edge::Start { clip.start } else { clip.end - frame };
                    self.player.show_source_frame(&self.project, &clip.media, time);
                }
            }
            Action::TrimDone { id, edge } => {
                if let Some(before) = self.before_trim.take() {
                    self.finish_edit(before);
                }
                // Leave the playhead at the edge that was just adjusted.
                if let Some(index) = self.project.index_of(id) {
                    let clip = &self.project.clips[index];
                    let frame = 1.0 / clip.media.fps.value();
                    let inside = if edge == Edge::Start { 0.0 } else { clip.len() - frame };
                    self.player.seek(&self.project, self.project.start_of(index) + inside);
                }
            }
            Action::Move { from, to } => self.edit(|p| p.move_clip(from, to)),
        }
    }

    // ---- Files ----

    fn pick_videos(&mut self) {
        if self.file_dialog_open {
            return;
        }
        self.file_dialog_open = true;
        let (tx, ctx) = (self.messages.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let files = rfd::FileDialog::new().add_filter("Video", &VIDEO_TYPES).pick_files();
            let _ = tx.send(Message::Picked(files));
            ctx.request_repaint();
        });
    }

    pub fn import(&mut self, paths: Vec<PathBuf>) {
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
            let _ = tx.send(Message::Probed(probed));
            ctx.request_repaint();
        });
    }

    fn pick_export_path(&mut self, size: (u32, u32)) {
        let Some(first) = self.project.clips.first().filter(|_| !self.file_dialog_open) else {
            return;
        };
        self.file_dialog_open = true;
        let mut dialog = rfd::FileDialog::new()
            .add_filter("MP4", &["mp4"])
            .set_file_name(format!("{}_edited.mp4", first.media.name()));
        if let Some(folder) = first.media.path.parent() {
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
        if self.project.clips.iter().any(|c| same(&c.media.path, &path)) {
            self.alert(self.text().cannot_replace_source.to_owned());
            return;
        }
        self.player.pause();
        self.dialog = Dialog::Exporting(Export::start(tools, self.project.clone(), size, path));
    }

    fn receive_messages(&mut self) {
        while let Ok(message) = self.messages.1.try_recv() {
            match message {
                Message::Picked(files) => {
                    self.file_dialog_open = false;
                    self.import(files.unwrap_or_default());
                }
                Message::Probed(probed) => {
                    self.importing -= 1;
                    self.add_probed(probed);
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

    fn add_probed(&mut self, probed: Vec<(PathBuf, Option<Media>)>) {
        let rejected: Vec<String> = probed
            .iter()
            .filter(|(_, media)| media.is_none())
            .map(|(path, _)| path.file_name().unwrap_or_default().to_string_lossy().into_owned())
            .collect();
        let added: Vec<Media> = probed.into_iter().filter_map(|(_, media)| media).collect();
        if !added.is_empty() {
            self.edit(|p| {
                for media in added {
                    p.append(media);
                }
            });
            self.timeline.show_all();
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
                self.import(dropped);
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
        }
        self.show_toast(ui);
        self.guard_close(ui);
    }

    fn shortcuts(&mut self, ui: &egui::Ui) {
        const REDO: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);
        let pressed = |modifiers, key| ui.input_mut(|i| i.consume_key(modifiers, key));
        if pressed(Modifiers::COMMAND, Key::O) {
            self.pick_videos();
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
            self.pick_videos();
        }
    }

    fn editor(&mut self, ui: &mut egui::Ui) {
        let bar = |x, y| egui::Frame::new().fill(theme::DESK).inner_margin(egui::Margin::symmetric(x, y));
        egui::Panel::top("top").frame(bar(14, 9)).show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("timeline")
            .frame(egui::Frame::new().fill(theme::MAT))
            .show_separator_line(false)
            .show(ui, |ui| self.timeline(ui));
        egui::Panel::bottom("controls")
            .frame(bar(14, 8))
            .show_separator_line(false)
            .show(ui, |ui| self.controls(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::SHADE).inner_margin(14))
            .show(ui, |ui| self.preview(ui));
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        ui.horizontal(|ui| {
            if ui
                .button(format!("{}  {}", icon::PLUS, t.add_video))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                self.pick_videos();
            }
            let undo = egui::Button::new(icon::ARROW_U_UP_LEFT).min_size(vec2(38.0, 0.0));
            let hint = format!("{}  (Ctrl+Z)", t.undo);
            if named(ui.add_enabled(self.history.can_undo(), undo), t.undo, &hint).clicked() {
                self.undo();
            }
            let redo = egui::Button::new(icon::ARROW_U_UP_RIGHT).min_size(vec2(38.0, 0.0));
            let hint = format!("{}  (Ctrl+Y)", t.redo);
            if named(ui.add_enabled(self.history.can_redo(), redo), t.redo, &hint).clicked() {
                self.redo();
            }
            if ui.button(t.start_over).on_hover_text(t.start_over_hint).clicked() {
                self.start_over();
            }
            if self.importing > 0 {
                ui.spinner();
                ui.label(t.reading);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let export = format!("{}  {}", icon::EXPORT, t.export);
                if theme::primary_button(ui, export).on_hover_text("Ctrl+E").clicked() {
                    self.open_export();
                }
                let mut aspect = self.project.aspect;
                egui::ComboBox::from_id_salt("shape")
                    .selected_text(format!("{}  {}", icon::FRAME_CORNERS, t.aspect(aspect)))
                    .width(170.0)
                    .show_ui(ui, |ui| {
                        for option in Aspect::ALL {
                            ui.selectable_value(&mut aspect, option, t.aspect(option));
                        }
                    })
                    .response
                    .on_hover_text(t.shape);
                if aspect != self.project.aspect {
                    self.edit(|p| p.aspect = aspect);
                }
                self.language_menu(ui);
            });
        });
    }

    fn preview(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let (w, h) = self.project.canvas();
        let canvas = vec2(w as f32, h as f32);
        let scale = (area.width() / canvas.x).min(area.height() / canvas.y).max(0.0);
        let picture = Rect::from_center_size(area.center(), canvas * scale);
        ui.painter().rect_filled(picture, 0, Color32::BLACK);
        if let Some(texture) = self.player.texture() {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), picture, uv, Color32::WHITE);
        }
        let here = self.project.locate(self.player.position()).map(|(i, _)| i);
        if here.is_some_and(|i| self.missing.contains(&self.project.clips[i].media.path)) {
            ui.painter().text(
                picture.center(),
                Align2::CENTER_CENTER,
                format!("{}  {}", icon::WARNING, self.text().file_missing),
                theme::regular(17.0),
                theme::ALERT,
            );
        }
        if ui.interact(picture, ui.scope_id().with("picture"), Sense::click()).clicked() {
            self.toggle_play();
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
        let mut part = |rect: Rect, layout: Layout| {
            ui.new_child(UiBuilder::new().max_rect(rect).layout(layout))
        };
        let middle = Rect::from_center_size(bar.center(), vec2(250.0, bar.height()));
        let left = Rect::from_min_max(bar.min, pos2(middle.left(), bar.bottom()));
        let right = Rect::from_min_max(pos2(middle.right(), bar.top()), bar.max);
        let mut left = part(left, Layout::left_to_right(Align::Center));
        let mut middle = part(middle, Layout::left_to_right(Align::Center));
        let mut right = part(right, Layout::right_to_left(Align::Center));
        self.clip_controls(&mut left);
        self.play_controls(&mut middle);
        self.zoom_controls(&mut right);
    }

    fn clip_controls(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        let cut = egui::Button::new(format!("{}  {}", icon::SCISSORS, t.cut));
        let can_cut = self.project.can_split(self.player.position());
        if ui
            .add_enabled(can_cut, cut)
            .on_hover_text(format!("{}  (S)", t.cut_hint))
            .on_disabled_hover_text(t.cut_not_here)
            .clicked()
        {
            self.cut();
        }
        let delete = egui::Button::new(format!("{}  {}", icon::TRASH, t.delete));
        if ui
            .add_enabled(self.selected.is_some(), delete)
            .on_hover_text(format!("{}  (Delete)", t.delete_hint))
            .on_disabled_hover_text(t.select_first)
            .clicked()
        {
            self.delete_selected();
        }

        let Some(clip) = self.selected.and_then(|id| self.project.get(id)) else { return };
        if !clip.media.has_audio {
            return;
        }
        let (id, mut volume) = (clip.id, clip.volume);
        ui.add_space(6.0);
        let (symbol, hint) = if volume > 0.0 {
            (icon::SPEAKER_HIGH, t.mute)
        } else {
            (icon::SPEAKER_SLASH, t.unmute)
        };
        if named(ui.button(symbol), hint, hint).clicked() {
            let target = if volume > 0.0 { 0.0 } else { 1.0 };
            self.edit(|p| set_volume(p, id, target));
            return;
        }
        ui.spacing_mut().slider_width = 100.0;
        let slider = egui::Slider::new(&mut volume, 0.0..=2.0).step_by(0.05).show_value(false);
        let slider = ui.add(slider).on_hover_text(t.volume);
        if slider.changed() {
            if self.before_volume.is_none() {
                self.before_volume = Some(self.project.clone());
            }
            set_volume(&mut self.project, id, volume);
        }
        // Dragging counts as one change, applied when the mouse is released.
        if !slider.dragged()
            && let Some(before) = self.before_volume.take()
        {
            self.finish_edit(before);
        }
        ui.label(RichText::new(format!("{:.0}%", volume * 100.0)).color(theme::INK_SOFT));
    }

    fn play_controls(&mut self, ui: &mut egui::Ui) {
        let t = self.text();
        ui.add_space(18.0);
        let to_start = ui.button(RichText::new(icon::SKIP_BACK).size(17.0));
        if named(to_start, t.to_start, &format!("{}  (Home)", t.to_start)).clicked() {
            self.player.seek(&self.project, 0.0);
        }
        let (symbol, name) =
            if self.player.is_playing() { (icon::PAUSE, t.pause) } else { (icon::PLAY, t.play) };
        let button = egui::Button::new(RichText::new(symbol).size(20.0)).min_size(vec2(54.0, 38.0));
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
                        let row = egui::Button::new(label)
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
                    buttons(ui, |ui| {
                        if theme::primary_button(ui, t.choose_place).clicked() {
                            pick = Some(*size);
                        }
                        close |= ui.button(t.cancel).clicked();
                    });
                }
                Dialog::Exporting(export) => {
                    ui.heading(t.exporting);
                    ui.label(RichText::new(file_name(&export.path)).color(theme::INK_SOFT));
                    let progress = export.progress();
                    ui.add(
                        egui::ProgressBar::new(progress)
                            .desired_height(12.0)
                            .corner_radius(6)
                            .fill(theme::BLADE),
                    );
                    ui.horizontal(|ui| {
                        let percent = format!("{:.0}%", progress * 100.0);
                        ui.label(RichText::new(percent).font(theme::bold(15.0)).color(theme::INK));
                        if let Some(seconds) = export.seconds_left() {
                            let time = theme::time_label(seconds.ceil());
                            let time = time.trim_end_matches(".0");
                            let text = t.time_left.replace("{time}", time);
                            ui.label(RichText::new(text).color(theme::INK_SOFT));
                        }
                    });
                    buttons(ui, |ui| {
                        if ui.button(t.cancel).clicked() {
                            export.cancel();
                        }
                    });
                }
                Dialog::ExportDone(path) => {
                    ui.heading(format!("{}  {}", icon::CHECK_CIRCLE, t.export_done));
                    let place = path.to_string_lossy();
                    ui.add(egui::Label::new(RichText::new(place).color(theme::INK_SOFT)).wrap());
                    buttons(ui, |ui| {
                        if theme::primary_button(ui, t.open_video).clicked() {
                            open_file(path);
                        }
                        if ui.button(t.open_folder).clicked() {
                            reveal_file(path);
                        }
                        close |= ui.button(t.close).clicked();
                    });
                }
                Dialog::ExportFailed(error) => {
                    ui.heading(RichText::new(t.export_failed).color(theme::ALERT));
                    egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                        ui.add(egui::Label::new(error.as_str()).selectable(true).wrap());
                    });
                    buttons(ui, |ui| close |= theme::primary_button(ui, t.back).clicked());
                }
            }
        });
        // Escape or a click outside closes everything except a running export.
        close |= response.should_close() && !matches!(dialog, Dialog::Exporting(_));
        if !close {
            self.dialog = dialog;
        }
        if let Some(size) = pick {
            self.pick_export_path(size);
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

impl eframe::App for CutDesk {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self) {
        // Stops a running export and removes its unfinished file.
        self.dialog = Dialog::None;
    }
}

fn set_volume(project: &mut Project, id: u64, volume: f32) {
    if let Some(clip) = project.clips.iter_mut().find(|c| c.id == id) {
        clip.volume = volume;
    }
}

/// Gives an icon button a name for screen readers, and a tooltip.
fn named(response: egui::Response, name: &str, hint: &str) -> egui::Response {
    let enabled = response.enabled();
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, name)
    });
    response.on_hover_text(hint)
}

/// A row of dialog buttons, the main one at the right.
fn buttons(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let size = vec2(ui.available_width(), 34.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), add);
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
