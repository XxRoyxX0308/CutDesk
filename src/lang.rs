//! All text shown in the app. This is the only file with languages other than English.
//!
//! To add a language: add it to [`Lang`] and write one more [`Text`]. The compiler
//! points out anything that is missing. Words in {braces} are filled in at run time.

use crate::model::{Aspect, Backdrop};
use crate::speech::Spoken;
use crate::voice::{NATURAL, Offer, Pitch, Speaker};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lang {
    #[default]
    English,
    TraditionalChinese,
}

impl Lang {
    pub const ALL: [Lang; 2] = [Lang::English, Lang::TraditionalChinese];

    /// Each language is listed under its own name.
    pub fn name(self) -> &'static str {
        match self {
            Lang::English => "English",
            Lang::TraditionalChinese => "繁體中文",
        }
    }

    /// How tags such as "zh-TW" begin.
    pub fn code(self) -> &'static str {
        match self {
            Lang::English => "en",
            Lang::TraditionalChinese => "zh",
        }
    }

    pub fn text(self) -> &'static Text {
        match self {
            Lang::English => &ENGLISH,
            Lang::TraditionalChinese => &TRADITIONAL_CHINESE,
        }
    }
}

/// Spoken languages are listed under their own names too.
fn spoken_name(spoken: Spoken) -> Option<&'static str> {
    Some(match spoken {
        Spoken::Auto => return None,
        Spoken::ChineseTraditional => "中文（繁體）",
        Spoken::ChineseSimplified => "中文（简体）",
        Spoken::English => "English",
        Spoken::Japanese => "日本語",
        Spoken::Korean => "한국어",
        Spoken::Spanish => "Español",
        Spoken::French => "Français",
        Spoken::German => "Deutsch",
    })
}

pub struct Text {
    pub language: &'static str,

    // First screen
    pub welcome: &'static str,
    pub welcome_hint: &'static str,
    pub choose_videos: &'static str,
    pub drop_to_add: &'static str,

    // Top bar
    pub add: &'static str,
    pub add_clip: &'static str,
    pub add_on_top: &'static str,
    pub add_on_top_hint: &'static str,
    pub add_text: &'static str,
    pub add_sound: &'static str,
    pub undo: &'static str,
    pub redo: &'static str,
    pub start_over: &'static str,
    pub start_over_hint: &'static str,
    pub export: &'static str,

    // Controls
    pub cut: &'static str,
    pub cut_hint: &'static str,
    pub cut_not_here: &'static str,
    pub copy: &'static str,
    pub copy_hint: &'static str,
    pub delete: &'static str,
    pub delete_hint: &'static str,
    pub select_first: &'static str,
    pub play: &'static str,
    pub pause: &'static str,
    pub to_start: &'static str,
    pub zoom_in: &'static str,
    pub zoom_out: &'static str,
    pub show_all: &'static str,

    // Timeline
    pub lane_on_top: &'static str,
    pub lane_sound: &'static str,
    pub file_missing: &'static str,

    // Panel: whole movie
    pub movie_settings: &'static str,
    pub movie_hint: &'static str,
    pub shape: &'static str,
    pub shape_first_clip: &'static str,
    pub shape_wide: &'static str,
    pub shape_tall: &'static str,
    pub shape_square: &'static str,
    pub backdrop: &'static str,
    pub backdrop_black: &'static str,
    pub backdrop_white: &'static str,
    pub backdrop_blur: &'static str,

    // Panel: text
    pub tab_text: &'static str,
    pub new_text: &'static str,
    pub type_here: &'static str,
    pub other_color: &'static str,
    pub backing: &'static str,
    pub backing_none: &'static str,
    pub backing_outline: &'static str,
    pub backing_box: &'static str,
    pub bold: &'static str,

