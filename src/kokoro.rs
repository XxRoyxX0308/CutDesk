//! The natural voices: the free speech model Kokoro, run by the library sherpa-onnx.
//!
//! The library is loaded while the app runs, so none of this is needed to build or start it.

use crate::job::{Contents, Failure, Item, Kit, other};
use ferrous_opencc::{OpenCC, config::BuiltinConfig};
use libloading::Library;
use std::collections::HashSet;
use std::ffi::{CString, c_char, c_void};
use std::path::{Path, PathBuf};

const LIBRARY: &str = "sherpa-onnx-c-api.dll";
const RUNTIME: &str = "onnxruntime.dll";

macro_rules! model_file {
    ($file:literal, $size:literal, $sha256:literal) => {
        Item {
            url: concat!(
                "https://huggingface.co/csukuangfj/kokoro-multi-lang-v1_1/resolve/",
                "423bfb9ccd6a66115a76602a9630ffea265ae176/",
                $file
            ),
            file: $file,
            size: $size,
            sha256: $sha256,
            contents: None,
        }
    };
}

const ITEMS: &[Item] = &[
    Item {
        url: "https://files.pythonhosted.org/packages/17/1c/\
              c257f40d17c228c627961f7d65fbb2aa4397c7393cb6779b99eeb32f9947/\
              sherpa_onnx_core-2.0.4-py3-none-win_amd64.whl",
        file: "sherpa.zip",
        size: 18_346_926,
        sha256: "c4ae7a06bedc35b52f1278c2dbddd5d33758ae0573a11357bcf87577c8502574",
        contents: Some(Contents {
            is_wanted: |file| file == LIBRARY || file == RUNTIME,
            last: LIBRARY,
        }),
    },
    model_file!(
        "model.onnx",
        325_561_476,
        "99db0bc8fd0c5033d249fe922db16768b71b4a6b26cfd93d206fbf66c76efb5f"
    ),
    model_file!(
        "voices.bin",
        53_790_720,
        "e64a5a581d8c2a350d848f51c3121657cd83aa07ed6109172177345874a7244c"
    ),
    model_file!(
        "tokens.txt",
        1_111,
        "931ab2df2400cd65d580a22402024c2347ced8ae9ea300e545144b1aacc48e14"
    ),
    model_file!(
        "lexicon-us-en.txt",
        5_956_885,
        "7daaab53a181be9885b853a8582bf1838186317e5dadacbcef9c426d6fa0da14"
    ),
    model_file!(
        "lexicon-zh.txt",
        2_120_131,
        "fea060803db3e59193987f1a3436f56917bda09f3b3595b6588e46ae60cebf93"
    ),
    model_file!(
        "phone-zh.fst",
        88_630,
        "1ac2b6fa56b1442320c4de7db08353bab8963a2b57f365eebcdd3a2d3562f8d7"
    ),
    model_file!(
        "date-zh.fst",
        59_154,
        "eb8aa079ae3cb81d8f4404992f39d61a0cb990947512b5b8d1e54d1f6980e718"
    ),
    model_file!(
        "number-zh.fst",
        64_482,
        "743f402181fcfebf76cc2f0546b71fa26476e626fbe4e460fb7b4c3a7a8bd5bd"
    ),
];

pub fn kit(dir: PathBuf) -> Kit {
    Kit { dir, items: ITEMS }
}

// ---- The library's own structures, from c-api.h of version 2.0.4 ----

