//! The panel on the right: everything that can be set for the selected clip, or for the whole
//! movie when nothing is selected. It changes the project directly.

use crate::lang::Text;
use crate::model::{
    Aspect, Backdrop, Backing, Clip, Content, Edge, Kind, Lane, Look, Project, SCALE, Target,
};
use crate::stage::wrap_degrees;
use crate::theme;
use eframe::egui::{
    self, Align, Button, Color32, Layout, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};
use egui_phosphor::regular as icon;

pub const WIDTH: f32 = 330.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Place,
    Text,
    Color,
    Time,
}

#[derive(Default)]
pub struct Inspector {
    tab: Tab,
    /// Put the cursor into the text box as soon as it is shown.
    start_typing: bool,
    /// Changes to one subtitle do not go to the others of the same clip.
    only_this_subtitle: bool,
}

/// Things the panel cannot do by itself.
pub enum Request {
    MakeSubtitles(u64),
    ReadAloud(u64),
    ChangeVoice(u64),
    /// Select a clip and go there.
    Show(u64),
}

impl Inspector {
    /// Opens the text tab, ready to type.
    pub fn edit_text(&mut self) {
        self.tab = Tab::Text;
        self.start_typing = true;
    }

    pub fn show_text(&mut self) {
        self.tab = Tab::Text;
    }

    /// Whether a new look for this clip is meant for all subtitles of the same speech.
    pub fn changes_all_subtitles(&self, clip: &Clip) -> bool {
        clip.subtitle_of.is_some() && !self.only_this_subtitle
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        selected: &mut Option<u64>,
        t: &Text,
    ) -> Option<Request> {
        ui.spacing_mut().item_spacing = vec2(8.0, 9.0);
        let Some(id) = selected.filter(|&id| project.get(id).is_some()) else {
            movie(ui, project, t);
            return None;
        };
        ui.horizontal(|ui| {
            let back = ui.button(icon::CARET_LEFT);
            if theme::named(back, t.movie_settings, t.movie_settings).clicked() {
                *selected = None;
            }
            if let Some(clip) = project.get(id) {
                let (symbol, name) = describe(clip);
                let title = format!("{symbol}  {name}");
                ui.add(egui::Label::new(RichText::new(title).font(theme::bold(15.0))).truncate());
            }
        });

        let clip = project.get(id)?;
        let is_subtitle = clip.subtitle_of.is_some();
        let mut tabs = Vec::new();
        if clip.text().is_some() {
            tabs.push((Tab::Text, t.tab_text));
        }
        if !clip.is_sound() {
            tabs.push((Tab::Place, t.tab_place));
        }
        if !clip.is_sound() && clip.text().is_none() {
            tabs.push((Tab::Color, t.tab_color));
        }
        tabs.push((Tab::Time, if clip.is_still() { t.tab_time } else { t.tab_time_sound }));
        if !tabs.iter().any(|(tab, _)| *tab == self.tab) {
            self.tab = tabs[0].0;
        }
        choices(ui, &mut self.tab, &tabs);
        ui.add_space(2.0);

        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                if is_subtitle && self.tab != Tab::Time {
                    let mut all = !self.only_this_subtitle;
                    ui.checkbox(&mut all, t.change_all_subtitles);
                    self.only_this_subtitle = !all;
                }
                match self.tab {
                    Tab::Text => return self.text(ui, project, id, t),
                    Tab::Place => place(ui, project, id, t),
                    Tab::Color => color(ui, project, id, t),
                    Tab::Time => return time(ui, project, id, t),
                }
                None
            })
            .inner
    }

    fn text(
        &mut self,
        ui: &mut Ui,
        project: &mut Project,
        id: u64,
        t: &Text,
    ) -> Option<Request> {
        const COLORS: [[u8; 3]; 7] = [
            [255, 255, 255],
            [20, 20, 20],
            [255, 207, 36],
            [255, 92, 72],
            [120, 220, 130],
            [92, 170, 255],
            [255, 140, 200],
        ];
        let clip = project.get_mut(id)?;
        let Content::Text(style) = &mut clip.content else { return None };
        let edit = egui::TextEdit::multiline(&mut style.text)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .hint_text(t.type_here);
        let output = edit.show(ui);
        if std::mem::take(&mut self.start_typing) {
            // Select everything, so typing replaces the example text.
            let all = egui::text::CCursorRange::select_all(&output.galley);
            let mut state = output.state;
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), output.response.response.id);
            output.response.response.request_focus();
        }

        ui.horizontal(|ui| {
            for color in COLORS {
                let fill = Color32::from_rgb(color[0], color[1], color[2]);
                let (rect, response) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                ui.painter().rect_filled(rect, 12, fill);
                let edge = if style.color == color {
                    Stroke::new(2.5, theme::BLADE)
                } else {
                    Stroke::new(1.0, theme::LINE)
                };
                ui.painter().rect_stroke(rect.expand(2.0), 14, edge, StrokeKind::Inside);
                if response.clicked() {
                    style.color = color;
                }
            }
            egui::color_picker::color_edit_button_srgb(ui, &mut style.color)
                .on_hover_text(t.other_color);
        });
        label(ui, t.backing);
        choices(
            ui,
            &mut style.backing,
            &[
                (Backing::None, t.backing_none),
                (Backing::Outline, t.backing_outline),
                (Backing::Box, t.backing_box),
            ],
        );
        ui.checkbox(&mut style.bold, t.bold);
        size_slider(ui, &mut clip.look, t);
        let read = ui.button(format!("{}  {}", icon::USER_SOUND, t.read_aloud));
        let read = read.clicked().then_some(Request::ReadAloud(id));
        read.or(subtitle_list(ui, project, id, t))
    }
}

