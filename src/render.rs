//! Turns the project into frames and sound.
//! Playback, single frames and export all use this, so what you see is what you get.

use crate::compose::{Canvas, Picture, Place, draw_text};
use crate::ffmpeg::{
    AudioReader, FrameReader, FrameSpec, Pick, Pixels, Section, Tools, grab,
};
use crate::model::{Backdrop, Clip, Fps, Kind, Project};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};

pub const CHANNELS: usize = 2;
/// Clips are opened this many seconds early, so there is no pause at a cut.
const HEAD_START: f64 = 0.8;

/// A clip with its place in time.
struct Item<'a> {
    clip: &'a Clip,
    on_main: bool,
    start: f64,
    length: f64,
    /// Extra time after its end, while the next clip dissolves in on top of it.
    tail: f64,
}

impl Item<'_> {
    fn end(&self) -> f64 {
        self.start + self.length + self.tail
    }

    /// Strength from 0 to 1, for picture and sound.
    fn strength(&self, inside: f64) -> f32 {
        self.clip.fade(inside, self.length)
    }

    /// How far it has dissolved in over the clip before it.
    fn dissolve(&self, inside: f64) -> f32 {
        if self.on_main && self.clip.blend > 0.0 {
            (inside / self.clip.blend.min(self.length)).clamp(0.0, 1.0) as f32
        } else {
            1.0
        }
    }

    fn frames(&self, fps: Fps) -> std::ops::Range<u64> {
        frame_at(self.start, fps)..frame_at(self.end(), fps)
    }
}

/// Times are always rounded from the start of the movie, so rounding errors never add up and
/// picture and sound stay in step however many clips there are.
fn frame_at(time: f64, fps: Fps) -> u64 {
    (time * fps.value()).round() as u64
}

fn sample_at(frame: u64, fps: Fps, rate: u32) -> u64 {
    (frame as f64 / fps.value() * rate as f64).round() as u64
}

fn main_items(project: &Project) -> Vec<Item<'_>> {
    let mut start = 0.0;
    let mut items: Vec<Item> = Vec::new();
    for (i, clip) in project.main.iter().enumerate() {
        let length = clip.len();
        if i > 0 {
            items[i - 1].tail = clip.blend.min(length);
        }
        items.push(Item { clip, on_main: true, start, length, tail: 0.0 });
        start += length;
    }
    items
}

fn placed_items(lanes: &[Vec<Clip>]) -> impl Iterator<Item = Item<'_>> {
    lanes.iter().flatten().map(|clip| Item {
        clip,
        on_main: false,
        start: clip.at,
        length: clip.len(),
        tail: 0.0,
    })
}

/// Everything with a picture, from bottom to top.
fn picture_items(project: &Project) -> Vec<Item<'_>> {
    let mut items = main_items(project);
    items.extend(placed_items(&project.over));
    items
}

pub fn frame_count(project: &Project, fps: Fps) -> u64 {
    frame_at(project.total(), fps)
}

/// Total number of stereo sample pairs that [`audio`] produces.
pub fn sample_count(project: &Project, fps: Fps, rate: u32) -> u64 {
    sample_at(frame_count(project, fps), fps, rate)
}

/// One picture of a frame, with how strongly it shows.
struct Layer<'a> {
    clip: &'a Clip,
    on_main: bool,
    alpha: f32,
    picture: &'a Picture,
}

fn compose(canvas: &mut Canvas, backdrop: Backdrop, layers: &[Layer]) {
    canvas.fill(if backdrop == Backdrop::White { [255; 3] } else { [0; 3] });
    if backdrop == Backdrop::Blur {
        let size = (canvas.width as f32, canvas.height as f32);
        for layer in layers.iter().filter(|l| l.on_main && !Place::new(l.clip, size).covers(size)) {
            canvas.draw_blurred(layer.picture, layer.alpha);
        }
    }
    for layer in layers {
        canvas.draw(layer.picture, layer.clip, layer.alpha);
    }
}

/// Delivers the pictures of one clip, one after the other.
enum Feed {
    Still(Picture),
    Moving { frames: Receiver<Picture>, current: Option<Picture> },
    Broken,
}

