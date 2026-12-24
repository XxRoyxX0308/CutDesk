//! The timeline: draws all lanes and turns mouse movements into [`Action`]s.
//! It never changes the project itself.
//!
//! From top to bottom: ruler, lanes on top, main lane, sound lanes.

use crate::ffmpeg::PEAKS_PER_SECOND;
use crate::inspector::describe;
use crate::lang::Text;
use crate::model::{Clip, Edge, Kind, Lane, Project, Target};
use crate::previews::Previews;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, pos2, vec2,
};
use std::collections::HashSet;
use std::path::PathBuf;

const RULER: f32 = 28.0;
const GAP: f32 = 5.0;
const MAIN_THUMBS: f32 = 52.0;
const MAIN_WAVE: f32 = 28.0;
const MAIN_HEIGHT: f32 = MAIN_THUMBS + MAIN_WAVE;
const SIDE_HEIGHT: f32 = 38.0;
/// The empty lanes at the top and bottom, where clips can be dropped to start a new lane.
const SPARE_HEIGHT: f32 = 28.0;
const SCROLLBAR: f32 = 10.0;
/// Empty space before time zero.
const LEAD: f32 = 20.0;
const HANDLE: f32 = 10.0;
/// How close, in points, before something snaps.
const SNAP: f32 = 8.0;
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
    Move { id: u64, target: Target },
    EditText(u64),
    AddOnTop,
    AddSound,
}

/// `last_x` is the mouse position already dealt with, so that holding still causes no work.
enum Drag {
    Trim { original: Box<Clip>, original_start: f64, edge: Edge, press_x: f32, last_x: f32 },
    /// `grab` is how far inside the clip the mouse took hold.
    Move { id: u64, grab: f32 },
    Playhead { last_x: f32 },
}

pub struct Timeline {
    zoom: f32,
    scroll: f32,
    scroll_down: f32,
    drag: Option<Drag>,
    fit: bool,
    width: f32,
}