/// All subtitles of the same speech below each other, for reading through and correcting.
fn subtitle_list(ui: &mut Ui, project: &mut Project, id: u64, t: &Text) -> Option<Request> {
    let sisters = project.sister_subtitles(id);
    if sisters.is_empty() {
        return None;
    }
    ui.add_space(6.0);
    label(ui, t.all_subtitles);
    let mut request = None;
    for sister in sisters {
        let Some(clip) = project.get_mut(sister) else { continue };
        let time = theme::time_label(clip.at);
        let Content::Text(style) = &mut clip.content else { continue };
        ui.horizontal(|ui| {
            let button = toggle(sister == id, RichText::new(time).size(12.5));
            if ui.add(button.min_size(vec2(62.0, 28.0))).clicked() {
                request = Some(Request::Show(sister));
            }
            ui.add(
                egui::TextEdit::singleline(&mut style.text)
                    .id_salt(("subtitle", sister))
                    .desired_width(f32::INFINITY),
            );
        });
    }
    request
}

/// Icon and name of a clip.
pub fn describe(clip: &Clip) -> (&'static str, String) {
    if let Some(voice) = &clip.voice {
        return (icon::USER_SOUND, voice.text.replace('\n', " "));
    }
    match clip.media() {
        Some(media) => {
            let symbol = match media.kind {
                Kind::Video => icon::FILM_STRIP,
                Kind::Image => icon::IMAGE,
                Kind::Sound => icon::MUSIC_NOTE,
            };
            (symbol, media.name())
        }
        None => {
            let text = clip.text().map(|s| s.text.replace('\n', " ")).unwrap_or_default();
            (icon::TEXT_T, text)
        }
    }
}

fn movie(ui: &mut Ui, project: &mut Project, t: &Text) {
    ui.label(RichText::new(t.movie_settings).font(theme::bold(17.0)));
    ui.label(RichText::new(t.movie_hint).color(theme::INK_SOFT));
    ui.add_space(6.0);
    label(ui, t.shape);
    for aspect in Aspect::ALL {
        option(ui, &mut project.aspect, aspect, t.aspect(aspect));
    }
    ui.add_space(6.0);
    label(ui, t.backdrop);
    for backdrop in Backdrop::ALL {
        option(ui, &mut project.backdrop, backdrop, t.backdrop(backdrop));
    }
}

