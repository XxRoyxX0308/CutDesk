//! The window for turning text into speech.

use crate::inspector::{self, TIMES};
use crate::job::{Failure, Job, Phase};
use crate::lang::{Lang, Text};
use crate::model::Media;
use crate::theme;
use crate::voice::{self, Offer, SPEED, Script, Speaker, Voices};
use eframe::egui::{self, Align, Layout, RichText, Ui, vec2};
use egui_phosphor::regular as icon;
use std::path::PathBuf;
use std::time::Duration;

/// What the voice is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A new sound at the playhead.
    New,
    /// Other words or another voice for this sound.
    Change(u64),
    /// Text in the picture.
    Read(u64),
}

/// The finished voices. The number is the text clip that each of them reads.
pub struct Spoken {
    pub target: Target,
    pub voices: Vec<(Option<u64>, String, Media)>,
}

/// What the window wants from the app.
pub enum Reply {
    Close,
    Add(Spoken),
    Failed(Failure),
}

enum Work {
    Download(Job<()>),
    Listen(Job<Vec<Option<Media>>>),
    Add(Job<Vec<Option<Media>>>),
}

impl Work {
    fn state(&self) -> (f32, Phase) {
        match self {
            Work::Download(job) => (job.progress(), job.phase()),
            Work::Listen(job) | Work::Add(job) => (job.progress(), job.phase()),
        }
    }
}

pub struct VoiceDialog {
    target: Target,
    text: String,
    /// The text when the window was opened.
    original: String,
    /// All subtitles that belong together, if there is more than one.
    subtitles: Vec<(u64, String)>,
    read_all: bool,
    voices: Voices,
    /// Where the sound files go.
    folder: PathBuf,
    windows: Vec<Offer>,
    natural: Vec<Offer>,
    work: Option<Work>,
    start_typing: bool,
    with_sound: bool,
    is_playing: bool,
}

impl Drop for VoiceDialog {
    fn drop(&mut self) {
        self.silence();
    }
}

impl VoiceDialog {
    pub fn new(
        target: Target,
        text: String,
        subtitles: Vec<(u64, String)>,
        voices: Voices,
        folder: PathBuf,
        with_sound: bool,
        lang: Lang,
    ) -> VoiceDialog {
        // Voices for the language of the interface come first.
        let sorted = |mut offers: Vec<Offer>| {
            offers.sort_by_key(|offer| !offer.language.starts_with(lang.code()));
            offers
        };
        VoiceDialog {
            target,
            original: text.clone(),
            text,
            read_all: subtitles.len() > 1,
            subtitles,
            voices,
            folder,
            windows: sorted(voice::windows_voices()),
            natural: sorted(voice::natural_voices()),
            work: None,
            start_typing: true,
            with_sound,
            is_playing: false,
        }
    }

    /// The voice to begin with: the last one, or else the first in the list.
    pub fn first_choice(&self, last: Option<&Speaker>) -> Speaker {
        let mut all = self.windows.iter().chain(&self.natural).map(|offer| &offer.speaker);
        let first = all.clone().next();
        all.find(|speaker| Some(*speaker) == last)
            .or(first)
            .cloned()
            .unwrap_or(Speaker::Natural(voice::NATURAL[0].0))
    }

    /// Whether closing the window would lose something.
    pub fn is_in_use(&self) -> bool {
        self.work.is_some() || self.text != self.original
    }

    fn silence(&mut self) {
        if std::mem::take(&mut self.is_playing) {
            voice::play(None);
        }
    }

    fn texts(&self) -> Vec<(Option<u64>, String)> {
        match self.target {
            Target::Read(_) if self.read_all => {
                self.subtitles.iter().map(|(id, text)| (Some(*id), text.clone())).collect()
            }
            Target::Read(id) => vec![(Some(id), self.text.clone())],
            _ => vec![(None, self.text.clone())],
        }
    }