    // Panel: place
    pub tab_place: &'static str,
    pub fill_names: [&'static str; 9],
    pub corner_names: [&'static str; 4],
    pub at_top: &'static str,
    pub at_middle: &'static str,
    pub at_bottom: &'static str,
    pub size: &'static str,
    pub angle: &'static str,
    pub turn_left: &'static str,
    pub turn_right: &'static str,
    pub mirror: &'static str,
    pub upside_down: &'static str,
    pub left_right: &'static str,
    pub up_down: &'static str,
    pub opacity: &'static str,
    pub crop: &'static str,
    pub crop_left: &'static str,
    pub crop_top: &'static str,
    pub crop_right: &'static str,
    pub crop_bottom: &'static str,
    pub reset: &'static str,
    pub share_frame: &'static str,
    pub side_by_side: &'static str,
    pub stacked: &'static str,
    pub to_main_line: &'static str,
    pub put_on_top: &'static str,
    pub put_on_top_hint: &'static str,

    // Panel: color
    pub tab_color: &'static str,
    pub color_normal: &'static str,
    pub color_vivid: &'static str,
    pub color_soft: &'static str,
    pub color_gray: &'static str,
    pub brightness: &'static str,
    pub contrast: &'static str,
    pub saturation: &'static str,

    // Panel: time and sound
    pub tab_time: &'static str,
    pub tab_time_sound: &'static str,
    pub length: &'static str,
    pub speed: &'static str,
    pub volume: &'static str,
    pub mute: &'static str,
    pub unmute: &'static str,
    pub fade_in: &'static str,
    pub fade_out: &'static str,
    pub blend: &'static str,
    pub blend_hint: &'static str,
    pub separate_sound: &'static str,
    pub separate_sound_hint: &'static str,
    pub starts_at: &'static str,

    // Subtitles
    pub subtitles: &'static str,
    pub make_subtitles: &'static str,
    pub make_subtitles_hint: &'static str,
    pub subtitles_need_sound: &'static str,
    pub subtitles_from: &'static str,
    pub spoken_language: &'static str,
    pub spoken_auto: &'static str,
    pub first_download: &'static str,
    pub start: &'static str,
    pub download_and_start: &'static str,
    pub downloading: &'static str,
    pub listening: &'static str,
    pub no_speech: &'static str,
    pub subtitles_added: &'static str,
    pub download_failed: &'static str,
    pub subtitles_failed: &'static str,
    pub change_all_subtitles: &'static str,
    pub all_subtitles: &'static str,

    // Text to speech
    pub voice: &'static str,
    pub choose_voice: &'static str,
    pub text_to_speech: &'static str,
    pub text_to_speech_hint: &'static str,
    pub type_what_to_say: &'static str,
    pub voices_on_computer: &'static str,
    pub voices_natural: &'static str,
    pub voice_with_name: &'static str,
    pub voice_with_pitch: &'static str,
    pub woman: &'static str,
    pub man: &'static str,
    pub pitch_high: &'static str,
    pub pitch_medium: &'static str,
    pub pitch_low: &'static str,
    pub chinese: &'static str,
    pub chinese_taiwan: &'static str,
    pub chinese_china: &'static str,
    pub chinese_hong_kong: &'static str,
    pub english: &'static str,
    pub english_us: &'static str,
    pub english_uk: &'static str,
    pub voice_download: &'static str,
    pub download: &'static str,
    pub downloading_voices: &'static str,
    pub speaking: &'static str,
    pub listen: &'static str,
    pub add_voice: &'static str,
    pub replace_voice: &'static str,
    pub read_aloud: &'static str,
    pub read_all_subtitles: &'static str,
    pub change_words: &'static str,
    pub nothing_to_say: &'static str,
    pub voice_failed: &'static str,
    pub voices_added: &'static str,

    // Export
    pub export_title: &'static str,
    pub size_original: &'static str,
    pub size_smaller: &'static str,
    pub choose_place: &'static str,
    pub cancel: &'static str,
    pub exporting: &'static str,
    pub time_left: &'static str,
    pub export_done: &'static str,
    pub open_video: &'static str,
    pub open_folder: &'static str,
    pub close: &'static str,
    pub export_failed: &'static str,
    pub back: &'static str,
    pub busy_exporting: &'static str,

    // Messages
    pub reading: &'static str,
    pub not_a_video: &'static str,
    pub cleared: &'static str,
    pub cannot_replace_source: &'static str,
    pub missing_files: &'static str,
    pub cannot_save: &'static str,

    // FFmpeg is not installed
    pub ffmpeg_title: &'static str,
    pub ffmpeg_body: &'static str,
    pub copy_command: &'static str,
    pub copied: &'static str,
    pub check_again: &'static str,
    pub still_missing: &'static str,
}

impl Text {
    pub fn aspect(&self, aspect: Aspect) -> &'static str {
        match aspect {
            Aspect::FirstClip => self.shape_first_clip,
            Aspect::Wide => self.shape_wide,
            Aspect::Tall => self.shape_tall,
            Aspect::Square => self.shape_square,
        }
    }

    pub fn spoken(&self, spoken: Spoken) -> &'static str {
        spoken_name(spoken).unwrap_or(self.spoken_auto)
    }

