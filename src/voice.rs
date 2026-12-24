//! Reads text aloud.
//!
//! There are two kinds of voices: those that come with Windows, and more natural ones that are
//! downloaded once. Both work without internet, and the text never leaves the computer.

use crate::ffmpeg::write_wav;
use crate::job::{Failure, Job, Kit, Shared, other};
use crate::kokoro::{self, Kokoro};
use crate::model::{Fps, Kind, MIN_CLIP, Media};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// Whose voice it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speaker {
    /// The id that Windows knows it by.
    Windows(String),
    /// Number of a natural voice.
    Natural(u32),
}

/// Kept with a sound that was made from text, so its words can be changed later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Voice {
    pub text: String,
    pub speaker: Speaker,
    pub speed: f32,
    /// The text clip that is read aloud, if there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reads: Option<u64>,
}

/// A voice to choose from.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub speaker: Speaker,
    /// Only Windows voices have names.
    pub name: String,
    /// Such as "zh-TW".
    pub language: String,
    pub is_woman: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pitch {
    High,
    Medium,
    Low,
}

/// A few of the hundred natural voices that are easy to tell apart.
pub const NATURAL: [(u32, &str, bool, Pitch); 8] = [
    (14, "zh-CN", true, Pitch::Medium),
    (54, "zh-CN", true, Pitch::High),
    (56, "zh-CN", true, Pitch::Low),
    (62, "zh-CN", false, Pitch::Medium),
    (86, "zh-CN", false, Pitch::High),
    (68, "zh-CN", false, Pitch::Low),
    (0, "en-US", true, Pitch::Medium),
    (2, "en-GB", true, Pitch::Low),
];

pub fn natural_voices() -> Vec<Offer> {
    NATURAL
        .iter()
        .map(|&(number, language, is_woman, _)| Offer {
            speaker: Speaker::Natural(number),
            name: String::new(),
            language: language.to_owned(),
            is_woman,
        })
        .collect()
}

pub const SPEED: std::ops::RangeInclusive<f32> = 0.5..=2.0;

/// What to say, and how.
pub struct Script {
    pub texts: Vec<String>,
    pub speaker: Speaker,
    pub speed: f32,
    /// Where the sound files go.
    pub folder: PathBuf,
}

/// The natural voices on this computer. They stay in memory until this and its clones are gone,
/// as loading them takes longer than speaking a sentence.
#[derive(Clone)]
pub struct Voices {
    kit: Kit,
    model: Arc<Mutex<Option<Kokoro>>>,
}

impl Voices {
    pub fn new(dir: PathBuf) -> Voices {
        Voices { kit: kokoro::kit(dir), model: Arc::default() }
    }

    pub fn default_dir() -> Option<PathBuf> {
        Kit::default_dir("voice")
    }

    pub fn is_installed(&self) -> bool {
        self.kit.is_installed()
    }

    pub fn megabytes(&self) -> u64 {
        self.kit.megabytes()
    }

    pub fn download(&self) -> Job<()> {
        Job::start(Some(self.kit.clone()), |_| Ok(()))
    }

    /// Reads every text into a file of its own, in the background. Texts without any words
    /// give nothing.
    pub fn start(&self, script: Script) -> Job<Vec<Option<Media>>> {
        let kit = matches!(script.speaker, Speaker::Natural(_)).then(|| self.kit.clone());
        let voices = self.clone();
        Job::start(kit, move |shared| voices.read_aloud(&script, shared)).without_files()
    }

    fn read_aloud(&self, script: &Script, shared: &Shared) -> Result<Vec<Option<Media>>, Failure> {
        let mut model = self.model.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(script.speaker, Speaker::Natural(_)) && model.is_none() {
            *model = Some(Kokoro::load(&self.kit.dir)?);
        }
        let sounds = speak(script, model.as_ref(), shared)?;
        save(sounds, &script.folder)
    }
}