impl Feed {
    /// `skip` is the number of output frames of this clip to leave out at the start.
    fn open(tools: &Tools, item: &Item, fps: Fps, skip: u64, size: (u32, u32), whole: bool) -> Feed {
        let canvas = (size.0 as f32, size.1 as f32);
        let Some(media) = item.clip.media() else {
            return draw_text(item.clip, canvas).map_or(Feed::Broken, Feed::Still);
        };
        let (width, height) = Place::read_size(item.clip, canvas, true);
        if media.kind == Kind::Image {
            return grab(tools, media, 0.0, width, height).map_or(Feed::Broken, Feed::Still);
        }
        let spec = if whole {
            FrameSpec { width: size.0, height: size.1, pixels: Pixels::Yuv420, bars: true }
        } else {
            FrameSpec::rgba(width, height)
        };
        let inside = skip as f64 / fps.value();
        let clip = item.clip;
        let section = Section {
            start: clip.source_time(inside),
            // Ask for a little extra, so rounding never leaves the clip one frame short.
            length: (item.length + item.tail - inside + 2.0 / fps.value()) * clip.speed,
            speed: clip.speed,
        };
        let Ok(mut reader) = FrameReader::open(tools, media, section, fps, Pick::Nearest, spec)
        else {
            return Feed::Broken;
        };
        // Reading in its own thread lets several videos be read at the same time.
        let (tx, frames) = sync_channel(3);
        std::thread::spawn(move || {
            loop {
                let mut data = vec![0; spec.bytes()];
                let (width, height) = (spec.width as usize, spec.height as usize);
                if !reader.read(&mut data)
                    || tx.send(Picture { width, height, data, opaque: true }).is_err()
                {
                    return;
                }
            }
        });
        Feed::Moving { frames, current: None }
    }

    /// Goes to the next picture. When the source runs out, the last one stays.
    fn next(&mut self) -> Option<&Picture> {
        match self {
            Feed::Still(picture) => Some(picture),
            Feed::Moving { frames, current } => {
                if let Ok(next) = frames.recv() {
                    *current = Some(next);
                }
                current.as_ref()
            }
            Feed::Broken => None,
        }
    }
}

/// Whether a main clip is all there is to see from its first to its last frame. Such clips go
/// straight from reader to encoder, which is faster and loses no quality.
fn is_whole_picture(items: &[Item], index: usize, project: &Project, size: (u32, u32)) -> bool {
    let item = &items[index];
    let canvas = (size.0 as f32, size.1 as f32);
    let clip = item.clip;
    item.on_main
        && clip.media().is_some_and(|m| m.kind == Kind::Video)
        && clip.look == Default::default()
        && (clip.fade_in, clip.fade_out, clip.blend, item.tail) == (0.0, 0.0, 0.0, 0.0)
        && (project.backdrop == Backdrop::Black || Place::new(clip, canvas).covers(canvas))
        && items
            .iter()
            .filter(|other| !other.on_main)
            .all(|other| other.end() <= item.start || other.start >= item.end())
}

/// Calls `sink` with every frame from number `from` on. Stops early when it returns false.
pub fn video(
    tools: &Tools,
    project: &Project,
    fps: Fps,
    size: (u32, u32),
    pixels: Pixels,
    from: u64,
    mut sink: impl FnMut(u64, &[u8]) -> bool,
) {
    let items = picture_items(project);
    let ranges: Vec<_> = items.iter().map(|item| item.frames(fps)).collect();
    let whole: Vec<bool> = (0..items.len())
        .map(|i| pixels == Pixels::Yuv420 && is_whole_picture(&items, i, project, size))
        .collect();
    let head_start = (HEAD_START * fps.value()) as u64;
    let mut feeds: Vec<Option<Feed>> = items.iter().map(|_| None).collect();
    let mut canvas = Canvas::new(size.0, size.1);
    let mut yuv = Vec::new();

    for number in from..frame_count(project, fps) {
        for (i, range) in ranges.iter().enumerate() {
            if number >= range.end {
                feeds[i] = None;
            } else if feeds[i].is_none() && number + head_start >= range.start {
                let skip = number.saturating_sub(range.start);
                feeds[i] = Some(Feed::open(tools, &items[i], fps, skip, size, whole[i]));
            }
        }
        let mut layers = Vec::new();
        let mut finished = None;
        for (i, feed) in feeds.iter_mut().enumerate() {
            if !ranges[i].contains(&number) {
                continue;
            }
            let Some(picture) = feed.as_mut().and_then(Feed::next) else { continue };
            if whole[i] {
                finished = Some(&picture.data);
                break;
            }
            let item = &items[i];
            // Half a frame in, so that a fade neither starts at nothing nor ends at full.
            let inside = ((number - ranges[i].start) as f64 + 0.5) / fps.value();
            let alpha = item.strength(inside) * item.dissolve(inside);
            layers.push(Layer { clip: item.clip, on_main: item.on_main, alpha, picture });
        }
        let frame = if let Some(frame) = finished {
            frame
        } else {
            compose(&mut canvas, project.backdrop, &layers);
            match pixels {
                Pixels::Rgba => &canvas.data,
                Pixels::Yuv420 => {
                    canvas.to_yuv420(&mut yuv);
                    &yuv
                }
            }
        };
        if !sink(number, frame) {
            return;
        }
    }
}

