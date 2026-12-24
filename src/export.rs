//! Writes the timeline to an MP4 file in the background.

use crate::ffmpeg::{FrameSpec, Pixels, Tools};
use crate::model::Project;
use crate::render;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Instant;

const RATE: u32 = 48000;

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// Tenths of a percent.
    progress: AtomicU32,
    cancel: AtomicBool,
    outcome: Mutex<Option<Outcome>>,
}

pub struct Export {
    pub path: PathBuf,
    started: Instant,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Export {
    pub fn start(tools: Tools, project: Project, size: (u32, u32), path: PathBuf) -> Export {
        let shared = Arc::new(Shared::default());
        let thread = {
            let (shared, path) = (shared.clone(), path.clone());
            std::thread::spawn(move || {
                let outcome = run(&tools, &project, size, &path, &shared);
                *shared.outcome.lock().unwrap() = Some(outcome);
            })
        };
        Export { path, started: Instant::now(), shared, thread: Some(thread) }
    }

    pub fn progress(&self) -> f32 {
        self.shared.progress.load(Relaxed) as f32 / 1000.0
    }

    pub fn seconds_left(&self) -> Option<f64> {
        let (done, spent) = (self.progress() as f64, self.started.elapsed().as_secs_f64());
        (done > 0.03 && spent > 1.0).then(|| spent / done * (1.0 - done))
    }

    pub fn cancel(&self) {
        self.shared.cancel.store(true, Relaxed);
    }

    pub fn outcome(&self) -> Option<Outcome> {
        self.shared.outcome.lock().unwrap().clone()
    }
}

impl Drop for Export {
    /// Waits for the thread, so the unfinished file is cleaned up before the app closes.
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Deletes the file when dropped, unless it has been renamed away.
struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// An ffmpeg that receives raw data and writes a file.
struct Encoder {
    child: Child,
    errors: JoinHandle<String>,
}

impl Encoder {
    fn spawn(mut cmd: std::process::Command) -> Result<Encoder, String> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut stderr = child.stderr.take().expect("stderr is piped");
        let errors = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).trim().to_owned()
        });
        Ok(Encoder { child, errors })
    }

    fn write(&mut self, data: &[u8]) -> bool {
        self.child.stdin.as_mut().is_some_and(|stdin| stdin.write_all(data).is_ok())
    }

    /// Lets ffmpeg finish the file.
    fn finish(mut self) -> Result<(), String> {
        drop(self.child.stdin.take());
        let status = self.child.wait().map_err(|e| e.to_string())?;
        let errors = self.errors.join().unwrap_or_default();
        if status.success() {
            Ok(())
        } else if errors.is_empty() {
            Err(format!("FFmpeg: {status}"))
        } else {
            Err(errors)
        }
    }

    fn abort(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(tools: &Tools, project: &Project, size: (u32, u32), path: &Path, shared: &Shared) -> Outcome {
    match write_file(tools, project, size, path, shared) {
        _ if shared.cancel.load(Relaxed) => Outcome::Cancelled,
        Ok(()) => Outcome::Done,
        Err(message) => Outcome::Failed(message),
    }
}

fn write_file(
    tools: &Tools,
    project: &Project,
    (width, height): (u32, u32),
    path: &Path,
    shared: &Shared,
) -> Result<(), String> {
    /// Share of the progress bar that sound takes. It is much quicker than video.
    const SOUND_SHARE: f64 = 0.05;
    let report = |done: f64| shared.progress.store((done * 1000.0) as u32, Relaxed);
    let running = || !shared.cancel.load(Relaxed);
    let fps = project.fps();
    let clips = &project.clips;

    // Work in temporary files next to the target. The real name appears only once it is complete.
    let sound = TempFile(path.with_extension("cutdesk-sound.m4a"));
    let picture = TempFile(path.with_extension("cutdesk-part.mp4"));

    let mut cmd = tools.ffmpeg();
    cmd.args(["-y", "-f", "f32le", "-ac", "2", "-ar", &RATE.to_string(), "-i", "pipe:0"])
        .args(["-c:a", "aac", "-b:a", "192k"])
        .arg(&sound.0);
    let mut encoder = Encoder::spawn(cmd)?;
    let total = render::sample_count(clips, fps, RATE).max(1);
    let mut done = 0;
    render::audio(tools, clips, fps, RATE, |block| {
        done += (block.len() / render::CHANNELS) as u64;
        report(done as f64 / total as f64 * SOUND_SHARE);
        let bytes: Vec<u8> = block.iter().flat_map(|s| s.to_le_bytes()).collect();
        running() && encoder.write(&bytes)
    });
    if !running() {
        encoder.abort();
        return Ok(());
    }
    encoder.finish()?;

    let mut cmd = tools.ffmpeg();
    cmd.args(["-y", "-f", "rawvideo", "-pix_fmt", "yuv420p"])
        .args(["-s", &format!("{width}x{height}"), "-r", &format!("{}/{}", fps.num, fps.den)])
        .args(["-i", "pipe:0", "-i"])
        .arg(&sound.0)
        .args(["-map", "0:v", "-map", "1:a", "-c:a", "copy"])
        .args(["-vf", "setparams=range=tv:color_primaries=bt709:color_trc=bt709:colorspace=bt709"])
        .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-movflags", "+faststart"])
        .arg(&picture.0);
    let mut encoder = Encoder::spawn(cmd)?;
    let total = render::frame_count(clips, fps).max(1);
    let spec = FrameSpec { width, height, pixels: Pixels::Yuv420 };
    render::video(tools, clips, fps, spec, |number, frame| {
        report(SOUND_SHARE + (number + 1) as f64 / total as f64 * (0.99 - SOUND_SHARE));
        running() && encoder.write(frame)
    });
    if !running() {
        encoder.abort();
        return Ok(());
    }
    encoder.finish()?;
    std::fs::rename(&picture.0, path).map_err(|e| e.to_string())?;
    report(1.0);
    Ok(())
}
