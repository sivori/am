// SPDX-FileCopyrightText: 2026 sivori
//
// SPDX-License-Identifier: GPL-3.0-or-later

use eyre::Result;
use image::{RgbImage, imageops::FilterType};

use super::{
    Color, Palette, RESET,
    kitty::{self, ArtStyle},
};

/// Art is drawn `ART_COLS` cells wide and `ART_ROWS` cells tall. Each cell
/// holds two vertically-stacked pixels (`▀` with fg = top, bg = bottom), and
/// terminal cells are roughly twice as tall as they are wide, so a 16×8 cell
/// block shows a 16×16 pixel image that looks square.
pub const ART_COLS: usize = 16;
pub const ART_ROWS: usize = 8;

const UPPER_HALF: char = '▀';

/// Longest side of the image uploaded for kitty graphics: about twice the
/// art's on-screen size on a Retina display, and ~100 KB of PNG.
const KITTY_PIXELS: u32 = 320;

#[derive(Debug, Clone)]
pub struct Artwork {
    /// `ART_ROWS` pre-rendered lines, each exactly `ART_COLS` cells wide.
    pub lines: Vec<String>,
    pub palette: Palette,
    /// For kitty graphics: the image the `lines` refer to, to be sent to the
    /// terminal once the cover is accepted.
    pub upload: Option<Upload>,
}

#[derive(Debug, Clone)]
pub struct Upload {
    pub image_id: u32,
    /// The escape sequences that transmit the image.
    pub command: String,
}

impl Artwork {
    /// Decode PNG/JPEG bytes and pre-render them in `style` (`Kitty` or
    /// `Blocks`; `Auto` is treated as `Blocks`). CPU-bound: call from
    /// `spawn_blocking`.
    #[expect(clippy::cast_possible_truncation)]
    pub fn from_bytes(bytes: &[u8], style: ArtStyle) -> Result<Self> {
        let image = image::load_from_memory(bytes)?.to_rgb8();
        let thumb = image::imageops::resize(&image, 24, 24, FilterType::Triangle);
        let palette = pick_palette(&thumb);

        if style == ArtStyle::Kitty {
            let image_id = kitty::next_image_id();
            let scaled = image::DynamicImage::ImageRgb8(image).resize(
                KITTY_PIXELS,
                KITTY_PIXELS,
                FilterType::Lanczos3,
            );
            let mut png = Vec::new();
            scaled.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)?;

            return Ok(Self {
                lines: kitty::placeholder_lines(image_id, ART_COLS, ART_ROWS),
                palette,
                upload: Some(Upload {
                    image_id,
                    command: kitty::transmit(image_id, &png, ART_COLS, ART_ROWS),
                }),
            });
        }

        let cells = image::imageops::resize(
            &image,
            ART_COLS as u32,
            (ART_ROWS * 2) as u32,
            FilterType::Triangle,
        );

        Ok(Self {
            lines: render_half_blocks(&cells),
            palette,
            upload: None,
        })
    }
}

/// Two image rows per terminal line: `▀` painted with the top pixel as
/// foreground and the bottom pixel as background.
pub fn render_half_blocks(image: &RgbImage) -> Vec<String> {
    let (width, height) = image.dimensions();
    let pixel = |x: u32, y: u32| {
        let p = image.get_pixel(x, y.min(height - 1));
        Color(p[0], p[1], p[2])
    };

    (0..height)
        .step_by(2)
        .map(|y| {
            let mut line = String::new();
            for x in 0..width {
                line += &pixel(x, y).fg();
                line += &pixel(x, y + 1).bg();
                line.push(UPPER_HALF);
            }
            line += RESET;
            line
        })
        .collect()
}

/// Pick a two-colour gradient from the cover: its most vivid colour, plus
/// the most vivid colour with a clearly different hue (or a lighter tint of
/// the first, for near-monochrome covers). Both are brightened so the bars
/// stay visible on a dark terminal.
pub fn pick_palette(image: &RgbImage) -> Palette {
    let pixels: Vec<(Color, Hsv)> = image
        .pixels()
        .map(|p| {
            let c = Color(p[0], p[1], p[2]);
            (c, Hsv::from(c))
        })
        .collect();

    let vividness = |hsv: &Hsv| if hsv.v < 0.2 { 0.0 } else { hsv.s * hsv.v };

    let Some((primary, primary_hsv)) = pixels
        .iter()
        .max_by(|a, b| vividness(&a.1).total_cmp(&vividness(&b.1)))
        .copied()
    else {
        return Palette::DEFAULT;
    };

    // Greyscale cover: a gentle grey→white gradient reads better than an
    // arbitrary tint.
    if vividness(&primary_hsv) < 0.12 {
        return Palette {
            low: Color(120, 120, 130),
            high: Color(235, 235, 240),
        };
    }

    let secondary = pixels
        .iter()
        .filter(|(_, hsv)| hue_distance(hsv.h, primary_hsv.h) >= 45.0 && vividness(hsv) >= 0.15)
        .max_by(|a, b| vividness(&a.1).total_cmp(&vividness(&b.1)))
        .map_or_else(|| primary.lerp(Color(255, 255, 255), 0.45), |(c, _)| *c);

    Palette {
        low: brighten(primary),
        high: brighten(secondary),
    }
}