fn place(ui: &mut Ui, project: &mut Project, id: u64, t: &Text) {
    let frame = project.frame_shape();
    let lane = project.spot(id).map(|(lane, _)| lane);
    let Some(clip) = project.get_mut(id) else { return };
    let picture = clip.media().map(|m| m.width as f32 / m.height as f32);
    if let Some(picture) = picture {
        presets(ui, &mut clip.look, picture, frame, t);
        if let Some(Lane::Over(_)) = lane {
            label(ui, t.share_frame);
            ui.horizontal(|ui| {
                if ui.button(format!("{}  {}", icon::COLUMNS, t.side_by_side)).clicked() {
                    project.side_by_side(id, false);
                }
                if ui.button(format!("{}  {}", icon::ROWS, t.stacked)).clicked() {
                    project.side_by_side(id, true);
                }
            });
        }
    }
    let Some(look) = project.get_mut(id).map(|c| &mut c.look) else { return };
    if picture.is_none() {
        ui.horizontal(|ui| {
            for (y, name) in [(-0.38, t.at_top), (0.0, t.at_middle), (0.38, t.at_bottom)] {
                if ui.button(name).clicked() {
                    (look.x, look.y, look.rotation) = (0.0, y, 0.0);
                }
            }
        });
    }
    ui.add_space(4.0);
    size_slider(ui, look, t);
    slider(ui, t.angle, &mut look.rotation, -180.0..=180.0, DEGREES);
    ui.horizontal(|ui| {
        let turn = ui.button(icon::ARROW_COUNTER_CLOCKWISE);
        if theme::named(turn, t.turn_left, t.turn_left).clicked() {
            look.rotation = wrap_degrees(look.rotation - 90.0);
        }
        let turn = ui.button(icon::ARROW_CLOCKWISE);
        if theme::named(turn, t.turn_right, t.turn_right).clicked() {
            look.rotation = wrap_degrees(look.rotation + 90.0);
        }
        let flip = ui.add(toggle(look.flip_x, icon::FLIP_HORIZONTAL));
        if theme::named(flip, t.mirror, t.mirror).clicked() {
            look.flip_x = !look.flip_x;
        }
        let flip = ui.add(toggle(look.flip_y, icon::FLIP_VERTICAL));
        if theme::named(flip, t.upside_down, t.upside_down).clicked() {
            look.flip_y = !look.flip_y;
        }
    });
    slider(ui, t.left_right, &mut look.x, -1.0..=1.0, PERCENT);
    slider(ui, t.up_down, &mut look.y, -1.0..=1.0, PERCENT);
    slider(ui, t.opacity, &mut look.opacity, 0.0..=1.0, PERCENT);

    if picture.is_some() {
        ui.add_space(4.0);
        label(ui, t.crop);
        for (side, name) in [t.crop_left, t.crop_top, t.crop_right, t.crop_bottom].iter().enumerate() {
            // Always leave a little of the picture.
            let most = (0.95 - look.crop[(side + 2) % 4]).max(0.0);
            slider(ui, name, &mut look.crop[side], 0.0..=0.95, PERCENT);
            look.crop[side] = look.crop[side].min(most);
        }
    }
    ui.add_space(4.0);
    if ui.add_enabled(!look.is_unplaced(), Button::new(t.reset)).clicked() {
        look.reset_place();
    }

    if let Some(Lane::Over(_)) = lane {
        if ui.button(t.to_main_line).clicked() {
            let time = project.start_of(id).unwrap_or(0.0);
            let index = project.main_at(time).map_or(project.main.len(), |(i, _)| i + 1);
            project.move_clip(id, Target::Main(index));
        }
    } else if ui.button(t.put_on_top).on_hover_text(t.put_on_top_hint).clicked() {
        let at = project.start_of(id).unwrap_or(0.0);
        project.move_clip(id, Target::Over { lane: 0, at });
    }
}

/// Small drawings of a frame with the part that the clip will take.
fn presets(ui: &mut Ui, look: &mut Look, picture: f32, frame: f32, t: &Text) {
    const FILL: [[f32; 4]; 9] = [
        [0.0, 0.0, 1.0, 1.0],
        [0.0, 0.0, 0.5, 1.0],
        [0.5, 0.0, 1.0, 1.0],
        [0.0, 0.0, 1.0, 0.5],
        [0.0, 0.5, 1.0, 1.0],
        [0.0, 0.0, 0.5, 0.5],
        [0.5, 0.0, 1.0, 0.5],
        [0.0, 0.5, 0.5, 1.0],
        [0.5, 0.5, 1.0, 1.0],
    ];
    const CORNERS: [(f32, f32); 4] = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        ui.horizontal_wrapped(|ui| {
            for (slot, name) in FILL.into_iter().zip(t.fill_names) {
                let mut new = *look;
                new.fill(slot, picture, frame);
                preset(ui, look, new, slot, frame, name);
            }
            for ((right, down), name) in CORNERS.into_iter().zip(t.corner_names) {
                let mut new = *look;
                new.corner(right, down, picture, frame);
                let (x, y) = (0.5 + right * 0.27, 0.5 + down * 0.27);
                preset(ui, look, new, [x - 0.16, y - 0.16, x + 0.16, y + 0.16], frame, name);
            }
        });
    });
}

