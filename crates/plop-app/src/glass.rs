//! Text seen through glass. GPUI cannot bend its own text, so the passage is
//! drawn flat into a bitmap with AppKit, bent by the maps in lens.rs, and shown
//! as an image. Only our own text is touched. Nothing is read from the screen.

use std::ptr::null_mut;
use std::sync::Arc;

use gpui::RenderImage;
use image::{Frame, RgbaImage};
use objc2::rc::autoreleasepool;
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
use plop_app::lens;

/// A piece of text to draw, placed in points from the top left of the canvas.
pub struct Block<'a> {
    pub text: &'a str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub font_pt: f32,
    pub line_pt: f32,
    pub bold: bool,
    pub rgba: [f32; 4],
}

/// Flat text: premultiplied RGBA, top row first.
pub struct Flat {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

/// Draws the blocks onto a transparent canvas of `w_pt` by `h_pt` points.
pub fn rasterize(w_pt: f32, h_pt: f32, scale: f32, blocks: &[Block]) -> Option<Flat> {
    let (w, h) = ((w_pt * scale) as usize, (h_pt * scale) as usize);
    autoreleasepool(|_| unsafe {
        let rep: *mut AnyObject = msg_send![class!(NSBitmapImageRep), alloc];
        let space = NSString::from_str("NSDeviceRGBColorSpace");
        let rep: *mut AnyObject = msg_send![
            rep,
            initWithBitmapDataPlanes: null_mut::<*mut u8>(),
            pixelsWide: w as isize,
            pixelsHigh: h as isize,
            bitsPerSample: 8isize,
            samplesPerPixel: 4isize,
            hasAlpha: Bool::YES,
            isPlanar: Bool::NO,
            colorSpaceName: &*space,
            bytesPerRow: (w * 4) as isize,
            bitsPerPixel: 32isize
        ];
        if rep.is_null() {
            return None;
        }
        let data: *mut u8 = msg_send![rep, bitmapData];
        std::ptr::write_bytes(data, 0, w * h * 4);
        let context: *mut AnyObject = msg_send![class!(NSGraphicsContext), graphicsContextWithBitmapImageRep: rep];
        let _: () = msg_send![class!(NSGraphicsContext), saveGraphicsState];
        let _: () = msg_send![class!(NSGraphicsContext), setCurrentContext: context];

        for block in blocks {
            let size = (block.font_pt * scale) as f64;
            let weight: f64 = if block.bold { 0.3 } else { 0.0 };
            let font: *mut AnyObject = msg_send![class!(NSFont), systemFontOfSize: size, weight: weight];
            let [r, g, b, a] = block.rgba;
            let color: *mut AnyObject = msg_send![
                class!(NSColor),
                colorWithSRGBRed: r as f64, green: g as f64, blue: b as f64, alpha: a as f64
            ];
            let style: *mut AnyObject = msg_send![class!(NSMutableParagraphStyle), new];
            let line = (block.line_pt * scale) as f64;
            let _: () = msg_send![style, setMinimumLineHeight: line];
            let _: () = msg_send![style, setMaximumLineHeight: line];
            let font_key = NSString::from_str("NSFont");
            let color_key = NSString::from_str("NSColor");
            let style_key = NSString::from_str("NSParagraphStyle");
            let keys = objc2_foundation::NSArray::from_slice(&[&*font_key, &*color_key, &*style_key]);
            let values: [*mut AnyObject; 3] = [font, color, style];
            let values: *mut AnyObject = msg_send![class!(NSArray), arrayWithObjects: values.as_ptr(), count: 3usize];
            let attributes: *mut AnyObject = msg_send![class!(NSDictionary), dictionaryWithObjects: values, forKeys: &*keys];
            let text = NSString::from_str(block.text);
            // The canvas has its origin at the bottom left.
            let rect = NSRect::new(
                NSPoint::new((block.x * scale) as f64, (h as f32 - (block.y + block.h) * scale) as f64),
                NSSize::new((block.w * scale) as f64, (block.h * scale) as f64),
            );
            let _: () = msg_send![&*text, drawInRect: rect, withAttributes: attributes];
            let _: () = msg_send![style, release];
        }
        let _: () = msg_send![class!(NSGraphicsContext), restoreGraphicsState];
        let rgba = std::slice::from_raw_parts(data, w * h * 4).to_vec();
        let _: () = msg_send![rep, release];
        Some(Flat { w, h, rgba })
    })
}

impl Flat {
    /// Premultiplied colour at a position given in pixels, blended between
    /// the four nearest pixels. Outside the canvas it is transparent.
    fn sample(&self, x: f32, y: f32) -> [f32; 4] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let mut out = [0.0; 4];
        for (dx, dy, weight) in [(0, 0, (1.0 - fx) * (1.0 - fy)), (1, 0, fx * (1.0 - fy)), (0, 1, (1.0 - fx) * fy), (1, 1, fx * fy)] {
            let (px, py) = (x0 as i64 + dx, y0 as i64 + dy);
            if px < 0 || py < 0 || px >= self.w as i64 || py >= self.h as i64 {
                continue;
            }
            let at = (py as usize * self.w + px as usize) * 4;
            for c in 0..4 {
                out[c] += self.rgba[at + c] as f32 * weight;
            }
        }
        out
    }
}

