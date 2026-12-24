# CutDesk

A simple video editor for Windows, written in Rust. One timeline, no tracks, no
media library: drop in your videos, cut them, reorder them, export one MP4.

The interface is in English and Traditional Chinese. Switch with the globe menu
at the top.

## Using it

| To do this | Do this |
| --- | --- |
| Add videos | Drag files into the window, or `Ctrl+O` |
| Move the playhead | Click a clip or drag along the ruler |
| Play or pause | `Space`, or click the picture |
| Cut at the playhead | `S` |
| Delete the selected clip | `Delete` |
| Make a clip shorter or longer | Drag its left or right edge |
| Change the order | Drag a clip |
| Go one frame back or forward | `Left` / `Right` |
| Jump to the start or end | `Home` / `End` |
| Undo or redo | `Ctrl+Z` / `Ctrl+Y` |
| Zoom the timeline | `Ctrl` + mouse wheel |
| Scroll the timeline | Mouse wheel |
| Export | `Ctrl+E` |

Work is saved by itself in `%APPDATA%\CutDesk` and comes back the next time the
app opens. CutDesk never changes the original video files.

## Building

Needs [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and
FFmpeg:

    winget install Gyan.FFmpeg.Essentials --version 9.0.2
    cargo run --release

To run on a computer without FFmpeg installed, put `ffmpeg.exe` and
`ffprobe.exe` in the same folder as `cutdesk.exe`.

## Tests

    cargo test

The tests make their own small videos with FFmpeg and drive the real window
contents off screen. Set `CUTDESK_SHOTS` to an existing folder to save
screenshots. One test needs a sound device and runs only when asked for:

    cargo test --release --test engine -- --ignored --nocapture

## Code

| File | Job |
| --- | --- |
| `model.rs` | The project, and everything that can be done to it |
| `ffmpeg.rs` | Reading video files through FFmpeg |
| `render.rs` | Clips to frames and sound, shared by preview and export |
| `player.rs` | Preview, kept in time by the sound card |
| `export.rs` | Writing the MP4 |
| `previews.rs` | Thumbnails and waveforms |
| `timeline.rs` | Drawing the timeline and reading the mouse |
| `app.rs` | The window |
| `lang.rs` | All interface text, in every language |
| `theme.rs`, `store.rs` | Looks, and automatic saving |

To add a language, add it to `Lang` in `lang.rs` and write one more `Text`. The
compiler lists anything that is missing.
