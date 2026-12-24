//! Thumbnails and waveforms for the timeline, made in the background and kept in memory.

use crate::ffmpeg::{FrameReader, FrameSpec, Pick, Section, Tools, grab, read_peaks};
use crate::model::{Fps, Media};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

const THUMB_HEIGHT: u32 = 96;
const WORKERS: usize = 3;
const MAX_WAITING: usize = 200;
const MAX_KEPT: usize = 800;

/// Up to this distance it is quicker to read straight through than to jump to each picture.
const MAX_BATCH_STEP: u64 = 4000;
const MAX_BATCH: u64 = 24;

/// Picture number `index` when a video is divided into steps of `step` milliseconds.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    path: PathBuf,
    step: u64,
    index: u64,
}

/// Loudness over time, filled in by a background thread.
type Peaks = Arc<Mutex<Vec<f32>>>;

struct Job {
    key: Key,
    media: Arc<Media>,
}

struct Thumb {
    /// `None` while loading, or if it could not be made.
    texture: Option<egui::TextureHandle>,
    last_used: u64,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    dropped: Vec<Key>,
    working: usize,
    closed: bool,
}

pub struct Previews {
    ctx: egui::Context,
    tools: Tools,
    pass: u64,
    thumbs: HashMap<Key, Thumb>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    results: Receiver<(Key, egui::ColorImage)>,
    waves: HashMap<PathBuf, Peaks>,
    wave_jobs: Sender<(Arc<Media>, Peaks)>,
}

impl Previews {
    pub fn new(ctx: &egui::Context, tools: Tools) -> Previews {
        let queue = Arc::new((Mutex::new(Queue::default()), Condvar::new()));
        let (result_tx, results) = channel();
        for _ in 0..WORKERS {
            let (ctx, tools, queue, tx) =
                (ctx.clone(), tools.clone(), queue.clone(), result_tx.clone());
            std::thread::spawn(move || make_thumbs(&ctx, &tools, &queue, &tx));
        }
        let (wave_jobs, wave_rx) = channel::<(Arc<Media>, Peaks)>();
        let (wave_ctx, wave_tools) = (ctx.clone(), tools.clone());
        std::thread::spawn(move || {
            for (media, peaks) in wave_rx {
                read_peaks(&wave_tools, &media, |new| {
                    peaks.lock().unwrap().extend_from_slice(new);
                    wave_ctx.request_repaint();
                    // Nobody else holds the data any more: the app is closing.
                    Arc::strong_count(&peaks) > 1
                });
            }
        });
        Previews {
            ctx: ctx.clone(),
            tools,
            pass: 0,
            thumbs: HashMap::new(),
            queue,
            results,
            waves: HashMap::new(),
            wave_jobs,
        }
    }

    pub fn tools(&self) -> &Tools {
        &self.tools
    }

    /// Call once per screen refresh.
    pub fn update(&mut self) {
        self.pass += 1;
        while let Ok((key, image)) = self.results.try_recv() {
            let texture = self.ctx.load_texture("thumb", image, egui::TextureOptions::LINEAR);
            if let Some(thumb) = self.thumbs.get_mut(&key) {
                thumb.texture = Some(texture);
            }
        }
        // Jobs that were pushed out of the queue may be asked for again later.
        for key in self.queue.0.lock().unwrap().dropped.drain(..) {
            self.thumbs.remove(&key);
        }
        if self.thumbs.len() > MAX_KEPT {
            let pass = self.pass;
            self.thumbs.retain(|_, t| pass - t.last_used < 300);
        }
    }

    /// True when no thumbnails are being made.
    pub fn is_idle(&self) -> bool {
        let queue = self.queue.0.lock().unwrap();
        queue.jobs.is_empty() && queue.working == 0
    }

    /// The picture at `index * step` milliseconds, or `None` until it is ready.
    pub fn thumb(&mut self, media: &Arc<Media>, step: u64, index: u64) -> Option<egui::TextureId> {
        let key = Key { path: media.path.clone(), step, index };
        let pass = self.pass;
        if let Some(thumb) = self.thumbs.get_mut(&key) {
            thumb.last_used = pass;
            return thumb.texture.as_ref().map(egui::TextureHandle::id);
        }
        self.thumbs.insert(key.clone(), Thumb { texture: None, last_used: pass });
        let mut queue = self.queue.0.lock().unwrap();
        queue.jobs.push(Job { key, media: media.clone() });
        if queue.jobs.len() > MAX_WAITING {
            let oldest = queue.jobs.remove(0);
            queue.dropped.push(oldest.key);
        }
        self.queue.1.notify_one();
        None
    }

