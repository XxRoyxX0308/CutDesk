//! Puts pictures together into one frame: placed, turned, cropped, colored and see-through.
//! Preview, export and the handles on screen all use [`Place`], so they always agree.

use crate::model::{Clip, Look};
use crate::text;
use rayon::prelude::*;

/// RGBA, with colors already multiplied by alpha.
#[derive(Clone, Debug)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
    /// Every pixel is fully solid, which allows shortcuts.
    pub opaque: bool,
}

impl Picture {
    /// From ordinary RGBA, where colors are not yet multiplied by alpha.
    pub fn from_rgba(width: usize, height: usize, mut data: Vec<u8>, may_be_clear: bool) -> Picture {
        let opaque = !may_be_clear || data.par_chunks_exact(4).all(|p| p[3] == 255);
        if !opaque {
            data.par_chunks_exact_mut(4).for_each(|p| {
                let alpha = p[3] as u32;
                for c in &mut p[..3] {
                    *c = ((*c as u32 * alpha + 127) / 255) as u8;
                }
            });
        }
        Picture { width, height, data, opaque }
    }
}

/// Font size at scale 1, as a share of the frame's shorter side.
const TEXT_SIZE: f32 = 0.1;

fn text_em(canvas: (f32, f32)) -> f32 {
    canvas.0.min(canvas.1) * TEXT_SIZE
}

/// Longest line in em. Text wraps a little before it reaches the sides of the frame, unless
/// it was enlarged on purpose.
fn text_wrap(canvas: (f32, f32), scale: f32) -> f32 {
    canvas.0 * 0.92 / (text_em(canvas) * scale.min(1.0))
}

pub fn draw_text(clip: &Clip, canvas: (f32, f32)) -> Option<Picture> {
    let em = text_em(canvas) * clip.look.scale;
    Some(text::draw(clip.text()?, em, text_wrap(canvas, clip.look.scale)))
}

/// Where a clip sits in a frame, in pixels of that frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub center: (f32, f32),
    /// Before cropping.
    pub size: (f32, f32),
    /// Clockwise, in radians.
    pub angle: f32,
    crop: [f32; 4],
}

impl Place {
    pub fn new(clip: &Clip, canvas: (f32, f32)) -> Place {
        let look = &clip.look;
        let base = if let Some(style) = clip.text() {
            let em = text_em(canvas);
            let (width, height) = text::size(style, text_wrap(canvas, look.scale));
            (width * em, height * em)
        } else {
            let (width, height) =
                clip.media().map_or((1.0, 1.0), |m| (m.width as f32, m.height as f32));
            let fit = (canvas.0 / width).min(canvas.1 / height);
            (width * fit, height * fit)
        };
        Place {
            center: (canvas.0 * (0.5 + look.x), canvas.1 * (0.5 + look.y)),
            size: (base.0 * look.scale, base.1 * look.scale),
            angle: look.rotation.to_radians(),
            crop: look.crop,
        }
    }

    /// Upright pictures are lined up with whole pixels, so they stay perfectly sharp.
    fn snapped(mut self) -> Place {
        if self.angle == 0.0 {
            let size = (self.size.0.round().max(1.0), self.size.1.round().max(1.0));
            let left = (self.center.0 - self.size.0 / 2.0).round();
            let top = (self.center.1 - self.size.1 / 2.0).round();
            self.size = size;
            self.center = (left + size.0 / 2.0, top + size.1 / 2.0);
        }
        self
    }

    /// The part left after cropping, relative to the center and before turning:
    /// left, top, right, bottom.
    fn visible(&self) -> [f32; 4] {
        let (w, h) = self.size;
        [
            w * (self.crop[0] - 0.5),
            h * (self.crop[1] - 0.5),
            w * (0.5 - self.crop[2]),
            h * (0.5 - self.crop[3]),
        ]
    }