    /// How a voice is listed.
    pub fn voice_name(&self, offer: &Offer) -> String {
        let is_natural = matches!(offer.speaker, Speaker::Natural(_));
        let language = match offer.language.as_str() {
            "zh-TW" => self.chinese_taiwan,
            "zh-CN" => self.chinese_china,
            "zh-HK" => self.chinese_hong_kong,
            "en-US" => self.english_us,
            "en-GB" => self.english_uk,
            other => match other.split('-').next() {
                Some("zh") => self.chinese,
                Some("en") => self.english,
                Some("ja") => self.spoken(Spoken::Japanese),
                Some("ko") => self.spoken(Spoken::Korean),
                Some("es") => self.spoken(Spoken::Spanish),
                Some("fr") => self.spoken(Spoken::French),
                Some("de") => self.spoken(Spoken::German),
                _ => other,
            },
        };
        let pitch = NATURAL
            .iter()
            .find(|natural| offer.speaker == Speaker::Natural(natural.0))
            .map_or("", |natural| match natural.3 {
                Pitch::High => self.pitch_high,
                Pitch::Medium => self.pitch_medium,
                Pitch::Low => self.pitch_low,
            });
        let who = if offer.is_woman { self.woman } else { self.man };
        let (pattern, who) = if is_natural {
            (self.voice_with_pitch, who.to_owned())
        } else {
            (self.voice_with_name, who.to_lowercase())
        };
        pattern
            .replace("{name}", &offer.name)
            .replace("{who}", &who)
            .replace("{pitch}", pitch)
            .replace("{language}", language)
    }

    pub fn backdrop(&self, backdrop: Backdrop) -> &'static str {
        match backdrop {
            Backdrop::Black => self.backdrop_black,
            Backdrop::White => self.backdrop_white,
            Backdrop::Blur => self.backdrop_blur,
        }
    }
}

