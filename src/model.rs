//! Project data and everything that can be done to it.
//!
//! - The main lane holds clips back to back, so a clip's position follows from those before it.
//! - Lanes above it hold anything shown on top: videos, pictures and text, placed freely in time.
//! - Sound lanes hold music and other sound, also placed freely.
//!
//! Lanes come and go by themselves. Nobody has to manage them.

use crate::speech::Line;
use crate::voice::Voice;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// Shortest allowed clip, in seconds.
pub const MIN_CLIP: f64 = 0.1;
/// Longest time a picture or text can be shown, in seconds.
const MAX_STILL: f64 = 3600.0;
/// How long pictures and text are shown when they are added.
pub const NEW_STILL: f64 = 4.0;
/// Differences below this are rounding noise.
const EPSILON: f64 = 1e-6;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Video,
    Image,
    Sound,
}

/// Facts about one source file. Width and height are as displayed, after phone rotation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub path: PathBuf,
    #[serde(default)]
    pub kind: Kind,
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

/// What is drawn behind the letters of a text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Backing {
    None,
    #[default]
    Outline,
    Box,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TextStyle {
    pub text: String,
    pub color: [u8; 3],
    pub bold: bool,
    pub backing: Backing,
}

impl TextStyle {
    pub fn new(text: &str) -> TextStyle {
        TextStyle {
            text: text.to_owned(),
            color: [255, 255, 255],
            bold: true,
            backing: Backing::Outline,
        }
    }
}

/// Told apart by their fields when loading, which also lets projects from version 0.1 load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Content {
    Media(Arc<Media>),
    Text(TextStyle),
}

/// Where and how a clip appears in the picture.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// Center, as a share of the frame's width and height. Zero is the middle, 0.5 the edge.
    pub x: f32,
    pub y: f32,
    /// 1 means just large enough to touch the frame's edges from inside.
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotation: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    pub opacity: f32,
    /// Share hidden from each side: left, top, right, bottom.
    pub crop: [f32; 4],
    /// All three from -1 to 1, where 0 changes nothing.
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            rotation: 0.0,
            flip_x: false,
            flip_y: false,
            opacity: 1.0,
            crop: [0.0; 4],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 0.0,
        }
    }
}

/// Smallest and largest [`Look::scale`].
pub const SCALE: std::ops::RangeInclusive<f32> = 0.05..=5.0;

impl Look {
    /// Size at scale 1 of a picture of shape `picture` (width / height), as a share of a frame
    /// of shape `frame`.
    fn fit(picture: f32, frame: f32) -> (f32, f32) {
        if picture > frame { (1.0, frame / picture) } else { (picture / frame, 1.0) }
    }

    /// Fills part of the frame completely, hiding what sticks out.
    /// `slot` is left, top, right, bottom as shares of the frame.
    pub fn fill(&mut self, slot: [f32; 4], picture: f32, frame: f32) {
        let (width, height) = (slot[2] - slot[0], slot[3] - slot[1]);
        let shape = frame * width / height;
        let (fit_width, fit_height) = Look::fit(picture, frame);
        self.crop = [0.0; 4];
        if picture > shape {
            let hidden = (1.0 - shape / picture) / 2.0;
            (self.crop[0], self.crop[2]) = (hidden, hidden);
            self.scale = height / fit_height;
        } else {
            let hidden = (1.0 - picture / shape) / 2.0;
            (self.crop[1], self.crop[3]) = (hidden, hidden);
            self.scale = width / fit_width;
        }
        self.x = (slot[0] + slot[2]) / 2.0 - 0.5;
        self.y = (slot[1] + slot[3]) / 2.0 - 0.5;
        self.rotation = 0.0;
    }

    /// Small, near a corner. `right` and `down` are -1 or 1.
    pub fn corner(&mut self, right: f32, down: f32, picture: f32, frame: f32) {
        const SCALE: f32 = 0.36;
        const MARGIN: f32 = 0.03;
        let (width, height) = Look::fit(picture, frame);
        self.crop = [0.0; 4];
        self.rotation = 0.0;
        self.scale = SCALE;
        self.x = right * (0.5 - MARGIN - width * SCALE / 2.0);
        self.y = down * (0.5 - MARGIN * frame.max(1.0) - height * SCALE / 2.0);
    }

    /// Back to the full frame. Colors stay.
    pub fn reset_place(&mut self) {
        let old = *self;
        *self = Look {
            brightness: old.brightness,
            contrast: old.contrast,
            saturation: old.saturation,
            ..Look::default()
        };
    }

    pub fn is_unplaced(&self) -> bool {
        let mut plain = *self;
        plain.reset_place();
        plain == *self
    }
}

fn one() -> f64 {
    1.0
}

/// A piece of the timeline: its content from `start` to `end`, in seconds of the source.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u64,
    #[serde(rename = "media")]
    pub content: Content,
    /// Timeline position. Not used on the main lane.
    #[serde(default)]
    pub at: f64,
    pub start: f64,
    pub end: f64,
    /// 2 plays twice as fast.
    #[serde(default = "one")]
    pub speed: f64,
    pub volume: f32,
    /// Seconds.
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    /// Seconds during which the clip before it on the main lane dissolves into this one.
    #[serde(default)]
    pub blend: f64,
    #[serde(default)]
    pub look: Look,
    /// Only for subtitles: the clip whose speech they show.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle_of: Option<u64>,
    /// Only for sound that was made from text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice: Option<Voice>,
}

impl Clip {
    fn new(id: u64, content: Content) -> Clip {
        let end = match &content {
            Content::Media(media) if media.kind != Kind::Image => media.duration,
            _ => NEW_STILL,
        };
        Clip {
            id,
            content,
            at: 0.0,
            start: 0.0,
            end,
            speed: 1.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            blend: 0.0,
            look: Look::default(),
            subtitle_of: None,
            voice: None,
        }
    }

    /// Seconds on the timeline.
    pub fn len(&self) -> f64 {
        (self.end - self.start) / self.speed
    }

    pub fn until(&self) -> f64 {
        self.at + self.len()
    }

    pub fn media(&self) -> Option<&Arc<Media>> {
        match &self.content {
            Content::Media(media) => Some(media),
            Content::Text(_) => None,
        }
    }

