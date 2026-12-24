//! CutDesk, a simple video editor.
//!
//! - `model`: the project and everything that can be done to it
//! - `ffmpeg`: reading files through FFmpeg
//! - `text`, `compose`: drawing letters, and putting pictures together into a frame
//! - `render`: the project -> frames and sound, shared by preview and export
//! - `player`, `export`, `previews`: the three users of the above
//! - `speech`: subtitles from spoken words
//! - `app`: the window, made of `stage` (the picture), `inspector` (settings of a clip) and
//!   `timeline`, with looks in `theme` and words in `lang`
//! - `store`: automatic saving

pub mod app;
pub mod compose;
pub mod export;
pub mod ffmpeg;
pub mod inspector;
pub mod lang;
pub mod model;
pub mod player;
pub mod previews;
pub mod render;
pub mod speech;
pub mod stage;
pub mod store;
pub mod text;
pub mod theme;
pub mod timeline;