    /// Corners of the visible part: top left, top right, bottom right, bottom left.
    pub fn corners(&self) -> [(f32, f32); 4] {
        let [left, top, right, bottom] = self.visible();
        [(left, top), (right, top), (right, bottom), (left, bottom)].map(|p| self.to_frame(p))
    }

    fn to_frame(self, (x, y): (f32, f32)) -> (f32, f32) {
        let (sin, cos) = self.angle.sin_cos();
        (self.center.0 + x * cos - y * sin, self.center.1 + x * sin + y * cos)
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        let (sin, cos) = self.angle.sin_cos();
        let (dx, dy) = (x - self.center.0, y - self.center.1);
        let (x, y) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let [left, top, right, bottom] = self.visible();
        (left..=right).contains(&x) && (top..=bottom).contains(&y)
    }

    /// The size a video should be read at. `exact` gives the sharpest result. Otherwise the
    /// size is rounded up to a few fixed steps, so pictures can be reused while resizing.
    pub fn read_size(clip: &Clip, canvas: (f32, f32), exact: bool) -> (u32, u32) {
        let mut clip = clip.clone();
        let source = clip.media().map_or((1.0, 1.0), |m| (m.width as f32, m.height as f32));
        // Beyond this size, enlarging adds data but no detail.
        let limit = (source.0 / canvas.0).max(source.1 / canvas.1).max(1.0);
        let wanted = clip.look.scale.min(limit);
        clip.look.scale =
            if exact { wanted } else { 2f32.powf(wanted.log2().ceil()).min(limit).max(0.125) };
        let place = Place::new(&clip, canvas).snapped();
        (place.size.0.round().max(2.0) as u32, place.size.1.round().max(2.0) as u32)
    }

    pub fn covers(&self, canvas: (f32, f32)) -> bool {
        [(0.0, 0.0), (canvas.0, 0.0), (0.0, canvas.1), canvas].iter().all(|&(x, y)| {
            // Allow for rounding at the very edge.
            let toward = |v: f32, middle: f32| v + (middle - v).signum();
            self.contains(toward(x, canvas.0 / 2.0), toward(y, canvas.1 / 2.0))
        })
    }
}