    pub fn text(&self) -> Option<&TextStyle> {
        match &self.content {
            Content::Media(_) => None,
            Content::Text(style) => Some(style),
        }
    }

    pub fn is_sound(&self) -> bool {
        self.media().is_some_and(|m| m.kind == Kind::Sound)
    }

    /// A picture or text, which can be shown for any length of time.
    pub fn is_still(&self) -> bool {
        self.media().is_none_or(|m| m.kind == Kind::Image)
    }

    pub fn has_sound(&self) -> bool {
        self.media().is_some_and(|m| m.has_audio)
    }

    /// Source time that is shown `inside` seconds after the clip begins.
    pub fn source_time(&self, inside: f64) -> f64 {
        self.start + inside * self.speed
    }

    /// The source times between which this clip can be stretched.
    fn limits(&self) -> (f64, f64) {
        match self.media() {
            Some(media) if media.kind != Kind::Image => (0.0, media.duration),
            _ => (-MAX_STILL, MAX_STILL),
        }
    }

    /// Strength from 0 to 1 at a moment inside the clip, for picture and sound alike.
    /// `length` can be shorter than the clip if the movie ends early.
    pub fn fade(&self, inside: f64, length: f64) -> f32 {
        let ramp = |time: f64, over: f64| if over > 0.0 { (time / over).clamp(0.0, 1.0) } else { 1.0 };
        (ramp(inside, self.fade_in) * ramp(length - inside, self.fade_out)) as f32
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

/// What shows where no picture reaches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Backdrop {
    #[default]
    Black,
    White,
    /// A blurred copy of the main clip.
    Blur,
}

impl Backdrop {
    pub const ALL: [Backdrop; 3] = [Backdrop::Black, Backdrop::White, Backdrop::Blur];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

/// Lanes above the main one count upward, sound lanes count downward.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lane {
    Main,
    Over(usize),
    Sound(usize),
}

/// Where a dragged clip is let go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Target {
    /// Position among the other clips of the main lane.
    Main(usize),
    Over { lane: usize, at: f64 },
    Sound { lane: usize, at: f64 },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Project {
    #[serde(alias = "clips")]
    pub main: Vec<Clip>,
    #[serde(default)]
    pub over: Vec<Vec<Clip>>,
    #[serde(default)]
    pub sound: Vec<Vec<Clip>>,
    pub aspect: Aspect,
    #[serde(default)]
    pub backdrop: Backdrop,
}

fn even(v: f64) -> u32 {
    ((v / 2.0).round() as u32 * 2).max(2)
}

fn is_free(lane: &[Clip], at: f64, len: f64) -> bool {
    lane.iter().all(|c| c.until() <= at + EPSILON || c.at >= at + len - EPSILON)
}

/// Puts a clip into the first lane from `lane` on that has room, or into a new one.
fn put(lanes: &mut Vec<Vec<Clip>>, lane: usize, clip: Clip) {
    let free = (lane..lanes.len()).find(|&i| is_free(&lanes[i], clip.at, clip.len()));
    let lane = free.unwrap_or_else(|| {
        lanes.push(Vec::new());
        lanes.len() - 1
    });
    let index = lanes[lane].partition_point(|c| c.at < clip.at);
    lanes[lane].insert(index, clip);
}

/// Moves clips that have come to overlap into other lanes, and drops empty lanes.
fn settle(lanes: &mut Vec<Vec<Clip>>) {
    for (lane, mut clips) in std::mem::take(lanes).into_iter().enumerate() {
        clips.sort_by(|a, b| a.at.total_cmp(&b.at));
        while lanes.len() <= lane {
            lanes.push(Vec::new());
        }
        for clip in clips {
            put(lanes, lane, clip);
        }
    }
    lanes.retain(|lane| !lane.is_empty());
}

impl Project {
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.main.iter().chain(self.over.iter().flatten()).chain(self.sound.iter().flatten())
    }

    pub fn is_empty(&self) -> bool {
        self.clips().next().is_none()
    }

    pub fn lane(&self, lane: Lane) -> &[Clip] {
        match lane {
            Lane::Main => &self.main,
            Lane::Over(i) => &self.over[i],
            Lane::Sound(i) => &self.sound[i],
        }
    }

    fn lane_mut(&mut self, lane: Lane) -> &mut Vec<Clip> {
        match lane {
            Lane::Main => &mut self.main,
            Lane::Over(i) => &mut self.over[i],
            Lane::Sound(i) => &mut self.sound[i],
        }
    }

    /// The lane a clip is on, and its place there.
    pub fn spot(&self, id: u64) -> Option<(Lane, usize)> {
        let lanes = std::iter::once(Lane::Main)
            .chain((0..self.over.len()).map(Lane::Over))
            .chain((0..self.sound.len()).map(Lane::Sound));
        lanes.into_iter().find_map(|lane| {
            self.lane(lane).iter().position(|c| c.id == id).map(|index| (lane, index))
        })
    }

