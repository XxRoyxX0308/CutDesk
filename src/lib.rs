//! CutDesk, a simple video editor.
//!
//! - `model`: the project and everything that can be done to it
//! - `ffmpeg`: reading video files through FFmpeg
//! - `render`: clips -> frames and sound, shared by preview and export
//! - `player`, `export`, `previews`: the three users of the above
//! - `app`, `timeline`, `theme`, `lang`: the window
//! - `store`: automatic saving

pub mod app;
pub mod export;
pub mod ffmpeg;
pub mod lang;
pub mod model;
pub mod player;
pub mod previews;
pub mod render;
pub mod store;
pub mod theme;
pub mod timeline;
