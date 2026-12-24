//! Lays out and draws text, using the fonts that come with Windows.

use crate::compose::Picture;
use crate::model::{Backing, TextStyle};
use ab_glyph::{Font, FontVec, GlyphId, PxScale, point};
use rayon::prelude::*;
use std::sync::OnceLock;

// All lengths are in em: 1 is the font size.
const LINE: f32 = 1.3;
const BASELINE: f32 = 0.98;
const OUTLINE: f32 = 0.055;

/// Fonts to try in order for each letter: Latin, Chinese, Japanese, Korean, emoji, symbols.
fn fonts(bold: bool) -> &'static [FontVec] {
    static REGULAR: OnceLock<Vec<FontVec>> = OnceLock::new();
    static BOLD: OnceLock<Vec<FontVec>> = OnceLock::new();
    let load = |files: [&str; 6]| {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let folder = std::path::Path::new(&windows).join("Fonts");
        files
            .iter()
            .filter_map(|file| {
                let bytes = std::fs::read(folder.join(file)).ok()?;
                FontVec::try_from_vec_and_index(bytes, 0).ok()
            })
            .collect()
    };
    if bold {
        BOLD.get_or_init(|| load([
                "segoeuib.ttf",
                "msjhbd.ttc",
                "YuGothB.ttc",
                "malgunbd.ttf",
                "seguiemj.ttf",
                "seguisym.ttf",
            ]))
    } else {
        REGULAR.get_or_init(|| load([
                "segoeui.ttf",
                "msjh.ttc",
                "YuGothR.ttc",
                "malgun.ttf",
                "seguiemj.ttf",
                "seguisym.ttf",
            ]))
    }
}

/// A glyph and the font it comes from.
type Found = (usize, GlyphId);

struct Letter {
    font: usize,
    glyph: GlyphId,
    x: f32,
}

#[derive(Default)]
struct Line {
    letters: Vec<Letter>,
    width: f32,
}

struct Layout {
    lines: Vec<Line>,
    width: f32,
    /// Space around the letters: sides, top and bottom.
    margin: (f32, f32),
}

impl Layout {
    fn size(&self) -> (f32, f32) {
        (
            self.width + self.margin.0 * 2.0,
            self.lines.len() as f32 * LINE + self.margin.1 * 2.0,
        )
    }
}

/// Chinese and Japanese can break between any two letters.
fn breaks_anywhere(c: char) -> bool {
    ('\u{2E80}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FFEF}').contains(&c)
}

fn layout(style: &TextStyle, max_width: f32) -> Layout {
    let fonts = fonts(style.bold);
    let mut lines = Vec::new();
    for paragraph in style.text.split('\n') {
        // Letters with their widths; `None` for letters no font has.
        let letters: Vec<(char, Option<Found>, f32)> = paragraph
            .chars()
            .filter(|c| !c.is_control())
            .map(|c| {
                let found = fonts.iter().enumerate().find_map(|(i, font)| {
                    let glyph = font.glyph_id(c);
                    (glyph.0 != 0).then_some((i, glyph))
                });
                let width = found.map_or(0.0, |(i, glyph)| {
                    let em = fonts[i].units_per_em().unwrap_or(1000.0);
                    fonts[i].h_advance_unscaled(glyph) / em
                });
                (c, found, width)
            })
            .collect();
        let mut start = 0;
        loop {
            let mut width = 0.0;
            let mut end = start;
            let mut last_break = None;
            while end < letters.len() {
                let (c, _, advance) = letters[end];
                if width + advance > max_width && end > start && c != ' ' {
                    break;
                }
                width += advance;
                end += 1;
                let next_breaks = letters.get(end).is_some_and(|l| breaks_anywhere(l.0));
                if c == ' ' || breaks_anywhere(c) || next_breaks {
                    last_break = Some(end);
                }
            }
            if end < letters.len() {
                end = last_break.unwrap_or(end);
            }
            let mut line = Line::default();
            let mut x = 0.0;
            for &(c, found, advance) in &letters[start..end] {
                if let Some((font, glyph)) = found {
                    line.letters.push(Letter { font, glyph, x });
                }
                x += advance;
                if c != ' ' {
                    line.width = x;
                }
            }
            lines.push(line);
            start = end;
            if start >= letters.len() {
                break;
            }
        }
    }
    let width = lines.iter().map(|l| l.width).fold(0.6, f32::max);
    let margin = match style.backing {
        Backing::Box => (0.35, 0.12),
        _ => (OUTLINE * 2.0, OUTLINE),
    };
    Layout { lines, width, margin }
}

/// Width and height in em. Lines wrap at `max_width` em.
pub fn size(style: &TextStyle, max_width: f32) -> (f32, f32) {
    layout(style, max_width).size()
}