#[repr(C)]
struct Vits {
    model: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct Matcha {
    files: [*const c_char; 5],
    noise_scale: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}

#[repr(C)]
struct KokoroFiles {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    dict_dir: *const c_char,
    lexicon: *const c_char,
    lang: *const c_char,
}

#[repr(C)]
struct Kitten {
    files: [*const c_char; 4],
    length_scale: f32,
    lexicon: *const c_char,
}

#[repr(C)]
struct Zipvoice {
    files: [*const c_char; 6],
    scales: [f32; 4],
}

#[repr(C)]
struct Pocket {
    files: [*const c_char; 7],
    voice_embedding_cache_capacity: i32,
}

#[repr(C)]
struct Config {
    vits: Vits,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: Matcha,
    kokoro: KokoroFiles,
    kitten: Kitten,
    zipvoice: Zipvoice,
    pocket: Pocket,
    supertonic: [*const c_char; 7],
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

#[repr(C)]
struct Audio {
    samples: *const f32,
    count: i32,
    rate: i32,
}

type OnProgress = extern "C" fn(*const f32, i32, f32, *mut c_void) -> i32;
type Create = unsafe extern "C" fn(*const Config) -> *const c_void;
type Destroy = unsafe extern "C" fn(*const c_void);
type Generate = unsafe extern "C" fn(
    *const c_void,
    *const c_char,
    i32,
    f32,
    OnProgress,
    *mut c_void,
) -> *const Audio;
type DestroyAudio = unsafe extern "C" fn(*const Audio);

/// The loaded model.
pub struct Kokoro {
    library: Library,
    model: *const c_void,
    /// English words it can pronounce.
    words: HashSet<String>,
    to_simplified: Option<OpenCC>,
}

impl Kokoro {
    pub fn load(dir: &Path) -> Result<Kokoro, Failure> {
        let text = |text: String| CString::new(text).map_err(other);
        let file = |name: &str| text(dir.join(name).to_string_lossy().into_owned());
        let (model, voices, tokens) =
            (file("model.onnx")?, file("voices.bin")?, file("tokens.txt")?);
        let words = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let lexicon = text(words("lexicon-us-en.txt") + "," + &words("lexicon-zh.txt"))?;
        // These cannot be opened in a folder with a name in Chinese, so go there instead.
        let rules = text("phone-zh.fst,date-zh.fst,number-zh.fst".to_owned())?;
        let provider = text("cpu".to_owned())?;

        let list = std::fs::read_to_string(dir.join("lexicon-us-en.txt")).map_err(other)?;
        let words = list.lines().filter_map(|line| line.split_whitespace().next());
        let words = words.map(str::to_lowercase).collect();

        // SAFETY: the file is the exact version these structures are written for, as its
        // checksum was compared. Zero means "use the default" for everything in `Config`. All
        // strings live until the model has been created.
        unsafe {
            let library = open(&dir.join(LIBRARY))?;
            let mut config: Config = std::mem::zeroed();
            // More threads are slower, above all while the computer is busy with other things.
            config.num_threads = 4;
            config.provider = provider.as_ptr();
            config.kokoro.model = model.as_ptr();
            config.kokoro.voices = voices.as_ptr();
            config.kokoro.tokens = tokens.as_ptr();
            config.kokoro.lexicon = lexicon.as_ptr();
            config.rule_fsts = rules.as_ptr();
            config.max_num_sentences = 1;
            let create = library.get::<Create>(b"SherpaOnnxCreateOfflineTts").map_err(other)?;
            let before = std::env::current_dir();
            std::env::set_current_dir(dir).map_err(other)?;
            let model = create(&config);
            if let Ok(before) = before {
                let _ = std::env::set_current_dir(before);
            }
            if model.is_null() {
                return Err(other("the voice model could not be loaded"));
            }
            let to_simplified = OpenCC::from_config(BuiltinConfig::T2s).ok();
            Ok(Kokoro { library, model, words, to_simplified })
        }
    }

