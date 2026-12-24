//! All text shown in the app. This is the only file with languages other than English.
//!
//! To add a language: add it to [`Lang`] and write one more [`Text`]. The compiler
//! points out anything that is missing. Words in {braces} are filled in at run time.

use crate::model::Aspect;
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

    pub fn text(self) -> &'static Text {
        match self {
            Lang::English => &ENGLISH,
            Lang::TraditionalChinese => &TRADITIONAL_CHINESE,
        }
    }
}

pub struct Text {
    pub language: &'static str,

    // First screen
    pub welcome: &'static str,
    pub welcome_hint: &'static str,
    pub choose_videos: &'static str,
    pub drop_to_add: &'static str,

    // Top bar
    pub add_video: &'static str,
    pub undo: &'static str,
    pub redo: &'static str,
    pub start_over: &'static str,
    pub start_over_hint: &'static str,
    pub shape: &'static str,
    pub shape_first_clip: &'static str,
    pub shape_wide: &'static str,
    pub shape_tall: &'static str,
    pub shape_square: &'static str,
    pub export: &'static str,

    // Controls
    pub cut: &'static str,
    pub cut_hint: &'static str,
    pub cut_not_here: &'static str,
    pub delete: &'static str,
    pub delete_hint: &'static str,
    pub select_first: &'static str,
    pub volume: &'static str,
    pub mute: &'static str,
    pub unmute: &'static str,
    pub play: &'static str,
    pub pause: &'static str,
    pub to_start: &'static str,
    pub zoom_in: &'static str,
    pub zoom_out: &'static str,
    pub show_all: &'static str,
    pub file_missing: &'static str,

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
}

static ENGLISH: Text = Text {
    language: "Language",

    welcome: "Drop your videos here",
    welcome_hint: "Cut them, reorder them, then export one finished video.",
    choose_videos: "Choose videos",
    drop_to_add: "Let go to add",

    add_video: "Add video",
    undo: "Undo",
    redo: "Redo",
    start_over: "Start over",
    start_over_hint: "Clears the timeline. Your video files are not touched.",
    shape: "Picture shape",
    shape_first_clip: "Same as first clip",
    shape_wide: "Wide 16:9",
    shape_tall: "Tall 9:16",
    shape_square: "Square 1:1",
    export: "Export",

    cut: "Cut",
    cut_hint: "Cut the clip at the yellow line",
    cut_not_here: "Move the yellow line to the middle of a clip first",
    delete: "Delete",
    delete_hint: "Remove the selected clip",
    select_first: "Click a clip first",
    volume: "Clip volume",
    mute: "Mute this clip",
    unmute: "Turn the sound back on",
    play: "Play",
    pause: "Pause",
    to_start: "Back to the start",
    zoom_in: "Zoom in",
    zoom_out: "Zoom out",
    show_all: "Show all",
    file_missing: "File not found",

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
    busy_exporting: "Cancel the export before closing CutDesk.",

    reading: "Reading videos",
    not_a_video: "Could not add {name}. It is not a video CutDesk can read.",
    cleared: "Timeline cleared. Undo brings it back.",
    cannot_replace_source: "That file is one of your original videos. Pick another name.",
    missing_files: "Some video files were moved or deleted. Put them back, or delete the red clips.",
    cannot_save: "Your work could not be saved: {error}",

    ffmpeg_title: "One more thing to install",
    ffmpeg_body: "CutDesk uses the free program FFmpeg to read and write videos. \
                  Open Terminal, paste this command, and press Enter:",
    copy_command: "Copy command",
    copied: "Copied",
    check_again: "I have installed it",
    still_missing: "FFmpeg was not found yet. Wait for the install to finish, then try again.",
};

static TRADITIONAL_CHINESE: Text = Text {
    language: "語言",

    welcome: "把影片拖進來",
    welcome_hint: "剪一剪、換順序，再匯出成一支影片。",
    choose_videos: "選擇影片",
    drop_to_add: "放開就會加入",

    add_video: "加入影片",
    undo: "復原",
    redo: "重做",
    start_over: "重新開始",
    start_over_hint: "清空時間軸，不會動到你的影片檔。",
    shape: "畫面形狀",
    shape_first_clip: "跟第一段一樣",
    shape_wide: "橫式 16:9",
    shape_tall: "直式 9:16",
    shape_square: "方形 1:1",
    export: "匯出",

    cut: "剪開",
    cut_hint: "從黃線的位置把片段剪開",
    cut_not_here: "先把黃線移到片段中間",
    delete: "刪除",
    delete_hint: "刪掉選取的片段",
    select_first: "先點選一個片段",
    volume: "片段音量",
    mute: "這段靜音",
    unmute: "恢復這段的聲音",
    play: "播放",
    pause: "暫停",
    to_start: "回到開頭",
    zoom_in: "放大",
    zoom_out: "縮小",
    show_all: "顯示全部",
    file_missing: "找不到檔案",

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

    reading: "讀取影片中",
    not_a_video: "無法加入 {name}，這不是 CutDesk 能讀取的影片。",
    cleared: "時間軸已清空，按「復原」可以找回來。",
    cannot_replace_source: "這是你的原始影片，請換一個檔名。",
    missing_files: "有些影片檔被移動或刪除了。請放回原位，或刪掉紅色的片段。",
    cannot_save: "無法儲存進度：{error}",

    ffmpeg_title: "還需要安裝一個東西",
    ffmpeg_body: "CutDesk 用免費程式 FFmpeg 來讀寫影片。\
                  請打開「終端機」，貼上這行指令後按 Enter：",
    copy_command: "複製指令",
    copied: "已複製",
    check_again: "我裝好了",
    still_missing: "還找不到 FFmpeg。請等安裝完成後再試一次。",
};
