//! The only place that talks to FFmpeg: finding it, probing files, and reading
//! frames and sound.
//! It runs ffmpeg as a separate program and reads raw data from its output.

use crate::compose::Picture;
use crate::model::{Fps, Kind, Media};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct Tools {
    ffmpeg: Arc<PathBuf>,
    ffprobe: Arc<PathBuf>,
}

impl Tools {
    /// Looks next to QuickCut, then on PATH, then where winget installs it.
    pub fn find() -> Option<Tools> {
        let mut dirs = Vec::new();
        if let Some(dir) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("ffmpeg"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        // Programs that were already open when winget ran still have the old PATH.
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let winget = Path::new(&local).join("Microsoft").join("WinGet");
            dirs.push(winget.join("Links"));
            for package in list_dirs(&winget.join("Packages")) {
                if package.to_string_lossy().contains("FFmpeg") {
                    dirs.extend(list_dirs(&package).into_iter().map(|d| d.join("bin")));
                }
            }
        }
        dirs.into_iter().find_map(|dir| {
            let ffmpeg = dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
            let ffprobe = dir.join(format!("ffprobe{}", std::env::consts::EXE_SUFFIX));
            (ffmpeg.is_file() && ffprobe.is_file())
                .then(|| Tools { ffmpeg: Arc::new(ffmpeg), ffprobe: Arc::new(ffprobe) })
        })
    }

    pub fn ffmpeg(&self) -> Command {
        let mut cmd = quiet_command(&self.ffmpeg);
        cmd.args(["-hide_banner", "-v", "error"]);
        cmd
    }

    /// Reads the facts about a file, or `None` if QuickCut cannot use it.
    pub fn probe(&self, path: &Path) -> Option<Media> {
        let output = quiet_command(&self.ffprobe)
            .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams"])
            .arg(path)
            .output()
            .ok()?;
        let mut media = parse_probe(&serde_json::from_slice(&output.stdout).ok()?, path)?;
        if media.kind == Kind::Image {
            (media.width, media.height) = self.image_size(path)?;
        }
        Some(media)
    }

    /// Size of a picture after turning it the way the camera was held. That is only known
    /// once the picture has been decoded, so read the start of the decoded result.
    fn image_size(&self, path: &Path) -> Option<(u32, u32)> {
        let mut cmd = self.ffmpeg();
        cmd.arg("-i").arg(path).args(["-map", "0:v:0", "-frames:v", "1"]);
        cmd.args(["-f", "image2pipe", "-c:v", "ppm", "-"]);
        let mut start = [0; 32];
        let got = Process::spawn(cmd).ok()?.fill(&mut start);
        let text = String::from_utf8_lossy(&start[..got]).into_owned();
        let mut words = text.split_ascii_whitespace().skip(1);
        Some((words.next()?.parse().ok()?, words.next()?.parse().ok()?))
    }
}

fn list_dirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default()
}

/// A program that runs without opening a window.
pub fn quiet_command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn ratio(text: &str) -> Option<f64> {
    let (a, b) = text.split_once(['/', ':'])?;
    let (a, b): (f64, f64) = (a.parse().ok()?, b.parse().ok()?);
    (a > 0.0 && b > 0.0).then(|| a / b)
}