static ENGLISH: Text = Text {
    language: "Language",

    welcome: "Drop your videos here",
    welcome_hint: "Cut them, combine them, add text and music, then export.",
    choose_videos: "Choose videos",
    drop_to_add: "Let go to add",

    add: "Add",
    add_clip: "Video or photo",
    add_on_top: "On top",
    add_on_top_hint: "Show another video or photo in the same picture",
    add_text: "Text",
    add_sound: "Music",
    undo: "Undo",
    redo: "Redo",
    start_over: "New",
    start_over_hint: "Clears the timeline. Your own files are not touched.",
    export: "Export",

    cut: "Cut",
    cut_hint: "Cut the clip at the yellow line",
    cut_not_here: "Move the yellow line to the middle of a clip first",
    copy: "Copy",
    copy_hint: "Add a copy right after the selected clip",
    delete: "Delete",
    delete_hint: "Remove the selected clip",
    select_first: "Click a clip first",
    play: "Play",
    pause: "Pause",
    to_start: "Back to the start",
    zoom_in: "Zoom in",
    zoom_out: "Zoom out",
    show_all: "Show all",

    lane_on_top: "Drag a clip up here to show it on top, or click to add one",
    lane_sound: "Click to add music",
    file_missing: "File not found",

    movie_settings: "Movie settings",
    movie_hint: "Click a clip to change its place, size, colors, speed and sound.",
    shape: "Picture shape",
    shape_first_clip: "Same as first clip",
    shape_wide: "Wide 16:9",
    shape_tall: "Tall 9:16",
    shape_square: "Square 1:1",
    backdrop: "Empty areas",
    backdrop_black: "Black",
    backdrop_white: "White",
    backdrop_blur: "Blurred copy of the clip",

    tab_text: "Text",
    new_text: "Your text",
    type_here: "Type here",
    other_color: "Another color",
    backing: "Behind the letters",
    backing_none: "Nothing",
    backing_outline: "Outline",
    backing_box: "Box",
    bold: "Bold",

    tab_place: "Place",
    fill_names: [
        "Fill the frame",
        "Left half",
        "Right half",
        "Upper half",
        "Lower half",
        "Upper left quarter",
        "Upper right quarter",
        "Lower left quarter",
        "Lower right quarter",
    ],
    corner_names: [
        "Small, upper left",
        "Small, upper right",
        "Small, lower left",
        "Small, lower right",
    ],
    at_top: "Top",
    at_middle: "Middle",
    at_bottom: "Bottom",
    size: "Size",
    angle: "Angle",
    turn_left: "Turn left",
    turn_right: "Turn right",
    mirror: "Mirror",
    upside_down: "Upside down",
    left_right: "Left / right",
    up_down: "Up / down",
    opacity: "Opacity",
    crop: "Cut off the sides",
    crop_left: "Left",
    crop_top: "Top",
    crop_right: "Right",
    crop_bottom: "Bottom",
    reset: "Reset place and size",
    share_frame: "Share the picture with the clip below",
    side_by_side: "Side by side",
    stacked: "Stacked",
    to_main_line: "Move to the main line",
    put_on_top: "Put on top",
    put_on_top_hint: "Take it off the main line, so it shows over another clip",

    tab_color: "Color",
    color_normal: "Normal",
    color_vivid: "Vivid",
    color_soft: "Soft",
    color_gray: "Gray",
    brightness: "Brightness",
    contrast: "Contrast",
    saturation: "Saturation",

    tab_time: "Time",
    tab_time_sound: "Speed & sound",
    length: "Length",
    speed: "Speed",
    volume: "Volume",
    mute: "Mute",
    unmute: "Turn sound on",
    fade_in: "Fade in",
    fade_out: "Fade out",
    blend: "Blend in",
    blend_hint: "The clip before dissolves into this one.",
    separate_sound: "Separate the sound",
    separate_sound_hint: "Puts the sound on its own line",
    starts_at: "Starts at",

    subtitles: "Subtitles",
    make_subtitles: "Make subtitles",
    make_subtitles_hint: "Write down what is said in this clip",
    subtitles_need_sound: "First click the clip or sound you want subtitles for.",
    subtitles_from: "From {name}, {time} long",
    spoken_language: "Language",
    spoken_auto: "Find out by itself",
    first_download: "The first time, QuickCut downloads a speech model of {size} MB. \
                     After that it works without internet. Your sound stays on this computer.",
    start: "Start",
    download_and_start: "Download and start",
    downloading: "Downloading the speech model",
    listening: "Listening",
    no_speech: "Nobody seems to speak in this clip.",
    subtitles_added: "{count} subtitles added. You can correct the words in the panel on the right.",
    download_failed: "The download stopped: {error}. Try again to continue where it left off.",
    subtitles_failed: "The subtitles could not be made: {error}",
    change_all_subtitles: "Change all subtitles together",
    all_subtitles: "All subtitles",

    voice: "Voice",
    choose_voice: "Voice",
    text_to_speech: "Text to speech",
    text_to_speech_hint: "Type something and have it read aloud",
    type_what_to_say: "Type what the voice should say",
    voices_on_computer: "Part of Windows",
    voices_natural: "More natural",
    voice_with_name: "{name}, {who}, {language}",
    voice_with_pitch: "{who}, {pitch} voice, {language}",
    woman: "Woman",
    man: "Man",
    pitch_high: "high",
    pitch_medium: "medium",
    pitch_low: "low",
    chinese: "Chinese",
    chinese_taiwan: "Chinese (Taiwan)",
    chinese_china: "Chinese (China)",
    chinese_hong_kong: "Chinese (Hong Kong)",
    english: "English",
    english_us: "English (US)",
    english_uk: "English (UK)",
    voice_download: "The natural voices are downloaded once, {size} MB. After that they work \
                     without internet. Your text stays on this computer.",
    download: "Download",
    downloading_voices: "Downloading the voices",
    speaking: "Making the voice",
    listen: "Listen",
    add_voice: "Add to the movie",
    replace_voice: "Replace",
    read_aloud: "Read aloud",
    read_all_subtitles: "Read all {count} subtitles, each at its own time",
    change_words: "Change words or voice",
    nothing_to_say: "This voice cannot read that text. Does it speak the language?",
    voice_failed: "The voice could not be made: {error}",
    voices_added: "{count} subtitles are read aloud now.",

    export_title: "Export video",
    size_original: "Original size",
    size_smaller: "Smaller file",
    choose_place: "Choose where to save",
    cancel: "Cancel",
    exporting: "Exporting",
    time_left: "About {time} left",
    export_done: "Your video is ready",
    open_video: "Play it",
    open_folder: "Open folder",
    close: "Close",
    export_failed: "The export did not work",
    back: "Back",
    busy_exporting: "Cancel the export before closing QuickCut.",

    reading: "Reading files",
    not_a_video: "Could not add {name}. QuickCut cannot read it.",
    cleared: "Timeline cleared. Undo brings it back.",
    cannot_replace_source: "That file is one of your original files. Pick another name.",
    missing_files: "Some files were moved or deleted. Put them back, or delete the red clips.",
    cannot_save: "Your work could not be saved: {error}",

    ffmpeg_title: "One more thing to install",
    ffmpeg_body: "QuickCut uses the free program FFmpeg to read and write videos. \
                  Open Terminal, paste this command, and press Enter:",
    copy_command: "Copy command",
    copied: "Copied",
    check_again: "I have installed it",
    still_missing: "FFmpeg was not found yet. Wait for the install to finish, then try again.",
};