/// The frame being put together. RGBA, always solid.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Canvas {
        let (width, height) = (width as usize, height as usize);
        Canvas { width, height, data: vec![255; width * height * 4] }
    }

    fn size(&self) -> (f32, f32) {
        (self.width as f32, self.height as f32)
    }

    pub fn fill(&mut self, [r, g, b]: [u8; 3]) {
        let color = [r, g, b, 255];
        self.data.par_chunks_exact_mut(self.width * 4).for_each(|row| {
            row.as_chunks_mut().0.fill(color);
        });
    }

    pub fn draw(&mut self, picture: &Picture, clip: &Clip, alpha: f32) {
        let look = &clip.look;
        let place = Place::new(clip, self.size()).snapped();
        let alpha = alpha * look.opacity;
        let [left, top, right, bottom] = place.visible();
        if alpha <= 0.0 || right <= left || bottom <= top {
            return;
        }
        let corners = place.corners();
        let range = |values: [f32; 4], limit: usize| {
            let low = values.into_iter().fold(f32::MAX, f32::min).floor().max(0.0) as usize;
            let high = values.into_iter().fold(f32::MIN, f32::max).ceil().max(0.0) as usize;
            low.min(limit)..high.min(limit)
        };
        let columns = range(corners.map(|c| c.0), self.width);
        let rows = range(corners.map(|c| c.1), self.height);
        if columns.is_empty() || rows.is_empty() {
            return;
        }

        let color = Color::new(look);
        let same_size =
            place.size.0 as usize == picture.width && place.size.1 as usize == picture.height;
        let plain = place.angle == 0.0
            && same_size
            && !look.flip_x
            && !look.flip_y
            && look.crop == [0.0; 4]
            && color.is_none()
            && alpha >= 1.0
            && picture.opaque;
        let stride = self.width * 4;
        let first_row = rows.start;
        let area = &mut self.data[rows.start * stride..rows.end * stride];

        if plain {
            let picture_left = (place.center.0 - place.size.0 / 2.0) as i64;
            let picture_top = (place.center.1 - place.size.1 / 2.0) as i64;
            area.par_chunks_exact_mut(stride).enumerate().for_each(|(i, row)| {
                let y = ((first_row + i) as i64 - picture_top) as usize;
                let x = (columns.start as i64 - picture_left) as usize;
                let from = (y * picture.width + x) * 4;
                let bytes = columns.len() * 4;
                row[columns.start * 4..][..bytes].copy_from_slice(&picture.data[from..][..bytes]);
            });
            return;
        }

        let (sin, cos) = place.angle.sin_cos();
        let (to_u, to_v) =
            (picture.width as f32 / place.size.0, picture.height as f32 / place.size.1);
        area.par_chunks_exact_mut(stride).enumerate().for_each(|(i, row)| {
            let dy = (first_row + i) as f32 + 0.5 - place.center.1;
            for column in columns.clone() {
                let dx = column as f32 + 0.5 - place.center.0;
                let (x, y) = (dx * cos + dy * sin, dy * cos - dx * sin);
                // Soft edges: how much of this pixel the picture covers.
                let cover = (x - left + 0.5).clamp(0.0, 1.0)
                    * (right - x + 0.5).clamp(0.0, 1.0)
                    * (y - top + 0.5).clamp(0.0, 1.0)
                    * (bottom - y + 0.5).clamp(0.0, 1.0);
                if cover <= 0.0 {
                    continue;
                }
                let x = if look.flip_x { -x } else { x };
                let y = if look.flip_y { -y } else { y };
                let mut pixel =
                    picture.sample((x + place.size.0 / 2.0) * to_u, (y + place.size.1 / 2.0) * to_v);
                if let Some(color) = &color {
                    color.apply(&mut pixel);
                }
                let strength = cover * alpha;
                let keep = 1.0 - pixel[3] / 255.0 * strength;
                for (out, new) in row[column * 4..][..3].iter_mut().zip(pixel) {
                    *out = (*out as f32 * keep + new * strength + 0.5) as u8;
                }
            }
        });
    }

    /// Covers the frame with a soft, darkened copy of `picture`.
    pub fn draw_blurred(&mut self, picture: &Picture, alpha: f32) {
        const COLUMNS: usize = 32;
        const DIM: f32 = 0.55;
        let (width, height) = self.size();
        let rows = ((COLUMNS as f32 * height / width).round() as usize).clamp(4, 96);
        // Shrink the middle part of the picture that has the shape of the frame.
        let (pw, ph) = (picture.width as f32, picture.height as f32);
        let fit = (pw / width).min(ph / height);
        let (part_w, part_h) = (width * fit, height * fit);
        let (left, top) = ((pw - part_w) / 2.0, (ph - part_h) / 2.0);
        const SAMPLES: usize = 6;
        let mut small: Vec<[f32; 3]> = (0..rows * COLUMNS)
            .into_par_iter()
            .map(|i| {
                let mut sum = [0.0; 3];
                for s in 0..SAMPLES * SAMPLES {
                    let part = |cell: usize, sub: usize, cells: usize| {
                        (cell as f32 + (sub as f32 + 0.5) / SAMPLES as f32) / cells as f32
                    };
                    let x = left + part_w * part(i % COLUMNS, s % SAMPLES, COLUMNS);
                    let y = top + part_h * part(i / COLUMNS, s / SAMPLES, rows);
                    let x = (x as usize).min(picture.width - 1);
                    let y = (y as usize).min(picture.height - 1);
                    let at = (y * picture.width + x) * 4;
                    for (sum, value) in sum.iter_mut().zip(&picture.data[at..at + 3]) {
                        *sum += *value as f32;
                    }
                }
                sum.map(|v| v / (SAMPLES * SAMPLES) as f32 * DIM)
            })
            .collect();
        for _ in 0..4 {
            let old = small.clone();
            for (i, out) in small.iter_mut().enumerate() {
                let (x, y) = ((i % COLUMNS) as i64, (i / COLUMNS) as i64);
                let mut sum = [0.0; 3];
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let x = (x + dx).clamp(0, COLUMNS as i64 - 1) as usize;
                        let y = (y + dy).clamp(0, rows as i64 - 1) as usize;
                        for (sum, value) in sum.iter_mut().zip(old[y * COLUMNS + x]) {
                            *sum += value / 9.0;
                        }
                    }
                }
                *out = sum;
            }
        }
        // Enlarge again, smoothly.
        self.data.par_chunks_exact_mut(self.width * 4).enumerate().for_each(|(y, row)| {
            let v = ((y as f32 + 0.5) / height * rows as f32 - 0.5).clamp(0.0, rows as f32 - 1.001);
            let (y0, fy) = (v as usize, smooth(v.fract()));
            for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let u = (x as f32 + 0.5) / width * COLUMNS as f32 - 0.5;
                let u = u.clamp(0.0, COLUMNS as f32 - 1.001);
                let (x0, fx) = (u as usize, smooth(u.fract()));
                for c in 0..3 {
                    let at = |x: usize, y: usize| small[y * COLUMNS + x][c];
                    let upper = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
                    let lower = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
                    let value = upper * (1.0 - fy) + lower * fy;
                    pixel[c] = (pixel[c] as f32 * (1.0 - alpha) + value * alpha + 0.5) as u8;
                }
            }
        });
    }

    /// Converts to the format video encoders take (BT.709, limited range).
    pub fn to_yuv420(&self, out: &mut Vec<u8>) {
        let (width, height) = (self.width, self.height);
        out.resize(width * height * 3 / 2, 0);
        let (luma, chroma) = out.split_at_mut(width * height);
        let (blue, red) = chroma.split_at_mut(width * height / 4);
        self.data
            .par_chunks_exact(width * 8)
            .zip(luma.par_chunks_exact_mut(width * 2))
            .zip(blue.par_chunks_exact_mut(width / 2))
            .zip(red.par_chunks_exact_mut(width / 2))
            .for_each(|(((rgba, luma), blue), red)| {
                for (pixel, y) in rgba.as_chunks::<4>().0.iter().zip(luma) {
                    let [r, g, b, _] = pixel.map(i32::from);
                    *y = ((11966 * r + 40254 * g + 4064 * b + (16 << 16) + 32768) >> 16) as u8;
                }
                let (upper, lower) = rgba.split_at(width * 4);
                let blocks = upper.as_chunks::<8>().0.iter().zip(lower.as_chunks::<8>().0);
                for (((a, b), u), v) in blocks.zip(blue).zip(red) {
                    let sum = |c: usize| {
                        a[c] as i32 + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32
                    };
                    let (r, g, b) = (sum(0), sum(1), sum(2));
                    let middle = (128 << 18) + (1 << 17);
                    *u = ((-6596 * r - 22189 * g + 28785 * b + middle) >> 18) as u8;
                    *v = ((28785 * r - 26145 * g - 2640 * b + middle) >> 18) as u8;
                }
            });
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

impl Picture {
    /// Color at a point between pixels, blended from the four around it.
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let (u, v) = (u - 0.5, v - 0.5);
        let (fu, fv) = (u - u.floor(), v - v.floor());
        let column = |x: f32| (x.max(0.0) as usize).min(self.width - 1);
        let row = |y: f32| (y.max(0.0) as usize).min(self.height - 1);
        let (x0, x1) = (column(u.floor()), column(u.floor() + 1.0));
        let (y0, y1) = (row(v.floor()), row(v.floor() + 1.0));
        let at = |x: usize, y: usize| &self.data[(y * self.width + x) * 4..][..4];
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        std::array::from_fn(|i| {
            let upper = a[i] as f32 * (1.0 - fu) + b[i] as f32 * fu;
            let lower = c[i] as f32 * (1.0 - fu) + d[i] as f32 * fu;
            upper * (1.0 - fv) + lower * fv
        })
    }
}