/// Turns premultiplied RGBA floats into the BGRA bytes GPUI expects.
fn put(bgra: &mut [u8], at: usize, rgba: [f32; 4], coverage: f32) {
    bgra[at] = (rgba[2] * coverage).round().clamp(0.0, 255.0) as u8;
    bgra[at + 1] = (rgba[1] * coverage).round().clamp(0.0, 255.0) as u8;
    bgra[at + 2] = (rgba[0] * coverage).round().clamp(0.0, 255.0) as u8;
    bgra[at + 3] = (rgba[3] * coverage).round().clamp(0.0, 255.0) as u8;
}

/// Bends flat text into a round lens of `out` by `out` pixels. The flat text
/// is a square canvas; the lens reads from the circle inside it.
pub fn lens_bubble(flat: &Flat, out: usize) -> Vec<u8> {
    let mut bgra = vec![0u8; out * out * 4];
    let half = out as f32 / 2.0;
    for oy in 0..out {
        for ox in 0..out {
            let (x, y) = ((ox as f32 + 0.5 - half) / half, (oy as f32 + 0.5 - half) / half);
            let Some((sx, sy)) = lens::bubble_source(x, y) else { continue };
            // Fade over the last pixel so the rim is smooth.
            let coverage = ((1.0 - x.hypot(y)) * half).clamp(0.0, 1.0);
            let px = (sx * 0.5 + 0.5) * flat.w as f32;
            let py = (sy * 0.5 + 0.5) * flat.h as f32;
            put(&mut bgra, (oy * out + ox) * 4, flat.sample(px, py), coverage);
        }
    }
    bgra
}

/// Bends flat text for the open card, leaving its middle alone. The output has
/// the same size as the flat canvas.
pub fn lens_card(flat: &Flat, core: f32, squeeze: f32) -> Vec<u8> {
    let (w, h) = (flat.w, flat.h);
    let mut bgra = vec![0u8; w * h * 4];
    for oy in 0..h {
        for ox in 0..w {
            let tx = (ox as f32 + 0.5) / w as f32 * 2.0 - 1.0;
            let ty = (oy as f32 + 0.5) / h as f32 * 2.0 - 1.0;
            let sx = (lens::card_source(tx, core, squeeze) * 0.5 + 0.5) * w as f32;
            let sy = (lens::card_source(ty, core, squeeze) * 0.5 + 0.5) * h as f32;
            put(&mut bgra, (oy * w + ox) * 4, flat.sample(sx, sy), 1.0);
        }
    }
    bgra
}

pub fn to_image(bgra: Vec<u8>, w: usize, h: usize) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(w as u32, h as u32, bgra)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}
