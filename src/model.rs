//! Project data: one timeline holding clips in order. There are no gaps, so a
//! clip's position follows from the clips before it.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// Shortest allowed clip, in seconds.
pub const MIN_CLIP: f64 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fps {
    pub num: u32,
    pub den: u32,
}

impl Fps {
    pub const PREVIEW: Fps = Fps { num: 30, den: 1 };

    pub fn value(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// Phones often report rates like 29.98. Snap to the nearest standard rate, 60 at most.
    pub fn snap(raw: f64) -> Fps {
        const STANDARD: [(u32, u32); 8] = [
            (24000, 1001),
            (24, 1),
            (25, 1),
            (30000, 1001),
            (30, 1),
            (50, 1),
            (60000, 1001),
            (60, 1),
        ];
        if !raw.is_finite() || raw <= 0.0 {
            return Fps { num: 30, den: 1 };
        }
        let raw = raw.clamp(10.0, 60.0);
        let nearest = STANDARD
            .iter()
            .map(|&(num, den)| Fps { num, den })
            .min_by(|a, b| (a.value() - raw).abs().total_cmp(&(b.value() - raw).abs()))
            .unwrap();
        if (nearest.value() - raw).abs() / raw < 0.02 {
            nearest
        } else {
            Fps { num: raw.round() as u32, den: 1 }
        }
    }
}

/// Facts about one source file. Width and height are as displayed, after phone rotation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub path: PathBuf,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: Fps,
    pub has_audio: bool,
    pub hdr: bool,
    /// The file does not state its color matrix, so it has to be guessed from the size.
    pub untagged_color: bool,
}

impl Media {
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

/// A piece of the timeline: the source from `start` to `end`, in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    pub media: Arc<Media>,
    pub start: f64,
    pub end: f64,
    pub volume: f32,
}

impl Clip {
    pub fn len(&self) -> f64 {
        self.end - self.start
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    #[default]
    FirstClip,
    Wide,
    Tall,
    Square,
}

impl Aspect {
    pub const ALL: [Aspect; 4] = [Aspect::FirstClip, Aspect::Wide, Aspect::Tall, Aspect::Square];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub clips: Vec<Clip>,
    pub aspect: Aspect,
}

fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

impl Project {
    pub fn is_empty(&self) -> bool {
        self.clips.is_empty()
    }

    pub fn total(&self) -> f64 {
        self.clips.iter().map(Clip::len).sum()
    }

    fn next_id(&self) -> u64 {
        self.clips.iter().map(|c| c.id).max().unwrap_or(0) + 1
    }

    pub fn index_of(&self, id: u64) -> Option<usize> {
        self.clips.iter().position(|c| c.id == id)
    }

    pub fn get(&self, id: u64) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }

    /// Timeline position where clip `index` starts.
    pub fn start_of(&self, index: usize) -> f64 {
        self.clips[..index].iter().map(Clip::len).sum()
    }

    /// Timeline time -> (clip index, seconds into that clip). Past the end gives the end of the last clip.
    pub fn locate(&self, time: f64) -> Option<(usize, f64)> {
        let mut left = time.max(0.0);
        for (i, clip) in self.clips.iter().enumerate() {
            if left < clip.len() {
                return Some((i, left));
            }
            left -= clip.len();
        }
        self.clips.last().map(|c| (self.clips.len() - 1, c.len()))
    }

    pub fn append(&mut self, media: Media) -> u64 {
        let id = self.next_id();
        let end = media.duration;
        self.clips.push(Clip { id, media: Arc::new(media), start: 0.0, end, volume: 1.0 });
        id
    }

    /// Whether a cut is possible here. Too close to a clip edge is not.
    pub fn can_split(&self, time: f64) -> bool {
        time < self.total()
            && self.locate(time).is_some_and(|(i, inside)| {
                inside >= MIN_CLIP && self.clips[i].len() - inside >= MIN_CLIP
            })
    }

    /// Cuts at `time` and returns the id of the right half.
    pub fn split(&mut self, time: f64) -> Option<u64> {
        if !self.can_split(time) {
            return None;
        }
        let (i, inside) = self.locate(time)?;
        let id = self.next_id();
        let mut right = self.clips[i].clone();
        right.id = id;
        right.start += inside;
        self.clips[i].end = right.start;
        self.clips.insert(i + 1, right);
        Some(id)
    }

