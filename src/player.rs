//! Preview: plays the timeline from any point, and shows single frames while scrubbing.
//! The sound card is the clock. Frames are shown when the sound reaches them.

use crate::ffmpeg::{FrameSpec, Pixels, Tools, grab_frame};
use crate::model::{Clip, Fps, Media, Project, limit_long_side};
use crate::render;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const FPS: Fps = Fps::PREVIEW;
const MAX_SIDE: u32 = 1280;
/// Used when there is no sound device.
const SILENT_RATE: u32 = 48000;

pub struct Player {
    tools: Option<Tools>,
    with_sound: bool,
    position: f64,
    session: Option<Session>,
    scrubber: Option<Scrubber>,
    texture: Option<egui::TextureHandle>,
}

impl Player {
    pub fn new(ctx: &egui::Context, tools: Option<Tools>, with_sound: bool) -> Player {
        let mut player = Player {
            tools: None,
            with_sound,
            position: 0.0,
            session: None,
            scrubber: None,
            texture: None,
        };
        player.set_tools(ctx, tools);
        player
    }

    pub fn set_tools(&mut self, ctx: &egui::Context, tools: Option<Tools>) {
        self.scrubber = tools.clone().map(|t| Scrubber::new(ctx.clone(), t));
        self.tools = tools;
    }

    pub fn position(&self) -> f64 {
        self.position
    }

    pub fn is_playing(&self) -> bool {
        self.session.is_some()
    }

    pub fn texture(&self) -> Option<&egui::TextureHandle> {
        self.texture.as_ref()
    }

    pub fn play(&mut self, project: &Project) {
        self.session = None;
        let Some(tools) = &self.tools else { return };
        // Pressing play at the very end starts over.
        if self.position >= project.total() - 1.0 / FPS.value() {
            self.position = 0.0;
        }
        let clips = project.tail(self.position);
        if !clips.is_empty() {
            let size = preview_size(project);
            self.session = Some(Session::start(tools, clips, size, self.position, self.with_sound));
        }
    }

    pub fn pause(&mut self) {
        self.session = None;
    }

    /// Moves the playhead and shows the frame there. Stops playback.
    pub fn seek(&mut self, project: &Project, time: f64) {
        self.session = None;
        self.position = time.clamp(0.0, project.total());
        match project.locate(self.position) {
            Some((i, inside)) => {
                let clip = &project.clips[i];
                // At the very end, show the last frame that belongs to the clip.
                let inside = inside.min(clip.len() - 1.0 / clip.media.fps.value()).max(0.0);
                self.show_source_frame(project, &clip.media, clip.start + inside);
            }
            None => self.texture = None,
        }
    }

    /// Shows a frame of a source file without moving the playhead, used while trimming.
    pub fn show_source_frame(&mut self, project: &Project, media: &Arc<Media>, time: f64) {
        self.session = None;
        if let Some(scrubber) = &self.scrubber {
            scrubber.request(media.clone(), time, preview_size(project));
        }
    }

    /// Call once per screen refresh.
    pub fn update(&mut self, ctx: &egui::Context) {
        if let Some(session) = &mut self.session {
            let (time, frame) = session.advance();
            self.position = session.offset + time;
            let finished = time >= session.length;
            if let Some(frame) = frame {
                self.set_image(ctx, frame);
            }
            if finished {
                self.session = None;
            } else {
                ctx.request_repaint();
            }
            // Drop scrub results that arrive after playback has begun.
            if let Some(scrubber) = &self.scrubber {
                scrubber.take();
            }
        } else if let Some(image) = self.scrubber.as_ref().and_then(Scrubber::take) {
            self.set_image(ctx, image);
        }
    }

    /// True when no single frame is being fetched.
    pub fn is_idle(&self) -> bool {
        self.scrubber.as_ref().is_none_or(Scrubber::is_idle)
    }

    /// True when the sound device disappeared, for example unplugged headphones.
    pub fn lost_sound(&self) -> bool {
        self.session.as_ref().is_some_and(|s| s.shared.device_lost.load(Relaxed))
    }

    fn set_image(&mut self, ctx: &egui::Context, image: egui::ColorImage) {
        let options = egui::TextureOptions::LINEAR;
        match &mut self.texture {
            Some(texture) => texture.set(image, options),
            None => self.texture = Some(ctx.load_texture("preview", image, options)),
        }
    }
}