    /// Reads a text and returns the sound with its rate, or nothing if there is nothing to say.
    /// `on_progress` gets the finished share and returns whether to go on.
    pub fn say(
        &self,
        text: &str,
        voice: u32,
        speed: f32,
        mut on_progress: impl FnMut(f32) -> bool,
    ) -> Result<Option<(Vec<f32>, u32)>, Failure> {
        extern "C" fn relay(_: *const f32, _: i32, share: f32, context: *mut c_void) -> i32 {
            // SAFETY: `context` is the pointer to `callback` below, used only during the call.
            let callback = unsafe { &mut *context.cast::<&mut dyn FnMut(f32) -> bool>() };
            callback(share) as i32
        }
        let text = match &self.to_simplified {
            // The model only knows simplified characters. The words stay the same.
            Some(converter) => converter.convert(text),
            None => text.to_owned(),
        };
        let text = spell_out(&text, &self.words);
        if !text.contains(char::is_alphanumeric) {
            return Ok(None);
        }
        let text = CString::new(text.replace('\0', "")).map_err(other)?;
        let mut callback: &mut dyn FnMut(f32) -> bool = &mut on_progress;
        // SAFETY: the types match c-api.h, and the samples are copied before they are freed.
        unsafe {
            let generate = self
                .library
                .get::<Generate>(b"SherpaOnnxOfflineTtsGenerateWithProgressCallbackWithArg")
                .map_err(other)?;
            let free = self
                .library
                .get::<DestroyAudio>(b"SherpaOnnxDestroyOfflineTtsGeneratedAudio")
                .map_err(other)?;
            let context = (&raw mut callback).cast();
            let audio = generate(self.model, text.as_ptr(), voice as i32, speed, relay, context);
            if audio.is_null() {
                return Ok(None);
            }
            let Audio { samples, count, rate } = *audio;
            let sound = (!samples.is_null() && count > 0)
                .then(|| (std::slice::from_raw_parts(samples, count as usize).to_vec(), rate as u32));
            free(audio);
            Ok(sound)
        }
    }
}

// SAFETY: the model may be used from any thread, as long as it is one at a time. `say` is only
// reached through a lock.
unsafe impl Send for Kokoro {}

impl Drop for Kokoro {
    fn drop(&mut self) {
        // SAFETY: created by the same library and not used after this.
        unsafe {
            if let Ok(destroy) = self.library.get::<Destroy>(b"SherpaOnnxDestroyOfflineTts") {
                destroy(self.model);
            }
        }
    }
}

/// Opens the library together with the runtime beside it. Windows has an older runtime with
/// the same name, which would otherwise be found first.
#[cfg(windows)]
unsafe fn open(path: &Path) -> Result<Library, Failure> {
    use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library};
    let library = unsafe { Library::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) };
    library.map(Into::into).map_err(other)
}

#[cfg(not(windows))]
unsafe fn open(path: &Path) -> Result<Library, Failure> {
    unsafe { Library::new(path) }.map_err(other)
}

// ---- Preparing the text ----

/// The model silently leaves out what it does not know. This writes unknown English words as
/// known ones or as single letters, and numbers in English texts as words. In Chinese texts the
/// model reads numbers by itself.
fn spell_out(text: &str, words: &HashSet<String>) -> String {
    let is_chinese = text.contains(|c: char| ('\u{3400}'..='\u{9FFF}').contains(&c));
    let kind = |c: char| match c {
        _ if c.is_ascii_alphabetic() => 1,
        _ if c.is_ascii_digit() => 2,
        _ => 0,
    };
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let start = i;
        let own = kind(chars[i]);
        i += 1;
        while i < chars.len() && {
            let next = chars.get(i + 1).copied().unwrap_or(' ');
            let joins = match (own, chars[i]) {
                (1, '\'' | '\u{2019}') => next.is_ascii_alphabetic(),
                (2, '.' | ',') => next.is_ascii_digit(),
                _ => false,
            };
            own != 0 && (kind(chars[i]) == own || joins)
        } {
            i += 1;
        }
        let part: String = chars[start..i].iter().collect();
        let part = match own {
            1 => say_word(&part.replace('\u{2019}', "'"), words),
            2 if !is_chinese => say_number(&part.replace(',', "")),
            2 => part,
            _ => match chars[start] {
                '\n' => if is_chinese { "\u{3002}" } else { ". " }.to_owned(),
                '%' if !is_chinese => " percent".to_owned(),
                '&' if !is_chinese => " and ".to_owned(),
                c => c.to_string(),
            },
        };
        // Letters and digits that touch, as in "mp4", are separate words now.
        let touches = own != 0 && start > 0 && kind(chars[start - 1]) != 0;
        if touches {
            out.push(' ');
        }
        out += &part;
    }
    out
}

