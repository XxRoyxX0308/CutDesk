# CutDesk

A simple video editor for Windows, written in Rust. Drop in videos, cut them,
combine several in one picture, add text and music, and export an MP4.

The interface is in English and Traditional Chinese. Switch with the globe menu
at the top.

## What it can do

- Cut, trim, copy, reorder and delete clips
- Show several videos and photos in one picture: picture in picture, side by
  side, stacked, or four at once
- Move, resize and turn any clip right in the picture, with snapping
- Crop, mirror, opacity, brightness, contrast and saturation
- Text with outline or box
- Music on its own lanes, mixed with the sound of the videos
- Speed from 0.25x to 4x, without changing the pitch
- Fades, and dissolves from one clip into the next
- Black, white or blurred areas around clips that do not fill the frame

## How it is laid out

The main lane is always packed: delete a clip and the rest moves up. Lanes above
it show things on top, and lanes below it hold music. Clips there stay where they
are put. Whatever lies on top follows the main clip below it when that one moves.
The movie ends with the picture, so long music is cut off.

## Using it

| To do this | Do this |
| --- | --- |
| Add videos, photos or music | Drag files into the window, or `Ctrl+O` |
| Show a clip on top of another | Drag it up from the main lane, or use "On top" |
| Move, resize or turn a clip | Click it in the picture and drag it or its handles |
| Change everything else | Click a clip and use the panel on the right |
| Add text | `T` |
| Play or pause | `Space` |
| Cut at the playhead | `S` |
| Copy the selected clip | `Ctrl+D` |
| Delete the selected clip | `Delete` |
| Make a clip shorter or longer | Drag its left or right edge |
| Go one frame back or forward | `Left` / `Right` |
| Jump to the start or end | `Home` / `End` |
| Undo or redo | `Ctrl+Z` / `Ctrl+Y` |
| Zoom the timeline | `Ctrl` + mouse wheel |
| Scroll the timeline | Mouse wheel, or `Alt` + wheel for up and down |
| Export | `Ctrl+E` |

Work is saved by itself in `%APPDATA%\CutDesk` and comes back the next time the
app opens. CutDesk never changes the original files.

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
screenshots. The tests for the sound device and for speed run only when asked for:

    cargo test --release --test engine -- --ignored --nocapture --test-threads=1

## Code

| File | Job |
| --- | --- |
| `model.rs` | The project, and everything that can be done to it |
| `ffmpeg.rs` | Reading files through FFmpeg |
| `compose.rs` | Putting pictures together into one frame |
| `text.rs` | Drawing text |
| `render.rs` | The project to frames and sound, shared by preview and export |
| `player.rs` | Preview, kept in time by the sound card |
| `export.rs` | Writing the MP4 |
| `previews.rs` | Thumbnails and waveforms |
| `app.rs` | The window |
| `stage.rs` | The picture, with its handles |
| `inspector.rs` | The panel on the right |
| `timeline.rs` | The timeline |
| `lang.rs` | All interface text, in every language |
| `theme.rs`, `store.rs` | Looks, and automatic saving |

To add a language, add it to `Lang` in `lang.rs` and write one more `Text`. The
compiler lists anything that is missing.
