//! Makes subtitles from speech, with the free program whisper.cpp.
//!
//! It is downloaded once, together with its speech model, and then works without internet.
//! Sound never leaves the computer.
//!
//! Steps: find where someone speaks, join those parts into one short recording, let Whisper
//! write it down, and cut the words into lines at sentence ends and pauses.

use crate::ffmpeg::{AudioReader, Section, Tools, quiet_command};
use crate::model::Media;
use ferrous_opencc::{OpenCC, config::BuiltinConfig};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The language that is spoken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Spoken {
    #[default]
    Auto,
    ChineseTraditional,
    ChineseSimplified,
    English,
    Japanese,
    Korean,
    Spanish,
    French,
    German,
}

impl Spoken {
    pub const ALL: [Spoken; 9] = [
        Spoken::Auto,
        Spoken::ChineseTraditional,
        Spoken::ChineseSimplified,
        Spoken::English,
        Spoken::Japanese,
        Spoken::Korean,
        Spoken::Spanish,
        Spoken::French,
        Spoken::German,
    ];

    fn code(self) -> &'static str {
        match self {
            Spoken::Auto => "auto",
            Spoken::ChineseTraditional | Spoken::ChineseSimplified => "zh",
            Spoken::English => "en",
            Spoken::Japanese => "ja",
            Spoken::Korean => "ko",
            Spoken::Spanish => "es",
            Spoken::French => "fr",
            Spoken::German => "de",
        }
    }
}

/// One subtitle, in seconds of the source file.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    NoSpeech,
    Download(String),
    Other(String),
}

fn other(error: impl std::fmt::Display) -> Failure {
    Failure::Other(error.to_string())
}

// ---- The program and its model ----

struct Item {
    url: &'static str,
    file: &'static str,
    size: u64,
    sha256: &'static str,
}

// Exact versions with checksums, so nothing else can ever be run or loaded.
const PROGRAM: Item = Item {
    url: "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip",
    file: "whisper.zip",
    size: 9_168_428,
    sha256: "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
};
const VOICE_MODEL: Item = Item {
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/\
          9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
    file: "voice.bin",
    size: 885_098,
    sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
};
const SPEECH_MODEL: Item = Item {
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/\
          5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
    file: "speech.bin",
    size: 574_041_195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};
const ITEMS: [&Item; 3] = [&PROGRAM, &VOICE_MODEL, &SPEECH_MODEL];

const LISTENER: &str = "whisper-cli.exe";
const VOICE_FINDER: &str = "whisper-vad-speech-segments.exe";

/// Where the program and its model are kept.
#[derive(Clone, Debug)]
pub struct Speech {
    dir: PathBuf,
}

impl Speech {
    pub fn new(dir: PathBuf) -> Speech {
        Speech { dir }
    }

