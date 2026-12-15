//! Stand-in for glass.rs where AppKit is missing. It draws the same blocks of
//! text into a bitmap with fontdue, from Inter if the system has it, or else
//! DejaVu Sans. It exists so bubbles can be previewed offscreen on Linux. The
//! letter shapes, widths and spacing differ from the Avenir text on macOS, so
//! line breaks differ too. PLOP_PREVIEW_FONT can name a font file to use instead.

use std::sync::{Arc, OnceLock};

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use plop_app::fonts::Weight;
use plop_app::lens::Flat;

pub struct Block<'a> {
    pub text: &'a str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub font_pt: f32,
    pub line_pt: f32,
    pub weight: Weight,
    pub rgba: [f32; 4],
}

fn font(weight: Weight) -> Option<&'static fontdue::Font> {
    static FONTS: OnceLock<[Option<fontdue::Font>; 3]> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| {
        let load = |names: &[&str]| {
            let custom = std::env::var("PLOP_PREVIEW_FONT").ok();
            custom.iter().map(String::as_str).chain(names.iter().copied()).find_map(|path| {
                let bytes = std::fs::read(path).ok()?;
                fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).ok()
            })
        };
        [
            load(&["/usr/share/fonts/opentype/inter/Inter-Regular.otf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]),
            load(&["/usr/share/fonts/opentype/inter/Inter-Medium.otf", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"]),
            load(&["/usr/share/fonts/opentype/inter/Inter-Bold.otf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"]),
        ]
    });
    fonts[weight as usize].as_ref()
}

fn advance(font: &fontdue::Font, text: &str, px: f32) -> f32 {
    text.chars().map(|c| font.metrics(c, px).advance_width).sum()
}

pub fn text_width(text: &str, font_pt: f32, weight: Weight) -> f32 {
    font(weight).map_or(text.chars().count() as f32 * font_pt * 0.55, |f| advance(f, text, font_pt))
}

/// Breaks `text` into lines no wider than `width`, at spaces.
fn lines(font: &fontdue::Font, text: &str, px: f32, width: f32) -> Vec<String> {
    let mut out = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            if !line.is_empty() && advance(font, (line.clone() + word).trim_end(), px) > width {
                out.push(std::mem::take(&mut line));
            }
            line.push_str(word);
        }
        out.push(line);
    }
    out
}

pub fn rasterize(w_pt: f32, h_pt: f32, scale: f32, blocks: &[Block]) -> Option<Flat> {
    let (w, h) = ((w_pt * scale) as usize, (h_pt * scale) as usize);
    let mut rgba = vec![0u8; w * h * 4];
    for block in blocks {
        let font = font(block.weight)?;
        let px = block.font_pt * scale;
        let line_height = block.line_pt * scale;
        let metrics = font.horizontal_line_metrics(px)?;
        let [r, g, b, a] = block.rgba;
        for (n, line) in lines(font, block.text, px, block.w * scale).iter().enumerate() {
            let top = block.y * scale + n as f32 * line_height;
            if top > (block.y + block.h) * scale {
                break;
            }
            // The text sits in the middle of its line, as AppKit sets it.
            let baseline = top + (line_height - (metrics.ascent - metrics.descent)) / 2.0 + metrics.ascent;
            let mut pen = block.x * scale;
            for c in line.trim_end().chars() {
                let (m, coverage) = font.rasterize(c, px);
                let left = (pen + m.xmin as f32).round() as i64;
                let up = (baseline - m.height as f32 - m.ymin as f32).round() as i64;
                for row in 0..m.height {
                    for col in 0..m.width {
                        let (x, y) = (left + col as i64, up + row as i64);
                        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                            continue;
                        }
                        let cover = coverage[row * m.width + col] as f32 / 255.0 * a;
                        let at = (y as usize * w + x as usize) * 4;
                        // Premultiplied "over".
                        for (k, v) in [r, g, b].into_iter().enumerate() {
                            let back = rgba[at + k] as f32 / 255.0;
                            rgba[at + k] = ((v * cover + back * (1.0 - cover)) * 255.0).round() as u8;
                        }
                        let back = rgba[at + 3] as f32 / 255.0;
                        rgba[at + 3] = ((cover + back * (1.0 - cover)) * 255.0).round() as u8;
                    }
                }
                pen += m.advance_width;
            }
        }
    }
    Some(Flat { w, h, rgba })
}

pub fn to_image(bgra: Vec<u8>, w: usize, h: usize) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(w as u32, h as u32, bgra)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}
