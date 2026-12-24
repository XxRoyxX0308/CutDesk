//! The timeline: draws the clips and turns mouse movements into [`Action`]s.
//! It never changes the project itself.

use crate::lang::Text;
use crate::model::{Clip, Edge, Project};
use crate::previews::Previews;
use crate::ffmpeg::PEAKS_PER_SECOND;
use crate::theme;
use eframe::egui::{self, Align2, Color32, CursorIcon, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::collections::HashSet;
use std::path::PathBuf;

pub const HEIGHT: f32 = RULER + GAP + CLIP_HEIGHT + GAP + SCROLLBAR + GAP;
const RULER: f32 = 28.0;
const GAP: f32 = 6.0;
const THUMBS: f32 = 60.0;
const WAVE: f32 = 34.0;
const CLIP_HEIGHT: f32 = THUMBS + WAVE;
const SCROLLBAR: f32 = 10.0;
/// Empty space before time zero.
const LEAD: f32 = 20.0;
const HANDLE: f32 = 10.0;
/// Points per second of video.
const ZOOM: std::ops::RangeInclusive<f32> = 0.05..=400.0;

#[derive(Debug, PartialEq)]
pub enum Action {
    Seek(f64),
    SeekDone,
    Select(Option<u64>),
    TrimStarted,
    Trim { id: u64, edge: Edge, source_time: f64 },
    TrimDone { id: u64, edge: Edge },
    Move { from: usize, to: usize },
}

/// `last_x` is the mouse position already dealt with, so that holding still causes no work.
enum Drag {
    Trim { original: Clip, edge: Edge, press_x: f32, last_x: f32 },
    /// `grab` is where inside the clip the mouse took hold.
    Move { id: u64, grab: f32 },
    Playhead { last_x: f32 },
}

pub struct Timeline {
    zoom: f32,
    scroll: f32,
    drag: Option<Drag>,
    fit: bool,
    width: f32,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline { zoom: 50.0, scroll: 0.0, drag: None, fit: true, width: 0.0 }
    }
}

/// What the timeline needs to know in order to draw.
pub struct View<'a> {
    pub project: &'a Project,
    pub selected: Option<u64>,
    pub playhead: f64,
    pub playing: bool,
    pub missing: &'a HashSet<PathBuf>,
    pub text: &'a Text,
}

impl Timeline {
    /// Zooms so the whole project is visible, the next time it is drawn.
    pub fn show_all(&mut self) {
        self.fit = true;
    }

    /// Zooms around the playhead, or the middle if the playhead is not visible.
    pub fn zoom_by(&mut self, factor: f32, playhead: f64) {
        let x = LEAD + playhead as f32 * self.zoom - self.scroll;
        let anchor = if (0.0..=self.width).contains(&x) { x } else { self.width / 2.0 };
        self.zoom_at(factor, anchor);
    }

