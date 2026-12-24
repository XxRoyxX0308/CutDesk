//! The picture in the middle of the window. Clips can be picked, moved, resized and turned
//! right there.

use crate::compose::Place;
use crate::model::{Clip, Look, Project, SCALE};
use crate::theme;
use eframe::egui::{
    self, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, Vec2, pos2, vec2,
};

/// How close to a line, in points on screen, before a clip snaps to it.
const SNAP: f32 = 7.0;
const HANDLE: f32 = 6.0;

pub enum Action {
    Select(Option<u64>),
    Change { id: u64, look: Look },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Move,
    Resize,
    Turn,
}

struct Drag {
    id: u64,
    grab: Grab,
    before: Look,
    press: Pos2,
}

pub struct Stage {
    drag: Option<Drag>,
    /// Where the picture was last drawn.
    pub frame: Rect,
}

impl Default for Stage {
    fn default() -> Stage {
        Stage { drag: None, frame: Rect::ZERO }
    }
}

/// Shares of the frame at which a guide line is shown.
#[derive(Default)]
struct Guides {
    x: Option<f32>,
    y: Option<f32>,
}

impl Stage {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        selected: Option<u64>,
        time: f64,
        texture: Option<egui::TextureId>,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        let area = ui.available_rect_before_wrap();
        // Room around the picture for handles at its edges.
        let room = area.shrink(16.0);
        let (width, height) = project.canvas();
        let canvas = vec2(width as f32, height as f32);
        let scale = (room.width() / canvas.x).min(room.height() / canvas.y).max(0.01);
        let frame = Rect::from_center_size(area.center(), canvas * scale);
        self.frame = frame;
        let painter = ui.painter_at(area);
        painter.rect_filled(frame, 0, Color32::BLACK);
        if let Some(texture) = texture {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture, frame, uv, Color32::WHITE);
        }

        let visible = project.visible_at(time);
        let chosen = visible.iter().copied().find(|c| Some(c.id) == selected);
        let size = (frame.width(), frame.height());
        let hit = |at: Pos2| {
            let at = at - frame.min;
            visible.iter().rev().find(|c| Place::new(c, size).contains(at.x, at.y)).copied()
        };
        let grab_at = |at: Pos2| -> Option<(&Clip, Grab)> {
            if let Some(clip) = chosen {
                let handles = Handles::new(clip, frame, area);
                if handles.turn.distance(at) < HANDLE * 2.0 {
                    return Some((clip, Grab::Turn));
                }
                if handles.corners.iter().any(|c| c.distance(at) < HANDLE * 2.0) {
                    return Some((clip, Grab::Resize));
                }
                let inside = at - frame.min;
                if Place::new(clip, size).contains(inside.x, inside.y) {
                    return Some((clip, Grab::Move));
                }
            }
            hit(at).map(|clip| (clip, Grab::Move))
        };

        let response = ui.interact(area, ui.scope_id().with("stage"), Sense::click_and_drag());
        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            actions.push(Action::Select(hit(at).map(|c| c.id)));
        }
        if response.drag_started()
            && let Some(press) = ui.input(|i| i.pointer.press_origin())
            && let Some((clip, grab)) = grab_at(press)
        {
            actions.push(Action::Select(Some(clip.id)));
            self.drag = Some(Drag { id: clip.id, grab, before: clip.look, press });
        }

        let mut guides = Guides::default();
        if let Some(drag) = &self.drag {
            let clip = visible.iter().find(|c| c.id == drag.id);
            let pointer = ui.input(|i| i.pointer.latest_pos());
            if let (Some(clip), Some(pointer)) = (clip, pointer) {
                let look = drag.apply(clip, frame, pointer, &mut guides);
                if look != clip.look {
                    actions.push(Action::Change { id: drag.id, look });
                }
            }
            if !ui.input(|i| i.pointer.primary_down()) {
                self.drag = None;
            }
        }

        let grab = self.drag.as_ref().map(|d| d.grab).or_else(|| {
            response.hover_pos().and_then(grab_at).map(|(_, grab)| grab)
        });
        if let Some(grab) = grab {
            ui.ctx().set_cursor_icon(match grab {
                Grab::Move => CursorIcon::Move,
                Grab::Resize => CursorIcon::ResizeNwSe,
                Grab::Turn => CursorIcon::Grabbing,
            });
        }

        let guide = Stroke::new(1.0, theme::BLADE);
        if let Some(x) = guides.x {
            painter.vline(frame.left() + x * frame.width(), frame.y_range(), guide);
        }
        if let Some(y) = guides.y {
            painter.hline(frame.x_range(), frame.top() + y * frame.height(), guide);
        }
        if let Some(clip) = chosen {
            Handles::new(clip, frame, area).paint(&painter);
        }
        actions
    }
}