fn preset(ui: &mut Ui, look: &mut Look, new: Look, slot: [f32; 4], frame: f32, name: &str) {
    let (rect, response) = ui.allocate_exact_size(vec2(50.0, 36.0), Sense::click());
    let response = theme::named(response, name, name);
    let active = *look == new;
    let fill = if response.hovered() { theme::RAISED_HOVER } else { theme::RAISED };
    ui.painter().rect_filled(rect, 5, fill);
    if active {
        ui.painter().rect_stroke(rect, 5, Stroke::new(1.5, theme::BLADE), StrokeKind::Inside);
    }
    let room = rect.shrink(7.0);
    let size = if frame > room.width() / room.height() {
        vec2(room.width(), room.width() / frame)
    } else {
        vec2(room.height() * frame, room.height())
    };
    let small = Rect::from_center_size(room.center(), size);
    ui.painter().rect_filled(small, 0, theme::SHADE);
    let at = |x: f32, y: f32| small.min + vec2(x * small.width(), y * small.height());
    let part = Rect::from_min_max(at(slot[0], slot[1]), at(slot[2], slot[3]));
    ui.painter().rect_filled(part.shrink(0.5), 0, theme::BLADE);
    if response.clicked() {
        *look = new;
    }
}

fn color(ui: &mut Ui, project: &mut Project, id: u64, t: &Text) {
    let Some(clip) = project.get_mut(id) else { return };
    let look = &mut clip.look;
    let ready = [
        (t.color_normal, [0.0, 0.0, 0.0]),
        (t.color_vivid, [0.03, 0.15, 0.4]),
        (t.color_soft, [0.12, -0.25, -0.2]),
        (t.color_gray, [0.0, 0.1, -1.0]),
    ];
    ui.horizontal_wrapped(|ui| {
        for (name, values) in ready {
            let active = [look.brightness, look.contrast, look.saturation] == values;
            if ui.add(toggle(active, name)).clicked() {
                [look.brightness, look.contrast, look.saturation] = values;
            }
        }
    });
    ui.add_space(4.0);
    slider(ui, t.brightness, &mut look.brightness, -1.0..=1.0, PERCENT);
    slider(ui, t.contrast, &mut look.contrast, -1.0..=1.0, PERCENT);
    slider(ui, t.saturation, &mut look.saturation, -1.0..=1.0, PERCENT);
}