    pub fn remove(&mut self, id: u64) {
        self.clips.retain(|c| c.id != id);
    }

    /// Moves clip `from` to position `to`, counted after it has been taken out.
    pub fn move_clip(&mut self, from: usize, to: usize) {
        if from < self.clips.len() {
            let clip = self.clips.remove(from);
            self.clips.insert(to.min(self.clips.len()), clip);
        }
    }

    /// Drags one end of a clip to `source_time` in the source, clamped to what is valid.
    pub fn trim(&mut self, id: u64, edge: Edge, source_time: f64) {
        if let Some(clip) = self.clips.iter_mut().find(|c| c.id == id) {
            match edge {
                Edge::Start => clip.start = source_time.min(clip.end - MIN_CLIP).max(0.0),
                Edge::End => {
                    clip.end = source_time.max(clip.start + MIN_CLIP).min(clip.media.duration)
                }
            }
        }
    }

    /// The clips from `time` onward, with the first one shortened to match.
    pub fn tail(&self, time: f64) -> Vec<Clip> {
        let Some((i, inside)) = self.locate(time) else { return Vec::new() };
        let mut clips = self.clips[i..].to_vec();
        clips[0].start += inside;
        clips.retain(|c| c.len() > 0.0);
        clips
    }

    /// Full output size (width, height). Always even, as video encoders require.
    pub fn canvas(&self) -> (u32, u32) {
        let Some(first) = self.clips.first() else { return (1920, 1080) };
        let short = self
            .clips
            .iter()
            .map(|c| c.media.width.min(c.media.height))
            .max()
            .unwrap_or(1080) as f64;
        match self.aspect {
            Aspect::FirstClip => (even(first.media.width as f64), even(first.media.height as f64)),
            Aspect::Wide => (even(short * 16.0 / 9.0), even(short)),
            Aspect::Tall => (even(short), even(short * 16.0 / 9.0)),
            Aspect::Square => (even(short), even(short)),
        }
    }

    /// Output frame rate: the highest of all clips, so none becomes choppier.
    pub fn fps(&self) -> Fps {
        self.clips
            .iter()
            .map(|c| c.media.fps)
            .max_by(|a, b| a.value().total_cmp(&b.value()))
            .unwrap_or(Fps::PREVIEW)
    }
}

/// Scales down so the long side is at most `limit`. Never scales up.
pub fn limit_long_side((w, h): (u32, u32), limit: u32) -> (u32, u32) {
    let scale = (limit as f64 / w.max(h) as f64).min(1.0);
    (even(w as f64 * scale), even(h as f64 * scale))
}

/// Scales down so the short side is at most `limit`. Never scales up.
pub fn limit_short_side((w, h): (u32, u32), limit: u32) -> (u32, u32) {
    let scale = (limit as f64 / w.min(h) as f64).min(1.0);
    (even(w as f64 * scale), even(h as f64 * scale))
}