impl Drag {
    fn apply(&self, clip: &Clip, frame: Rect, pointer: Pos2, guides: &mut Guides) -> Look {
        let mut look = clip.look;
        let before = &self.before;
        let center =
            frame.min + vec2(0.5 + before.x, 0.5 + before.y) * vec2(frame.width(), frame.height());
        match self.grab {
            Grab::Move => {
                let moved = pointer - self.press;
                look.x = before.x + moved.x / frame.width();
                look.y = before.y + moved.y / frame.height();
                let mut trial = clip.clone();
                trial.look = look;
                let corners = Place::new(&trial, (1.0, frame.height() / frame.width())).corners();
                let xs = corners.map(|c| c.0);
                let ys = corners.map(|c| c.1 * frame.width() / frame.height());
                let (dx, x) = snap(xs, 0.5 + look.x, SNAP / frame.width());
                let (dy, y) = snap(ys, 0.5 + look.y, SNAP / frame.height());
                // Exactly the middle, without rounding noise.
                look.x = if x == Some(0.5) { 0.0 } else { look.x + dx };
                look.y = if y == Some(0.5) { 0.0 } else { look.y + dy };
                (guides.x, guides.y) = (x, y);
            }
            Grab::Resize => {
                let from = center.distance(self.press).max(1.0);
                let scale = before.scale * center.distance(pointer) / from;
                let scale = if (scale - 1.0).abs() < 0.02 { 1.0 } else { scale };
                look.scale = scale.clamp(*SCALE.start(), *SCALE.end());
            }
            Grab::Turn => {
                let turned = (pointer - center).angle() - (self.press - center).angle();
                let degrees = before.rotation + turned.to_degrees();
                let nearest = (degrees / 45.0).round() * 45.0;
                let degrees = if (degrees - nearest).abs() < 4.0 { nearest } else { degrees };
                look.rotation = wrap_degrees(degrees);
            }
        }
        look
    }
}

/// To -180 (not included) up to 180.
pub fn wrap_degrees(degrees: f32) -> f32 {
    let wrapped = degrees.rem_euclid(360.0);
    if wrapped > 180.0 { wrapped - 360.0 } else { wrapped }
}

/// How far to shift so that an edge meets the frame's edge or the center its center, and
/// where to draw the guide line. Everything as shares of the frame.
fn snap(edges: [f32; 4], center: f32, reach: f32) -> (f32, Option<f32>) {
    let low = edges.into_iter().fold(f32::MAX, f32::min);
    let high = edges.into_iter().fold(f32::MIN, f32::max);
    [(center, 0.5), (low, 0.0), (high, 1.0)]
        .into_iter()
        .map(|(from, to)| (to - from, to))
        .filter(|(shift, _)| shift.abs() < reach)
        .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
        .map_or((0.0, None), |(shift, line)| (shift, Some(line)))
}

struct Handles {
    outline: [Pos2; 4],
    corners: [Pos2; 4],
    turn: Pos2,
    turn_from: Pos2,
}

impl Handles {
    fn new(clip: &Clip, frame: Rect, area: Rect) -> Handles {
        let place = Place::new(clip, (frame.width(), frame.height()));
        let outline = place.corners().map(|(x, y)| frame.min + vec2(x, y));
        // Keep handles reachable when a clip is larger than the frame.
        let reachable = area.shrink(HANDLE + 1.0);
        let corners = outline.map(|c| reachable.clamp(c));
        let top = outline[0].lerp(outline[1], 0.5);
        let up = Vec2::angled(place.angle - std::f32::consts::FRAC_PI_2);
        let outside = top + up * 28.0;
        // Without room outside, the handle goes inside the picture.
        let turn = if reachable.contains(outside) {
            outside
        } else {
            reachable.shrink(28.0).clamp(top - up * 28.0)
        };
        Handles { outline, corners, turn, turn_from: reachable.clamp(top) }
    }

    fn paint(&self, painter: &egui::Painter) {
        let shadow = Stroke::new(3.5, Color32::from_black_alpha(120));
        let line = Stroke::new(1.5, theme::BLADE);
        for stroke in [shadow, line] {
            painter.add(Shape::closed_line(self.outline.to_vec(), stroke));
            painter.line_segment([self.turn_from, self.turn], stroke);
        }
        for corner in self.corners {
            let square = Rect::from_center_size(corner, Vec2::splat(HANDLE * 2.0));
            painter.rect_filled(square.expand(1.0), 3, Color32::from_black_alpha(120));
            painter.rect_filled(square, 2, theme::BLADE);
        }
        painter.circle_filled(self.turn, HANDLE + 5.0, Color32::from_black_alpha(120));
        painter.circle_filled(self.turn, HANDLE + 4.0, theme::BLADE);
        painter.text(
            self.turn,
            egui::Align2::CENTER_CENTER,
            egui_phosphor::regular::ARROW_CLOCKWISE,
            theme::regular(13.0),
            theme::ON_BLADE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_stay_in_range() {
        assert_eq!(wrap_degrees(190.0), -170.0);
        assert_eq!(wrap_degrees(-190.0), 170.0);
        assert_eq!(wrap_degrees(180.0), 180.0);
        assert_eq!(wrap_degrees(720.0), 0.0);
    }

    #[test]
    fn the_nearest_line_wins() {
        let edges = |low, high| [low, high, high, low];
        assert_eq!(snap(edges(0.3, 0.69), 0.495, 0.01).1, Some(0.5));
        assert_eq!(snap(edges(0.004, 0.4), 0.2, 0.01).1, Some(0.0));
        assert_eq!(snap(edges(0.6, 0.995), 0.8, 0.01).1, Some(1.0));
        assert_eq!(snap(edges(0.2, 0.4), 0.3, 0.01), (0.0, None));
    }
}