    pub fn default_dir() -> Option<PathBuf> {
        let base = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("HOME"))?;
        Some(PathBuf::from(base).join("CutDesk").join("speech"))
    }

    pub fn is_installed(&self) -> bool {
        [LISTENER, VOICE_FINDER, VOICE_MODEL.file, SPEECH_MODEL.file]
            .iter()
            .all(|file| self.dir.join(file).is_file())
    }

    pub fn download_megabytes() -> u64 {
        ITEMS.iter().map(|item| item.size).sum::<u64>() / 1_000_000
    }

    /// Loads everything that is missing, all at once, as one of the servers can be slow.
    fn install(&self, shared: &Shared) -> Result<(), Failure> {
        std::fs::create_dir_all(&self.dir).map_err(other)?;
        let total: u64 = ITEMS.iter().map(|item| item.size).sum();
        let loaded = ITEMS.map(|_| AtomicU64::new(0));
        let has_failed = AtomicBool::new(false);
        let must_stop = || shared.cancel.load(Relaxed) || has_failed.load(Relaxed);
        let outcomes = std::thread::scope(|scope| {
            let (loaded, has_failed, must_stop) = (&loaded, &has_failed, &must_stop);
            let workers: Vec<_> = (0..ITEMS.len())
                .map(|i| {
                    scope.spawn(move || {
                        let on_progress = |bytes| {
                            loaded[i].store(bytes, Relaxed);
                            let sum: u64 = loaded.iter().map(|bytes| bytes.load(Relaxed)).sum();
                            shared.report(sum as f64 / total as f64);
                        };
                        let outcome = self.install_item(ITEMS[i], must_stop, &on_progress);
                        has_failed.fetch_or(outcome.is_err(), Relaxed);
                        outcome
                    })
                })
                .collect();
            workers.into_iter().map(|w| w.join().expect("no panics")).collect::<Vec<_>>()
        });
        // A failure also stops the others. Report the one that caused it.
        let mut failures: Vec<Failure> = outcomes.into_iter().filter_map(Result::err).collect();
        failures.sort_by_key(|failure| *failure == Failure::Cancelled);
        failures.into_iter().next().map_or(Ok(()), Err)
    }

    fn install_item(
        &self,
        item: &Item,
        must_stop: &dyn Fn() -> bool,
        on_progress: &dyn Fn(u64),
    ) -> Result<(), Failure> {
        let is_program = item.file == PROGRAM.file;
        let result = if is_program { LISTENER } else { item.file };
        if !self.dir.join(result).is_file() {
            let mut outcome = self.download(item, must_stop, on_progress);
            for _ in 0..3 {
                if !matches!(outcome, Err(Failure::Download(_))) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(500));
                outcome = self.download(item, must_stop, on_progress);
            }
            outcome?;
            if is_program {
                self.unpack()?;
            }
        }
        on_progress(item.size);
        Ok(())
    }

    /// Continues where an earlier try stopped, and checks the result.
    fn download(
        &self,
        item: &Item,
        must_stop: &dyn Fn() -> bool,
        on_progress: &dyn Fn(u64),
    ) -> Result<(), Failure> {
        let failed = |error: &dyn std::fmt::Display| Failure::Download(error.to_string());
        let part = self.dir.join(format!("{}.part", item.file));
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&part)
            .map_err(other)?;
        let mut buffer = vec![0; 1 << 18];
        let mut hash = Sha256::new();
        let mut have = 0u64;
        loop {
            let count = file.read(&mut buffer).map_err(other)?;
            if count == 0 {
                break;
            }
            hash.update(&buffer[..count]);
            have += count as u64;
        }

        if have < item.size {
            let tls = ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build();
            let agent = ureq::Agent::config_builder()
                .tls_config(tls)
                .timeout_connect(Some(Duration::from_secs(20)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .build()
                .new_agent();
            let mut request = agent.get(item.url);
            if have > 0 {
                request = request.header("Range", format!("bytes={have}-"));
            }
            let response = request.call().map_err(|e| failed(&e))?;
            if have > 0 && response.status().as_u16() != 206 {
                // The server sends everything again.
                file.set_len(0).map_err(other)?;
                file.rewind().map_err(other)?;
                hash = Sha256::new();
                have = 0;
            }
            let mut body = response.into_body().into_reader();
            loop {
                if must_stop() {
                    return Err(Failure::Cancelled);
                }
                let count = body.read(&mut buffer).map_err(|e| failed(&e))?;
                if count == 0 {
                    break;
                }
                file.write_all(&buffer[..count]).map_err(other)?;
                hash.update(&buffer[..count]);
                have += count as u64;
                on_progress(have);
            }
        }
        drop(file);
        if have < item.size {
            return Err(failed(&"connection closed early"));
        }
        let sum: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if sum != item.sha256 {
            let _ = std::fs::remove_file(&part);
            return Err(failed(&"the file arrived damaged"));
        }
        std::fs::rename(&part, self.dir.join(item.file)).map_err(other)
    }

    /// Takes only the needed programs out of the archive.
    fn unpack(&self) -> Result<(), Failure> {
        let archive = self.dir.join(PROGRAM.file);
        let mut zip = zip::ZipArchive::new(File::open(&archive).map_err(other)?).map_err(other)?;
        let mut names: Vec<String> =
            zip.file_names().filter_map(|name| Some(name.ok()?.into_owned())).collect();
        // The listener comes last: once it is there, everything is.
        names.sort_by_key(|name| name.ends_with(LISTENER));
        for name in names {
            let Some(file) = Path::new(&name).file_name().and_then(|f| f.to_str()) else { continue };
            let is_library =
                file.ends_with(".dll") && (file.starts_with("ggml") || file == "whisper.dll");
            if is_library || file == LISTENER || file == VOICE_FINDER {
                let mut from = zip.by_name(&name).map_err(other)?;
                // Under its real name only when complete.
                let part = self.dir.join(format!("{file}.part"));
                let mut to = File::create(&part).map_err(other)?;
                std::io::copy(&mut from, &mut to).map_err(other)?;
                drop(to);
                std::fs::rename(&part, self.dir.join(file)).map_err(other)?;
            }
        }
        drop(zip);
        let _ = std::fs::remove_file(archive);
        Ok(())
    }
}

// ---- The background job ----

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Downloading,
    Listening,
}

#[derive(Default)]
struct Shared {
    listening: AtomicBool,
    /// Tenths of a percent of the current phase.
    progress: AtomicU32,
    cancel: AtomicBool,
    outcome: Mutex<Option<Result<Vec<Line>, Failure>>>,
}

