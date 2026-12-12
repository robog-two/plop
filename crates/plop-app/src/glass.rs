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
use plop_app::fonts;
use plop_app::lens::Flat;

/// A piece of text to draw, placed in points from the top left of the canvas.
pub struct Block<'a> {
    pub text: &'a str,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub font_pt: f32,
    pub line_pt: f32,
    pub rgba: [f32; 4],
}

/// How tall `text` is when wrapped to `width_pt` in the default font at
/// `font_pt` with lines `line_pt` apart.
pub fn measure(text: &str, width_pt: f32, font_pt: f32, line_pt: f32, weight: fonts::Weight) -> f32 {
    autoreleasepool(|_| unsafe {
        let name = NSString::from_str(fonts::face_name(weight, false));
        let mut font: *mut AnyObject = msg_send![class!(NSFont), fontWithName: &*name, size: font_pt as f64];
        if font.is_null() {
            font = msg_send![class!(NSFont), systemFontOfSize: font_pt as f64];
        }
        let string = NSString::from_str(text);
        let font_key = NSString::from_str("NSFont");
        let keys = objc2_foundation::NSArray::from_slice(&[&*font_key]);
        let values: [*mut AnyObject; 1] = [font];
        let values: *mut AnyObject = msg_send![class!(NSArray), arrayWithObjects: values.as_ptr(), count: 1usize];
        let attributes: *mut AnyObject = msg_send![class!(NSDictionary), dictionaryWithObjects: values, forKeys: &*keys];
        // Options: uses line fragment origin (1) so the width is respected.
        let rect: NSRect = msg_send![&*string, boundingRectWithSize: NSSize::new(width_pt as f64, 100000.0), options: 1isize, attributes: attributes];
        let ascender: f64 = msg_send![font, ascender];
        let descender: f64 = msg_send![font, descender];
        let leading: f64 = msg_send![font, leading];
        let natural = (ascender - descender + leading).max(1.0) as f32;
        let lines = (rect.size.height as f32 / natural).round().max(1.0);
        lines * line_pt
    })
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
            let name = NSString::from_str(fonts::face_name(fonts::Weight::Regular, false));
            let mut font: *mut AnyObject = msg_send![class!(NSFont), fontWithName: &*name, size: size];
            if font.is_null() {
                font = msg_send![class!(NSFont), systemFontOfSize: size];
            }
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

pub fn to_image(bgra: Vec<u8>, w: usize, h: usize) -> Option<Arc<RenderImage>> {
    let image = RgbaImage::from_raw(w as u32, h as u32, bgra)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}