/// Scale up so the brightest channel is at least ~170.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless
)]
fn brighten(c: Color) -> Color {
    let max = c.0.max(c.1).max(c.2);
    if max >= 170 || max == 0 {
        return c;
    }
    let k = 170.0 / max as f64;
    let scale = |v: u8| (v as f64 * k).round().min(255.0) as u8;
    Color(scale(c.0), scale(c.1), scale(c.2))
}

fn hue_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    d.min(360.0 - d)
}

#[derive(Debug, Clone, Copy)]
struct Hsv {
    h: f64,
    s: f64,
    v: f64,
}

impl From<Color> for Hsv {
    #[expect(clippy::cast_lossless, clippy::many_single_char_names)]
    fn from(Color(r, g, b): Color) -> Self {
        let (r, g, b) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;

        let h = if d == 0.0 {
            0.0
        } else if (max - r).abs() < f64::EPSILON {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if (max - g).abs() < f64::EPSILON {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };

        Self {
            h,
            s: if max == 0.0 { 0.0 } else { d / max },
            v: max,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn half_blocks_pair_rows_and_reset_each_line() {
        let mut img = RgbImage::new(2, 4);
        img.put_pixel(0, 0, Rgb([255, 0, 0]));
        img.put_pixel(0, 1, Rgb([0, 0, 255]));

        let lines = render_half_blocks(&img);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("\x1b[38;2;255;0;0m\x1b[48;2;0;0;255m▀"));
        assert!(lines.iter().all(|l| l.ends_with(RESET)));
        assert_eq!(lines[0].matches(UPPER_HALF).count(), 2);
    }

    #[test]
    fn decodes_real_png_to_fixed_size() {
        let mut png = Vec::new();
        RgbImage::from_pixel(40, 40, Rgb([200, 30, 30]))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();

        let art = Artwork::from_bytes(&png, ArtStyle::Blocks).unwrap();
        assert_eq!(art.lines.len(), ART_ROWS);
        assert!(
            art.lines
                .iter()
                .all(|l| l.matches(UPPER_HALF).count() == ART_COLS)
        );
        assert!(art.upload.is_none());
    }

    #[test]
    fn kitty_style_uploads_a_downscaled_png() {
        let mut jpeg = Vec::new();
        RgbImage::from_pixel(800, 800, Rgb([30, 120, 200]))
            .write_to(
                &mut std::io::Cursor::new(&mut jpeg),
                image::ImageFormat::Jpeg,
            )
            .unwrap();

        let art = Artwork::from_bytes(&jpeg, ArtStyle::Kitty).unwrap();
        let upload = art.upload.expect("kitty art carries an upload");
        assert_eq!(art.lines.len(), ART_ROWS);
        assert!(upload.command.starts_with(&format!(
            "\x1b_Ga=T,U=1,C=1,f=100,q=2,i={},c={ART_COLS},r={ART_ROWS},",
            upload.image_id
        )));
        // PNG magic, base64-encoded, right after the first header.
        assert!(upload.command.contains(";iVBORw0KGgo"));
    }

    #[test]
    fn palette_prefers_two_distinct_vivid_hues() {
        let mut img = RgbImage::from_pixel(4, 4, Rgb([20, 20, 20]));
        img.put_pixel(0, 0, Rgb([250, 40, 40])); // red
        img.put_pixel(1, 0, Rgb([240, 60, 50])); // near-identical red
        img.put_pixel(2, 0, Rgb([40, 180, 220])); // cyan, a little less vivid

        let p = pick_palette(&img);
        assert_eq!(p.low, Color(250, 40, 40));
        assert_eq!(p.high, Color(40, 180, 220));
    }

    #[test]
    fn greyscale_cover_gets_neutral_palette() {
        let img = RgbImage::from_pixel(4, 4, Rgb([128, 128, 128]));
        assert_eq!(pick_palette(&img).low, Color(120, 120, 130));
    }

    #[test]
    fn dark_colours_are_brightened() {
        assert_eq!(brighten(Color(85, 0, 0)), Color(170, 0, 0));
        assert_eq!(brighten(Color(200, 10, 10)), Color(200, 10, 10));
    }
}
