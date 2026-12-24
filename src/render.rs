//! Turns clips into one continuous run of frames and sound.
//! Playback and export both use this, so what you see is what you get.

use crate::ffmpeg::{AudioReader, FrameReader, FrameSpec, Pick, Tools};
use crate::model::{Clip, Fps};

pub const CHANNELS: usize = 2;

/// A clip with its exact place on the output's frame grid.
struct Span<'a> {
    clip: &'a Clip,
    first: u64,
    end: u64,
}

/// Rounds clip edges to whole frames. Edges are rounded from the running total, so rounding
/// errors never add up and picture and sound stay in step however many clips there are.
fn spans(clips: &[Clip], fps: Fps) -> Vec<Span<'_>> {
    let mut time = 0.0;
    let mut first = 0;
    let mut spans = Vec::with_capacity(clips.len());
    for clip in clips {
        time += clip.len();
        let end = (time * fps.value()).round() as u64;
        if end > first {
            spans.push(Span { clip, first, end });
        }
        first = end;
    }
    spans
}

pub fn frame_count(clips: &[Clip], fps: Fps) -> u64 {
    spans(clips, fps).last().map_or(0, |s| s.end)
}

fn sample_at(frame: u64, fps: Fps, rate: u32) -> u64 {
    (frame as f64 / fps.value() * rate as f64).round() as u64
}

/// Total number of stereo sample pairs that [`audio`] produces.
pub fn sample_count(clips: &[Clip], fps: Fps, rate: u32) -> u64 {
    sample_at(frame_count(clips, fps), fps, rate)
}

/// Calls `sink` with every frame and its number. Stops early when `sink` returns false.
pub fn video(
    tools: &Tools,
    clips: &[Clip],
    fps: Fps,
    spec: FrameSpec,
    mut sink: impl FnMut(u64, &[u8]) -> bool,
) {
    let spans = spans(clips, fps);
    let open = |span: &Span| {
        // Ask for a little extra, so rounding never leaves the clip one frame short.
        let length = (span.end - span.first + 2) as f64 / fps.value();
        FrameReader::open(tools, &span.clip.media, span.clip.start, length, fps, Pick::Nearest, spec).ok()
    };
    let mut frame = spec.black();
    let mut next = spans.first().and_then(open);
    for (i, span) in spans.iter().enumerate() {
        let mut reader = next.take();
        // Start the following clip early, so there is no pause at the cut.
        next = spans.get(i + 1).and_then(open);
        let mut incoming = vec![0; frame.len()];
        for number in span.first..span.end {
            if reader.as_mut().is_some_and(|r| r.read(&mut incoming)) {
                std::mem::swap(&mut frame, &mut incoming);
            } else {
                // The source ran out: hold the last frame, or black if there never was one.
                reader = None;
                if number == span.first {
                    frame = spec.black();
                }
            }
            if !sink(number, &frame) {
                return;
            }
        }
    }
}

/// Calls `sink` with blocks of interleaved stereo sound. Stops early when `sink` returns false.
pub fn audio(
    tools: &Tools,
    clips: &[Clip],
    fps: Fps,
    rate: u32,
    mut sink: impl FnMut(Vec<f32>) -> bool,
) {
    const BLOCK: u64 = 1024;
    let spans = spans(clips, fps);
    let open = |span: &Span| {
        let clip = span.clip;
        let length = (span.end - span.first) as f64 / fps.value();
        (clip.media.has_audio && clip.volume > 0.0)
            .then(|| AudioReader::open(tools, &clip.media, clip.start, length, rate).ok())
            .flatten()
    };
    let mut next = spans.first().and_then(open);
    for (i, span) in spans.iter().enumerate() {
        let mut reader = next.take();
        next = spans.get(i + 1).and_then(open);
        let mut left = sample_at(span.end, fps, rate) - sample_at(span.first, fps, rate);
        while left > 0 {
            let count = left.min(BLOCK);
            let mut block = vec![0.0; count as usize * CHANNELS];
            if let Some(reader) = &mut reader {
                reader.read(&mut block);
                for sample in &mut block {
                    *sample = (*sample * span.clip.volume).clamp(-1.0, 1.0);
                }
            }
            if !sink(block) {
                return;
            }
            left -= count;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Media, Project};

    #[test]
    fn many_short_clips_do_not_drift() {
        let mut project = Project::default();
        let fps = Fps { num: 30000, den: 1001 };
        for _ in 0..500 {
            project.append(Media {
                path: "a.mp4".into(),
                duration: 0.3337,
                width: 2,
                height: 2,
                fps,
                has_audio: false,
                hdr: false,
                untagged_color: false,
            });
        }
        let frames = frame_count(&project.clips, fps) as f64 / fps.value();
        assert!((frames - project.total()).abs() < 1.0 / fps.value());
        let samples = sample_count(&project.clips, fps, 48000) as f64 / 48000.0;
        assert!((samples - frames).abs() < 1e-4);
    }
}