/// Samples from -1 to 1, and how many there are per second.
type Sound = (Vec<f32>, u32);

fn speak(
    script: &Script,
    model: Option<&Kokoro>,
    shared: &Shared,
) -> Result<Vec<Option<Sound>>, Failure> {
    let count = script.texts.len();
    let mut sounds: Vec<Option<Sound>> = Vec::with_capacity(count);
    for (i, text) in script.texts.iter().enumerate() {
        let mut on_progress = |share: f32| {
            shared.report((i as f64 + share as f64) / count as f64);
            !shared.is_cancelled()
        };
        if !on_progress(0.0) {
            return Err(Failure::Cancelled);
        }
        let sound = match (&script.speaker, model) {
            (Speaker::Natural(voice), Some(model)) => {
                model.say(text, *voice, script.speed, &mut on_progress)?
            }
            (Speaker::Windows(id), _) if text.contains(char::is_alphanumeric) => {
                Some(system::say(id, text, script.speed)?)
            }
            _ => None,
        };
        if !on_progress(1.0) {
            return Err(Failure::Cancelled);
        }
        sounds.push(sound.map(trim_silence).filter(|(samples, rate)| {
            samples.len() as f64 / *rate as f64 >= MIN_CLIP
        }));
    }
    if sounds.iter().all(Option::is_none) { Err(Failure::NoSpeech) } else { Ok(sounds) }
}

/// Writes every sound into a file of its own.
fn save(sounds: Vec<Option<Sound>>, folder: &Path) -> Result<Vec<Option<Media>>, Failure> {
    // As loud as speech in videos usually is. The same for all, so none stands out.
    let peak = sounds.iter().flatten().flat_map(|(s, _)| s).fold(0.0f32, |a, b| a.max(b.abs()));
    let gain = (0.85 / peak.max(1e-4)).min(4.0);
    std::fs::create_dir_all(folder).map_err(other)?;
    let now = std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_millis());
    let mut files = Vec::with_capacity(sounds.len());
    for (i, sound) in sounds.into_iter().enumerate() {
        let Some((samples, rate)) = sound else {
            files.push(None);
            continue;
        };
        let path = folder.join(format!("{now}-{i}.wav"));
        let samples: Vec<i16> =
            samples.iter().map(|s| (s * gain * 32767.0).clamp(-32767.0, 32767.0) as i16).collect();
        write_wav(&path, &samples, rate).map_err(other)?;
        files.push(Some(Media {
            path,
            kind: Kind::Sound,
            duration: samples.len() as f64 / rate as f64,
            width: 0,
            height: 0,
            fps: Fps::PREVIEW,
            has_audio: true,
            hdr: false,
            untagged_color: false,
        }));
    }
    Ok(files)
}

/// Voices begin and end with silence, some with half a second. Keeps only a little of it.
fn trim_silence((mut samples, rate): Sound) -> Sound {
    let peak = samples.iter().fold(0.0f32, |a, b| a.max(b.abs()));
    let is_loud = |s: &f32| s.abs() > peak * 0.02;
    let margin = rate as usize / 20;
    let first = samples.iter().position(is_loud).unwrap_or(0);
    let last = samples.iter().rposition(is_loud).unwrap_or(0);
    samples.truncate((last + margin * 2).min(samples.len()));
    samples.drain(..first.saturating_sub(margin).min(samples.len()));
    (samples, rate)
}

/// Plays a sound file, or stops the one that is playing. Returns whether that worked.
pub fn play(path: Option<&Path>) -> bool {
    system::play(path)
}

/// The voices that come with Windows.
pub fn windows_voices() -> Vec<Offer> {
    system::voices().unwrap_or_default()
}

#[cfg(windows)]
mod system {
    use super::{Offer, Sound, Speaker};
    use crate::job::{Failure, other};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::Media::SpeechSynthesis::{
        SpeechAppendedSilence, SpeechSynthesizer, VoiceGender,
    };
    use windows::Storage::Streams::DataReader;
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    use windows::core::{HSTRING, PCWSTR, Result};