fn say_word(word: &str, words: &HashSet<String>) -> String {
    let knows = |word: &str| words.contains(&word.to_lowercase());
    if knows(word) {
        return word.to_owned();
    }
    // "QuickCut" is "Quick Cut".
    let mut parts: Vec<String> = Vec::new();
    let mut was_lower = false;
    for c in word.chars() {
        match parts.last_mut() {
            Some(part) if !(was_lower && c.is_ascii_uppercase()) => part.push(c),
            _ => parts.push(c.to_string()),
        }
        was_lower = c.is_ascii_lowercase();
    }
    if parts.len() > 1 {
        let parts: Vec<String> = parts.iter().map(|part| say_word(part, words)).collect();
        return parts.join(" ");
    }
    // "livestream" is "live stream". The most even split sounds best.
    let has_vowel = word.contains(|c: char| "aeiouyAEIOUY".contains(c));
    let is_name = word.chars().skip(1).any(|c| c.is_ascii_lowercase());
    if has_vowel && is_name && word.is_ascii() {
        let mut splits: Vec<usize> = (2..word.len().saturating_sub(1)).collect();
        splits.sort_by_key(|&at| at.abs_diff(word.len() / 2));
        if let Some(at) = splits.into_iter().find(|&at| knows(&word[..at]) && knows(&word[at..])) {
            return format!("{} {}", &word[..at], &word[at..]);
        }
    }
    let letters: Vec<String> =
        word.chars().filter(char::is_ascii_alphabetic).map(|c| c.to_uppercase().to_string()).collect();
    letters.join(" ")
}

fn say_number(number: &str) -> String {
    const DIGITS: [&str; 10] =
        ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine"];
    let digits = |text: &str| -> String {
        let names: Vec<&str> =
            text.chars().filter_map(|c| c.to_digit(10)).map(|d| DIGITS[d as usize]).collect();
        names.join(" ")
    };
    let (whole, rest) = number.split_once('.').unwrap_or((number, ""));
    // Longer ones are phone or serial numbers, as are those that start with zero.
    let mut out = match whole.parse::<u64>() {
        Ok(value) if whole.len() <= 12 && (whole == "0" || !whole.starts_with('0')) => count(value),
        _ => digits(whole),
    };
    if !rest.is_empty() {
        out += &format!(" point {}", digits(rest));
    }
    out
}

fn count(value: u64) -> String {
    const SMALL: [&str; 20] = [
        "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
        "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] =
        ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    let split = |unit: u64, name: &str| {
        let head = format!("{} {name}", count(value / unit));
        if value.is_multiple_of(unit) { head } else { format!("{head} {}", count(value % unit)) }
    };
    match value {
        0..20 => SMALL[value as usize].to_owned(),
        20..100 if value.is_multiple_of(10) => TENS[value as usize / 10].to_owned(),
        20..100 => format!("{} {}", TENS[value as usize / 10], SMALL[value as usize % 10]),
        100..1000 => split(100, "hundred"),
        1000..1_000_000 => split(1000, "thousand"),
        1_000_000..1_000_000_000 => split(1_000_000, "million"),
        _ => split(1_000_000_000, "billion"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spell(text: &str) -> String {
        let known = [
            "quick", "cut", "live", "stream", "open", "press", "video", "it's", "a", "i", "phone",
            "the", "is", "youtube", "welcome", "to",
        ];
        spell_out(text, &known.map(str::to_owned).into())
    }

    #[test]
    fn unknown_words_are_not_left_out() {
        assert_eq!(spell("Welcome to QuickCut"), "Welcome to Quick Cut");
        assert_eq!(spell("the livestream"), "the live stream");
        assert_eq!(spell("press Ctrl"), "press C T R L");
        assert_eq!(spell("open USB"), "open U S B");
        assert_eq!(spell("It\u{2019}s YouTube"), "It's YouTube");
        assert_eq!(spell("iPhone"), "i Phone");
        assert_eq!(spell("\u{6253}\u{5F00}QuickCut\u{3002}"), "\u{6253}\u{5F00}Quick Cut\u{3002}");
    }

    #[test]
    fn numbers_become_words_in_english_only() {
        assert_eq!(spell("the 3"), "the three");
        assert_eq!(spell("2,026"), "two thousand twenty six");
        assert_eq!(spell("1000000"), "one million");
        assert_eq!(spell("50%"), "fifty percent");
        assert_eq!(spell("is 3.14."), "is three point one four.");
        assert_eq!(spell("007"), "zero zero seven");
        assert_eq!(spell("open mp4"), "open M P four");
        assert_eq!(spell("\u{4E00}\u{5171}350\u{5143}"), "\u{4E00}\u{5171}350\u{5143}");
        assert_eq!(spell("\u{6253}\u{5F00}mp4"), "\u{6253}\u{5F00}M P 4");
    }

    #[test]
    fn a_new_line_is_a_pause() {
        assert_eq!(spell("open\nthe"), "open. the");
        assert_eq!(spell("\u{597D}\n\u{597D}"), "\u{597D}\u{3002}\u{597D}");
    }
}