struct Color {
    add: f32,
    contrast: f32,
    saturation: f32,
}

impl Color {
    /// `None` if the colors stay as they are.
    fn new(look: &Look) -> Option<Color> {
        let unchanged = look.brightness == 0.0 && look.contrast == 0.0 && look.saturation == 0.0;
        (!unchanged).then_some(Color {
            add: look.brightness * 110.0,
            contrast: if look.contrast > 0.0 {
                1.0 + look.contrast * 1.5
            } else {
                1.0 + look.contrast * 0.8
            },
            saturation: if look.saturation > 0.0 {
                1.0 + look.saturation * 1.5
            } else {
                1.0 + look.saturation
            },
        })
    }

    fn apply(&self, pixel: &mut [f32; 4]) {
        // Colors are multiplied by alpha, so fixed amounts have to be as well.
        let alpha = pixel[3];
        let share = alpha / 255.0;
        let gray = 0.2126 * pixel[0] + 0.7152 * pixel[1] + 0.0722 * pixel[2];
        for value in &mut pixel[..3] {
            let v = gray + (*value - gray) * self.saturation;
            let v = (v - 128.0 * share) * self.contrast + (128.0 + self.add) * share;
            *value = v.clamp(0.0, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Content, Fps, Kind, Media, Project};

    /// A clip whose picture is red on the left half and blue on the right half.
    fn clip(width: u32, height: u32) -> (Clip, Picture) {
        let mut project = Project::default();
        project.append(Media {
            path: "a".into(),
            kind: Kind::Video,
            duration: 1.0,
            width,
            height,
            fps: Fps::PREVIEW,
            has_audio: false,
            hdr: false,
            untagged_color: false,
        });
        let data = (0..width * height)
            .flat_map(|i| if i % width < width / 2 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })
            .collect();
        (
            project.main.remove(0),
            Picture { width: width as usize, height: height as usize, data, opaque: true },
        )
    }

    fn at(canvas: &Canvas, x: usize, y: usize) -> [u8; 3] {
        let i = (y * canvas.width + x) * 4;
        canvas.data[i..i + 3].try_into().unwrap()
    }

    const RED: [u8; 3] = [255, 0, 0];
    const BLUE: [u8; 3] = [0, 0, 255];
    const WHITE: [u8; 3] = [255, 255, 255];

    fn draw(clip: &Clip, picture: &Picture) -> Canvas {
        let mut canvas = Canvas::new(200, 100);
        canvas.fill(WHITE);
        canvas.draw(picture, clip, 1.0);
        canvas
    }

    #[test]
    fn a_plain_clip_fills_a_frame_of_its_shape() {
        let (clip, picture) = clip(200, 100);
        let canvas = draw(&clip, &picture);
        assert_eq!((at(&canvas, 0, 0), at(&canvas, 199, 99)), (RED, BLUE));
        assert_eq!((at(&canvas, 99, 50), at(&canvas, 100, 50)), (RED, BLUE));
    }

    #[test]
    fn moving_and_resizing() {
        let (mut clip, picture) = clip(200, 100);
        clip.look.scale = 0.5;
        (clip.look.x, clip.look.y) = (0.25, 0.25);
        let canvas = draw(&clip, &picture);
        assert_eq!(at(&canvas, 99, 75), WHITE);
        assert_eq!((at(&canvas, 101, 75), at(&canvas, 198, 98)), (RED, BLUE));
        assert_eq!(at(&canvas, 150, 48), WHITE);
    }

    #[test]
    fn turning_is_clockwise() {
        let (mut clip, picture) = clip(200, 100);
        clip.look.scale = 0.4;
        clip.look.rotation = 90.0;
        let canvas = draw(&clip, &picture);
        // 80 x 40 upright on its side: the left half now points up.
        assert_eq!((at(&canvas, 100, 20), at(&canvas, 100, 80)), (RED, BLUE));
        assert_eq!((at(&canvas, 70, 50), at(&canvas, 130, 50)), (WHITE, WHITE));
    }

    #[test]
    fn mirror_crop_and_opacity() {
        let (mut clip, picture) = clip(200, 100);
        clip.look.flip_x = true;
        assert_eq!(at(&draw(&clip, &picture), 10, 50), BLUE);
        // Cropping hides a side as seen on screen, and nothing moves.
        clip.look.crop = [0.25, 0.0, 0.0, 0.0];
        let canvas = draw(&clip, &picture);
        assert_eq!((at(&canvas, 48, 50), at(&canvas, 52, 50)), (WHITE, BLUE));
        assert_eq!(at(&canvas, 150, 50), RED);
        clip.look.opacity = 0.5;
        assert_eq!(at(&draw(&clip, &picture), 150, 50), [255, 128, 128]);
    }

    #[test]
    fn colors_can_be_changed() {
        let (mut clip, picture) = clip(200, 100);
        clip.look.saturation = -1.0;
        let [r, g, b] = at(&draw(&clip, &picture), 10, 50);
        assert!(r == g && g == b && r > 30 && r < 80, "{r} {g} {b}");
        clip.look.brightness = 1.0;
        assert!(at(&draw(&clip, &picture), 10, 50)[0] > r + 80);
    }

    #[test]
    fn handles_agree_with_the_picture() {
        let (mut clip, picture) = clip(200, 100);
        clip.look.scale = 0.6;
        clip.look.rotation = 30.0;
        (clip.look.x, clip.look.y) = (0.1, -0.05);
        clip.look.crop = [0.1, 0.2, 0.0, 0.1];
        let canvas = draw(&clip, &picture);
        let place = Place::new(&clip, (200.0, 100.0));
        let mut wrong = 0;
        for y in 0..100 {
            for x in 0..200 {
                let inside = place.contains(x as f32 + 0.5, y as f32 + 0.5);
                wrong += (inside != (at(&canvas, x, y) != WHITE)) as u32;
            }
        }
        // Only soft edge pixels may differ.
        assert!(wrong < 250, "{wrong}");
    }

    #[test]
    fn yuv_of_known_colors() {
        for (rgb, expected) in [
            ([255, 255, 255], [235, 128, 128]),
            ([0, 0, 0], [16, 128, 128]),
            ([255, 0, 0], [63, 102, 240]),
        ] {
            let mut canvas = Canvas::new(4, 4);
            canvas.fill(rgb);
            let mut yuv = Vec::new();
            canvas.to_yuv420(&mut yuv);
            let got = [yuv[0], yuv[16], yuv[20]];
            for (a, b) in got.iter().zip(expected) {
                assert!(a.abs_diff(b) <= 1, "{rgb:?}: {got:?} is not {expected:?}");
            }
        }
    }

    #[test]
    fn see_through_text_lets_the_picture_show() {
        let (_, picture) = clip(200, 100);
        let mut project = Project::default();
        project.add_over(Content::Text(crate::model::TextStyle::new("I")), 0.0);
        let title = &project.over[0][0];
        let letters = draw_text(title, (200.0, 100.0)).unwrap();
        let mut canvas = Canvas::new(200, 100);
        let (base, _) = clip(200, 100);
        canvas.draw(&picture, &base, 1.0);
        canvas.draw(&letters, title, 1.0);
        assert_eq!(at(&canvas, 20, 50), RED);
        assert!(canvas.data.chunks(4).any(|p| p[1] > 200), "white letter");
    }
}