impl Default for Timeline {
    fn default() -> Self {
        Timeline { zoom: 50.0, scroll: 0.0, scroll_down: 0.0, drag: None, fit: true, width: 0.0 }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Row {
    SpareTop,
    Lane(Lane),
    SpareSound,
}

impl Row {
    fn height(self) -> f32 {
        match self {
            Row::SpareTop | Row::SpareSound => SPARE_HEIGHT,
            Row::Lane(Lane::Main) => MAIN_HEIGHT,
            Row::Lane(_) => SIDE_HEIGHT,
        }
    }
}

fn rows(project: &Project) -> Vec<Row> {
    let mut rows = vec![Row::SpareTop];
    rows.extend((0..project.over.len()).rev().map(|i| Row::Lane(Lane::Over(i))));
    rows.push(Row::Lane(Lane::Main));
    rows.extend((0..project.sound.len()).map(|i| Row::Lane(Lane::Sound(i))));
    rows.push(Row::SpareSound);
    rows
}

/// Height at which every lane is visible.
pub fn full_height(project: &Project) -> f32 {
    let lanes: f32 = rows(project).iter().map(|r| r.height() + GAP).sum();
    RULER + GAP + lanes + SCROLLBAR + GAP
}

/// Where things are on screen right now.
struct Map {
    area: Rect,
    /// The part below the ruler.
    lanes: Rect,
    /// Screen position of time zero.
    origin: f32,
    zoom: f32,
    rows: Vec<(Row, Rect)>,
}

impl Map {
    fn x(&self, time: f64) -> f32 {
        self.origin + time as f32 * self.zoom
    }

    fn time(&self, x: f32) -> f64 {
        ((x - self.origin) / self.zoom) as f64
    }

    fn row(&self, row: Row) -> Option<Rect> {
        self.rows.iter().find(|(r, _)| *r == row).map(|(_, rect)| *rect)
    }

    fn clip(&self, row: Rect, start: f64, length: f64) -> Rect {
        Rect::from_min_size(
            pos2(self.x(start), row.top()),
            vec2(length as f32 * self.zoom, row.height()),
        )
    }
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
        let size = vec2(ui.available_width(), ui.available_height());
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        self.width = area.width();
        // Music may reach past the end of the movie.
        let last = project.clips().map(Clip::until).fold(project.total(), f64::max) as f32;
        if self.fit {
            self.fit = false;
            let total = project.total() as f32;
            self.zoom = ((area.width() - LEAD * 3.0) / total.max(1.0)).clamp(*ZOOM.start(), 120.0);
            self.scroll = 0.0;
        }

        let content = LEAD + last * self.zoom + area.width() * 0.3;
        let max_scroll = (content - area.width()).max(0.0);
        let max_down = (full_height(project) - area.height()).max(0.0);
        self.wheel(ui, area, max_down);
        if view.playing && self.drag.is_none() {
            let x = LEAD + view.playhead as f32 * self.zoom - self.scroll;
            if x < 0.0 || x > area.width() - LEAD {
                self.scroll += x - area.width() * 0.1;
            }
        }
        if !matches!(self.drag, Some(Drag::Trim { .. })) {
            self.scroll = self.scroll.clamp(0.0, max_scroll);
        }
        self.scroll_down = self.scroll_down.clamp(0.0, max_down);

        let ruler = Rect::from_min_size(area.min, vec2(area.width(), RULER));
        let lanes = Rect::from_min_max(
            pos2(area.left(), ruler.bottom()),
            pos2(area.right(), area.bottom() - SCROLLBAR - GAP),
        );
        let mut map = Map {
            area,
            lanes,
            origin: area.left() + LEAD - self.scroll,
            zoom: self.zoom,
            rows: Vec::new(),
        };
        let mut top = lanes.top() + GAP - self.scroll_down;
        for row in rows(project) {
            let rect = Rect::from_min_size(pos2(area.left(), top), vec2(area.width(), row.height()));
            map.rows.push((row, rect));
            top = rect.bottom() + GAP;
        }

        paint_ruler(&ui.painter_at(area), &map, ruler);
        self.background_input(ui, &map, ruler, &mut actions);

        // While the front of a main clip is dragged, everything before it slides along, so that
        // the edge stays under the mouse and the rest of the timeline stands still.
        if let Some(Drag::Trim { original, edge: Edge::Start, .. }) = &self.drag
            && let Some((Lane::Main, index)) = project.spot(original.id)
        {
            let shorter = original.len() - project.main[index].len();
            map.origin += shorter as f32 * self.zoom;
        }

        let painter = ui.painter_at(lanes);
        self.spare_rows(ui, &painter, &map, view, &mut actions);
        for &(row, row_rect) in &map.rows {
            let Row::Lane(lane) = row else { continue };
            if lane != Lane::Main {
                painter.rect_filled(row_rect, 0, Color32::from_black_alpha(26));
            }
            let mut start = 0.0;
            for clip in project.lane(lane) {
                if lane != Lane::Main {
                    start = clip.at;
                }
                let rect = map.clip(row_rect, start, clip.len());
                start += clip.len();
                if !rect.intersects(lanes) {
                    continue;
                }
                let selected = view.selected == Some(clip.id);
                let lifted = matches!(self.drag, Some(Drag::Move { id, .. }) if id == clip.id);
                let opacity = if lifted { 0.35 } else { 1.0 };
                paint_clip(&painter, &map, clip, rect, view, previews, opacity);
                self.clip_input(ui, &map, project, clip, rect, selected, &mut actions);
                if selected && !lifted {
                    paint_selection(&painter, rect);
                }
            }
        }

        self.drag_clip(ui, &painter, &map, view, previews, &mut actions);
        self.drag_edge(ui, &painter, &map, view, &mut actions);
        paint_playhead(&ui.painter_at(area), &map, map.x(view.playhead));
        self.scrollbar(ui, area, content, max_scroll);
        actions
    }

    fn wheel(&mut self, ui: &egui::Ui, area: Rect, max_down: f32) {
        if !ui.rect_contains_pointer(area) || self.drag.is_some() {
            return;
        }
        let (scroll, zoom, pointer, alt) = ui.input(|i| {
            (i.smooth_scroll_delta(), i.zoom_delta(), i.pointer.hover_pos(), i.modifiers.alt)
        });
        if zoom != 1.0 {
            let anchor = pointer.map_or(0.0, |p| p.x - area.left());
            self.zoom_at(zoom, anchor);
        } else if alt && max_down > 0.0 {
            self.scroll_down -= scroll.y;
        } else {
            self.scroll -= scroll.x + scroll.y;
        }
    }

    /// Clicking or dragging on the ruler, or on empty mat, moves the playhead.
    fn background_input(
        &mut self,
        ui: &egui::Ui,
        map: &Map,
        ruler: Rect,
        actions: &mut Vec<Action>,
    ) {
        let back = ui.interact(map.lanes, ui.scope_id().with("mat"), Sense::click());
        if back.clicked() {
            actions.push(Action::Select(None));
            if let Some(pos) = back.interact_pointer_pos() {
                actions.push(Action::Seek(map.time(pos.x)));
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
                actions.push(Action::Seek(map.time(pos.x)));
            }
        } else if matches!(self.drag, Some(Drag::Playhead { .. })) {
            self.drag = None;
            actions.push(Action::SeekDone);
        }
    }

    /// The empty lanes say what they are for, and can be clicked to add something.
    fn spare_rows(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        map: &Map,
        view: &View,
        actions: &mut Vec<Action>,
    ) {
        for (row, is_empty, hint, symbol) in [
            (
                Row::SpareTop,
                view.project.over.is_empty(),
                view.text.lane_on_top,
                egui_phosphor::regular::STACK,
            ),
            (
                Row::SpareSound,
                view.project.sound.is_empty(),
                view.text.lane_sound,
                egui_phosphor::regular::MUSIC_NOTES,
            ),
        ] {
            let Some(rect) = map.row(row).filter(|_| is_empty) else { continue };
            let rect = rect.with_max_x(map.area.right() - GAP).with_min_x(map.area.left() + LEAD);
            let id = ui.scope_id().with(("spare", hint));
            let response = ui.interact(rect.intersect(map.lanes), id, Sense::click());
            let color = if response.hovered() { theme::MAT_INK } else { theme::WAVE };
            let outline = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
                rect.left_top(),
            ];
            let stroke = Stroke::new(1.0, color.gamma_multiply(0.5));
            painter.extend(Shape::dashed_line(&outline, stroke, 5.0, 5.0));
            painter.text(
                rect.left_center() + vec2(10.0, 0.0),
                Align2::LEFT_CENTER,
                format!("{symbol}  {hint}"),
                theme::regular(12.5),
                color,
            );
            if response.clicked() {
                actions.push(match row {
                    Row::SpareSound => Action::AddSound,
                    _ => Action::AddOnTop,
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn clip_input(
        &mut self,
        ui: &egui::Ui,
        map: &Map,
        project: &Project,
        clip: &Clip,
        rect: Rect,
        selected: bool,
        actions: &mut Vec<Action>,
    ) {
        let id = ui.scope_id().with(("clip", clip.id));
        let body = ui
            .interact(rect.intersect(map.lanes), id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        let pointer = body.interact_pointer_pos();
        if body.clicked() {
            actions.push(Action::Select(Some(clip.id)));
            if let Some(pos) = pointer {
                actions.push(Action::Seek(map.time(pos.x)));
                actions.push(Action::SeekDone);
            }
        }
        if body.double_clicked() && clip.text().is_some() {
            actions.push(Action::EditText(clip.id));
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
            let left = if edge == Edge::Start { rect.left() } else { rect.right() - width };
            let grip = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
            let response = ui
                .interact(grip.intersect(map.lanes), id.with(edge == Edge::Start), Sense::drag())
                .on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal);
            if response.drag_started()
                && let Some(press) = ui.input(|i| i.pointer.press_origin())
            {
                self.drag = Some(Drag::Trim {
                    original: Box::new(clip.clone()),
                    original_start: project.start_of(clip.id).unwrap_or(0.0),
                    edge,
                    press_x: press.x,
                    last_x: press.x,
                });
                actions.push(Action::Select(Some(clip.id)));
                actions.push(Action::TrimStarted);
            }
        }
    }

    /// Moves `time` onto the playhead or the edge of another clip, if one is near.
    fn snap(&self, view: &View, skip: u64, time: f64) -> Option<f64> {
        let project = view.project;
        let mut marks = vec![0.0, view.playhead];
        for clip in project.clips().filter(|c| c.id != skip) {
            if let Some(start) = project.start_of(clip.id) {
                marks.extend([start, start + clip.len()]);
            }
        }
        let reach = (SNAP / self.zoom) as f64;
        marks
            .into_iter()
            .filter(|mark| (mark - time).abs() < reach)
            .min_by(|a, b| (a - time).abs().total_cmp(&(b - time).abs()))
    }

    fn drag_edge(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        map: &Map,
        view: &View,
        actions: &mut Vec<Action>,
    ) {
        let project = view.project;
        let Some(Drag::Trim { original, original_start, edge, press_x, last_x }) = &self.drag
        else {
            return;
        };
        let (id, edge, press_x, last_x) = (original.id, *edge, *press_x, *last_x);
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        let Some((lane, index)) = project.spot(id) else {
            self.drag = None;
            return;
        };
        if let Some(pointer) = pointer.filter(|p| p.x != last_x) {
            let mut moved = ((pointer.x - press_x) / self.zoom) as f64;
            let old = original_start + if edge == Edge::End { original.len() } else { 0.0 };
            // The front of a main clip has no fixed place on the timeline to snap to.
            if !(lane == Lane::Main && edge == Edge::Start)
                && let Some(mark) = self.snap(view, id, old + moved)
            {
                moved = mark - old;
            }
            let from = if edge == Edge::Start { original.start } else { original.end };
            actions.push(Action::Trim { id, edge, source_time: from + moved * original.speed });
            if let Some(Drag::Trim { last_x, .. }) = &mut self.drag {
                *last_x = pointer.x;
            }
        }
        if let Some(row) = map.row(Row::Lane(lane)) {
            let clip = &project.lane(lane)[index];
            let rect = map.clip(row, project.start_of(id).unwrap_or(0.0), clip.len());
            let x = if edge == Edge::Start { rect.left() } else { rect.right() };
            bubble(painter, pos2(x, rect.center().y), &theme::time_label(clip.len()));
        }
        if !down {
            self.drag = None;
            actions.push(Action::TrimDone { id, edge });
        }
    }

    fn drag_clip(
        &mut self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        map: &Map,
        view: &View,
        previews: &mut Previews,
        actions: &mut Vec<Action>,
    ) {
        let Some(Drag::Move { id, grab }) = self.drag else { return };
        let project = view.project;
        let (down, pointer) = ui.input(|i| (i.pointer.primary_down(), i.pointer.latest_pos()));
        let (Some((from, index)), Some(pointer)) = (project.spot(id), pointer) else {
            self.drag = None;
            return;
        };
        let clip = &project.lane(from)[index];
        let length = clip.len();
        let target = self.target(map, view, clip, pointer, grab);
        if !down {
            self.drag = None;
            let stays = match target {
                Target::Main(to) => from == Lane::Main && to == index,
                Target::Over { lane, at } => from == Lane::Over(lane) && at == clip.at,
                Target::Sound { lane, at } => from == Lane::Sound(lane) && at == clip.at,
            };
            if !stays {
                actions.push(Action::Move { id, target });
            }
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);

        // Show where it will land.
        match target {
            Target::Main(to) => {
                if let Some(row) = map.row(Row::Lane(Lane::Main)) {
                    let others = project.main.iter().filter(|c| c.id != id).take(to);
                    let mut time: f64 = others.map(Clip::len).sum();
                    if from == Lane::Main && to > index {
                        time += length;
                    }
                    let x = map.x(time);
                    let marker = Rect::from_x_y_ranges(x - 2.0..=x + 2.0, row.y_range());
                    painter.rect_filled(marker.expand2(vec2(0.0, 3.0)), 2, theme::INK);
                }
            }
            Target::Over { lane, at } | Target::Sound { lane, at } => {
                let (row, spare) = if matches!(target, Target::Over { .. }) {
                    (Row::Lane(Lane::Over(lane)), Row::SpareTop)
                } else {
                    (Row::Lane(Lane::Sound(lane)), Row::SpareSound)
                };
                if let Some(row) = map.row(row).or_else(|| map.row(spare)) {
                    let landing = map.clip(row, at, length);
                    painter.rect_filled(landing, 2, theme::BLADE.gamma_multiply(0.25));
                    let edge = Stroke::new(1.5, theme::BLADE);
                    painter.rect_stroke(landing, 2, edge, StrokeKind::Inside);
                }
            }
        }
        let height = if from == Lane::Main { MAIN_HEIGHT } else { SIDE_HEIGHT };
        let ghost = Rect::from_min_size(
            pos2(pointer.x - grab, pointer.y - height / 2.0),
            vec2(length as f32 * self.zoom, height),
        );
        paint_clip(painter, map, clip, ghost, view, previews, 0.75);
        painter.rect_stroke(ghost, 0, Stroke::new(2.0, theme::BLADE), StrokeKind::Outside);

        // Keep going when the clip is held against either side.
        let edge = 40.0;
        let push = (pointer.x - (map.area.right() - edge)).max(0.0)
            - ((map.area.left() + edge) - pointer.x).max(0.0);
        if push != 0.0 {
            self.scroll += push.clamp(-edge, edge) * 0.3;
            ui.ctx().request_repaint();
        }
    }

    fn target(&self, map: &Map, view: &View, clip: &Clip, pointer: Pos2, grab: f32) -> Target {
        let project = view.project;
        // The nearest lane that can take this kind of clip.
        let fits = |row: &Row| {
            let is_sound = matches!(row, Row::SpareSound | Row::Lane(Lane::Sound(_)));
            is_sound == clip.is_sound()
        };
        let row = map
            .rows
            .iter()
            .filter(|(row, _)| fits(row))
            .min_by(|a, b| {
                let distance =
                    |rect: &Rect| (rect.top() - pointer.y).max(pointer.y - rect.bottom()).max(0.0);
                distance(&a.1).total_cmp(&distance(&b.1))
            })
            .map_or(Row::Lane(Lane::Main), |(row, _)| *row);

        let length = clip.len();
        let mut at = map.time(pointer.x - grab).max(0.0);
        let front = self.snap(view, clip.id, at).map(|mark| mark - at);
        let back = self.snap(view, clip.id, at + length).map(|mark| mark - at - length);
        let shift = [front, back].into_iter().flatten().min_by(|a, b| a.abs().total_cmp(&b.abs()));
        at = (at + shift.unwrap_or(0.0)).max(0.0);
        match row {
            Row::Lane(Lane::Main) => {
                // It lands before the first other clip whose middle is right of the mouse.
                let mut start = 0.0;
                let mut index = 0;
                for other in &project.main {
                    let middle = map.x(start + other.len() / 2.0);
                    start += other.len();
                    if other.id != clip.id && middle < pointer.x {
                        index += 1;
                    }
                }
                Target::Main(index)
            }
            Row::Lane(Lane::Over(lane)) => Target::Over { lane, at },
            Row::Lane(Lane::Sound(lane)) => Target::Sound { lane, at },
            Row::SpareTop => Target::Over { lane: project.over.len(), at },
            Row::SpareSound => Target::Sound { lane: project.sound.len(), at },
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

fn paint_ruler(painter: &egui::Painter, map: &Map, ruler: Rect) {
    const STEPS: [f32; 15] = [
        0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
        7200.0,
    ];
    let area = map.area;
    let step = STEPS.into_iter().find(|s| s * map.zoom >= 72.0).unwrap_or(14400.0);
    let major = step * map.zoom;
    painter.rect_filled(area, 0, theme::MAT);
    let first = ((area.left() - map.origin) / major).floor().max(0.0) as i32;
    for n in first.. {
        let x = map.origin + n as f32 * major;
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

fn bubble(painter: &egui::Painter, at: Pos2, text: &str) {
    let galley = painter.layout_no_wrap(text.to_owned(), theme::bold(13.0), theme::ON_BLADE);
    let rect = Align2::CENTER_CENTER.anchor_size(at, galley.size() + vec2(14.0, 6.0));
    painter.rect_filled(rect, 5, theme::BLADE);
    painter.galley(rect.min + vec2(7.0, 3.0), galley, theme::ON_BLADE);
}

fn paint_clip(
    painter: &egui::Painter,
    map: &Map,
    clip: &Clip,
    full: Rect,
    view: &View,
    previews: &mut Previews,
    opacity: f32,
) {
    // Leave a sliver of mat visible at each cut.
    let gap = if full.width() > 6.0 { 1.0 } else { 0.0 };
    let rect = full.shrink2(vec2(gap, 0.0));
    let visible = rect.intersect(map.lanes);
    if visible.width() <= 0.0 || visible.height() <= 0.0 {
        return;
    }
    let mut painter = painter.with_clip_rect(visible.intersect(painter.clip_rect()));
    painter.multiply_opacity(opacity);
    let missing = clip.media().is_some_and(|m| view.missing.contains(&m.path));
    let is_text = clip.text().is_some();
    let is_main = rect.height() >= MAIN_HEIGHT;
    painter.rect_filled(
        rect,
        0,
        match (missing, is_text) {
            (true, _) => theme::ALERT_FILL,
            (_, true) => theme::TAPE,
            _ => theme::CLIP,
        },
    );

    if !missing && let Some(media) = clip.media() {
        // Points per second of the source file.
        let scale = map.zoom / clip.speed as f32;
        let zero = full.left() - clip.start as f32 * scale;
        let source = Source { zero, scale, visible };
        if media.kind == Kind::Sound {
            paint_wave(&painter, clip, rect.shrink2(vec2(0.0, 2.0)), &source, previews);
        } else {
            let height = if is_main { MAIN_THUMBS } else { rect.height() };
            let strip = Rect::from_min_size(full.min, vec2(full.width(), height));
            paint_thumbs(&painter, clip, strip, &source, previews);
            if is_main {
                let wave = Rect::from_min_max(pos2(full.left(), strip.bottom()), full.max);
                paint_wave(&painter, clip, wave, &source, previews);
            }
        }
    }
    paint_fades(&painter, clip, full, map.zoom);

    if clip.is_sound() {
        // The movie ends with the picture, so the rest of the music will not be heard.
        let end = map.x(view.project.total());
        if end < rect.right() {
            let rest = rect.with_min_x(end.max(rect.left()));
            painter.rect_filled(rest, 0, theme::MAT.gamma_multiply(0.8));
        }
    }

    if rect.width() > 40.0 {
        let (symbol, name) = describe(clip);
        let (label, color) = match (missing, is_text) {
            (true, _) => (view.text.file_missing.to_owned(), theme::ALERT),
            (_, true) => (format!("{symbol}  {name}"), theme::TAPE_INK),
            // The pictures already say what a main clip is.
            _ if is_main => (name, Color32::WHITE),
            _ => (format!("{symbol}  {name}"), Color32::WHITE),
        };
        let galley = painter.layout_no_wrap(label, theme::regular(12.0), color);
        // Stay in view while the clip is scrolled partly out.
        let grip = if view.selected == Some(clip.id) { HANDLE } else { 0.0 };
        let left = (rect.left() + grip).max(visible.left());
        let at = pos2(left + 5.0, rect.top() + 5.0);
        if !is_text {
            let back = Rect::from_min_size(at, galley.size() + vec2(10.0, 3.0));
            painter.rect_filled(back, 3, Color32::from_black_alpha(150));
        }
        painter.galley(at + vec2(5.0, 1.5), galley, color);
    }
    let mut marks = String::new();
    if clip.has_sound() && clip.volume <= 0.0 {
        marks += egui_phosphor::regular::SPEAKER_SLASH;
    }
    if clip.speed != 1.0 {
        marks += &format!("  {}x", clip.speed);
    }
    if !marks.is_empty() && rect.width() > 40.0 {
        let galley =
            painter.layout_no_wrap(marks.trim().to_owned(), theme::regular(12.0), Color32::WHITE);
        let size = galley.size() + vec2(10.0, 3.0);
        let at = rect.right_bottom() - vec2(HANDLE + 4.0, 4.0) - size;
        painter.rect_filled(Rect::from_min_size(at, size), 3, Color32::from_black_alpha(190));
        painter.galley(at + vec2(5.0, 1.5), galley, Color32::WHITE);
    }
}

/// Fades are drawn as dark wedges, and a blend as a bright one.
fn paint_fades(painter: &egui::Painter, clip: &Clip, rect: Rect, zoom: f32) {
    let shade = Color32::from_black_alpha(140);
    let width = |seconds: f64| (seconds as f32 * zoom).min(rect.width());
    let wedge = |points: [Pos2; 3], color: Color32| {
        painter.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
    };
    if clip.fade_in > 0.0 {
        let x = rect.left() + width(clip.fade_in);
        wedge([rect.left_top(), pos2(x, rect.top()), rect.left_bottom()], shade);
    }
    if clip.fade_out > 0.0 {
        let x = rect.right() - width(clip.fade_out);
        wedge([pos2(x, rect.top()), rect.right_top(), rect.right_bottom()], shade);
    }
    if clip.blend > 0.0 {
        let x = rect.left() + width(clip.blend);
        let color = theme::BLADE.gamma_multiply(0.55);
        wedge([rect.left_top(), pos2(x, rect.top()), rect.left_bottom()], color);
    }
}

/// Connects source time to screen position for one clip.
struct Source {
    /// Screen position of the source's time zero.
    zero: f32,
    /// Points per second of the source.
    scale: f32,
    visible: Rect,
}

/// Fills a strip with pictures. Tiles are tied to the source video, not to the clip's edge, so
/// they stand still while the clip is trimmed.
fn paint_thumbs(
    painter: &egui::Painter,
    clip: &Clip,
    strip: Rect,
    source: &Source,
    previews: &mut Previews,
) {
    let Some(media) = clip.media() else { return };
    let aspect = media.width as f32 / media.height.max(1) as f32;
    let width = (strip.height() * aspect).clamp(12.0, 240.0);
    let is_image = media.kind == Kind::Image;
    // Times are rounded to steps of a power of two, so zooming reuses pictures.
    let step = 2f64.powf(((width / source.scale) as f64).log2().floor()).max(0.125);
    let zero = if is_image { strip.left() } else { source.zero };
    let first = ((source.visible.left() - zero) / width).floor().max(0.0) as i32;
    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let mut texture = None;
    for n in first.. {
        let x = zero + n as f32 * width;
        if x > source.visible.right() {
            break;
        }
        let (millis, index) = if is_image {
            (1000, 0)
        } else {
            let time = ((x - zero) / source.scale) as f64;
            ((step * 1000.0) as u64, (time / step + 1e-3) as u64)
        };
        // Until a picture is ready, its neighbor stands in.
        texture = previews.thumb(media, millis, index).or(texture);
        if let Some(texture) = texture {
            let tile = Rect::from_min_size(pos2(x, strip.top()), vec2(width, strip.height()));
            painter.image(texture, tile, uv, Color32::WHITE);
        }
    }
}

fn paint_wave(
    painter: &egui::Painter,
    clip: &Clip,
    strip: Rect,
    source: &Source,
    previews: &mut Previews,
) {
    const PITCH: f32 = 3.0;
    let Some(media) = clip.media().filter(|m| m.has_audio) else { return };
    if clip.volume <= 0.0 {
        return;
    }
    let wave = previews.wave(media);
    let peaks = wave.lock().unwrap();
    let zero = source.zero;
    let index =
        |x: f32| ((x - zero) / source.scale * PEAKS_PER_SECOND as f32).max(0.0) as usize;
    let middle = strip.center().y;
    let mut n = ((source.visible.left() - zero) / PITCH).floor() as i64;
    loop {
        let x = zero + n as f32 * PITCH;
        if x > source.visible.right() {
            break;
        }
        let from = index(x);
        let to = index(x + PITCH).max(from + 1).min(peaks.len());
        let Some(range) = peaks.get(from..to) else { break };
        let peak = range.iter().copied().fold(0.0, f32::max) * clip.volume;
        // The square root lets quiet speech show up next to loud parts.
        let half = (peak.min(1.0).sqrt() * (strip.height() / 2.0 - 2.0)).max(0.5);
        let bar = Rect::from_min_max(pos2(x, middle - half), pos2(x + PITCH - 1.0, middle + half));
        painter.rect_filled(bar, 0, theme::WAVE);
        n += 1;
    }
}

fn paint_selection(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(rect, 2, Stroke::new(2.5, theme::BLADE), StrokeKind::Outside);
    let width = HANDLE.min(rect.width() / 3.0);
    for left in [rect.left(), rect.right() - width] {
        let grip = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
        painter.rect_filled(grip, 0, theme::BLADE);
        if width >= 8.0 {
            let center = grip.center();
            for dx in [-1.5, 1.5] {
                let y = center.y - 6.0..=center.y + 6.0;
                painter.vline(center.x + dx, y, Stroke::new(1.0, theme::ON_BLADE));
            }
        }
    }
}

/// A knife blade whose straight edge is the exact cutting position.
fn paint_playhead(painter: &egui::Painter, map: &Map, x: f32) {
    let area = map.area;
    let line = Rect::from_min_max(pos2(x - 1.0, area.top()), pos2(x + 1.0, map.lanes.bottom()));
    // A dark edge keeps the line visible on bright pictures.
    painter.rect_filled(line.expand2(vec2(1.0, 0.0)), 0, Color32::from_black_alpha(110));
    painter.rect_filled(line, 0, theme::BLADE);
    let top = area.top() + 2.0;
    painter.add(Shape::convex_polygon(
        vec![
            pos2(x - 1.0, top),
            pos2(x + 11.0, top),
            pos2(x + 11.0, top + 9.0),
            pos2(x - 1.0, top + 21.0),
        ],
        theme::BLADE,
        Stroke::NONE,
    ));
    painter.line_segment(
        [pos2(x + 1.0, top + 12.0), pos2(x + 11.0, top + 2.0)],
        Stroke::new(1.0, theme::ON_BLADE.gamma_multiply(0.5)),
    );
}