fn preview_size(project: &Project) -> (u32, u32) {
    limit_long_side(project.canvas(), MAX_SIDE)
}

fn to_image((w, h): (u32, u32), rgba: &[u8]) -> egui::ColorImage {
    // Frames are fully opaque, so premultiplied and unmultiplied are the same.
    egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], rgba)
}

/// State shared with the sound callback.
#[derive(Default)]
struct Shared {
    go: AtomicBool,
    sound_ready: AtomicBool,
    device_lost: AtomicBool,
    samples_played: AtomicU64,
}

enum Clock {
    Sound { _stream: cpal::Stream, rate: u32 },
    Wall(Option<Instant>),
}

/// One run of playback. Dropping it stops everything.
struct Session {
    offset: f64,
    length: f64,
    shared: Arc<Shared>,
    clock: Clock,
    frames: Receiver<(u64, egui::ColorImage)>,
    waiting: Option<(u64, egui::ColorImage)>,
}

impl Session {
    fn start(
        tools: &Tools,
        clips: Vec<Clip>,
        size: (u32, u32),
        offset: f64,
        with_sound: bool,
    ) -> Session {
        let shared = Arc::new(Shared::default());
        let length = render::frame_count(&clips, FPS) as f64 / FPS.value();

        // About one second of sound may wait in line.
        let (sound_tx, sound_rx) = sync_channel::<Vec<f32>>(48);
        let stream = if with_sound { open_stream(shared.clone(), sound_rx) } else { None };
        let clock = match stream {
            Some((stream, rate)) => Clock::Sound { _stream: stream, rate },
            None => Clock::Wall(None),
        };
        let rate = match &clock {
            Clock::Sound { rate, .. } => *rate,
            Clock::Wall(_) => SILENT_RATE,
        };
        if matches!(clock, Clock::Sound { .. }) {
            let (tools, clips, shared) = (tools.clone(), clips.clone(), shared.clone());
            std::thread::spawn(move || play_sound(&tools, &clips, rate, &shared, sound_tx));
        } else {
            shared.sound_ready.store(true, Relaxed);
        }

        let (frame_tx, frames) = sync_channel(12);
        let tools = tools.clone();
        std::thread::spawn(move || {
            let spec = FrameSpec { width: size.0, height: size.1, pixels: Pixels::Rgba };
            render::video(&tools, &clips, FPS, spec, |number, rgba| {
                frame_tx.send((number, to_image(size, rgba))).is_ok()
            });
        });

        Session { offset, length, shared, clock, frames, waiting: None }
    }

    /// Returns the current time in this session, and a frame if a new one is due.
    fn advance(&mut self) -> (f64, Option<egui::ColorImage>) {
        if !self.shared.go.load(Relaxed) {
            // Wait for both picture and sound, so they begin together.
            if self.waiting.is_none() {
                self.waiting = self.frames.try_recv().ok();
            }
            if self.waiting.is_none() || !self.shared.sound_ready.load(Relaxed) {
                return (0.0, None);
            }
            self.shared.go.store(true, Relaxed);
            if let Clock::Wall(start) = &mut self.clock {
                *start = Some(Instant::now());
            }
        }
        let time = match &self.clock {
            Clock::Sound { rate, .. } => {
                self.shared.samples_played.load(Relaxed) as f64 / *rate as f64
            }
            Clock::Wall(start) => start.map_or(0.0, |s| s.elapsed().as_secs_f64()),
        };
        let due = (time * FPS.value()) as u64;
        let mut show = None;
        loop {
            if self.waiting.is_none() {
                self.waiting = self.frames.try_recv().ok();
            }
            match self.waiting.take() {
                Some((number, image)) if number <= due => show = Some(image),
                early => {
                    self.waiting = early;
                    break;
                }
            }
        }
        (time.min(self.length), show)
    }
}

fn play_sound(tools: &Tools, clips: &[Clip], rate: u32, shared: &Shared, tx: SyncSender<Vec<f32>>) {
    const HEAD_START: usize = 10;
    let mut sent = 0;
    render::audio(tools, clips, FPS, rate, |block| {
        let ok = tx.send(block).is_ok();
        sent += 1;
        if sent == HEAD_START {
            shared.sound_ready.store(true, Relaxed);
        }
        ok
    });
    shared.sound_ready.store(true, Relaxed);
}