    /// Loudness over the whole file. May still be growing.
    pub fn wave(&mut self, media: &Arc<Media>) -> Peaks {
        if let Some(peaks) = self.waves.get(&media.path) {
            return peaks.clone();
        }
        let peaks = Arc::new(Mutex::new(Vec::new()));
        self.waves.insert(media.path.clone(), peaks.clone());
        if media.has_audio {
            let _ = self.wave_jobs.send((media.clone(), peaks.clone()));
        }
        peaks
    }
}

impl Drop for Previews {
    fn drop(&mut self) {
        self.queue.0.lock().unwrap().closed = true;
        self.queue.1.notify_all();
    }
}

fn make_thumbs(
    ctx: &egui::Context,
    tools: &Tools,
    (queue, wake): &(Mutex<Queue>, Condvar),
    results: &Sender<(Key, egui::ColorImage)>,
) {
    loop {
        let batch = {
            let mut queue = queue.lock().unwrap();
            loop {
                if queue.closed {
                    return;
                }
                if let Some(batch) = next_batch(&mut queue.jobs) {
                    queue.working += 1;
                    break batch;
                }
                queue = wake.wait(queue).unwrap();
            }
        };
        let media = &batch[0].media;
        let width = THUMB_HEIGHT as f64 * media.width as f64 / media.height as f64;
        let width = ((width / 2.0).round() as u32 * 2).clamp(16, 512);
        let spec = FrameSpec::rgba(width, THUMB_HEIGHT);
        read_batch(tools, &batch, spec, |key, rgba| {
            let size = [width as usize, THUMB_HEIGHT as usize];
            let image = egui::ColorImage::from_rgba_premultiplied(size, rgba);
            let _ = results.send((key.clone(), image));
            ctx.request_repaint();
        });
        queue.lock().unwrap().working -= 1;
    }
}

/// Takes the newest job, since that is what is on screen now, along with its neighbors.
/// The result is sorted by time.
fn next_batch(jobs: &mut Vec<Job>) -> Option<Vec<Job>> {
    let Key { path, step, index } = jobs.last()?.key.clone();
    let from = index - index % MAX_BATCH;
    let near = |key: &Key| {
        key.path == path
            && key.step == step
            && if step <= MAX_BATCH_STEP {
                (from..from + MAX_BATCH).contains(&key.index)
            } else {
                key.index == index
            }
    };
    let mut batch: Vec<Job> = jobs.extract_if(.., |job| near(&job.key)).collect();
    batch.sort_by_key(|job| job.key.index);
    Some(batch)
}

fn read_batch(tools: &Tools, batch: &[Job], spec: FrameSpec, mut done: impl FnMut(&Key, &[u8])) {
    let (first, last) = (&batch[0], &batch[batch.len() - 1]);
    let step = first.key.step;
    let mut todo = batch.iter().map(|job| &job.key).peekable();
    if batch.len() > 1 {
        let start = (first.key.index * step) as f64 / 1000.0;
        let length = ((last.key.index - first.key.index + 1) * step) as f64 / 1000.0;
        let section = Section { start, length, speed: 1.0 };
        let fps = Fps { num: 1000, den: step as u32 };
        let reader =
            FrameReader::open(tools, &first.media, section, fps, Pick::Current, spec);
        if let Ok(mut reader) = reader {
            let mut frame = vec![0; spec.bytes()];
            for index in first.key.index..=last.key.index {
                if !reader.read(&mut frame) {
                    break;
                }
                if let Some(key) = todo.next_if(|key| key.index == index) {
                    done(key, &frame);
                }
            }
        }
    }
    // Single pictures, and any that are too close to the end for the reader above.
    for key in todo {
        let time = (key.index * step) as f64 / 1000.0;
        if let Some(picture) = grab(tools, &first.media, time, spec.width, spec.height) {
            done(key, &picture.data);
        }
    }
}