    pub fn get(&self, id: u64) -> Option<&Clip> {
        self.clips().find(|c| c.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Clip> {
        let (lane, index) = self.spot(id)?;
        self.lane_mut(lane).get_mut(index)
    }

    /// Timeline position where main clip `index` starts.
    pub fn main_start(&self, index: usize) -> f64 {
        self.main[..index].iter().map(Clip::len).sum()
    }

    /// Timeline position where any clip starts.
    pub fn start_of(&self, id: u64) -> Option<f64> {
        let (lane, index) = self.spot(id)?;
        Some(match lane {
            Lane::Main => self.main_start(index),
            _ => self.lane(lane)[index].at,
        })
    }

    pub fn main_length(&self) -> f64 {
        self.main_start(self.main.len())
    }

    /// Length of the finished movie. It ends with the picture, so music that is too long is
    /// cut off instead of leaving a black ending.
    pub fn total(&self) -> f64 {
        let last = |lanes: &[Vec<Clip>]| lanes.iter().flatten().map(Clip::until).fold(0.0, f64::max);
        let picture = self.main_length().max(last(&self.over));
        if picture > 0.0 { picture } else { last(&self.sound) }
    }

    /// Timeline time -> (main clip index, seconds into that clip). `None` past the end.
    pub fn main_at(&self, time: f64) -> Option<(usize, f64)> {
        let mut left = time.max(0.0);
        for (i, clip) in self.main.iter().enumerate() {
            if left < clip.len() - EPSILON {
                return Some((i, left));
            }
            left -= clip.len();
        }
        None
    }

    /// Clips with a picture at `time`, from bottom to top.
    pub fn visible_at(&self, time: f64) -> Vec<&Clip> {
        // At the very end, the last frame is still on screen.
        let time = time.min(self.total() - 0.02).max(0.0);
        let main = self.main_at(time).map(|(i, _)| &self.main[i]);
        let over = self.over.iter().flatten().filter(|c| (c.at..c.until()).contains(&time));
        main.into_iter().chain(over).collect()
    }

    fn next_id(&self) -> u64 {
        self.clips().map(|c| c.id).max().unwrap_or(0) + 1
    }

    /// Adds a video or picture to the end of the main lane.
    pub fn append(&mut self, media: Media) -> u64 {
        let id = self.next_id();
        self.main.push(Clip::new(id, Content::Media(Arc::new(media))));
        id
    }

    /// Makes a clip small and puts it into a corner that nothing else is using.
    fn put_in_free_corner(&self, clip: &mut Clip) {
        const CORNERS: [(f32, f32); 4] = [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)];
        let Some(picture) = clip.media().map(|m| m.width as f32 / m.height as f32) else { return };
        let is_taken = |&(right, down): &(f32, f32)| {
            self.over.iter().flatten().any(|other| {
                let together = other.at < clip.until() && clip.at < other.until();
                let place = (other.look.x * right, other.look.y * down);
                together && other.media().is_some() && place.0 > 0.1 && place.1 > 0.1
            })
        };
        let free = CORNERS.into_iter().find(|corner| !is_taken(corner));
        let (right, down) = free.unwrap_or(CORNERS[0]);
        clip.look.corner(right, down, picture, self.frame_shape());
    }

    /// Adds something on top of the main lane.
    pub fn add_over(&mut self, content: Content, at: f64) -> u64 {
        let mut clip = Clip::new(self.next_id(), content);
        clip.at = at.max(0.0);
        self.put_in_free_corner(&mut clip);
        let id = clip.id;
        put(&mut self.over, 0, clip);
        id
    }

    pub fn add_sound(&mut self, media: Media, at: f64) -> u64 {
        let mut clip = Clip::new(self.next_id(), Content::Media(Arc::new(media)));
        clip.at = at.max(0.0);
        let id = clip.id;
        put(&mut self.sound, 0, clip);
        id
    }

    /// Makes a change, and takes everything along that belongs to the clips it moves.
    ///
    /// - What lies on top follows the main clip below it. A title over the third clip stays
    ///   over the third clip, wherever that ends up.
    /// - Subtitles follow the clip whose speech they show, on any lane. They go when the words
    ///   are cut away.
    /// - A voice follows the text that it reads.
    ///
    /// `edited` is the clip that is being changed itself. It goes where the change puts it.
    fn change(&mut self, edited: u64, change: impl FnOnce(&mut Project)) {
        enum Anchor {
            Below { id: u64, source: f64 },
            AfterEnd(f64),
            Speech { id: u64, source: f64, middle: f64, was_heard: bool, speed: f64 },
        }
        let anchor = |c: &Clip| {
            if let Some((owner, start)) =
                c.subtitle_of.and_then(|id| Some((self.get(id)?, self.start_of(id)?)))
            {
                let source = owner.source_time(c.at - start);
                let middle = source + c.len() / 2.0 * owner.speed;
                let was_heard = (owner.start..owner.end).contains(&middle);
                return Anchor::Speech { id: owner.id, source, middle, was_heard, speed: owner.speed };
            }
            match self.main_at(c.at) {
                Some((i, inside)) => {
                    let below = &self.main[i];
                    Anchor::Below { id: below.id, source: below.source_time(inside) }
                }
                None => Anchor::AfterEnd(c.at - self.main_length()),
            }
        };
        let anchors: Vec<(u64, Anchor)> = self
            .over
            .iter()
            .flatten()
            .filter(|c| c.id != edited)
            .map(|c| (c.id, anchor(c)))
            .collect();
        let voices: Vec<(u64, u64, f64)> = self
            .sound
            .iter()
            .flatten()
            .filter(|c| c.id != edited)
            .filter_map(|c| {
                let text = c.voice.as_ref()?.reads?;
                Some((c.id, text, c.at - self.start_of(text)?))
            })
            .collect();
        change(self);

        let mut gone = Vec::new();
        for (id, anchor) in anchors {
            let mut length = None;
            let at = match anchor {
                Anchor::AfterEnd(distance) => Some(self.main_length() + distance),
                Anchor::Below { id, source } => {
                    self.main.iter().position(|c| c.id == id).map(|i| {
                        let below = &self.main[i];
                        let inside = (source - below.start) / below.speed;
                        self.main_start(i) + inside.clamp(0.0, below.len())
                    })
                }
                Anchor::Speech { id: owner, source, middle, was_heard, speed } => {
                    let found = self.get(owner).zip(self.start_of(owner));
                    let is_heard = |c: &Clip| (c.start..c.end).contains(&middle);
                    let Some((owner, start)) = found.filter(|(c, _)| !was_heard || is_heard(c))
                    else {
                        gone.push(id);
                        continue;
                    };
                    let old = self.get(id).map_or(0.0, Clip::len);
                    let mut from = start + (source - owner.start) / owner.speed;
                    let mut to = from + old * speed / owner.speed;
                    if was_heard {
                        from = from.max(start);
                        to = to.min(start + owner.len()).max(from + MIN_CLIP);
                    }
                    length = Some(to - from);
                    Some(from)
                }
            };
            let Some(clip) = self.over.iter_mut().flatten().find(|c| c.id == id) else { continue };
            // Leave clips alone that stay where they are, instead of adding rounding noise.
            if let Some(at) = at.filter(|at| (at - clip.at).abs() > EPSILON) {
                clip.at = at.max(0.0);
            }
            if let Some(length) = length.filter(|length| (length - clip.len()).abs() > EPSILON) {
                clip.end = clip.start + length * clip.speed;
            }
        }
        for lane in &mut self.over {
            lane.retain(|c| !gone.contains(&c.id));
        }
        for (id, text, distance) in voices {
            let at = self.start_of(text).map(|start| (start + distance).max(0.0));
            if let (Some(at), Some(clip)) = (at, self.get_mut(id))
                && (at - clip.at).abs() > EPSILON
            {
                clip.at = at;
            }
        }
        settle(&mut self.over);
        settle(&mut self.sound);
    }

    /// The clip that a cut at `time` applies to: the selected one if it is there, otherwise
    /// the main clip.
    pub fn cut_target(&self, selected: Option<u64>, time: f64) -> Option<u64> {
        selected
            .filter(|&id| self.can_split(id, time))
            .or_else(|| self.main_at(time).map(|(i, _)| self.main[i].id))
            .filter(|&id| self.can_split(id, time))
    }

    /// Whether a cut is possible here. Too close to a clip edge is not.
    pub fn can_split(&self, id: u64, time: f64) -> bool {
        let (Some(start), Some(clip)) = (self.start_of(id), self.get(id)) else { return false };
        let inside = time - start;
        inside >= MIN_CLIP && clip.len() - inside >= MIN_CLIP
    }

    /// Cuts a clip in two and returns the id of the right half.
    pub fn split(&mut self, id: u64, time: f64) -> Option<u64> {
        if !self.can_split(id, time) {
            return None;
        }
        let inside = time - self.start_of(id)?;
        let (lane, index) = self.spot(id)?;
        let new_id = self.next_id();
        let clips = self.lane_mut(lane);
        let left = &mut clips[index];
        let mut right = left.clone();
        right.id = new_id;
        right.start = left.source_time(inside);
        right.at = left.at + inside;
        (right.fade_in, right.blend) = (0.0, 0.0);
        left.end = right.start;
        left.fade_out = 0.0;
        clips.insert(index + 1, right);
        // Subtitles of the second half now belong to the new clip.
        for clip in self.over.iter_mut().flatten().filter(|c| c.subtitle_of == Some(id)) {
            if clip.at + clip.len() / 2.0 >= time {
                clip.subtitle_of = Some(new_id);
            }
        }
        Some(new_id)
    }

    pub fn remove(&mut self, id: u64) {
        if let Some((lane, index)) = self.spot(id) {
            self.change(id, |p| {
                p.lane_mut(lane).remove(index);
            });
        }
    }

    /// Adds a copy right after the original and returns its id.
    pub fn duplicate(&mut self, id: u64) -> Option<u64> {
        let (lane, index) = self.spot(id)?;
        let mut copy = self.lane(lane)[index].clone();
        copy.id = self.next_id();
        copy.at = copy.until();
        copy.subtitle_of = None;
        if let Some(voice) = &mut copy.voice {
            voice.reads = None;
        }
        let new_id = copy.id;
        match lane {
            Lane::Main => self.change(new_id, |p| p.main.insert(index + 1, copy)),
            Lane::Over(i) => put(&mut self.over, i, copy),
            Lane::Sound(i) => put(&mut self.sound, i, copy),
        }
        Some(new_id)
    }

    /// Moves a clip to another time or lane.
    pub fn move_clip(&mut self, id: u64, target: Target) {
        let Some((from, index)) = self.spot(id) else { return };
        let is_sound = matches!(from, Lane::Sound(_));
        if is_sound != matches!(target, Target::Sound { .. }) {
            return;
        }
        self.change(id, |p| {
            let mut clip = p.lane_mut(from).remove(index);
            match target {
                Target::Main(to) => {
                    if from != Lane::Main {
                        // A clip that joins the main lane is usually meant to fill the frame.
                        clip.look.reset_place();
                    }
                    p.main.insert(to.min(p.main.len()), clip);
                }
                Target::Over { lane, at } => {
                    clip.at = at.max(0.0);
                    clip.blend = 0.0;
                    if from == Lane::Main && clip.look.is_unplaced() {
                        // Full size would hide everything below it.
                        p.put_in_free_corner(&mut clip);
                    }
                    put(&mut p.over, lane, clip);
                }
                Target::Sound { lane, at } => {
                    clip.at = at.max(0.0);
                    put(&mut p.sound, lane, clip);
                }
            }
        });
    }

    /// Drags one end of a clip to `source_time` in the source, clamped to what is valid.
    pub fn trim(&mut self, id: u64, edge: Edge, source_time: f64) {
        let Some((lane, index)) = self.spot(id) else { return };
        if lane == Lane::Main {
            self.change(id, |p| {
                let clip = &mut p.main[index];
                let (low, high) = clip.limits();
                let shortest = MIN_CLIP * clip.speed;
                match edge {
                    Edge::Start => clip.start = source_time.min(clip.end - shortest).max(low),
                    Edge::End => clip.end = source_time.max(clip.start + shortest).min(high),
                }
            });
            return;
        }
        // Clips on other lanes stop at their neighbors.
        self.change(id, |p| {
            let clips = p.lane_mut(lane);
            let before = index.checked_sub(1).map_or(0.0, |i| clips[i].until());
            let after = clips.get(index + 1).map_or(f64::MAX, |c| c.at);
            let clip = &mut clips[index];
            let (low, high) = clip.limits();
            let shortest = MIN_CLIP * clip.speed;
            match edge {
                Edge::Start => {
                    let low = low.max(clip.start - (clip.at - before) * clip.speed);
                    let start = source_time.min(clip.end - shortest).max(low);
                    clip.at += (start - clip.start) / clip.speed;
                    clip.start = start;
                }
                Edge::End => {
                    let high = high.min(clip.start + (after - clip.at) * clip.speed);
                    clip.end = source_time.max(clip.start + shortest).min(high);
                }
            }
        });
    }

    pub fn set_speed(&mut self, id: u64, speed: f64) {
        self.change(id, |p| {
            if let Some(clip) = p.get_mut(id) {
                clip.speed = speed;
            }
        });
    }

    /// Adds a subtitle for every line and returns the id of the first one. Older subtitles of
    /// the same clip are replaced, and new ones look like those that are already there.
    pub fn add_subtitles(&mut self, owner: u64, lines: &[Line]) -> Option<u64> {
        let known = self.over.iter().flatten().filter(|c| c.subtitle_of.is_some());
        let model = known.max_by_key(|c| c.subtitle_of == Some(owner)).cloned();
        for lane in &mut self.over {
            lane.retain(|c| c.subtitle_of != Some(owner));
        }
        settle(&mut self.over);
        let start = self.start_of(owner)?;
        let speech = self.get(owner)?.clone();
        let has_subtitles = |lane: &Vec<Clip>| lane.iter().any(|c| c.subtitle_of.is_some());
        let lane = self.over.iter().position(has_subtitles).unwrap_or_else(|| {
            self.over.push(Vec::new());
            self.over.len() - 1
        });
        let mut first = None;
        for line in lines {
            let (from, to) = (line.start.max(speech.start), line.end.min(speech.end));
            if to - from < MIN_CLIP * speech.speed {
                continue;
            }
            let mut style = TextStyle::new(&line.text);
            let mut clip = Clip::new(self.next_id(), Content::Text(style.clone()));
            clip.look = Look { y: 0.4, scale: 0.55, ..Look::default() };
            if let Some(model) = &model {
                clip.look = model.look;
                if let Some(old) = model.text() {
                    style = TextStyle { text: line.text.clone(), ..old.clone() };
                    clip.content = Content::Text(style);
                }
            }
            clip.subtitle_of = Some(owner);
            clip.at = start + (from - speech.start) / speech.speed;
            clip.end = (to - from) / speech.speed;
            first = first.or(Some(clip.id));
            put(&mut self.over, lane, clip);
        }
        settle(&mut self.over);
        first
    }

    /// All subtitles made from the same clip as this one, in order.
    pub fn sister_subtitles(&self, id: u64) -> Vec<u64> {
        let Some(owner) = self.get(id).and_then(|c| c.subtitle_of) else { return Vec::new() };
        let mut sisters: Vec<&Clip> =
            self.over.iter().flatten().filter(|c| c.subtitle_of == Some(owner)).collect();
        sisters.sort_by(|a, b| a.at.total_cmp(&b.at));
        sisters.iter().map(|c| c.id).collect()
    }

    /// Gives all subtitles of the same clip the place, size and style of this one.
    pub fn share_subtitle_look(&mut self, id: u64) {
        let Some(model) = self.get(id).cloned() else { return };
        let Some(style) = model.text() else { return };
        for sister in self.sister_subtitles(id) {
            if let Some(clip) = self.get_mut(sister)
                && let Content::Text(own) = &mut clip.content
            {
                *own = TextStyle { text: std::mem::take(&mut own.text), ..style.clone() };
                clip.look = model.look;
            }
        }
    }

    /// Adds text that was read aloud.
    pub fn add_voice(&mut self, media: Media, at: f64, voice: Voice) -> u64 {
        let id = self.add_sound(media, at);
        if let Some(clip) = self.get_mut(id) {
            clip.voice = Some(voice);
        }
        id
    }

    /// Replaces what a sound says. Its place, volume and speed stay.
    pub fn change_voice(&mut self, id: u64, media: Media, voice: Voice) {
        self.change(id, |p| {
            if let Some(clip) = p.get_mut(id) {
                (clip.start, clip.end) = (0.0, media.duration);
                clip.content = Content::Media(Arc::new(media));
                clip.voice = Some(voice);
            }
        });
    }

    /// Adds the voices for text clips, each at the time of its text, and returns the id of the
    /// first one. Voices that read the same clips before are replaced. A voice that takes longer
    /// than there is time until the next one speaks faster, and if that is not enough, the next
    /// one waits.
    pub fn read_aloud(&mut self, spoken: Vec<(u64, Media, Voice)>) -> Option<u64> {
        const FASTEST: f64 = 1.4;
        for lane in &mut self.sound {
            let reads = |c: &Clip| c.voice.as_ref().and_then(|voice| voice.reads);
            lane.retain(|c| !spoken.iter().any(|(id, ..)| reads(c) == Some(*id)));
        }
        settle(&mut self.sound);
        let mut spoken: Vec<(f64, Media, Voice)> = spoken
            .into_iter()
            .filter_map(|(id, media, voice)| Some((self.start_of(id)?, media, voice)))
            .collect();
        spoken.sort_by(|a, b| a.0.total_cmp(&b.0));
        let starts: Vec<f64> = spoken.iter().map(|text| text.0).collect();
        let mut first = None;
        let mut free = 0.0;
        for (i, (start, media, voice)) in spoken.into_iter().enumerate() {
            let at = start.max(free);
            let room = starts.get(i + 1).map_or(f64::MAX, |next| next - at);
            let hurry = (media.duration / room.max(0.01)).clamp(1.0, FASTEST);
            let id = self.add_voice(media, at, voice);
            if let Some(clip) = self.get_mut(id) {
                clip.speed = (hurry * 100.0).ceil() / 100.0;
                free = clip.until();
            }
            first = first.or(Some(id));
        }
        first
    }

    /// Moves a video's sound to its own lane, so both can be changed separately.
    pub fn separate_sound(&mut self, id: u64) -> Option<u64> {
        let at = self.start_of(id)?;
        let new_id = self.next_id();
        let clip = self.get_mut(id)?;
        let media = clip.media().filter(|m| m.has_audio && m.kind == Kind::Video)?;
        let mut sound = clip.clone();
        sound.id = new_id;
        sound.content = Content::Media(Arc::new(Media { kind: Kind::Sound, ..(**media).clone() }));
        sound.at = at;
        sound.look = Look::default();
        sound.blend = 0.0;
        clip.volume = 0.0;
        put(&mut self.sound, 0, sound);
        Some(new_id)
    }

    /// Shares the frame between a clip on top and the main clip below it.
    pub fn side_by_side(&mut self, id: u64, stacked: bool) {
        let frame = self.frame_shape();
        let Some(time) = self.start_of(id) else { return };
        let below = self.main_at(time).map(|(i, _)| self.main[i].id);
        let halves = if stacked {
            [[0.0, 0.0, 1.0, 0.5], [0.0, 0.5, 1.0, 1.0]]
        } else {
            [[0.0, 0.0, 0.5, 1.0], [0.5, 0.0, 1.0, 1.0]]
        };
        for (id, slot) in [(below, halves[0]), (Some(id), halves[1])] {
            if let Some(clip) = id.and_then(|id| self.get_mut(id))
                && let Some(media) = clip.media()
            {
                let picture = media.width as f32 / media.height as f32;
                clip.look.fill(slot, picture, frame);
            }
        }
    }

    /// Full output size (width, height). Always even, as video encoders require.
    pub fn canvas(&self) -> (u32, u32) {
        let shown = || {
            let clips = self.main.iter().chain(self.over.iter().flatten());
            clips.filter_map(Clip::media)
        };
        let short = shown()
            .filter(|m| m.kind == Kind::Video)
            .map(|m| m.width.min(m.height))
            .max()
            .unwrap_or(1080) as f64;
        let shape = |ratio: f64| {
            if ratio >= 1.0 { (short * ratio, short) } else { (short, short / ratio) }
        };
        let (width, height) = match self.aspect {
            Aspect::FirstClip => match shown().next() {
                Some(m) if m.kind == Kind::Video => (m.width as f64, m.height as f64),
                Some(m) => shape(m.width as f64 / m.height as f64),
                None => shape(16.0 / 9.0),
            },
            Aspect::Wide => shape(16.0 / 9.0),
            Aspect::Tall => shape(9.0 / 16.0),
            Aspect::Square => shape(1.0),
        };
        limit_long_side((even(width), even(height)), 4096)
    }

    /// Width / height of the frame.
    pub fn frame_shape(&self) -> f32 {
        let (width, height) = self.canvas();
        width as f32 / height as f32
    }

    /// Output frame rate: the highest of all clips, so none becomes choppier.
    pub fn fps(&self) -> Fps {
        self.clips()
            .filter_map(Clip::media)
            .filter(|m| m.kind == Kind::Video)
            .map(|m| m.fps)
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
    use crate::voice::Speaker;

    fn media(duration: f64, width: u32, height: u32) -> Media {
        Media {
            path: "a.mp4".into(),
            kind: Kind::Video,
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

    fn text(p: &mut Project, at: f64) -> u64 {
        p.add_over(Content::Text(TextStyle::new("hi")), at)
    }

    fn ids(clips: &[Clip]) -> Vec<u64> {
        clips.iter().map(|c| c.id).collect()
    }

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} is not {b}");
    }

    fn sound(duration: f64) -> Media {
        Media { kind: Kind::Sound, ..media(duration, 0, 0) }
    }

    fn voice(text: &str, reads: Option<u64>) -> Voice {
        Voice { text: text.to_owned(), speaker: Speaker::Natural(1), speed: 1.0, reads }
    }

    #[test]
    fn voices_read_texts_at_their_time() {
        let mut p = project(&[10.0]);
        let title = |p: &mut Project, at: f64| {
            let id = p.add_over(Content::Text(TextStyle::new("Hi")), at);
            p.get_mut(id).unwrap().end = 1.0;
            id
        };
        let texts = [title(&mut p, 1.0), title(&mut p, 3.0), title(&mut p, 5.0)];
        let spoken = |lengths: [f64; 3]| -> Vec<(u64, Media, Voice)> {
            let both = texts.iter().zip(lengths);
            both.map(|(&id, len)| (id, sound(len), voice("Hi", Some(id)))).collect()
        };
        let first = p.read_aloud(spoken([1.5, 2.4, 1.0]));
        let found = |p: &Project| -> Vec<(f64, f64)> {
            p.sound.iter().flatten().map(|c| (c.at, c.speed)).collect()
        };
        assert_eq!(p.sound[0][0].id, first.unwrap());
        // The second one is a bit too long, so it speaks faster.
        assert_eq!(found(&p), [(1.0, 1.0), (3.0, 1.2), (5.0, 1.0)]);
        // Much too long: as fast as is still pleasant, and the next one waits. Doing it again
        // replaces the voices.
        p.read_aloud(spoken([1.5, 4.2, 1.0]));
        let voices = found(&p);
        assert_eq!(p.sound.len(), 1);
        assert_eq!(voices[..2], [(1.0, 1.0), (3.0, 1.4)]);
        assert!((voices[2].0 - 6.0).abs() < 1e-6, "{voices:?}");
    }

    #[test]
    fn voices_follow_their_text() {
        let mut p = project(&[4.0, 6.0]);
        let text = p.add_over(Content::Text(TextStyle::new("Hi")), 5.0);
        let read = p.add_voice(sound(1.0), 5.0, voice("Hi", Some(text)));
        let free = p.add_voice(sound(1.0), 7.0, voice("Free", None));
        // The text follows the clip below it, and the voice follows the text.
        let first = p.main[0].id;
        p.remove(first);
        let at = |p: &Project, id| p.start_of(id).unwrap();
        assert_eq!((at(&p, text), at(&p, read), at(&p, free)), (1.0, 1.0, 7.0));
        p.move_clip(text, Target::Over { lane: 0, at: 2.5 });
        assert_eq!(at(&p, read), 2.5);
        // The voice can be moved by itself, and stays when the text goes.
        p.move_clip(read, Target::Sound { lane: 0, at: 3.0 });
        assert_eq!((at(&p, text), at(&p, read)), (2.5, 3.0));
        p.remove(text);
        assert_eq!(at(&p, read), 3.0);
    }

    #[test]
    fn other_words_keep_their_place() {
        let mut p = project(&[10.0]);
        let id = p.add_voice(sound(2.0), 1.0, voice("Old", None));
        p.get_mut(id).unwrap().volume = 0.5;
        let copy = p.duplicate(id).unwrap();
        p.change_voice(id, sound(4.0), voice("New", None));
        let clip = p.get(id).unwrap();
        assert_eq!((clip.at, clip.len(), clip.volume), (1.0, 4.0, 0.5));
        assert_eq!(clip.voice.as_ref().unwrap().text, "New");
        // It got longer, so the copy behind it made room on another lane.
        assert_eq!(p.sound.len(), 2);
        assert_eq!(p.get(copy).unwrap().at, 3.0);
    }

    #[test]
    fn split_keeps_total_and_source_is_continuous() {
        let mut p = project(&[10.0, 5.0]);
        let id = p.cut_target(None, 4.0).unwrap();
        let right = p.split(id, 4.0).unwrap();
        assert_eq!(p.main.len(), 3);
        assert_eq!(p.main[1].id, right);
        assert_eq!((p.main[0].start, p.main[0].end), (0.0, 4.0));
        assert_eq!((p.main[1].start, p.main[1].end), (4.0, 10.0));
        close(p.total(), 15.0);
    }

    #[test]
    fn cuts_too_close_to_an_edge_are_refused() {
        let p = project(&[10.0, 5.0]);
        for t in [0.0, 0.05, 9.95, 10.0, 15.0, 99.0] {
            assert_eq!(p.cut_target(None, t), None, "should not cut at {t}");
        }
    }

    #[test]
    fn a_cut_prefers_the_selected_clip() {
        let mut p = project(&[10.0]);
        let title = text(&mut p, 3.0);
        assert_eq!(p.cut_target(Some(title), 5.0), Some(title));
        // The title is not there at 1 s, so the main clip is cut.
        assert_eq!(p.cut_target(Some(title), 1.0), Some(p.main[0].id));
        let right = p.split(title, 5.0).unwrap();
        close(p.get(right).unwrap().at, 5.0);
        close(p.get(right).unwrap().len(), 2.0);
    }

    #[test]
    fn speed_changes_length_and_cutting_still_lines_up() {
        let mut p = project(&[10.0]);
        let id = p.main[0].id;
        p.set_speed(id, 2.0);
        close(p.total(), 5.0);
        p.split(id, 2.0).unwrap();
        close(p.main[0].end, 4.0);
        close(p.total(), 5.0);
    }

    #[test]
    fn trim_stays_inside_the_source() {
        let mut p = project(&[10.0]);
        let id = p.main[0].id;
        p.trim(id, Edge::End, 99.0);
        assert_eq!(p.main[0].end, 10.0);
        p.trim(id, Edge::Start, -5.0);
        assert_eq!(p.main[0].start, 0.0);
        p.trim(id, Edge::Start, 50.0);
        close(p.main[0].len(), MIN_CLIP);
    }

    #[test]
    fn trimming_on_top_moves_the_start_and_stops_at_neighbors() {
        let mut p = project(&[20.0]);
        let (a, b) = (text(&mut p, 2.0), text(&mut p, 8.0));
        assert_eq!(p.over.len(), 1);
        // Stills can grow to the left as well.
        p.trim(a, Edge::Start, -1.0);
        close(p.get(a).unwrap().at, 1.0);
        close(p.get(a).unwrap().len(), 5.0);
        p.trim(a, Edge::End, 100.0);
        close(p.get(a).unwrap().until(), 8.0);
        p.trim(b, Edge::Start, -100.0);
        close(p.get(b).unwrap().at, 8.0);
    }

    #[test]
    fn overlapping_clips_get_their_own_lanes_and_empty_lanes_vanish() {
        let mut p = project(&[20.0]);
        let (a, b) = (text(&mut p, 2.0), text(&mut p, 3.0));
        assert_eq!((p.spot(a), p.spot(b)), (Some((Lane::Over(0), 0)), Some((Lane::Over(1), 0))));
        p.move_clip(b, Target::Over { lane: 0, at: 10.0 });
        assert_eq!(p.over.len(), 1);
        assert_eq!(ids(&p.over[0]), [a, b]);
        p.remove(a);
        p.remove(b);
        assert!(p.over.is_empty());
    }

    #[test]
    fn what_lies_on_top_follows_the_clip_below() {
        let mut p = project(&[10.0, 5.0, 8.0]);
        let [first, second, _] = ids(&p.main)[..] else { panic!() };
        let title = text(&mut p, 12.0);
        let at = |p: &Project| p.get(title).unwrap().at;
        p.trim(first, Edge::End, 6.0);
        close(at(&p), 8.0);
        p.move_clip(second, Target::Main(0));
        close(at(&p), 2.0);
        p.remove(first);
        close(at(&p), 2.0);
        // Speeding up the clip below keeps the title at the same moment of it.
        p.set_speed(second, 2.0);
        close(at(&p), 1.0);
    }

    #[test]
    fn music_does_not_follow_and_does_not_make_the_movie_longer() {
        let mut p = project(&[10.0, 5.0]);
        let song = p.add_sound(Media { kind: Kind::Sound, ..media(60.0, 0, 0) }, 0.0);
        close(p.total(), 15.0);
        let first = p.main[0].id;
        p.remove(first);
        close(p.get(song).unwrap().at, 0.0);
        close(p.total(), 5.0);
    }

    #[test]
    fn moving_between_lanes() {
        let mut p = project(&[10.0, 5.0]);
        let second = p.main[1].id;
        p.move_clip(second, Target::Over { lane: 0, at: 3.0 });
        assert_eq!((p.main.len(), p.over.len()), (1, 1));
        assert!(p.get(second).unwrap().look.scale < 0.5, "made small, so both can be seen");
        close(p.total(), 10.0);
        p.move_clip(second, Target::Main(0));
        assert_eq!(p.main[0].id, second);
        assert!(p.main[0].look.is_unplaced());
        assert!(p.over.is_empty());
        // Pictures do not go to sound lanes.
        p.move_clip(second, Target::Sound { lane: 0, at: 0.0 });
        assert_eq!(p.main[0].id, second);
    }

    #[test]
    fn new_clips_on_top_do_not_hide_each_other() {
        let mut p = project(&[10.0]);
        let content = || Content::Media(Arc::new(media(4.0, 1920, 1080)));
        let ids: Vec<u64> = (0..4).map(|_| p.add_over(content(), 1.0)).collect();
        let mut corners: Vec<_> = ids
            .iter()
            .map(|&id| p.get(id).unwrap().look)
            .map(|look| (look.x > 0.0, look.y > 0.0))
            .collect();
        assert_eq!(corners[0], (true, true));
        corners.sort();
        corners.dedup();
        assert_eq!(corners.len(), 4);
        // Much later the first corner is free again.
        let later = p.add_over(content(), 8.0);
        assert!(p.get(later).unwrap().look.x > 0.0 && p.get(later).unwrap().look.y > 0.0);
    }

    #[test]
    fn copies_and_separated_sound() {
        let mut p = project(&[10.0, 5.0]);
        let first = p.main[0].id;
        let copy = p.duplicate(first).unwrap();
        assert_eq!(p.main[1].id, copy);
        let sound = p.separate_sound(copy).unwrap();
        assert_eq!(p.get(copy).unwrap().volume, 0.0);
        assert!(p.get(sound).unwrap().is_sound());
        close(p.get(sound).unwrap().at, 10.0);
    }

    fn line(start: f64, end: f64, text: &str) -> Line {
        Line { start, end, text: text.to_owned() }
    }

    fn subtitles(p: &Project) -> Vec<(String, f64, f64)> {
        let round = |v: f64| (v * 1000.0).round() / 1000.0;
        let mut found: Vec<_> = p
            .over
            .iter()
            .flatten()
            .filter(|c| c.subtitle_of.is_some())
            .map(|c| (c.text().unwrap().text.clone(), round(c.at), round(c.len())))
            .collect();
        found.sort_by(|a, b| a.1.total_cmp(&b.1));
        found
    }

    #[test]
    fn subtitles_follow_their_speech() {
        let mut p = project(&[4.0, 10.0]);
        let [first, second] = ids(&p.main)[..] else { panic!() };
        let lines = [line(1.0, 2.0, "a"), line(3.0, 5.0, "b"), line(8.0, 9.0, "c")];
        p.add_subtitles(second, &lines).unwrap();
        let of = |list: &[(&str, f64, f64)]| -> Vec<(String, f64, f64)> {
            list.iter().map(|(t, a, l)| (t.to_string(), *a, *l)).collect()
        };
        assert_eq!(p.over.len(), 1);
        assert_eq!(subtitles(&p), of(&[("a", 5.0, 1.0), ("b", 7.0, 2.0), ("c", 12.0, 1.0)]));
        // They move, speed up and are cut away together with the words.
        p.remove(first);
        assert_eq!(subtitles(&p), of(&[("a", 1.0, 1.0), ("b", 3.0, 2.0), ("c", 8.0, 1.0)]));
        p.set_speed(second, 2.0);
        assert_eq!(subtitles(&p), of(&[("a", 0.5, 0.5), ("b", 1.5, 1.0), ("c", 4.0, 0.5)]));
        p.trim(second, Edge::Start, 3.5);
        assert_eq!(subtitles(&p), of(&[("b", 0.0, 0.75), ("c", 2.25, 0.5)]));
        // After a cut, each half keeps its own.
        let right = p.split(second, 1.5).unwrap();
        p.remove(second);
        assert_eq!(subtitles(&p), of(&[("c", 0.75, 0.5)]));
        p.move_clip(right, Target::Over { lane: 0, at: 5.0 });
        assert_eq!(subtitles(&p), of(&[("c", 5.75, 0.5)]));
        p.remove(right);
        assert!(p.is_empty());
    }

    #[test]
    fn subtitles_of_a_voice_recording_ignore_the_main_lane() {
        let mut p = project(&[10.0, 10.0]);
        let voice = p.add_sound(Media { kind: Kind::Sound, ..media(6.0, 0, 0) }, 12.0);
        p.add_subtitles(voice, &[line(1.0, 2.0, "a")]).unwrap();
        let first = p.main[0].id;
        p.trim(first, Edge::End, 8.0);
        assert_eq!(subtitles(&p)[0].1, 13.0);
        p.move_clip(voice, Target::Sound { lane: 0, at: 2.0 });
        assert_eq!(subtitles(&p)[0].1, 3.0);
    }

    #[test]
    fn subtitles_are_replaced_and_share_their_look() {
        let mut p = project(&[10.0]);
        let id = p.main[0].id;
        let first = p.add_subtitles(id, &[line(1.0, 2.0, "a"), line(3.0, 4.0, "b")]).unwrap();
        p.get_mut(first).unwrap().look.y = -0.4;
        if let Content::Text(style) = &mut p.get_mut(first).unwrap().content {
            style.color = [1, 2, 3];
        }
        p.share_subtitle_look(first);
        assert_eq!(p.sister_subtitles(first).len(), 2);
        assert!(p.over[0].iter().all(|c| c.look.y == -0.4));
        assert_eq!(p.over[0][1].text().unwrap().text, "b");
        p.add_subtitles(id, &[line(5.0, 6.0, "new")]).unwrap();
        assert_eq!(subtitles(&p).len(), 1);
        assert_eq!(p.over[0][0].text().unwrap().color, [1, 2, 3]);
    }

    #[test]
    fn halves_fill_the_frame_exactly() {
        let mut p = project(&[10.0]);
        let id = p.add_over(Content::Media(Arc::new(media(4.0, 1080, 1920))), 1.0);
        p.side_by_side(id, false);
        for (clip, picture) in [(&p.main[0], 16.0 / 9.0), (&p.over[0][0], 9.0 / 16.0)] {
            let look = clip.look;
            let (width, height) = Look::fit(picture, 16.0 / 9.0);
            let shown = (
                width * look.scale * (1.0 - look.crop[0] - look.crop[2]),
                height * look.scale * (1.0 - look.crop[1] - look.crop[3]),
            );
            assert!((shown.0 - 0.5).abs() < 1e-4 && (shown.1 - 1.0).abs() < 1e-4, "{shown:?}");
        }
        assert_eq!((p.main[0].look.x, p.over[0][0].look.x), (-0.25, 0.25));
    }

    #[test]
    fn undo_and_redo_restore_exactly() {
        let mut p = project(&[10.0]);
        let mut h = History::default();
        let before = p.clone();
        h.record(p.clone());
        p.split(1, 5.0).unwrap();
        let after = p.clone();
        assert!(h.undo(&mut p));
        assert_eq!(p, before);
        assert!(h.redo(&mut p));
        assert_eq!(p, after);
        assert!(!h.redo(&mut p));
    }

    #[test]
    fn projects_can_be_saved_and_old_ones_still_open() {
        let mut p = project(&[10.0]);
        text(&mut p, 1.0);
        let json = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);

        let old = r#"{"clips":[{"id":1,"media":{"path":"a.mp4","duration":6.0,"width":1920,
            "height":1080,"fps":{"num":30,"den":1},"has_audio":true,"hdr":false,
            "untagged_color":true},"start":1.0,"end":5.0,"volume":0.5}],"aspect":"Wide"}"#;
        let p: Project = serde_json::from_str(old).unwrap();
        close(p.total(), 4.0);
        assert_eq!((p.main[0].volume, p.main[0].look), (0.5, Look::default()));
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
        // A large photo does not make a huge video.
        let mut p = Project::default();
        p.append(Media { kind: Kind::Image, ..media(1.0, 6000, 4000) });
        assert_eq!(p.canvas(), (1620, 1080));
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
