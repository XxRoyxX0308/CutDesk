# QuickCut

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
- Type any number exactly, or use its slider
- Text with outline or box
- Subtitles made from speech, in Chinese, English, Japanese and other languages
- Text to speech, for a script or for the subtitles, without internet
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
| Set an exact number | Click the number beside a slider, type, and press `Enter` |
| Add text | `T` |
| Make subtitles | Click a clip with speech, then "Subtitles" |
| Have text read aloud | "Voice", or "Read aloud" for a text or subtitle |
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

Work is saved by itself in `%APPDATA%\QuickCut` and comes back the next time the
app opens. QuickCut never changes the original files.

## Subtitles

QuickCut listens to the selected clip and puts every line where it is said. To use
only a part of a clip, cut it first. Correct the words in the list on the right.
Style, size and place change for all subtitles together, unless you turn that off.
Subtitles follow their clip when it is moved, cut or sped up. Making them again
replaces them.

The first time, QuickCut downloads [whisper.cpp](https://github.com/ggml-org/whisper.cpp)
and a speech model to `%LOCALAPPDATA%\QuickCut\speech`, 584 MB in total. After that
it works without internet, and the sound never leaves the computer. Delete that
folder to get the space back.

## Text to speech

"Voice" reads what you type and puts it at the playhead. With a text or subtitle
selected, it reads that instead, and can read all subtitles at their own times. A
voice that needs more time than there is until the next subtitle speaks a little
faster. Click a voice in the timeline to change its words later.

There are two kinds of voices:

- The voices of Windows work right away. For more of them, add a language with
  speech under Settings > Time & language > Speech.
- The natural voices, for Mandarin and English, come from the model
  [Kokoro](https://huggingface.co/hexgrad/Kokoro-82M-v1.1-zh), run by
  [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx). Both are free under the
  Apache 2.0 license. QuickCut downloads them once, 405 MB, to
  `%LOCALAPPDATA%\QuickCut\voice`.

Either way, the text never leaves the computer. Sound files for a project are in
`%APPDATA%\QuickCut\voices`, and those no longer used are deleted at the next start.

## Building

Needs [Rust](https://rustup.rs) with the Visual Studio C++ build tools, and
FFmpeg:

    winget install Gyan.FFmpeg.Essentials --version 9.0.2
    cargo run --release

To run on a computer without FFmpeg installed, put `ffmpeg.exe` and
`ffprobe.exe` in the same folder as `quickcut.exe`.

## Tests

    cargo test

The tests make their own small videos with FFmpeg and drive the real window
contents off screen. Set `QUICKCUT_SHOTS` to an existing folder to save
screenshots. The tests for the sound device, speed, speech and natural voices run
only when asked for. The last two download their models:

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
| `speech.rs` | Speech to subtitles |
| `voice.rs`, `kokoro.rs` | Text to speech, and its natural voices |
| `job.rs` | Long work in the background, and downloads |
| `app.rs` | The window |
| `stage.rs` | The picture, with its handles |
| `inspector.rs` | The panel on the right |
| `voice_dialog.rs` | The window for text to speech |
| `timeline.rs` | The timeline |
| `lang.rs` | All interface text, in every language |
| `theme.rs`, `store.rs` | Looks, and automatic saving |

To add a language, add it to `Lang` in `lang.rs` and write one more `Text`. The
compiler lists anything that is missing.

## License

[MIT](LICENSE)