fn time(ui: &mut Ui, project: &mut Project, id: u64, t: &Text) -> Option<Request> {
    let (lane, index) = project.spot(id)?;
    let clip = project.get(id)?;
    let (is_still, length, speed) = (clip.is_still(), clip.len(), clip.speed);
    if clip.voice.is_some() {
        let button = ui.button(format!("{}  {}", icon::PENCIL_SIMPLE, t.change_words));
        if button.clicked() {
            return Some(Request::ChangeVoice(id));
        }
        ui.add_space(2.0);
    }
    if lane != Lane::Main {
        let mut at = clip.at;
        if number_row(ui, t.starts_at, &mut at) {
            project.move_clip(id, match lane {
                Lane::Sound(lane) => Target::Sound { lane, at },
                Lane::Over(lane) => Target::Over { lane, at },
                Lane::Main => Target::Main(index),
            });
        }
    }
    let mut seconds = length;
    let changed = if is_still {
        let mut value = length as f32;
        let changed = slider(ui, t.length, &mut value, 0.5..=30.0, SECONDS.up_to(3600.0));
        if changed {
            seconds = value as f64;
        }
        changed
    } else {
        number_row(ui, t.length, &mut seconds)
    };
    if changed {
        let end = project.get(id)?.source_time(seconds);
        project.trim(id, Edge::End, end);
    }
    if !is_still {
        let (mut value, mut new) = (speed as f32, speed);
        if slider_with(ui, t.speed, &mut value, SPEED, true, TIMES) {
            new = (value as f64 * 100.0).round() / 100.0;
        }
        ui.horizontal(|ui| {
            for (name, value) in [("0.5x", 0.5), ("1x", 1.0), ("1.5x", 1.5), ("2x", 2.0)] {
                if ui.add(toggle(speed == value, name)).clicked() {
                    new = value;
                }
            }
        });
        if new != speed {
            project.set_speed(id, new);
        }
    }

    let clip = project.get_mut(id)?;
    let has_sound = clip.has_sound();
    if has_sound {
        slider(ui, t.volume, &mut clip.volume, 0.0..=2.0, PERCENT);
        let is_muted = clip.volume <= 0.0;
        let (symbol, name) = if is_muted {
            (icon::SPEAKER_HIGH, t.unmute)
        } else {
            (icon::SPEAKER_SLASH, t.mute)
        };
        if ui.button(format!("{symbol}  {name}")).clicked() {
            clip.volume = if is_muted { 1.0 } else { 0.0 };
        }
    }
    ui.add_space(4.0);
    let longest = (clip.len() as f32).min(5.0);
    seconds_slider(ui, t.fade_in, &mut clip.fade_in, longest);
    seconds_slider(ui, t.fade_out, &mut clip.fade_out, longest);
    if lane == Lane::Main && index > 0 {
        seconds_slider(ui, t.blend, &mut clip.blend, longest.min(3.0));
        ui.label(RichText::new(t.blend_hint).small().color(theme::INK_SOFT));
    }
    let is_video = clip.media().is_some_and(|m| m.kind == Kind::Video);
    if has_sound && is_video {
        ui.add_space(4.0);
        let button = ui.button(format!("{}  {}", icon::MUSIC_NOTE, t.separate_sound));
        if button.on_hover_text(t.separate_sound_hint).clicked() {
            project.separate_sound(id);
        }
    }
    if has_sound {
        let button = ui.button(format!("{}  {}", icon::SUBTITLES, t.make_subtitles));
        if button.on_hover_text(t.make_subtitles_hint).clicked() {
            return Some(Request::MakeSubtitles(id));
        }
    }
    None
}

const SPEED: std::ops::RangeInclusive<f32> = 0.25..=4.0;

// ---- Building blocks ----

/// How a value is written: what it is multiplied by, and what stands behind it.
#[derive(Clone, Copy)]
pub struct Unit {
    factor: f32,
    suffix: &'static str,
    decimals: usize,
    /// Typing allows more than the slider, up to this.
    most: Option<f32>,
}

impl Unit {
    const fn new(factor: f32, suffix: &'static str, decimals: usize) -> Unit {
        Unit { factor, suffix, decimals, most: None }
    }

    const fn up_to(self, most: f32) -> Unit {
        Unit { most: Some(most), ..self }
    }
}

const PERCENT: Unit = Unit::new(100.0, "%", 1);
const DEGREES: Unit = Unit::new(1.0, "\u{B0}", 1);
const SECONDS: Unit = Unit::new(1.0, " s", 2);
pub const TIMES: Unit = Unit::new(1.0, "x", 2);

/// Reads a number as people type it: with or without its unit, and also with the wide digits
/// that Chinese keyboards produce.
fn read_number(text: &str) -> Option<f64> {
    let text: String = text
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3002}' => '.',
            '\u{2212}' => '-',
            ',' => '.',
            c => c,
        })
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-'))
        .collect();
    text.parse().ok()
}

const NUMBER: f32 = 68.0;

/// A box to type a number into. Dragging it sideways works too.
fn number(ui: &mut Ui, name: &str, value: &mut f64, range: [f64; 2], unit: Unit) -> bool {
    let before = *value;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(6.0, 2.0);
        ui.spacing_mut().interact_size = vec2(NUMBER, 24.0);
        ui.style_mut().drag_value_text_style = egui::TextStyle::Small;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = theme::SHADE;
        widgets.inactive.bg_stroke = Stroke::new(1.0, theme::LINE);
        let drag = egui::DragValue::new(value)
            .range(range[0]..=range[1])
            .clamp_existing_to_range(false)
            .speed((range[1] - range[0]).min(200.0) / 400.0)
            .max_decimals(unit.decimals)
            .suffix(unit.suffix)
            .custom_parser(read_number)
            .update_while_editing(false);
        ui.add_sized(vec2(NUMBER, 24.0), drag).accessible_name(name);
    });
    *value != before
}