    fn zoom_at(&mut self, factor: f32, anchor: f32) {
        let time = (anchor + self.scroll - LEAD) / self.zoom;
        self.zoom = (self.zoom * factor).clamp(*ZOOM.start(), *ZOOM.end());
        self.scroll = time * self.zoom + LEAD - anchor;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, view: &View, previews: &mut Previews) -> Vec<Action> {
        let mut actions = Vec::new();
        let project = view.project;
        let total = project.total() as f32;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
        self.width = area.width();
        if self.fit {
            self.fit = false;
            self.zoom = ((area.width() - LEAD * 3.0) / total.max(1.0)).clamp(*ZOOM.start(), 120.0);
            self.scroll = 0.0;
        }
        self.wheel(ui, area);
        let content = LEAD + total * self.zoom + area.width() * 0.3;
        let max_scroll = (content - area.width()).max(0.0);
        if view.playing && self.drag.is_none() {
            let x = LEAD + view.playhead as f32 * self.zoom - self.scroll;
            if x < 0.0 || x > area.width() - LEAD {
                self.scroll += x - area.width() * 0.1;
            }
        }
        if !matches!(self.drag, Some(Drag::Trim { .. })) {
            self.scroll = self.scroll.clamp(0.0, max_scroll);
        }

        let ruler = Rect::from_min_size(area.min, vec2(area.width(), RULER));
        let track =
            Rect::from_min_size(area.min + vec2(0.0, RULER + GAP), vec2(area.width(), CLIP_HEIGHT));
        let origin = area.left() + LEAD - self.scroll;
        let zoom = self.zoom;
        let time_at = |x: f32| ((x - origin) / zoom) as f64;

        let painter = ui.painter_at(area);
        self.paint_ruler(&painter, area, ruler, origin);

        // Clicking or dragging on the ruler, or on empty mat, moves the playhead.
        let back = ui.interact(track, ui.scope_id().with("mat"), Sense::click());
        if back.clicked() {
            actions.push(Action::Select(None));
            if let Some(pos) = back.interact_pointer_pos() {
                actions.push(Action::Seek(time_at(pos.x)));
                actions.push(Action::SeekDone);
            }
        }
        let scrub = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
        if scrub.is_pointer_button_down_on() {
            let handled = match self.drag {
                Some(Drag::Playhead { last_x }) => Some(last_x),
                _ => None,
            };
            if let Some(pos) = scrub.interact_pointer_pos().filter(|p| Some(p.x) != handled) {
                self.drag = Some(Drag::Playhead { last_x: pos.x });
                actions.push(Action::Seek(time_at(pos.x)));
            }
        } else if matches!(self.drag, Some(Drag::Playhead { .. })) {
            self.drag = None;
            actions.push(Action::SeekDone);
        }

        // While the front of a clip is dragged, everything before it slides along,
        // so that the edge stays under the mouse and the rest of the timeline stands still.
        let slide = match &self.drag {
            Some(Drag::Trim { original, edge: Edge::Start, .. }) => project
                .get(original.id)
                .map_or(0.0, |clip| (clip.start - original.start) as f32 * zoom),
            _ => 0.0,
        };
        let mut left = origin + slide;
        let mut rects = Vec::with_capacity(project.clips.len());
        for clip in &project.clips {
            let width = clip.len() as f32 * zoom;
            rects.push(Rect::from_min_size(pos2(left, track.top()), vec2(width, CLIP_HEIGHT)));
            left += width;
        }

        for (clip, &rect) in project.clips.iter().zip(&rects) {
            if rect.right() < area.left() || rect.left() > area.right() {
                continue;
            }
            let selected = view.selected == Some(clip.id);
            let lifted = matches!(self.drag, Some(Drag::Move { id, .. }) if id == clip.id);
            paint_clip(&painter, area, clip, rect, zoom, view, previews, if lifted { 0.35 } else { 1.0 });
            self.clip_input(ui, area, clip, rect, selected, &time_at, &mut actions);
            if selected && !lifted {
                paint_selection(&painter, rect);
            }
        }

        self.drag_clip(ui, &painter, area, view, &rects, previews, &mut actions);
        self.drag_edge(ui, &painter, project, &rects, &mut actions);
        paint_playhead(&painter, area, track, origin + slide + view.playhead as f32 * zoom);
        self.scrollbar(ui, area, content, max_scroll);
        actions
    }