fn parse_probe(json: &serde_json::Value, path: &Path) -> Option<Media> {
    let streams = json["streams"].as_array()?;
    let format = json["format"]["format_name"].as_str().unwrap_or("");
    let has_audio = streams.iter().any(|s| s["codec_type"] == "audio");
    let seconds = |v: &serde_json::Value| v.as_str()?.parse::<f64>().ok().filter(|d| *d > 0.0);
    let whole = seconds(&json["format"]["duration"]);
    // Cover art in music files also shows up as a video stream.
    let video = streams
        .iter()
        .find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1);
    let mut media = Media {
        path: path.to_path_buf(),
        kind: Kind::Sound,
        duration: whole.unwrap_or(0.0),
        width: 0,
        height: 0,
        fps: Fps::PREVIEW,
        has_audio,
        hdr: false,
        untagged_color: false,
    };
    let Some(video) = video else {
        return (has_audio && media.duration >= crate::model::MIN_CLIP).then_some(media);
    };

    let duration = match (seconds(&video["duration"]), whole) {
        (Some(v), Some(w)) => v.min(w),
        (v, w) => v.or(w).unwrap_or(0.0),
    };
    if format.contains("_pipe") || format.contains("image2") || duration < crate::model::MIN_CLIP {
        media.kind = Kind::Image;
        media.duration = 0.0;
        media.has_audio = false;
        return Some(media);
    }

    let mut width = video["width"].as_f64()?;
    let mut height = video["height"].as_f64()?;
    if let Some(sar) = video["sample_aspect_ratio"].as_str().and_then(ratio) {
        width *= sar;
    }
    let rotation = video["side_data_list"]
        .as_array()
        .and_then(|list| list.iter().find_map(|d| d["rotation"].as_f64()))
        .unwrap_or(0.0);
    if (rotation.abs() - 90.0).abs() < 1.0 || (rotation.abs() - 270.0).abs() < 1.0 {
        std::mem::swap(&mut width, &mut height);
    }
    let fps = ["avg_frame_rate", "r_frame_rate"]
        .iter()
        .find_map(|k| video[*k].as_str().and_then(ratio))
        .unwrap_or(30.0);
    let transfer = video["color_transfer"].as_str().unwrap_or("");
    Some(Media {
        kind: Kind::Video,
        duration,
        width: width.round().max(2.0) as u32,
        height: height.round().max(2.0) as u32,
        fps: Fps::snap(fps),
        hdr: matches!(transfer, "arib-std-b67" | "smpte2084"),
        untagged_color: matches!(video["color_space"].as_str(), None | Some("unknown")),
        ..media
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pixels {
    /// 4 bytes per pixel, for the screen and for putting pictures together.
    Rgba,
    /// What the video encoder takes.
    Yuv420,
}

#[derive(Clone, Copy, Debug)]
pub struct FrameSpec {
    pub width: u32,
    pub height: u32,
    pub pixels: Pixels,
    /// Keep the picture's shape and fill up with black bars, instead of stretching it.
    pub bars: bool,
}

impl FrameSpec {
    pub fn rgba(width: u32, height: u32) -> FrameSpec {
        FrameSpec { width, height, pixels: Pixels::Rgba, bars: false }
    }

    pub fn bytes(&self) -> usize {
        let area = self.width as usize * self.height as usize;
        match self.pixels {
            Pixels::Rgba => area * 4,
            Pixels::Yuv420 => area * 3 / 2,
        }
    }

    fn filter(&self, media: &Media) -> String {
        let (w, h) = (self.width, self.height);
        let (fw, fh) = if self.bars {
            let scale = (w as f64 / media.width as f64).min(h as f64 / media.height as f64);
            let fit =
                |v: u32, max: u32| (((v as f64 * scale) / 2.0).round() as u32 * 2).clamp(2, max);
            (fit(media.width, w), fit(media.height, h))
        } else {
            (w, h)
        };
        let mut chain = format!("scale={fw}:{fh}");
        if media.hdr {
            // HDR, such as iPhone footage, looks washed out unless it is tone mapped.
            chain += ",zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,\
                      tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p";
        } else {
            if media.untagged_color {
                let hd = media.width.max(media.height) >= 1280;
                chain += if hd { ":in_color_matrix=bt709" } else { ":in_color_matrix=bt601" };
            }
            if self.pixels == Pixels::Yuv420 {
                chain += ":out_color_matrix=bt709:out_range=tv";
            }
        }
        if (fw, fh) != (w, h) {
            chain += &format!(",pad={w}:{h}:{}:{}:color=black", (w - fw) / 2, (h - fh) / 2);
        }
        chain += match self.pixels {
            Pixels::Rgba => ",setsar=1,format=rgba",
            Pixels::Yuv420 => ",setsar=1,format=yuv420p",
        };
        chain
    }
}

/// The part of a file to read, in seconds of the file, and how fast to play it.
#[derive(Clone, Copy, Debug)]
pub struct Section {
    pub start: f64,
    pub length: f64,
    pub speed: f64,
}

impl Section {
    fn open(&self, tools: &Tools, media: &Media) -> Command {
        let mut cmd = tools.ffmpeg();
        let (start, length) = (self.start.max(0.0), self.length.max(0.001));
        cmd.args(["-ss", &format!("{start:.6}"), "-t", &format!("{length:.6}"), "-i"]);
        cmd.arg(&media.path);
        cmd
    }
}

/// A running ffmpeg. Dropping it ends the program, so none are left behind.
struct Process {
    child: Child,
    stdout: ChildStdout,
}

impl Process {
    fn spawn(mut cmd: Command) -> io::Result<Process> {
        let mut child = cmd.spawn()?;
        let stdout = child.stdout.take().expect("stdout is piped");
        Ok(Process { child, stdout })
    }

    /// Fills `buf` as far as possible and returns the number of bytes read.
    fn fill(&mut self, buf: &mut [u8]) -> usize {
        let mut done = 0;
        while done < buf.len() {
            match self.stdout.read(&mut buf[done..]) {
                Ok(0) => break,
                Ok(n) => done += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        done
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Which source frame to show when the source has more frames than are asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// The closest one. Right for playing.
    Nearest,
    /// The one on screen at that exact time. Right for frames that are seconds apart.
    Current,
}

/// Reads part of a video as frames at a fixed rate.
pub struct FrameReader(Process);

impl FrameReader {
    pub fn open(
        tools: &Tools,
        media: &Media,
        section: Section,
        fps: Fps,
        pick: Pick,
        spec: FrameSpec,
    ) -> io::Result<FrameReader> {
        let round = if pick == Pick::Nearest { "near" } else { "up" };
        let speed = if section.speed == 1.0 {
            String::new()
        } else {
            format!("setpts=PTS/{:.6},", section.speed)
        };
        let filter = spec.filter(media);
        let mut cmd = section.open(tools, media);
        cmd.args(["-map", "0:v:0", "-vf"])
            .arg(format!("{speed}fps={}/{}:start_time=0:round={round},{filter}", fps.num, fps.den))
            .args(["-f", "rawvideo", "-"]);
        Process::spawn(cmd).map(FrameReader)
    }

    /// Reads the next frame. At the end returns false and leaves `frame` unusable.
    pub fn read(&mut self, frame: &mut [u8]) -> bool {
        self.0.fill(frame) == frame.len()
    }
}

/// Reads part of a file as stereo f32 sound.
pub struct AudioReader {
    process: Process,
    bytes: Vec<u8>,
}

impl AudioReader {
    pub fn open(tools: &Tools, media: &Media, section: Section, rate: u32) -> io::Result<AudioReader> {
        let mut filter = "aresample=async=1:first_pts=0".to_owned();
        // Changes speed but not pitch. One step sounds best between half and double.
        let mut speed = section.speed;
        while speed != 1.0 {
            let step = speed.clamp(0.5, 2.0);
            filter += &format!(",atempo={step:.6}");
            speed /= step;
            if (speed - 1.0).abs() < 1e-6 {
                break;
            }
        }
        let mut cmd = section.open(tools, media);
        cmd.args(["-map", "0:a:0", "-af", &filter, "-ac", "2", "-ar"])
            .arg(rate.to_string())
            .args(["-f", "f32le", "-"]);
        Ok(AudioReader { process: Process::spawn(cmd)?, bytes: Vec::new() })
    }

    /// Fills `out`, with silence once the sound runs out.
    pub fn read(&mut self, out: &mut [f32]) {
        self.bytes.resize(out.len() * 4, 0);
        let got = self.process.fill(&mut self.bytes);
        self.bytes[got..].fill(0);
        for (sample, bytes) in out.iter_mut().zip(self.bytes.as_chunks().0) {
            *sample = f32::from_le_bytes(*bytes);
        }
    }
}

/// Writes sound with one channel.
pub fn write_wav(path: &Path, samples: &[i16], rate: u32) -> io::Result<()> {
    let size = samples.len() as u32 * 2;
    let mut bytes = Vec::with_capacity(size as usize + 44);
    bytes.extend(b"RIFF");
    bytes.extend((size + 36).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(path, bytes)
}

/// Grabs a single frame, for scrubbing, thumbnails and still pictures.
pub fn grab(tools: &Tools, media: &Media, time: f64, width: u32, height: u32) -> Option<Picture> {
    let spec = FrameSpec::rgba(width, height);
    let is_image = media.kind == Kind::Image;
    let last = (media.duration - 1.5 / media.fps.value()).max(0.0);
    let mut time = time.clamp(0.0, last);
    let mut frame = vec![0; spec.bytes()];
    // Some files claim to be a little longer than their picture. Step back if so.
    for _ in 0..3 {
        let mut cmd = tools.ffmpeg();
        if !is_image {
            cmd.args(["-ss", &format!("{time:.6}")]);
        }
        cmd.arg("-i")
            .arg(&media.path)
            .args(["-map", "0:v:0", "-frames:v", "1", "-vf", &spec.filter(media)])
            .args(["-f", "rawvideo", "-"]);
        if Process::spawn(cmd).ok()?.fill(&mut frame) == frame.len() {
            return Some(Picture::from_rgba(width as usize, height as usize, frame, is_image));
        }
        if time <= 0.0 {
            break;
        }
        time = (time - 0.5).max(0.0);
    }
    None
}

/// Waveform resolution.
pub const PEAKS_PER_SECOND: usize = 100;

/// Measures the loudness of a whole file, reporting peaks as they are found. Stops when
/// `on_peaks` returns false.
pub fn read_peaks(tools: &Tools, media: &Media, mut on_peaks: impl FnMut(&[f32]) -> bool) {
    const RATE: usize = 8000;
    const WINDOW: usize = RATE / PEAKS_PER_SECOND;
    let mut cmd = tools.ffmpeg();
    cmd.arg("-i")
        .arg(&media.path)
        .args(["-map", "0:a:0", "-af", "aresample=async=1:first_pts=0", "-ac", "1", "-ar"])
        .arg(RATE.to_string())
        .args(["-f", "s16le", "-"]);
    let Ok(mut process) = Process::spawn(cmd) else { return };
    let mut bytes = vec![0; WINDOW * 2 * PEAKS_PER_SECOND * 10];
    loop {
        let got = process.fill(&mut bytes);
        let peaks: Vec<f32> = bytes[..got]
            .chunks(WINDOW * 2)
            .map(|window| {
                window
                    .as_chunks()
                    .0
                    .iter()
                    .map(|bytes| i16::from_le_bytes(*bytes).unsigned_abs())
                    .max()
                    .unwrap_or(0) as f32
                    / 32768.0
            })
            .collect();
        if !on_peaks(&peaks) || got < bytes.len() {
            return;
        }
    }
}
