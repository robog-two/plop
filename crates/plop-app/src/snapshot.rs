//! Development aid. With PLOP_SNAPSHOT set to a file path, the app draws its
//! own windows to PNG files through GPUI's offscreen renderer and quits. It
//! writes the document to that path, and a resting and an open bubble to the
//! same path with .bubble.png and .card.png added. It reads no pixels from
//! the screen.

use std::time::Duration;

use gpui::{App, Entity, WindowHandle};

use crate::bubbles::BubbleHub;
use crate::Root;

/// Saves a rendered window. The renderer returns bytes in BGRA order.
fn save(mut image: image::RgbaImage, name: &str) {
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    image.save(name).ok();
}

pub fn render(handle: WindowHandle<Root>, hub: Entity<BubbleHub>, cx: &mut App) {
    let Ok(path) = std::env::var("PLOP_SNAPSHOT") else { return };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(1500)).await;
        cx.update(|cx| {
            if let Ok(Ok(image)) = handle.update(cx, |_, window, _| window.render_to_image()) {
                save(image, &path);
            }
            let bubble = hub.read(cx).bubbles[0].handle;
            if let Some(Ok(Ok(image))) = bubble.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                save(image, &format!("{path}.bubble.png"));
            }
        });
        // Open a bubble the way hovering does, give it a moment, then draw it.
        cx.update(|cx| hub.update(cx, |h, cx| h.set_hover(1, true, cx)));
        cx.background_executor().timer(Duration::from_millis(700)).await;
        cx.update(|cx| {
            let card = hub.read(cx).bubbles[1].handle;
            if let Some(Ok(Ok(image))) = card.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                save(image, &format!("{path}.card.png"));
            }
            cx.quit();
        });
    })
    .detach();
}