    pub fn voices() -> Result<Vec<Offer>> {
        SpeechSynthesizer::AllVoices()?
            .into_iter()
            .map(|voice| {
                let name = voice.DisplayName()?.to_string();
                Ok(Offer {
                    speaker: Speaker::Windows(voice.Id()?.to_string()),
                    name: name.trim_start_matches("Microsoft ").to_owned(),
                    language: voice.Language()?.to_string(),
                    is_woman: voice.Gender()? == VoiceGender::Female,
                })
            })
            .collect()
    }

    pub fn say(id: &str, text: &str, speed: f32) -> std::result::Result<Sound, Failure> {
        let bytes = synthesize(id, text, speed).map_err(other)?;
        read_wav(&bytes).ok_or_else(|| other("Windows returned no sound"))
    }

    fn synthesize(id: &str, text: &str, speed: f32) -> Result<Vec<u8>> {
        let synthesizer = SpeechSynthesizer::new()?;
        // A voice that has been removed from Windows falls back to the usual one.
        let is_it = |voice: &windows::Media::SpeechSynthesis::VoiceInformation| {
            voice.Id().is_ok_and(|own| own == id)
        };
        if let Some(voice) = SpeechSynthesizer::AllVoices()?.into_iter().find(is_it) {
            synthesizer.SetVoice(&voice)?;
        }
        let options = synthesizer.Options()?;
        options.SetSpeakingRate(speed as f64)?;
        options.SetAppendedSilence(SpeechAppendedSilence::Min)?;
        let stream = synthesizer.SynthesizeTextToStreamAsync(&HSTRING::from(text))?.join()?;
        let size = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.join()?;
        let mut bytes = vec![0; size as usize];
        reader.ReadBytes(&mut bytes)?;
        Ok(bytes)
    }

    /// Windows gives 16 bit sound with one channel.
    fn read_wav(bytes: &[u8]) -> Option<Sound> {
        let number = |at: usize| Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?));
        let mut at = 12;
        let mut rate = None;
        loop {
            let (name, size) = (bytes.get(at..at + 4)?, number(at + 4)? as usize);
            let body = at + 8;
            match name {
                b"fmt " => rate = number(body + 4),
                b"data" => {
                    let end = (body + size).min(bytes.len());
                    let samples = bytes[body..end].as_chunks::<2>().0.iter();
                    let samples = samples.map(|b| i16::from_le_bytes(*b) as f32 / 32768.0);
                    return Some((samples.collect(), rate?));
                }
                _ => {}
            }
            at = body + size + size % 2;
        }
    }

    pub fn play(path: Option<&Path>) -> bool {
        let name: Option<Vec<u16>> =
            path.map(|path| path.as_os_str().encode_wide().chain([0]).collect());
        let pointer = name.as_ref().map_or(PCWSTR::null(), |name| PCWSTR(name.as_ptr()));
        // SAFETY: the name ends with zero and is read before the call returns.
        unsafe { PlaySoundW(pointer, None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) }.as_bool()
    }
}

#[cfg(not(windows))]
mod system {
    use super::{Offer, Sound};
    use crate::job::{Failure, other};
    use std::path::Path;

    pub fn voices() -> Result<Vec<Offer>, ()> {
        Ok(Vec::new())
    }

    pub fn say(_: &str, _: &str, _: f32) -> Result<Sound, Failure> {
        Err(other("this needs Windows"))
    }

    pub fn play(_: Option<&Path>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_around_the_words_goes() {
        let mut samples = vec![0.001; 1000];
        samples.extend([0.5; 500]);
        samples.extend([0.0; 9000]);
        let (kept, _) = trim_silence((samples, 1000));
        assert_eq!(kept.len(), 50 + 500 + 99);
        assert_eq!(trim_silence((Vec::new(), 1000)).0.len(), 0);
    }
}