/// Draws the text with a font size of `em` pixels.
pub fn draw(style: &TextStyle, em: f32, max_width: f32) -> Picture {
    let layout = layout(style, max_width);
    let fonts = fonts(style.bold);
    let (width, height) = layout.size();
    let width = ((width * em).round() as usize).max(1);
    let height = ((height * em).round() as usize).max(1);

    let mut ink = vec![0f32; width * height];
    for (row, line) in layout.lines.iter().enumerate() {
        let left = layout.margin.0 + (layout.width - line.width) / 2.0;
        let y = (layout.margin.1 + row as f32 * LINE + BASELINE) * em;
        for letter in &line.letters {
            let font = &fonts[letter.font];
            let scale = em * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0);
            let glyph = letter
                .glyph
                .with_scale_and_position(PxScale::from(scale), point((left + letter.x) * em, y));
            let Some(outline) = font.outline_glyph(glyph) else { continue };
            let bounds = outline.px_bounds();
            outline.draw(|dx, dy, amount| {
                let x = bounds.min.x as i64 + dx as i64;
                let y = bounds.min.y as i64 + dy as i64;
                if (0..width as i64).contains(&x) && (0..height as i64).contains(&y) {
                    let spot = &mut ink[y as usize * width + x as usize];
                    *spot = (*spot + amount).min(1.0);
                }
            });
        }
    }

    let color = style.color.map(|c| c as f32);
    let is_light = color[0] * 0.3 + color[1] * 0.6 + color[2] * 0.1 > 110.0;
    let (back_color, box_strength) = if is_light { (0.0, 0.62) } else { (255.0, 0.8) };
    let back = match style.backing {
        Backing::None => None,
        Backing::Outline => Some(grow(&ink, width, em * OUTLINE)),
        Backing::Box => Some(vec![box_strength; width * height]),
    };

    let mut data = vec![0u8; width * height * 4];
    data.par_chunks_exact_mut(4).enumerate().for_each(|(i, pixel)| {
        let ink = ink[i];
        let behind = back.as_ref().map_or(0.0, |b| b[i]) * (1.0 - ink);
        for c in 0..3 {
            pixel[c] = (color[c] * ink + back_color * behind).round() as u8;
        }
        pixel[3] = ((ink + behind) * 255.0).round() as u8;
    });
    Picture { width, height, data, opaque: false }
}

/// Makes shapes thicker by `radius` pixels on all sides.
fn grow(ink: &[f32], width: usize, radius: f32) -> Vec<f32> {
    let reach = radius.ceil() as i64;
    let mut brush = Vec::new();
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let strength = radius + 0.5 - ((dx * dx + dy * dy) as f32).sqrt();
            if strength > 0.0 {
                brush.push((dx, dy, strength.min(1.0)));
            }
        }
    }
    let height = ink.len() / width;
    let mut grown = vec![0f32; ink.len()];
    grown.par_chunks_exact_mut(width).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            for &(dx, dy, strength) in &brush {
                let (sx, sy) = (x as i64 + dx, y as i64 + dy);
                if (0..width as i64).contains(&sx) && (0..height as i64).contains(&sy) {
                    *out = out.max(ink[sy as usize * width + sx as usize] * strength);
                }
            }
        }
    });
    grown
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str, max_width: f32) -> usize {
        layout(&TextStyle::new(text), max_width).lines.len()
    }

    #[test]
    fn long_text_wraps_between_words() {
        assert_eq!(lines("one two three", 100.0), 1);
        assert_eq!(lines("one two three", 4.0), 2);
        assert_eq!(lines("a\nb\n\nc", 100.0), 4);
        assert_eq!(lines("", 10.0), 1);
        // Chinese wraps anywhere, and a single long word is broken by force.
        assert_eq!(lines("\u{4F60}\u{597D}\u{4F60}\u{597D}\u{4F60}\u{597D}", 3.0), 2);
        assert_eq!(lines("aaaaaaaaaaaaaaaaaaaa", 3.0), 4);
    }

    #[test]
    fn drawn_size_matches_the_measured_size() {
        for backing in [Backing::None, Backing::Outline, Backing::Box] {
            let style = TextStyle { backing, ..TextStyle::new("Hello \u{4F60}\u{597D}") };
            let (width, height) = size(&style, 100.0);
            let picture = draw(&style, 40.0, 100.0);
            assert_eq!(picture.width, (width * 40.0).round() as usize);
            assert_eq!(picture.height, (height * 40.0).round() as usize);
            let solid = picture.data.chunks(4).filter(|p| p[0] > 200 && p[3] > 200).count();
            assert!(solid > 300, "letters are visible: {solid}");
        }
    }
}