    fn wheel(&mut self, ui: &egui::Ui, area: Rect) {
        if !ui.rect_contains_pointer(area) || self.drag.is_some() {
            return;
        }
        let (scroll, zoom, pointer) =
            ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos()));
        if zoom != 1.0 {
            let anchor = pointer.map_or(0.0, |p| p.x - area.left());
            self.zoom_at(zoom, anchor);
        } else {
            self.scroll -= scroll.x + scroll.y;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn clip_input(
        &mut self,
        ui: &egui::Ui,
        area: Rect,
        clip: &Clip,
        rect: Rect,
        selected: bool,
        time_at: &dyn Fn(f32) -> f64,
        actions: &mut Vec<Action>,
    ) {
        let id = ui.scope_id().with(("clip", clip.id));
        let body = ui
            .interact(rect.intersect(area), id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        let pointer = body.interact_pointer_pos();
        if body.clicked() {
            actions.push(Action::Select(Some(clip.id)));
            if let Some(pos) = pointer {
                actions.push(Action::Seek(time_at(pos.x)));
                actions.push(Action::SeekDone);
            }
        }
        if body.drag_started() {
            actions.push(Action::Select(Some(clip.id)));
            let press = ui.input(|i| i.pointer.press_origin()).or(pointer);
            let grab = press.map_or(0.0, |p| p.x - rect.left());
            self.drag = Some(Drag::Move { id: clip.id, grab });
        }

        // Unselected clips get narrower grips, so that a click near a cut still selects.
        let width = if selected { HANDLE } else { HANDLE * 0.6 }.min(rect.width() / 3.0);
        for edge in [Edge::Start, Edge::End] {
            let grip = match edge {
                Edge::Start => Rect::from_min_size(rect.min, vec2(width, CLIP_HEIGHT)),
                Edge::End => {
                    Rect::from_min_size(rect.right_top() - vec2(width, 0.0), vec2(width, CLIP_HEIGHT))
                }
            };
            let response = ui
                .interact(grip.intersect(area), id.with(edge == Edge::Start), Sense::drag())
                .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
            if response.drag_started()
                && let Some(press) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = Some(Drag::Trim {
                    original: clip.clone(),
                    edge,
                    press_x: press.x,
                    last_x: press.x,
                });
                actions.push(Action::Select(Some(clip.id)));
                actions.push(Action::TrimStarted);
            }
        }
    }

    fn drag_edge(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        project: &Project,
        rects: &[Rect],
        actions: &mut Vec<Action>,
    ) {
        let Some(Drag::Trim { original, edge, press_x, last_x }) = &mut self.drag else { return };
        let (id, edge) = (original.id, *edge);
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        if let Some(pointer) = pointer.filter(|p| p.x != *last_x) {
            *last_x = pointer.x;
            let from = if edge == Edge::Start { original.start } else { original.end };
            let source_time = from + ((pointer.x - *press_x) / self.zoom) as f64;
            actions.push(Action::Trim { id, edge, source_time });
        }
        if let Some(i) = project.index_of(id) {
            let x = if edge == Edge::Start { rects[i].left() } else { rects[i].right() };
            let label = theme::time_label(project.clips[i].len());
            let galley = painter.layout_no_wrap(label, theme::bold(13.0), theme::ON_BLADE);
            let bubble = Align2::CENTER_CENTER
                .anchor_size(pos2(x, rects[i].center().y), galley.size() + vec2(14.0, 6.0));
            painter.rect_filled(bubble, 5, theme::BLADE);
            painter.galley(bubble.min + vec2(7.0, 3.0), galley, theme::ON_BLADE);
        }
        if !down {
            self.drag = None;
            actions.push(Action::TrimDone { id, edge });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn drag_clip(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        area: Rect,
        view: &View,
        rects: &[Rect],
        previews: &mut Previews,
        actions: &mut Vec<Action>,
    ) {
        let Some(Drag::Move { id, grab }) = self.drag else { return };
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        let (Some(from), Some(pointer)) = (view.project.index_of(id), pointer) else {
            self.drag = None;
            return;
        };
        // The clip lands before the first other clip whose middle is right of the mouse.
        let to = rects
            .iter()
            .enumerate()
            .filter(|(i, rect)| *i != from && rect.center().x < pointer.x)
            .count();
        if !down {
            self.drag = None;
            if to != from {
                actions.push(Action::Move { from, to });
            }
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let ghost = Rect::from_min_size(
            pos2(pointer.x - grab, rects[from].top() - 5.0),
            rects[from].size(),
        );
        let clip = &view.project.clips[from];
        paint_clip(painter, area, clip, ghost, self.zoom, view, previews, 0.85);
        painter.rect_stroke(ghost, 0, Stroke::new(2.0, theme::BLADE), StrokeKind::Outside);
        if to != from {
            let slot = if to < from { rects[to].left() } else { rects[to].right() };
            let marker = Rect::from_x_y_ranges(slot - 2.0..=slot + 2.0, rects[from].y_range());
            painter.rect_filled(marker.expand2(vec2(0.0, 4.0)), 2, theme::INK);
        }
        // Keep going when the clip is held against either side.
        let edge = 40.0;
        let push = (pointer.x - (area.right() - edge)).max(0.0)
            - ((area.left() + edge) - pointer.x).max(0.0);
        if push != 0.0 {
            self.scroll += push.clamp(-edge, edge) * 0.3;
            ui.ctx().request_repaint();
        }
    }

    fn paint_ruler(&self, painter: &egui::Painter, area: Rect, ruler: Rect, origin: f32) {
        const STEPS: [f32; 15] = [
            0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
            7200.0,
        ];
        let step = STEPS.into_iter().find(|s| s * self.zoom >= 72.0).unwrap_or(14400.0);
        let major = step * self.zoom;
        painter.rect_filled(area, 0, theme::MAT);
        let first = ((area.left() - origin) / major).floor().max(0.0) as i32;
        for n in first.. {
            let x = origin + n as f32 * major;
            if x > area.right() {
                break;
            }
            painter.vline(x, area.y_range(), Stroke::new(1.0, theme::MAT_LINE));
            for tick in 1..5 {
                let x = x + tick as f32 * major / 5.0;
                let top = ruler.bottom() - 5.0;
                painter.vline(x, top..=ruler.bottom(), Stroke::new(1.0, theme::MAT_LINE));
            }
            let seconds = n as f32 * step;
            let mut label = theme::time_label(seconds as f64);
            if step >= 1.0 {
                label.truncate(label.len() - 2);
            }
            painter.text(
                pos2(x + 5.0, ruler.center().y - 1.0),
                Align2::LEFT_CENTER,
                label,
                theme::regular(12.0),
                theme::MAT_INK,
            );
        }
    }

    fn scrollbar(&mut self, ui: &egui::Ui, area: Rect, content: f32, max_scroll: f32) {
        if max_scroll <= 0.0 || self.scroll < 0.0 {
            return;
        }
        let rail = Rect::from_min_size(
            pos2(area.left() + GAP, area.bottom() - SCROLLBAR - GAP / 2.0),
            vec2(area.width() - GAP * 2.0, SCROLLBAR),
        );
        let length = (rail.width() * area.width() / content).max(40.0);
        let travel = rail.width() - length;
        let left = rail.left() + self.scroll.min(max_scroll) / max_scroll * travel;
        let thumb = Rect::from_min_size(pos2(left, rail.top()), vec2(length, SCROLLBAR));
        let response = ui.interact(thumb, ui.scope_id().with("scrollbar"), Sense::drag());
        if response.dragged() {
            let moved = response.drag_delta().x / travel.max(1.0) * max_scroll;
            self.scroll = (self.scroll + moved).clamp(0.0, max_scroll);
        }
        let active = response.hovered() || response.dragged();
        let color = if active { theme::MAT_INK } else { theme::WAVE.gamma_multiply(0.55) };
        ui.painter().rect_filled(thumb.shrink2(vec2(0.0, 2.0)), 3, color);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_clip(
    painter: &egui::Painter,
    area: Rect,
    clip: &Clip,
    full: Rect,
    zoom: f32,
    view: &View,
    previews: &mut Previews,
    opacity: f32,
) {
    // Leave a sliver of mat visible at each cut.
    let gap = if full.width() > 6.0 { 1.0 } else { 0.0 };
    let rect = full.shrink2(vec2(gap, 0.0));
    let visible = rect.intersect(area);
    if visible.width() <= 0.0 {
        return;
    }
    let mut painter = painter.with_clip_rect(visible);
    painter.multiply_opacity(opacity);
    let missing = view.missing.contains(&clip.media.path);
    painter.rect_filled(rect, 0, if missing { theme::ALERT_FILL } else { theme::CLIP });

    if !missing {
        paint_thumbs(&painter, clip, full, visible, zoom, previews);
        paint_wave(&painter, clip, full, visible, zoom, previews);
    }

    if rect.width() > 46.0 {
        let (label, color) = if missing {
            (view.text.file_missing.to_owned(), theme::ALERT)
        } else {
            (clip.media.name(), Color32::WHITE)
        };
        let galley = painter.layout_no_wrap(label, theme::regular(12.0), color);
        // Stay in view while the clip is scrolled partly out.
        let grip = if view.selected == Some(clip.id) { HANDLE } else { 0.0 };
        let left = (rect.left() + grip).max(visible.left());
        let at = pos2(left + 5.0, rect.top() + 5.0);
        let back = Rect::from_min_size(at, galley.size() + vec2(10.0, 3.0));
        painter.rect_filled(back, 3, Color32::from_black_alpha(150));
        painter.galley(at + vec2(5.0, 1.5), galley, color);
    }
    if clip.volume <= 0.0 && rect.width() > 24.0 {
        painter.text(
            pos2(rect.left() + 7.0, rect.bottom() - WAVE / 2.0),
            Align2::LEFT_CENTER,
            egui_phosphor::regular::SPEAKER_SLASH,
            theme::regular(16.0),
            theme::MAT_INK,
        );
    }
}

/// Fills the upper part with pictures. Tiles are tied to the source video, not to the clip's
/// edge, so they stand still while the clip is trimmed.
fn paint_thumbs(
    painter: &egui::Painter,
    clip: &Clip,
    full: Rect,
    visible: Rect,
    zoom: f32,
    previews: &mut Previews,
) {
    let aspect = clip.media.width as f32 / clip.media.height as f32;
    let width = (THUMBS * aspect).clamp(16.0, 240.0);
    // Times are rounded to steps of a power of two, so zooming reuses pictures.
    let step = 2f64.powf(((width / zoom) as f64).log2().floor()).max(0.125);
    let millis = (step * 1000.0) as u64;
    let zero = full.left() - clip.start as f32 * zoom;
    let first = ((visible.left() - zero) / width).floor().max(0.0) as i32;
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let mut texture = None;
    for n in first.. {
        let x = zero + n as f32 * width;
        if x > visible.right() {
            break;
        }
        let index = (((x - zero) / zoom) as f64 / step + 1e-3) as u64;
        // Until a picture is ready, its neighbor stands in.
        texture = previews.thumb(&clip.media, millis, index).or(texture);
        if let Some(texture) = texture {
            let tile = Rect::from_min_size(pos2(x, full.top()), vec2(width, THUMBS));
            painter.image(texture, tile, uv, Color32::WHITE);
        }
    }
}

fn paint_wave(
    painter: &egui::Painter,
    clip: &Clip,
    full: Rect,
    visible: Rect,
    zoom: f32,
    previews: &mut Previews,
) {
    const PITCH: f32 = 3.0;
    if !clip.media.has_audio || clip.volume <= 0.0 {
        return;
    }
    let wave = previews.wave(&clip.media);
    let peaks = wave.lock().unwrap();
    let zero = full.left() - clip.start as f32 * zoom;
    let index = |x: f32| ((x - zero) / zoom * PEAKS_PER_SECOND as f32).max(0.0) as usize;
    let middle = full.bottom() - WAVE / 2.0;
    let mut n = ((visible.left() - zero) / PITCH).floor() as i64;
    loop {
        let x = zero + n as f32 * PITCH;
        if x > visible.right() {
            break;
        }
        let from = index(x);
        let to = index(x + PITCH).max(from + 1).min(peaks.len());
        let Some(range) = peaks.get(from..to) else { break };
        let peak = range.iter().copied().fold(0.0, f32::max) * clip.volume;
        // The square root lets quiet speech show up next to loud parts.
        let half = (peak.min(1.0).sqrt() * (WAVE / 2.0 - 3.0)).max(0.5);
        let bar = Rect::from_min_max(pos2(x, middle - half), pos2(x + PITCH - 1.0, middle + half));
        painter.rect_filled(bar, 0, theme::WAVE);
        n += 1;
    }
}

fn paint_selection(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(rect, 2, Stroke::new(2.5, theme::BLADE), StrokeKind::Outside);
    let width = HANDLE.min(rect.width() / 3.0);
    for left in [rect.left(), rect.right() - width] {
        let grip = Rect::from_min_size(pos2(left, rect.top()), vec2(width, CLIP_HEIGHT));
        painter.rect_filled(grip, 0, theme::BLADE);
        if width >= 8.0 {
            let center = grip.center();
            for dx in [-1.5, 1.5] {
                let y = center.y - 7.0..=center.y + 7.0;
                painter.vline(center.x + dx, y, Stroke::new(1.0, theme::ON_BLADE));
            }
        }
    }
}

/// A knife blade whose straight edge is the exact cutting position.
fn paint_playhead(painter: &egui::Painter, area: Rect, track: Rect, x: f32) {
    let line = Rect::from_min_max(pos2(x - 1.0, area.top()), pos2(x + 1.0, track.bottom() + GAP));
    // A dark edge keeps the line visible on bright pictures.
    painter.rect_filled(line.expand2(vec2(1.0, 0.0)), 0, Color32::from_black_alpha(110));
    painter.rect_filled(line, 0, theme::BLADE);
    let top = area.top() + 2.0;
    painter.add(egui::Shape::convex_polygon(
        vec![pos2(x - 1.0, top), pos2(x + 11.0, top), pos2(x + 11.0, top + 9.0), pos2(x - 1.0, top + 21.0)],
        theme::BLADE,
        Stroke::NONE,
    ));
    painter.line_segment(
        [pos2(x + 1.0, top + 12.0), pos2(x + 11.0, top + 2.0)],
        Stroke::new(1.0, theme::ON_BLADE.gamma_multiply(0.5)),
    );
}