pub fn row_name(ui: &mut Ui, name: &str) {
    // The controls themselves carry the name for screen readers.
    let (rect, _) = ui.allocate_exact_size(vec2(NAME, 22.0), Sense::hover());
    let ink = ui.visuals().text_color();
    let font = theme::regular(13.5);
    ui.painter_at(rect).text(rect.left_center(), egui::Align2::LEFT_CENTER, name, font, ink);
}

/// Name and a number of seconds, without a slider.
fn number_row(ui: &mut Ui, name: &str, seconds: &mut f64) -> bool {
    let row = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        row_name(ui, name);
        number(ui, name, seconds, [0.0, 86400.0], SECONDS)
    })
    .inner
}

fn label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(theme::bold(13.5)).color(theme::INK_SOFT));
}

fn size_slider(ui: &mut Ui, look: &mut Look, t: &Text) {
    slider_with(ui, t.size, &mut look.scale, SCALE, true, PERCENT);
}

fn seconds_slider(ui: &mut Ui, name: &str, value: &mut f64, longest: f32) {
    let mut seconds = *value as f32;
    if slider(ui, name, &mut seconds, 0.0..=longest.max(0.1), SECONDS) {
        *value = (seconds as f64 * 100.0).round() / 100.0;
    }
}

fn slider(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    unit: Unit,
) -> bool {
    slider_with(ui, name, value, range, false, unit)
}

/// Width of the names in front of sliders.
const NAME: f32 = 84.0;

/// Name, slider and number in one row. Returns whether the user changed it.
pub fn slider_with(
    ui: &mut Ui,
    name: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    logarithmic: bool,
    unit: Unit,
) -> bool {
    let row = vec2(ui.available_width(), 26.0);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().interact_size.y = 22.0;
        row_name(ui, name);
        ui.spacing_mut().slider_width = (ui.available_width() - NUMBER - 18.0).max(60.0);
        let slider = egui::Slider::new(value, range.clone())
            .show_value(false)
            .logarithmic(logarithmic)
            .smallest_positive(0.01)
            // A number typed beyond the end of the slider stays.
            .clamping(egui::SliderClamping::Never);
        let slid = ui.add(slider).accessible_name(name).changed();
        let limits = [*range.start(), unit.most.unwrap_or(*range.end())];
        if slid {
            *value = value.clamp(limits[0], limits[1]);
        }
        let factor = unit.factor as f64;
        let mut shown = (*value * unit.factor) as f64;
        let typed = number(ui, name, &mut shown, limits.map(|l| l as f64 * factor), unit);
        if typed {
            *value = (shown / factor) as f32;
        }
        slid || typed
    })
    .inner
}

fn toggle<'a>(on: bool, text: impl Into<egui::WidgetText>) -> Button<'a> {
    let edge = if on { theme::BLADE } else { theme::RAISED };
    Button::new(text.into()).stroke(Stroke::new(1.5, edge))
}

/// One of several choices in a row of equal buttons.
fn choices<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, all: &[(T, &str)]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.spacing_mut().button_padding.x = 2.0;
        let width = (ui.available_width() - 5.0 * (all.len() - 1) as f32) / all.len() as f32;
        for (value, name) in all {
            let text = RichText::new(*name).size(13.5);
            let button = toggle(current == value, text).min_size(vec2(width, 32.0));
            if ui.add(button).clicked() {
                *current = *value;
            }
        }
    });
}

/// One of several choices, one per row.
fn option<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, name: &str) -> Response {
    let on = *current == value;
    let mark = if on { icon::RADIO_BUTTON } else { icon::CIRCLE };
    let size = vec2(ui.available_width(), 34.0);
    let row = toggle(on, format!("{mark}  {name}")).min_size(size);
    let response = ui.add(row);
    if response.clicked() {
        *current = value;
    }
    response
}

#[cfg(test)]
mod tests {
    use super::read_number;

    #[test]
    fn numbers_are_read_the_way_people_type_them() {
        assert_eq!(read_number("36"), Some(36.0));
        assert_eq!(read_number(" -12.5 % "), Some(-12.5));
        assert_eq!(read_number("1.5x"), Some(1.5));
        assert_eq!(read_number("0,75"), Some(0.75));
        // Wide digits, as typed with a Chinese keyboard: 45.5
        assert_eq!(read_number("\u{FF14}\u{FF15}\u{FF0E}\u{FF15}"), Some(45.5));
        assert_eq!(read_number("abc"), None);
        assert_eq!(read_number(""), None);
    }
}