static TRADITIONAL_CHINESE: Text = Text {
    language: "語言",

    welcome: "把影片拖進來",
    welcome_hint: "剪接、疊加、加文字和音樂，再匯出成一支影片。",
    choose_videos: "選擇影片",
    drop_to_add: "放開就會加入",

    add: "加入",
    add_clip: "影片或照片",
    add_on_top: "疊加",
    add_on_top_hint: "在同一個畫面裡再放一個影片或照片",
    add_text: "文字",
    add_sound: "音樂",
    undo: "復原",
    redo: "重做",
    start_over: "重新開始",
    start_over_hint: "清空時間軸，不會動到你的檔案。",
    export: "匯出",

    cut: "剪開",
    cut_hint: "從黃線的位置把片段剪開",
    cut_not_here: "先把黃線移到片段中間",
    copy: "複製",
    copy_hint: "在選取的片段後面加一個一樣的",
    delete: "刪除",
    delete_hint: "刪掉選取的片段",
    select_first: "先點選一個片段",
    play: "播放",
    pause: "暫停",
    to_start: "回到開頭",
    zoom_in: "放大",
    zoom_out: "縮小",
    show_all: "顯示全部",

    lane_on_top: "把片段拖上來就會疊在畫面上，也可以點這裡加入",
    lane_sound: "點這裡加入音樂",
    file_missing: "找不到檔案",

    movie_settings: "整部影片的設定",
    movie_hint: "點一個片段，就能調整它的位置、大小、顏色、速度和聲音。",
    shape: "畫面形狀",
    shape_first_clip: "跟第一段一樣",
    shape_wide: "橫式 16:9",
    shape_tall: "直式 9:16",
    shape_square: "方形 1:1",
    backdrop: "空白的地方",
    backdrop_black: "黑色",
    backdrop_white: "白色",
    backdrop_blur: "模糊的影片",

    tab_text: "文字",
    new_text: "輸入文字",
    type_here: "在這裡輸入",
    other_color: "其他顏色",
    backing: "文字底下",
    backing_none: "無",
    backing_outline: "外框",
    backing_box: "底色",
    bold: "粗體",

    tab_place: "位置",
    fill_names: [
        "填滿畫面",
        "左半邊",
        "右半邊",
        "上半部",
        "下半部",
        "左上四分之一",
        "右上四分之一",
        "左下四分之一",
        "右下四分之一",
    ],
    corner_names: ["左上小畫面", "右上小畫面", "左下小畫面", "右下小畫面"],
    at_top: "上方",
    at_middle: "中間",
    at_bottom: "下方",
    size: "大小",
    angle: "角度",
    turn_left: "向左轉",
    turn_right: "向右轉",
    mirror: "左右翻轉",
    upside_down: "上下翻轉",
    left_right: "左右位置",
    up_down: "上下位置",
    opacity: "不透明度",
    crop: "裁掉邊緣",
    crop_left: "左邊",
    crop_top: "上面",
    crop_right: "右邊",
    crop_bottom: "下面",
    reset: "還原位置和大小",
    share_frame: "和下面的片段一起分割畫面",
    side_by_side: "左右並排",
    stacked: "上下並排",
    to_main_line: "移到主軌",
    put_on_top: "疊到上層",
    put_on_top_hint: "從主軌拿起來，疊在其他片段上面",

    tab_color: "顏色",
    color_normal: "原色",
    color_vivid: "鮮豔",
    color_soft: "柔和",
    color_gray: "黑白",
    brightness: "亮度",
    contrast: "對比",
    saturation: "飽和度",

    tab_time: "時間",
    tab_time_sound: "速度與聲音",
    length: "長度",
    speed: "速度",
    volume: "音量",
    mute: "靜音",
    unmute: "恢復聲音",
    fade_in: "淡入",
    fade_out: "淡出",
    blend: "轉場",
    blend_hint: "前一段會慢慢變成這一段。",
    separate_sound: "把聲音分開",
    separate_sound_hint: "把聲音移到自己的軌道",
    starts_at: "開始時間",

    subtitles: "字幕",
    make_subtitles: "產生字幕",
    make_subtitles_hint: "把這段裡說的話變成字幕",
    subtitles_need_sound: "請先點選要產生字幕的影片或聲音。",
    subtitles_from: "來源：{name}，長度 {time}",
    spoken_language: "說話的語言",
    spoken_auto: "自動偵測",
    first_download: "第一次使用要下載 {size} MB 的語音模型，之後不用網路也能用。\
                     聲音只在這台電腦上處理，不會上傳。",
    start: "開始",
    download_and_start: "下載並開始",
    downloading: "下載語音模型中",
    listening: "辨識語音中",
    no_speech: "這段聲音裡聽不到有人說話。",
    subtitles_added: "加入了 {count} 句字幕，可以在右邊修改文字。",
    download_failed: "下載中斷：{error}。再試一次會從中斷的地方繼續。",
    subtitles_failed: "無法產生字幕：{error}",
    change_all_subtitles: "一起調整所有字幕",
    all_subtitles: "所有字幕",

    voice: "語音",
    choose_voice: "聲音",
    text_to_speech: "文字轉語音",
    text_to_speech_hint: "輸入文字，讓電腦唸出來",
    type_what_to_say: "輸入要唸的內容",
    voices_on_computer: "Windows 內建",
    voices_natural: "更自然的聲音",
    voice_with_name: "{name}（{who}，{language}）",
    voice_with_pitch: "{who}，{pitch}（{language}）",
    woman: "女聲",
    man: "男聲",
    pitch_high: "偏高",
    pitch_medium: "適中",
    pitch_low: "偏低",
    chinese: "中文",
    chinese_taiwan: "台灣中文",
    chinese_china: "普通話",
    chinese_hong_kong: "香港粵語",
    english: "英文",
    english_us: "美國英文",
    english_uk: "英國英文",
    voice_download: "自然的聲音要先下載一次，共 {size} MB，之後不用網路也能用。文字只在這台電腦上處理，不會上傳。",
    download: "下載",
    downloading_voices: "正在下載聲音",
    speaking: "正在產生語音",
    listen: "試聽",
    add_voice: "加入影片",
    replace_voice: "取代",
    read_aloud: "唸出來",
    read_all_subtitles: "唸出全部 {count} 句字幕，對準各自的時間",
    change_words: "修改內容或聲音",
    nothing_to_say: "這個聲音唸不出這段文字，請確認語言是否相符。",
    voice_failed: "無法產生語音：{error}",
    voices_added: "已經為 {count} 句字幕配上語音。",

    export_title: "匯出影片",
    size_original: "原始大小",
    size_smaller: "檔案較小",
    choose_place: "選擇儲存位置",
    cancel: "取消",
    exporting: "匯出中",
    time_left: "大約還要 {time}",
    export_done: "影片完成了",
    open_video: "播放影片",
    open_folder: "打開資料夾",
    close: "關閉",
    export_failed: "匯出沒有成功",
    back: "返回",
    busy_exporting: "影片還在匯出，要關閉請先按取消。",

    reading: "讀取檔案中",
    not_a_video: "無法加入 {name}，QuickCut 讀不了這個檔案。",
    cleared: "時間軸已清空，按「復原」可以找回來。",
    cannot_replace_source: "這是你的原始檔案，請換一個檔名。",
    missing_files: "有些檔案被移動或刪除了。請放回原位，或刪掉紅色的片段。",
    cannot_save: "無法儲存進度：{error}",

    ffmpeg_title: "還需要安裝一個東西",
    ffmpeg_body: "QuickCut 用免費程式 FFmpeg 來讀寫影片。\
                  請打開「終端機」，貼上這行指令後按 Enter：",
    copy_command: "複製指令",
    copied: "已複製",
    check_again: "我裝好了",
    still_missing: "還找不到 FFmpeg。請等安裝完成後再試一次。",
};