    /// Checks on the work in the background.
    fn poll(&mut self) -> Option<Reply> {
        let failure = match self.work.as_ref()? {
            Work::Download(job) => job.take_outcome()?.err(),
            Work::Listen(job) => match job.take_outcome()? {
                Ok(media) => {
                    if let Some(media) = media.into_iter().flatten().next()
                        && self.with_sound
                    {
                        voice::play(Some(&media.path));
                        self.is_playing = true;
                    }
                    None
                }
                Err(failure) => Some(failure),
            },
            Work::Add(job) => match job.take_outcome()? {
                Ok(media) => {
                    let voices = self.texts().into_iter().zip(media);
                    let voices = voices.filter_map(|((id, text), media)| Some((id, text, media?)));
                    let target = self.target.clone();
                    return Some(Reply::Add(Spoken { target, voices: voices.collect() }));
                }
                Err(failure) => Some(failure),
            },
        };
        self.work = None;
        failure.map(Reply::Failed)
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        speaker: &mut Speaker,
        speed: &mut f32,
        t: &Text,
    ) -> Option<Reply> {
        let mut reply = self.poll();
        ui.heading(t.text_to_speech);
        let is_busy = self.work.is_some();
        ui.add_enabled_ui(!is_busy, |ui| self.settings(ui, speaker, speed, t));

        let needs_download =
            matches!(speaker, Speaker::Natural(_)) && !self.voices.is_installed();
        let is_loading = matches!(self.work, Some(Work::Download(_)));
        if needs_download || is_loading {
            let size = self.voices.megabytes().to_string();
            let note = RichText::new(t.voice_download.replace("{size}", &size));
            ui.add(egui::Label::new(note.color(theme::INK_SOFT)).wrap());
        }
        ui.add_space(4.0);
        let has_words = self.texts().iter().any(|(_, text)| text.contains(char::is_alphanumeric));
        // Something to begin, or nothing to stop what is going on.
        let mut next: Option<Option<Work>> = None;
        theme::buttons(ui, |ui| {
            // Takes the place of the buttons, so nothing in the window moves.
            if let Some(work) = &self.work {
                let (progress, phase) = work.state();
                // Dropping the job stops it.
                if ui.button(t.cancel).clicked() {
                    next = Some(None);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add(egui::Spinner::new().size(16.0).color(theme::INK_SOFT));
                    let is_download = phase == Phase::Downloading;
                    ui.label(if is_download { t.downloading_voices } else { t.speaking });
                    let percent = format!("{:.0}%", progress * 100.0);
                    ui.label(RichText::new(percent).font(theme::bold(15.0)));
                });
                return;
            }
            let start = |count| {
                let texts = self.texts().into_iter().map(|(_, text)| text).take(count).collect();
                let (speaker, speed, folder) = (speaker.clone(), *speed, self.folder.clone());
                self.voices.start(Script { texts, speaker, speed, folder })
            };
            if needs_download {
                let label = format!("{}  {}", icon::DOWNLOAD_SIMPLE, t.download);
                if theme::primary_button(ui, label).clicked() {
                    next = Some(Some(Work::Download(self.voices.download())));
                }
            } else {
                ui.add_enabled_ui(has_words, |ui| {
                    let is_change = matches!(self.target, Target::Change(_));
                    let done = if is_change { t.replace_voice } else { t.add_voice };
                    if theme::primary_button(ui, done).clicked() {
                        next = Some(Some(Work::Add(start(usize::MAX))));
                    }
                    if ui.button(format!("{}  {}", icon::PLAY, t.listen)).clicked() {
                        next = Some(Some(Work::Listen(start(1))));
                    }
                });
            }
            if ui.button(t.cancel).clicked() {
                reply = Some(Reply::Close);
            }
        });
        if let Some(work) = next {
            self.silence();
            self.work = work;
        }
        if self.work.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        reply
    }

    fn settings(&mut self, ui: &mut Ui, speaker: &mut Speaker, speed: &mut f32, t: &Text) {
        if self.subtitles.len() > 1 {
            let count = self.subtitles.len().to_string();
            ui.checkbox(&mut self.read_all, t.read_all_subtitles.replace("{count}", &count));
        }
        if !self.read_all {
            egui::ScrollArea::vertical().max_height(170.0).show(ui, |ui| {
                let edit = egui::TextEdit::multiline(&mut self.text)
                    .desired_rows(5)
                    .desired_width(f32::INFINITY)
                    .hint_text(t.type_what_to_say);
                let response = ui.add(edit);
                if std::mem::take(&mut self.start_typing) {
                    response.request_focus();
                }
            });
        }
        let offers = || self.windows.iter().chain(&self.natural);
        let chosen = offers().find(|offer| offer.speaker == *speaker);
        ui.horizontal(|ui| {
            inspector::row_name(ui, t.choose_voice);
            egui::ComboBox::from_id_salt("voice")
                .selected_text(chosen.map(|offer| t.voice_name(offer)).unwrap_or_default())
                .width(ui.available_width() - 8.0)
                .height(400.0)
                .show_ui(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.spacing_mut().button_padding.y = 3.0;
                    ui.spacing_mut().interact_size.y = 0.0;
                    let groups =
                        [(t.voices_on_computer, &self.windows), (t.voices_natural, &self.natural)];
                    for (title, offers) in groups {
                        if offers.is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(title).font(theme::bold(13.0)).color(theme::INK_SOFT));
                        for offer in offers {
                            let name = t.voice_name(offer);
                            ui.selectable_value(speaker, offer.speaker.clone(), name);
                        }
                        ui.allocate_space(vec2(0.0, 6.0));
                    }
                });
        });
        inspector::slider_with(ui, t.speed, speed, SPEED, true, TIMES);
    }
}