fn open_stream(shared: Arc<Shared>, blocks: Receiver<Vec<f32>>) -> Option<(cpal::Stream, u32)> {
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => build_stream::<f32>(&device, config, shared, blocks),
        cpal::SampleFormat::I16 => build_stream::<i16>(&device, config, shared, blocks),
        cpal::SampleFormat::I32 => build_stream::<i32>(&device, config, shared, blocks),
        _ => None,
    }?;
    stream.play().ok()?;
    Some((stream, rate))
}

fn build_stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    shared: Arc<Shared>,
    blocks: Receiver<Vec<f32>>,
) -> Option<cpal::Stream> {
    let channels = config.channels as usize;
    let mut block = Vec::new();
    let mut at = 0;
    let mut ended = false;
    let on_error = {
        let shared = shared.clone();
        move |error: cpal::Error| {
            use cpal::ErrorKind::{DeviceChanged, RealtimeDenied, Xrun};
            if !matches!(error.kind(), DeviceChanged | RealtimeDenied | Xrun) {
                shared.device_lost.store(true, Relaxed);
            }
        }
    };
    let on_data = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        out.fill(T::from_sample(0.0));
        if !shared.go.load(Relaxed) {
            return;
        }
        let mut played = 0;
        for frame in out.chunks_exact_mut(channels) {
            if at >= block.len() && !ended {
                match blocks.try_recv() {
                    Ok(next) => (block, at) = (next, 0),
                    // Decoding fell behind: hold the clock too, so the picture waits as well.
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => ended = true,
                }
            }
            if !ended {
                let (left, right) = (block[at], block[at + 1]);
                at += render::CHANNELS;
                if channels == 1 {
                    frame[0] = T::from_sample((left + right) / 2.0);
                } else {
                    frame[0] = T::from_sample(left);
                    frame[1] = T::from_sample(right);
                }
            }
            played += 1;
        }
        shared.samples_played.fetch_add(played, Relaxed);
    };
    device.build_output_stream(config, on_data, on_error, Some(Duration::from_secs(1))).ok()
}

struct ScrubRequest {
    media: Arc<Media>,
    time: f64,
    size: (u32, u32),
}

#[derive(Default)]
struct ScrubState {
    request: Option<ScrubRequest>,
    result: Option<egui::ColorImage>,
    working: bool,
    closed: bool,
}

/// Fetches single frames in the background. Only the newest request matters.
struct Scrubber(Arc<(Mutex<ScrubState>, Condvar)>);

impl Scrubber {
    fn new(ctx: egui::Context, tools: Tools) -> Scrubber {
        let shared = Arc::new((Mutex::new(ScrubState::default()), Condvar::new()));
        let worker = shared.clone();
        std::thread::spawn(move || {
            let (state, wake) = &*worker;
            loop {
                let request = {
                    let mut state = state.lock().unwrap();
                    loop {
                        if state.closed {
                            return;
                        }
                        if let Some(request) = state.request.take() {
                            state.working = true;
                            break request;
                        }
                        state = wake.wait(state).unwrap();
                    }
                };
                let (width, height) = request.size;
                let spec = FrameSpec { width, height, pixels: Pixels::Rgba };
                let frame = grab_frame(&tools, &request.media, request.time, spec)
                    .unwrap_or_else(|| spec.black());
                let image = to_image(request.size, &frame);
                {
                    let mut state = state.lock().unwrap();
                    state.result = Some(image);
                    state.working = false;
                }
                ctx.request_repaint();
            }
        });
        Scrubber(shared)
    }

    fn request(&self, media: Arc<Media>, time: f64, size: (u32, u32)) {
        self.0.0.lock().unwrap().request = Some(ScrubRequest { media, time, size });
        self.0.1.notify_one();
    }

    fn is_idle(&self) -> bool {
        let state = self.0.0.lock().unwrap();
        state.request.is_none() && !state.working
    }

    fn take(&self) -> Option<egui::ColorImage> {
        self.0.0.lock().unwrap().result.take()
    }
}

impl Drop for Scrubber {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().closed = true;
        self.0.1.notify_one();
    }
}