/// Calls `sink` with blocks of mixed stereo sound, starting at frame `from`. Stops early when
/// `sink` returns false.
pub fn audio(
    tools: &Tools,
    project: &Project,
    fps: Fps,
    rate: u32,
    from: u64,
    mut sink: impl FnMut(Vec<f32>) -> bool,
) {
    const BLOCK: u64 = 1024;
    let total = project.total();
    let mut items = main_items(project);
    items.extend(placed_items(&project.over));
    items.extend(placed_items(&project.sound).map(|mut item| {
        // Music that runs past the end still gets its fade out.
        item.length = item.length.min(total - item.start);
        item
    }));
    items.retain(|i| i.clip.has_sound() && i.clip.volume > 0.0 && i.length > 0.0);

    enum State {
        Waiting,
        Open(AudioReader),
        Done,
    }
    let mut states: Vec<State> = items.iter().map(|_| State::Waiting).collect();
    let end = sample_count(project, fps, rate);
    let mut now = sample_at(from, fps, rate);
    let mut part = Vec::new();
    while now < end {
        let count = BLOCK.min(end - now);
        let mut mix = vec![0f32; count as usize * CHANNELS];
        for (item, state) in items.iter().zip(&mut states) {
            let frames = item.frames(fps);
            let first = sample_at(frames.start, fps, rate);
            let last = sample_at(frames.end, fps, rate);
            if now >= last {
                *state = State::Done;
                continue;
            }
            if matches!(state, State::Waiting)
                && now + count + (HEAD_START * rate as f64) as u64 >= first
                && let Some(media) = item.clip.media()
            {
                let inside = now.saturating_sub(first) as f64 / rate as f64;
                let section = Section {
                    start: item.clip.source_time(inside),
                    length: (item.length + item.tail - inside) * item.clip.speed,
                    speed: item.clip.speed,
                };
                *state = AudioReader::open(tools, media, section, rate)
                    .map_or(State::Done, State::Open);
            }
            let (begin, stop) = (now.max(first), (now + count).min(last));
            let State::Open(reader) = state else { continue };
            if begin >= stop {
                continue;
            }
            part.resize((stop - begin) as usize * CHANNELS, 0.0);
            reader.read(&mut part);
            let offset = (begin - now) as usize * CHANNELS;
            for (i, (pair, out)) in part
                .as_chunks::<CHANNELS>()
                .0
                .iter()
                .zip(mix[offset..].as_chunks_mut::<CHANNELS>().0)
                .enumerate()
            {
                let inside = (begin - first + i as u64) as f64 / rate as f64;
                // While dissolving, the sound of the clip before fades out as this fades in.
                let leaving = if item.tail > 0.0 {
                    1.0 - ((inside - item.length) / item.tail).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                let gain =
                    item.clip.volume * item.strength(inside) * item.dissolve(inside) * leaving;
                out[0] += pair[0] * gain;
                out[1] += pair[1] * gain;
            }
        }
        for sample in &mut mix {
            *sample = sample.clamp(-1.0, 1.0);
        }
        if !sink(mix) {
            return;
        }
        now += count;
    }
}

/// A clip as it looks at one moment.
#[derive(Clone)]
struct Shot {
    clip: Clip,
    on_main: bool,
    source_time: f64,
    alpha: f32,
}

/// Everything needed to draw one moment of the movie.
#[derive(Clone)]
pub struct Scene {
    shots: Vec<Shot>,
    backdrop: Backdrop,
}

impl Scene {
    pub fn at(project: &Project, time: f64) -> Scene {
        // At the very end, show the last frame.
        let time = time.min(project.total() - 0.5 / Fps::PREVIEW.value()).max(0.0);
        let shots = picture_items(project)
            .iter()
            .filter(|item| (item.start..item.end()).contains(&time))
            .map(|item| {
                let inside = time - item.start;
                Shot {
                    clip: item.clip.clone(),
                    on_main: item.on_main,
                    source_time: item.clip.source_time(inside),
                    alpha: item.strength(inside) * item.dissolve(inside),
                }
            })
            .collect();
        Scene { shots, backdrop: project.backdrop }
    }

    /// Only one clip, at a given time of its source. Used while trimming.
    pub fn of_clip(project: &Project, id: u64, source_time: f64) -> Scene {
        let shot = project.get(id).filter(|c| !c.is_sound()).map(|clip| Shot {
            clip: clip.clone(),
            on_main: true,
            source_time,
            alpha: 1.0,
        });
        Scene { shots: shot.into_iter().collect(), backdrop: project.backdrop }
    }
}

type FrameKey = (PathBuf, u64, (u32, u32));

/// Draws single moments, and remembers the pictures it has read. That makes moving or
/// recoloring a clip instant.
pub struct Studio {
    tools: Tools,
    frames: Vec<(FrameKey, Arc<Picture>)>,
}

impl Studio {
    const KEPT: usize = 24;

    pub fn new(tools: Tools) -> Studio {
        Studio { tools, frames: Vec::new() }
    }

    pub fn draw(&mut self, scene: &Scene, size: (u32, u32)) -> Canvas {
        let area = (size.0 as f32, size.1 as f32);
        let key = |shot: &Shot| {
            shot.clip.media().map(|media| {
                let time = if media.kind == Kind::Image { 0.0 } else { shot.source_time.max(0.0) };
                let read = Place::read_size(&shot.clip, area, false);
                (media.path.clone(), (time * 1000.0) as u64, read)
            })
        };
        // Read what is missing, all at the same time.
        let missing: Vec<(FrameKey, &Shot)> = scene
            .shots
            .iter()
            .filter_map(|shot| Some((key(shot)?, shot)))
            .filter(|(key, _)| self.frames.iter().all(|(known, _)| known != key))
            .collect();
        let read: Vec<_> = std::thread::scope(|scope| {
            let tools = &self.tools;
            let threads: Vec<_> = missing
                .into_iter()
                .map(|(key, shot)| {
                    scope.spawn(move || {
                        let (width, height) = key.2;
                        let media = shot.clip.media()?;
                        let picture = grab(tools, media, shot.source_time, width, height)?;
                        Some((key, Arc::new(picture)))
                    })
                })
                .collect();
            threads.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
        });
        self.frames.extend(read);

        let pictures: Vec<Option<Arc<Picture>>> = scene
            .shots
            .iter()
            .map(|shot| match key(shot) {
                None => draw_text(&shot.clip, area).map(Arc::new),
                Some(key) => {
                    let index = self.frames.iter().position(|(known, _)| *known == key)?;
                    // Keep recently used pictures at the end.
                    let frame = self.frames.remove(index);
                    let picture = frame.1.clone();
                    self.frames.push(frame);
                    Some(picture)
                }
            })
            .collect();
        let extra = self.frames.len().saturating_sub(Self::KEPT);
        self.frames.drain(..extra);

        let layers: Vec<Layer> = scene
            .shots
            .iter()
            .zip(&pictures)
            .filter_map(|(shot, picture)| {
                Some(Layer {
                    clip: &shot.clip,
                    on_main: shot.on_main,
                    alpha: shot.alpha,
                    picture: picture.as_deref()?,
                })
            })
            .collect();
        let mut canvas = Canvas::new(size.0, size.1);
        compose(&mut canvas, scene.backdrop, &layers);
        canvas
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Media;

    #[test]
    fn many_short_clips_do_not_drift() {
        let mut project = Project::default();
        let fps = Fps { num: 30000, den: 1001 };
        for _ in 0..500 {
            project.append(Media {
                path: "a.mp4".into(),
                kind: Kind::Video,
                duration: 0.3337,
                width: 2,
                height: 2,
                fps,
                has_audio: false,
                hdr: false,
                untagged_color: false,
            });
        }
        // Every clip begins exactly where the one before it ends.
        let items = picture_items(&project);
        for pair in items.windows(2) {
            assert_eq!(pair[0].frames(fps).end, pair[1].frames(fps).start);
        }
        let frames = frame_count(&project, fps) as f64 / fps.value();
        assert!((frames - project.total()).abs() < 1.0 / fps.value());
        let samples = sample_count(&project, fps, 48000) as f64 / 48000.0;
        assert!((samples - frames).abs() < 1e-4);
    }
}