impl Shared {
    fn report(&self, share: f64) {
        self.progress.store((share.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
    }
}

/// What to listen to.
pub struct Task {
    pub media: Arc<Media>,
    /// Seconds of the source file.
    pub start: f64,
    pub end: f64,
    pub spoken: Spoken,
    /// Whether to write Chinese in traditional characters when the language is found by itself.
    pub traditional: bool,
}

pub struct Job(Arc<Shared>);

impl Job {
    pub fn start(speech: Speech, tools: Tools, task: Task) -> Job {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        let is_installed = speech.is_installed();
        shared.listening.store(is_installed, Relaxed);
        std::thread::spawn(move || {
            let result = if is_installed { Ok(()) } else { speech.install(&worker) };
            let result = result.and_then(|()| {
                worker.report(0.0);
                worker.listening.store(true, Relaxed);
                speech.listen(&tools, &task, &worker)
            });
            *worker.outcome.lock().unwrap() = Some(result);
        });
        Job(shared)
    }

    pub fn phase(&self) -> Phase {
        if self.0.listening.load(Relaxed) { Phase::Listening } else { Phase::Downloading }
    }

    pub fn progress(&self) -> f32 {
        self.0.progress.load(Relaxed) as f32 / 1000.0
    }

    pub fn cancel(&self) {
        self.0.cancel.store(true, Relaxed);
    }

    /// Available once.
    pub fn take_outcome(&self) -> Option<Result<Vec<Line>, Failure>> {
        self.0.outcome.lock().unwrap().take()
    }
}

impl Drop for Job {
    /// Gives the worker a moment to stop its program and remove its files.
    fn drop(&mut self) {
        self.cancel();
        for _ in 0..20 {
            // The worker holds the only other reference.
            if Arc::strong_count(&self.0) == 1 {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

// ---- Listening ----

const RATE: u32 = 16000;

/// Files for one run. Their names are plain and relative, because whisper.cpp cannot open
/// every path that Windows allows.
struct WorkFiles {
    dir: PathBuf,
    stem: String,
}

impl WorkFiles {
    fn name(&self, ending: &str) -> String {
        format!("{}{ending}", self.stem)
    }

    fn path(&self, ending: &str) -> PathBuf {
        self.dir.join(self.name(ending))
    }
}

impl Drop for WorkFiles {
    fn drop(&mut self) {
        for ending in [".wav", ".json"] {
            let _ = std::fs::remove_file(self.path(ending));
        }
    }
}

impl Speech {
    fn listen(&self, tools: &Tools, task: &Task, shared: &Shared) -> Result<Vec<Line>, Failure> {
        let samples = read_sound(tools, task, shared)?;
        let length = samples.len() as f64 / RATE as f64;
        let stem = format!("work-{}", std::process::id());
        let files = WorkFiles { dir: self.dir.clone(), stem };

        write_wav(&files.path(".wav"), &samples)?;
        let voice = self.find_voice(&files, shared)?;
        if voice.is_empty() {
            // Whisper would make something up.
            return Err(Failure::NoSpeech);
        }
        let joined = Joined::new(&voice, length);
        write_wav(&files.path(".wav"), &joined.collect(&samples))?;
        drop(samples);

        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let threads = (threads * 3 / 4).clamp(1, 16).to_string();
        let mut cmd = quiet_command(&self.dir.join(LISTENER));
        cmd.current_dir(&self.dir)
            .args(["-m", SPEECH_MODEL.file, "-f", &files.name(".wav"), "-of", &files.stem])
            .args(["-l", task.spoken.code(), "-t", &threads, "-ojf", "-pp"])
            // Finds out when exactly each word is said.
            .args(["-dtw", "large.v3.turbo", "-nfa"]);
        run(cmd, shared, |line| {
            if let Some(percent) = line.split("progress =").nth(1)
                && let Ok(percent) = percent.trim().trim_end_matches('%').parse::<f64>()
            {
                shared.report(percent / 100.0);
            }
        })?;

        let bytes = std::fs::read(files.path(".json")).map_err(other)?;
        let heard = Heard::parse(&bytes).ok_or_else(|| other("unreadable result"))?;
        let words = join_words(&heard.tokens, &joined, &voice);
        let mut lines = make_lines(&words, &voice);
        let traditional = match task.spoken {
            Spoken::ChineseTraditional => Some(true),
            Spoken::ChineseSimplified => Some(false),
            Spoken::Auto if heard.language == "zh" => Some(task.traditional),
            _ => None,
        };
        if let Some(traditional) = traditional {
            convert_chinese(&mut lines, traditional);
        }
        for line in &mut lines {
            line.start += task.start;
            line.end += task.start;
        }
        if lines.is_empty() { Err(Failure::NoSpeech) } else { Ok(lines) }
    }

    /// Start and end of every stretch in which someone speaks, in seconds.
    fn find_voice(&self, files: &WorkFiles, shared: &Shared) -> Result<Vec<(f64, f64)>, Failure> {
        let mut cmd = quiet_command(&self.dir.join(VOICE_FINDER));
        // Less strict than usual, for voices with music.
        let strictness = ["-vt", "0.35"];
        cmd.current_dir(&self.dir)
            .args(["-vm", VOICE_MODEL.file, "-f", &files.name(".wav")])
            .args(strictness);
        let output = run(cmd, shared, |_| {})?;
        Ok(output.lines().filter_map(parse_voice).collect())
    }
}

/// "Speech segment 0: start = 16.00, end = 400.00", in hundredths of a second.
fn parse_voice(line: &str) -> Option<(f64, f64)> {
    let (_, rest) = line.split_once("start = ")?;
    let (start, end) = rest.split_once(", end = ")?;
    Some((start.trim().parse::<f64>().ok()? / 100.0, end.trim().parse::<f64>().ok()? / 100.0))
}

/// Runs a program to its end and returns what it printed. `on_message` gets every line of its
/// messages.
fn run(
    mut cmd: std::process::Command,
    shared: &Shared,
    mut on_message: impl FnMut(&str) + Send,
) -> Result<String, Failure> {
    let mut child = cmd.stderr(Stdio::piped()).spawn().map_err(other)?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    std::thread::scope(|scope| {
        let output = scope.spawn(move || {
            let mut bytes = Vec::new();
            let _ = stdout.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let messages = scope.spawn(move || {
            let mut last = String::new();
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).trim().to_owned();
                on_message(&line);
                if !line.is_empty() {
                    last = line;
                }
            }
            last
        });
        let status = loop {
            if shared.cancel.load(Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Failure::Cancelled);
            }
            match child.try_wait().map_err(other)? {
                Some(status) => break status,
                None => std::thread::sleep(Duration::from_millis(30)),
            }
        };
        let last = messages.join().unwrap_or_default();
        if status.success() {
            Ok(output.join().unwrap_or_default())
        } else {
            Err(Failure::Other(format!("{status}: {last}")))
        }
    })
}

fn read_sound(tools: &Tools, task: &Task, shared: &Shared) -> Result<Vec<i16>, Failure> {
    let section = Section { start: task.start, length: task.end - task.start, speed: 1.0 };
    let mut reader = AudioReader::open(tools, &task.media, section, RATE).map_err(other)?;
    let mut left = ((task.end - task.start) * RATE as f64) as usize;
    let mut samples = Vec::with_capacity(left);
    let mut block = vec![0.0; RATE as usize * 2];
    while left > 0 {
        if shared.cancel.load(Relaxed) {
            return Err(Failure::Cancelled);
        }
        reader.read(&mut block);
        let count = left.min(RATE as usize);
        samples.extend(
            block.as_chunks::<2>().0[..count]
                .iter()
                .map(|[a, b]| ((a + b) / 2.0 * 32767.0).clamp(-32768.0, 32767.0) as i16),
        );
        left -= count;
    }
    Ok(samples)
}

fn write_wav(path: &Path, samples: &[i16]) -> Result<(), Failure> {
    let size = samples.len() as u32 * 2;
    let mut bytes = Vec::with_capacity(size as usize + 44);
    bytes.extend(b"RIFF");
    bytes.extend((size + 36).to_le_bytes());
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(RATE.to_le_bytes());
    bytes.extend((RATE * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0data");
    bytes.extend(size.to_le_bytes());
    bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    std::fs::write(path, bytes).map_err(other)
}

/// The spoken parts of a recording, put one after the other. Leaving out silence is faster,
/// and keeps Whisper from making up words where there are none.
struct Joined {
    parts: Vec<Part>,
}

struct Part {
    /// Start in the joined recording.
    at: f64,
    /// Start and length in the original.
    source: f64,
    length: f64,
}

impl Joined {
    /// Silence between parts.
    const GAP: f64 = 0.4;

    fn new(voice: &[(f64, f64)], length: f64) -> Joined {
        const PAD: f64 = 0.2;
        const KEEP: f64 = 1.0;
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for &(start, end) in voice {
            let (start, end) = ((start - PAD).max(0.0), (end + PAD).min(length));
            match spans.last_mut() {
                // Short pauses stay, they belong to the rhythm of speech.
                Some(last) if start - last.1 < KEEP => last.1 = end.max(last.1),
                _ => spans.push((start, end)),
            }
        }
        let mut at = 0.0;
        let parts = spans
            .into_iter()
            .map(|(start, end)| {
                let part = Part { at, source: start, length: end - start };
                at += part.length + Self::GAP;
                part
            })
            .collect();
        Joined { parts }
    }

    fn collect(&self, samples: &[i16]) -> Vec<i16> {
        let mut joined = Vec::new();
        for part in &self.parts {
            // Fill up to the exact place, so times stay right over many parts.
            joined.resize((part.at * RATE as f64) as usize, 0);
            let from = ((part.source * RATE as f64) as usize).min(samples.len());
            let to = (((part.source + part.length) * RATE as f64) as usize).min(samples.len());
            joined.extend_from_slice(&samples[from..to]);
        }
        // Whisper wants at least a second.
        joined.resize(joined.len().max(RATE as usize) + RATE as usize / 2, 0);
        joined
    }

    fn to_source(&self, time: f64) -> f64 {
        let index = self.parts.partition_point(|p| p.at <= time).max(1) - 1;
        self.parts.get(index).map_or(time, |p| p.source + (time - p.at).clamp(0.0, p.length))
    }
}

/// A piece of text as Whisper writes it, often only part of a word.
struct Token {
    bytes: Vec<u8>,
    /// Seconds in the joined recording, close to the moment it has been said.
    time: f64,
    /// Whether Whisper ends a phrase here. It does so even where it writes no commas.
    ends_phrase: bool,
}

struct Heard {
    language: String,
    tokens: Vec<Token>,
}

/// Whisper can split a letter between two tokens, which makes the file invalid as text. Such
/// bytes are carried through as characters from this unused range.
const RAW: u32 = 0xE000;

impl Heard {
    fn parse(json: &[u8]) -> Option<Heard> {
        let mut text = String::with_capacity(json.len());
        for chunk in json.utf8_chunks() {
            text.push_str(chunk.valid());
            text.extend(chunk.invalid().iter().filter_map(|&b| char::from_u32(RAW + b as u32)));
        }
        let to_bytes = |text: &str| -> Vec<u8> {
            let mut bytes = Vec::new();
            for c in text.chars() {
                match (c as u32).checked_sub(RAW) {
                    Some(raw @ 0..=255) => bytes.push(raw as u8),
                    _ => bytes.extend(c.encode_utf8(&mut [0; 4]).as_bytes()),
                }
            }
            bytes
        };
        let json: serde_json::Value = serde_json::from_str(&text).ok()?;
        let mut tokens = Vec::new();
        for segment in json["transcription"].as_array()? {
            // Notes such as "[Music]" are not speech.
            let text = segment["text"].as_str().unwrap_or("").trim();
            let is_note = text.starts_with(['[', '(', '\u{FF08}', '\u{3010}', '\u{266A}'])
                && text.ends_with([']', ')', '\u{FF09}', '\u{3011}', '\u{266A}']);
            if is_note {
                continue;
            }
            for token in segment["tokens"].as_array()? {
                let text = token["text"].as_str().unwrap_or("");
                if text.starts_with("[_") {
                    continue;
                }
                let time = match token["t_dtw"].as_f64() {
                    Some(time) if time >= 0.0 => time / 100.0,
                    _ => token["offsets"]["to"].as_f64()? / 1000.0,
                };
                tokens.push(Token { bytes: to_bytes(text), time, ends_phrase: false });
            }
            if let Some(last) = tokens.last_mut() {
                last.ends_phrase = true;
            }
        }
        let language = json["result"]["language"].as_str().unwrap_or("").to_owned();
        Some(Heard { language, tokens })
    }
}

// ---- From words to lines ----

/// A word with its times in the original recording. Chinese and Japanese are not divided into
/// words, so there it is a letter or a few.
#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    start: f64,
    end: f64,
    ends_phrase: bool,
}

/// Letters that are written without spaces between words.
fn is_dense(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30FF}' | '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}')
}

fn is_mark(c: char) -> bool {
    c.is_ascii_punctuation() && !matches!(c, '$' | '#' | '@' | '&' | '+')
        || matches!(c, '\u{3001}'..='\u{3002}' | '\u{300C}'..='\u{300F}' | '\u{2026}' | '\u{2014}')
        || matches!(c, '\u{FF01}' | '\u{FF08}' | '\u{FF09}' | '\u{FF0C}' | '\u{FF1A}'..='\u{FF1F}')
        || matches!(c, '\u{2018}'..='\u{201D}')
}

fn join_words(tokens: &[Token], joined: &Joined, voice: &[(f64, f64)]) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut pending = Vec::new();
    for token in tokens {
        pending.extend_from_slice(&token.bytes);
        let Ok(text) = std::str::from_utf8(&pending) else {
            // The rest of a letter is in the next token. Give up on lasting nonsense.
            if pending.len() > 16 {
                pending.clear();
            }
            continue;
        };
        let text = text.to_owned();
        pending.clear();
        let trimmed = text.trim();
        let Some(first) = trimmed.chars().next() else { continue };
        let time = joined.to_source(token.time);
        let previous = words.last_mut();
        let continues = previous.as_ref().is_some_and(|word| {
            let after_dense = word.text.chars().last().is_some_and(is_dense);
            is_mark(first) || !(text.starts_with(' ') || is_dense(first) || after_dense)
        });
        if continues && let Some(word) = previous {
            word.text.push_str(trimmed);
            word.ends_phrase = token.ends_phrase;
            // Marks are not spoken.
            if !trimmed.chars().all(is_mark) {
                word.end = time.max(word.end);
            }
            continue;
        }
        let before = previous.map_or(0.0, |word| word.end);
        let end = time.max(before);
        // After a pause, a word begins where the voice sets in again.
        let start = if end - before < 0.45 {
            before
        } else {
            voice
                .iter()
                .map(|v| v.0)
                .rfind(|&start| start > before - 0.05 && start < end)
                .unwrap_or((end - 0.4).max(before))
        };
        let start = start.max(before);
        words.push(Word { text: trimmed.to_owned(), start, end, ends_phrase: token.ends_phrase });
    }
    words
}

/// Longest line. Chinese letters count double, as they are twice as wide.
const LINE_WIDTH: usize = 36;
const LONGEST: f64 = 6.0;
const PAUSE: f64 = 0.6;

fn width(text: &str) -> usize {
    text.chars().map(|c| if is_dense(c) { 2 } else { 1 }).sum()
}

fn ends_sentence(word: &Word) -> bool {
    let is_title = ["Mr.", "Mrs.", "Ms.", "Dr.", "St."].contains(&word.text.as_str());
    !is_title && word.text.ends_with(['.', '?', '!', '\u{3002}', '\u{FF1F}', '\u{FF01}', '\u{2026}'])
}

fn ends_clause(word: &Word) -> bool {
    word.ends_phrase
        || word.text.ends_with([',', ';', ':', '\u{FF0C}', '\u{3001}', '\u{FF1B}', '\u{FF1A}'])
}

/// Divides words that are said without a stop into lines of about the same length, at commas
/// where possible.
fn divide(words: &[Word]) -> Vec<&[Word]> {
    // For every number of words: the lowest cost to divide them, and where the last line starts.
    let mut best = vec![(0.0, 0)];
    for end in 1..=words.len() {
        let breaks_phrase = end < words.len() && !ends_clause(&words[end - 1]);
        let mut found = (f64::MAX, end - 1);
        for start in (0..end).rev() {
            let line = &words[start..end];
            let size = width(&join_text(line));
            let is_too_long = size > LINE_WIDTH || words[end - 1].end - line[0].start > LONGEST;
            if is_too_long && line.len() > 1 {
                break;
            }
            let empty = LINE_WIDTH.saturating_sub(size) as f64 / LINE_WIDTH as f64;
            let mut cost = best[start].0 + empty * empty;
            if breaks_phrase {
                cost += 0.3;
                // Worse: the first word or two of a phrase left behind a comma.
                let before = &line[..line.len() - 1];
                if before.iter().rev().take(2).any(ends_clause) {
                    cost += 0.6;
                }
            }
            if cost < found.0 {
                found = (cost, start);
            }
        }
        best.push(found);
    }
    let mut lines = Vec::new();
    let mut end = words.len();
    while end > 0 {
        let start = best[end].1;
        lines.push(&words[start..end]);
        end = start;
    }
    lines.reverse();
    lines
}

fn make_lines(words: &[Word], voice: &[(f64, f64)]) -> Vec<Line> {
    // A new sentence and speaking after a pause always begin a new line.
    let groups = words
        .chunk_by(|a, b| !ends_sentence(a) && b.start - a.end <= PAUSE)
        .flat_map(divide);
    let mut lines: Vec<Line> = groups
        .filter_map(|group| {
            let (first, last) = (group.first()?, group.last()?);
            // The last sound goes on for a moment after its time mark.
            let fades = voice.iter().map(|v| v.1).find(|&end| end >= last.end).unwrap_or(last.end);
            let end = fades.clamp(last.end + 0.1, last.end + 0.6);
            let text = polish(&join_text(group));
            text.contains(char::is_alphanumeric).then_some(Line { start: first.start, end, text })
        })
        .collect();
    for i in 0..lines.len() {
        let next = lines.get(i + 1).map_or(f64::MAX, |l| l.start);
        let line = &mut lines[i];
        line.end = line.end.max(line.start + 0.8);
        // Stay until the next line if that is close, so nothing flickers.
        if next - line.end < 0.3 {
            line.end = next;
        }
        line.end = line.end.min(next);
    }
    lines.retain(|line| line.end - line.start > 0.05);
    lines
}

fn join_text(words: &[Word]) -> String {
    let mut text = String::new();
    for word in words {
        let dense = |c: Option<char>| c.is_some_and(is_dense);
        let last = text.chars().rfind(|c| !is_mark(*c));
        // Only words written with letters like these need a space.
        if !text.is_empty() && !dense(last) && !dense(word.text.chars().next()) {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

/// Chinese and Japanese subtitles use wide marks, and none at the end of a line.
fn polish(text: &str) -> String {
    let text = text.trim();
    if !text.chars().any(is_dense) {
        return text.trim_end_matches(',').to_owned();
    }
    let text: String = text
        .chars()
        .map(|c| match c {
            ',' => '\u{FF0C}',
            '?' => '\u{FF1F}',
            '!' => '\u{FF01}',
            c => c,
        })
        .collect();
    text.trim_matches(['\u{FF0C}', '\u{3002}', '\u{3001}', '.', ' ']).to_owned()
}

fn convert_chinese(lines: &mut [Line], traditional: bool) {
    let config = if traditional { BuiltinConfig::S2tw } else { BuiltinConfig::T2s };
    let Ok(converter) = OpenCC::from_config(config) else { return };
    for line in lines {
        line.text = converter.convert(&line.text);
        if traditional {
            // The form people in Taiwan actually write.
            line.text = line.text.replace('\u{81FA}', "\u{53F0}");
        }
    }
}

/// Whether Chinese should be written in traditional characters on this computer.
pub fn prefers_traditional() -> bool {
    sys_locale::get_locales().any(|locale| {
        let locale = locale.to_lowercase();
        ["zh-tw", "zh-hk", "zh-mo", "zh-hant"].iter().any(|t| locale.starts_with(t))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, time: f64) -> Token {
        Token { bytes: text.as_bytes().to_vec(), time, ends_phrase: false }
    }

    fn whole(length: f64) -> Joined {
        Joined { parts: vec![Part { at: 0.0, source: 0.0, length }] }
    }

    /// Lines for tokens given as text and time in hundredths, as Whisper reports them.
    fn lines(tokens: &[(&str, u32)], voice: &[(f64, f64)]) -> Vec<Line> {
        let tokens: Vec<Token> =
            tokens.iter().map(|(text, time)| token(text, *time as f64 / 100.0)).collect();
        make_lines(&join_words(&tokens, &whole(60.0), voice), voice)
    }

    #[test]
    fn english_breaks_at_sentences_and_pauses() {
        // Real output for a computer voice.
        let tokens = [
            (" Welcome", 36), (" back", 68), (" to", 84), (" the", 96), (" channel", 134),
            (".", 188), (" Today", 256), (" we", 276), (" are", 294), (" going", 318),
            (" to", 338), (" cook", 358), (" a", 370), (" very", 390), (" simple", 424),
            (" dinner", 454), (",", 488), (" with", 520), (" only", 548), (" three", 572),
            (" ingredients", 640), (".", 674), (" First", 1422), (",", 1450), (" boil", 1496),
            (" the", 1512), (" water", 1542), (".", 1580),
        ];
        let voice = [(0.1, 1.53), (2.31, 4.77), (5.06, 6.65), (13.89, 14.43), (14.75, 15.65)];
        let lines = lines(&tokens, &voice);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Welcome back to the channel.",
                "Today we are going to cook",
                "a very simple dinner",
                "with only three ingredients.",
                "First, boil the water."
            ],
            "{lines:?}"
        );
        assert!((lines[1].start - 2.31).abs() < 0.01, "starts with the voice: {:?}", lines[1]);
        let last = lines.last().unwrap();
        assert!((last.start - 13.89).abs() < 0.01 && (last.end - 15.65).abs() < 0.01, "{last:?}");
    }

    #[test]
    fn chinese_has_no_spaces_and_no_mark_at_the_end() {
        // Real output for a computer voice.
        let tokens = [
            ("\u{5927}\u{5BB6}\u{597D}", 78), (",", 116), ("\u{4ECA}\u{5929}", 138),
            ("\u{8981}", 174), ("\u{6559}", 198), ("\u{5927}\u{5BB6}", 246),
            ("\u{600E}\u{4E48}", 286), ("\u{526A}", 306), ("\u{8F91}", 332),
            ("\u{5F71}\u{7247}", 374), ("\u{3002}", 444), ("\u{9996}\u{5148}", 802),
        ];
        let lines = lines(&tokens, &[(0.16, 4.0), (7.62, 13.25)]);
        assert_eq!(
            lines[0].text,
            "\u{5927}\u{5BB6}\u{597D}\u{FF0C}\u{4ECA}\u{5929}\u{8981}\u{6559}\u{5927}\u{5BB6}\
             \u{600E}\u{4E48}\u{526A}\u{8F91}\u{5F71}\u{7247}"
        );
        assert_eq!(lines.len(), 2);
        assert!((lines[1].start - 7.62).abs() < 0.01);
    }

    #[test]
    fn no_word_is_left_alone() {
        let text = "with only three ingredients, that you probably already have at home. \
                    Dr. Smith agrees.";
        let tokens: Vec<Token> = text
            .split_inclusive(' ')
            .map(str::trim)
            .filter(|word| !word.is_empty())
            .enumerate()
            .map(|(i, word)| token(&format!(" {word}"), 0.3 + i as f64 * 0.3))
            .collect();
        let voice = [(0.0, 5.0)];
        let lines = make_lines(&join_words(&tokens, &whole(60.0), &voice), &voice);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "with only three ingredients",
                "that you probably",
                "already have at home.",
                "Dr. Smith agrees."
            ]
        );
    }

    #[test]
    fn phrases_are_used_where_commas_are_missing() {
        // Real phrases for a computer voice that Whisper wrote without any marks.
        let phrases = [
            "\u{9996}\u{5148}\u{6253}\u{5F00}\u{8F6F}\u{4F53}",
            "\u{628A}\u{5F71}\u{7247}\u{62D6}\u{8FDB}\u{6765}",
            "\u{7136}\u{540E}\u{628A}\u{4E0D}\u{8981}\u{7684}\u{90E8}\u{5206}\u{526A}\u{6389}",
        ];
        let mut tokens = Vec::new();
        for phrase in phrases {
            for letter in phrase.chars() {
                tokens.push(token(&letter.to_string(), 0.2 + tokens.len() as f64 * 0.2));
            }
            tokens.last_mut().unwrap().ends_phrase = true;
        }
        let voice = [(0.0, 5.0)];
        let lines = make_lines(&join_words(&tokens, &whole(60.0), &voice), &voice);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, [&format!("{}{}", phrases[0], phrases[1]), phrases[2]]);
    }

    #[test]
    fn marks_alone_are_no_subtitle() {
        assert_eq!(lines(&[(" .", 50), (" ...", 90)], &[(0.0, 1.0)]), []);
    }

    #[test]
    fn nothing_is_longer_than_a_line() {
        let tokens: Vec<Token> = (1..200).map(|i| token(" word", i as f64 * 0.2)).collect();
        let voice = [(0.0, 40.0)];
        let lines = make_lines(&join_words(&tokens, &whole(60.0), &voice), &voice);
        assert!(lines.len() > 20);
        assert!(lines.iter().all(|l| width(&l.text) <= LINE_WIDTH));
        assert_eq!(lines.iter().map(|l| l.text.split(' ').count()).sum::<usize>(), 199);
        assert!(lines.windows(2).all(|pair| pair[0].end <= pair[1].start + 1e-9));
    }

    #[test]
    fn times_are_mapped_back_past_removed_silence() {
        let joined = Joined::new(&[(1.0, 2.0), (2.5, 3.0), (30.0, 31.0)], 40.0);
        // The short pause stays, the long one goes.
        assert_eq!(joined.parts.len(), 2);
        assert!((joined.to_source(0.0) - 0.8).abs() < 1e-9);
        let second = joined.parts[1].at;
        assert!((joined.to_source(second + 0.2) - 30.0).abs() < 1e-9);
        // A time inside the added silence belongs to the end of the part before it.
        assert!((joined.to_source(second - 0.1) - 3.2).abs() < 1e-9);
        let samples = vec![1i16; 40 * RATE as usize];
        let seconds = joined.collect(&samples).len() as f64 / RATE as f64;
        assert!((seconds - (2.4 + 0.4 + 1.4 + 0.5)).abs() < 0.01, "{seconds}");
    }

    #[test]
    fn letters_split_between_tokens_are_put_together() {
        let mut json = br#"{"result":{"language":"zh"},"transcription":[
            {"text":"[Music]","tokens":[{"text":"[Music]","t_dtw":5}]},
            {"text":"x","tokens":[{"text":"[_BEG_]","t_dtw":-1},{"text":""#
            .to_vec();
        // The first two bytes of one letter, then the last one.
        json.extend(b"\xE5\xA4\",\"t_dtw\":50},{\"text\":\"\xA7\",\"t_dtw\":60}]}]}");
        let heard = Heard::parse(&json).unwrap();
        assert_eq!((heard.language.as_str(), heard.tokens.len()), ("zh", 2));
        let words = join_words(&heard.tokens, &whole(10.0), &[]);
        assert_eq!(words[0].text, "\u{5927}");
    }

    #[test]
    fn chinese_can_be_converted_both_ways() {
        let line = |text: &str| Line { start: 0.0, end: 1.0, text: text.to_owned() };
        // "Software", "how", "Taiwan"
        let mut lines = [line("\u{8F6F}\u{4F53}\u{600E}\u{4E48}\u{53F0}\u{6E7E}")];
        convert_chinese(&mut lines, true);
        assert_eq!(lines[0].text, "\u{8EDF}\u{9AD4}\u{600E}\u{9EBC}\u{53F0}\u{7063}");
        convert_chinese(&mut lines, false);
        assert_eq!(lines[0].text, "\u{8F6F}\u{4F53}\u{600E}\u{4E48}\u{53F0}\u{6E7E}");
    }

    #[test]
    fn damaged_downloads_are_thrown_away() {
        let dir = std::env::temp_dir().join(format!("cutdesk-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let part = dir.join("voice.bin.part");
        std::fs::write(&part, vec![7; VOICE_MODEL.size as usize]).unwrap();
        let speech = Speech::new(dir.clone());
        let outcome = speech.download(&VOICE_MODEL, &|| false, &|_| {});
        assert!(matches!(outcome, Err(Failure::Download(_))), "{outcome:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn the_voice_finder_is_understood() {
        let line = "Speech segment 1: start = 762.00, end = 1325.00";
        assert_eq!(parse_voice(line), Some((7.62, 13.25)));
        assert_eq!(parse_voice("Detected 2 speech segments:"), None);
    }
}
