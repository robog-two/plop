//! Development aid. With PLOP_SNAPSHOT set to a file path, the app draws its
//! own windows to PNG files through GPUI's offscreen renderer and quits. It
//! writes the document to that path, and a resting bubble, the open popover
//! and some frames in between to the same path with a suffix added. With
//! PLOP_APPEARANCE set to dark or light, it uses that appearance. It reads no
//! pixels from the screen.

use std::time::Duration;

use gpui::{App, Entity, WindowHandle};

use crate::bubbles::BubbleHub;
use crate::Root;

/// Saves a rendered window. The renderer returns premultiplied RGBA bytes, and the
/// transparent parts of a bubble are laid over the page color so they show.
fn save(mut image: image::RgbaImage, name: &str, backdrop: Option<[u8; 3]>) {
    for pixel in image.pixels_mut() {
        if let Some(b) = backdrop {
            let k = 255 - pixel.0[3] as u32;
            for (v, back) in pixel.0.iter_mut().zip(b) {
                *v = (*v as u32 + back as u32 * k / 255).min(255) as u8;
            }
            pixel.0[3] = 255;
        }
    }
    image.save(name).ok();
}

pub fn render(handle: WindowHandle<Root>, hub: Entity<BubbleHub>, cx: &mut App) {
    let Ok(path) = std::env::var("PLOP_SNAPSHOT") else { return };
    let backdrop = if std::env::var("PLOP_APPEARANCE").as_deref() == Ok("dark") { [0x1e, 0x1e, 0x1e] } else { [0xff, 0xff, 0xff] };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(1500)).await;
        cx.update(|cx| {
            if let Ok(Ok(image)) = handle.update(cx, |_, window, _| window.render_to_image()) {
                save(image, &path, None);
            }
            let bubble = hub.read(cx).bubbles[0].handle;
            if let Some(Ok(Ok(image))) = bubble.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                save(image, &format!("{path}.rest.png"), Some(backdrop));
            }
        });
        // Hold one bubble at moments of the change and draw each.
        for (name, p) in [("t25", 0.25), ("t45", 0.45), ("t65", 0.65), ("t85", 0.85), ("t99", 0.999), ("open", 1.0)] {
            cx.update(|cx| hub.update(cx, |h, cx| h.freeze(1, Some(p), cx)));
            cx.background_executor().timer(Duration::from_millis(400)).await;
            cx.update(|cx| {
                let view = hub.read(cx).bubbles[1].handle;
                if let Some(Ok(Ok(image))) = view.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                    save(image, &format!("{path}.{name}.png"), Some(backdrop));
                }
            });
        }
        // A long passage that fits the screen, and one with a long link in it.
        let sentence = "People who change their diet because of illness are often grouped with people who never drank a food, and this can make the food look harmful. ";
        let long: String = (0..9).map(|_| sentence).collect::<String>() + "See https://example.com/studies/coffee/long/path/with/many/parts/and/more/parts/until/it/is/wider/than/the/card?query=1 for the data.";
        for (name, title, text) in [
            ("long", "Limits of observational research", long.as_str()),
            ("link", "A passage with a link", "Read https://example.com/studies/coffee/long/path/with/many/parts/and/more/parts/until/it/is/wider/than/the/card?query=1 for the data."),
        ] {
            cx.update(|cx| {
                hub.update(cx, |h, cx| {
                    h.set_sample(1, title, text, cx);
                    h.freeze(1, Some(1.0), cx);
                })
            });
            cx.background_executor().timer(Duration::from_millis(600)).await;
            cx.update(|cx| {
                let view = hub.read(cx).bubbles[1].handle;
                if let Some(Ok(Ok(image))) = view.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                    save(image, &format!("{path}.{name}.png"), Some(backdrop));
                }
            });
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}