/// Undo and redo by keeping whole copies of the project, which is tiny.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    const LIMIT: usize = 200;

    /// Records one change. `before` is the project as it was.
    pub fn record(&mut self, before: Project) {
        self.undo.push(before);
        if self.undo.len() > Self::LIMIT {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self, current: &mut Project) -> bool {
        Self::step(&mut self.undo, &mut self.redo, current)
    }

    pub fn redo(&mut self, current: &mut Project) -> bool {
        Self::step(&mut self.redo, &mut self.undo, current)
    }

    fn step(from: &mut Vec<Project>, to: &mut Vec<Project>, current: &mut Project) -> bool {
        let Some(target) = from.pop() else { return false };
        to.push(std::mem::replace(current, target));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(duration: f64, width: u32, height: u32) -> Media {
        Media {
            path: "a.mp4".into(),
            duration,
            width,
            height,
            fps: Fps { num: 30, den: 1 },
            has_audio: true,
            hdr: false,
            untagged_color: false,
        }
    }

    fn project(lengths: &[f64]) -> Project {
        let mut p = Project::default();
        for &d in lengths {
            p.append(media(d, 1920, 1080));
        }
        p
    }

    #[test]
    fn split_keeps_total_and_source_is_continuous() {
        let mut p = project(&[10.0, 5.0]);
        let right = p.split(4.0).unwrap();
        assert_eq!(p.clips.len(), 3);
        assert_eq!(p.clips[1].id, right);
        assert_eq!((p.clips[0].start, p.clips[0].end), (0.0, 4.0));
        assert_eq!((p.clips[1].start, p.clips[1].end), (4.0, 10.0));
        assert!((p.total() - 15.0).abs() < 1e-9);
    }

    #[test]
    fn split_refuses_edges_and_beyond_the_end() {
        let mut p = project(&[10.0, 5.0]);
        for t in [0.0, 0.05, 9.95, 10.0, 15.0, 99.0] {
            assert!(p.split(t).is_none(), "should not cut at {t}");
        }
        assert_eq!(p.clips.len(), 2);
    }

    #[test]
    fn locate_boundaries_belong_to_the_next_clip() {
        let p = project(&[10.0, 5.0]);
        assert_eq!(p.locate(0.0), Some((0, 0.0)));
        assert_eq!(p.locate(10.0), Some((1, 0.0)));
        assert_eq!(p.locate(15.0), Some((1, 5.0)));
        assert_eq!(Project::default().locate(1.0), None);
    }

    #[test]
    fn trim_stays_inside_the_source() {
        let mut p = project(&[10.0]);
        let id = p.clips[0].id;
        p.trim(id, Edge::End, 99.0);
        assert_eq!(p.clips[0].end, 10.0);
        p.trim(id, Edge::Start, -5.0);
        assert_eq!(p.clips[0].start, 0.0);
        p.trim(id, Edge::Start, 50.0);
        assert!((p.clips[0].len() - MIN_CLIP).abs() < 1e-9);
    }

    #[test]
    fn move_clip_reorders() {
        let mut p = project(&[1.0, 2.0, 3.0]);
        let ids: Vec<_> = p.clips.iter().map(|c| c.id).collect();
        p.move_clip(0, 2);
        assert_eq!(p.clips.iter().map(|c| c.id).collect::<Vec<_>>(), [ids[1], ids[2], ids[0]]);
        p.move_clip(2, 0);
        assert_eq!(p.clips.iter().map(|c| c.id).collect::<Vec<_>>(), ids);
    }

    #[test]
    fn tail_starts_inside_the_right_clip() {
        let p = project(&[10.0, 5.0]);
        let tail = p.tail(12.0);
        assert_eq!(tail.len(), 1);
        assert_eq!((tail[0].start, tail[0].end), (2.0, 5.0));
        assert!(p.tail(15.0).is_empty());
    }

    #[test]
    fn undo_and_redo_restore_exactly() {
        let mut p = project(&[10.0]);
        let mut h = History::default();
        let before = p.clone();
        h.record(p.clone());
        p.split(5.0);
        let after = p.clone();
        assert!(h.undo(&mut p));
        assert_eq!(p, before);
        assert!(h.redo(&mut p));
        assert_eq!(p, after);
        assert!(!h.redo(&mut p));
    }

    #[test]
    fn canvas_follows_the_chosen_shape() {
        let mut p = Project::default();
        p.append(media(1.0, 1080, 1920));
        p.append(media(1.0, 1920, 1080));
        assert_eq!(p.canvas(), (1080, 1920));
        p.aspect = Aspect::Wide;
        assert_eq!(p.canvas(), (1920, 1080));
        p.aspect = Aspect::Square;
        assert_eq!(p.canvas(), (1080, 1080));
        assert_eq!(limit_long_side((3840, 2160), 1280), (1280, 720));
        assert_eq!(limit_short_side((1080, 1920), 720), (720, 1280));
        assert_eq!(limit_short_side((640, 360), 720), (640, 360));
    }

    #[test]
    fn odd_frame_rates_snap_to_standard_ones() {
        assert_eq!(Fps::snap(29.98), Fps { num: 30000, den: 1001 });
        assert_eq!(Fps::snap(30.0), Fps { num: 30, den: 1 });
        assert_eq!(Fps::snap(240.0), Fps { num: 60, den: 1 });
        assert_eq!(Fps::snap(15.0), Fps { num: 15, den: 1 });
        assert_eq!(Fps::snap(f64::NAN), Fps { num: 30, den: 1 });
    }
}
