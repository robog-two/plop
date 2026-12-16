//! Development aid. With PLOP_SNAPSHOT set to a file path, the app draws its
//! own windows to PNG files through GPUI's offscreen renderer and quits. It
//! writes the document to that path, and a resting bubble, the open popover
//! and some frames in between to the same path with a suffix added. With
//! PLOP_APPEARANCE set to dark or light, it uses that appearance. It reads no
//! pixels from the screen.

use std::time::Duration;

use gpui::{App, Entity, WindowHandle};

use plop_app::bubbled::BubbledSet;
use plop_app::comments::CommentSet;

use crate::bubbles::{BubbleHub, CardKind};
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

pub const DEMO_STATUS: &str = "Reading 3 of 12 files";

/// With PLOP_SNAPSHOT_DEMO set, a yellow comment and a purple extracted bubble
/// are put on two paragraphs of the sample document.
pub fn demo_sets(comments: CommentSet, bubbled: BubbledSet) -> (CommentSet, BubbledSet) {
    if std::env::var("PLOP_SNAPSHOT_DEMO").is_err() {
        return (comments, bubbled);
    }
    let text = plop_app::tags::parse(plop_app::sample::DOCUMENT).vis;
    let at = |start: &str| text.find(start).unwrap_or(0);
    let (mut comments, mut bubbled) = (comments, bubbled);
    let c = at("Caffeine stays");
    comments.add(c..c + 8, "Is this the same study as the one in the introduction? Check the dates.", 0);
    let b = at("A cup is not a fixed");
    bubbled.add(b..b, "Idea: ask what a cup means in each study, then compare doses by milligrams of caffeine.", 0);
    if std::env::var("PLOP_SNAPSHOT_BUBBLED").is_ok() {
        let old = bubbled.add(b..b, "Open with the cost of a cup in minutes of sleep, not milligrams.", 0);
        bubbled.dismiss(old);
    }
    (comments, bubbled)
}

/// The demo: the document, one related-text bubble, the comment bubble and the
/// extracted bubble, each open.
fn render_demo(handle: WindowHandle<Root>, hub: Entity<BubbleHub>, path: String, backdrop: [u8; 3], cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(1500)).await;
        cx.update(|cx| {
            if let Ok(Ok(image)) = handle.update(cx, |_, window, _| window.render_to_image()) {
                save(image, &path, None);
            }
        });
        for (name, kind) in [("comment", Some(CardKind::Comment)), ("extracted", Some(CardKind::Idea)), ("related", None)] {
            let slot = cx.update(|cx| kind.map_or(Some(1), |k| hub.read(cx).card_slot(k)));
            let Some(slot) = slot else { continue };
            // PLOP_SNAPSHOT_SIDE=left or right draws the bubble on that side of the page.
            match std::env::var("PLOP_SNAPSHOT_SIDE").as_deref() {
                Ok("left") => cx.update(|cx| hub.update(cx, |h, cx| h.set_side(slot, plop_app::bubble_layout::Side::Left, cx))),
                Ok("right") => cx.update(|cx| hub.update(cx, |h, cx| h.set_side(slot, plop_app::bubble_layout::Side::Right, cx))),
                _ => {}
            }
            // Open, then minimized to the glass droplet, then part way between.
            for (suffix, p) in [("", 1.0), (".min", 0.0), (".mid", 0.3)] {
                cx.update(|cx| hub.update(cx, |h, cx| h.freeze(slot, Some(p), cx)));
                cx.background_executor().timer(Duration::from_millis(600)).await;
                cx.update(|cx| {
                    let view = hub.read(cx).bubbles[slot].handle;
                    if let Some(Ok(Ok(image))) = view.map(|h| h.update(cx, |_, window, _| window.render_to_image())) {
                        save(image, &format!("{path}.{name}{suffix}.png"), Some(backdrop));
                    }
                });
            }
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

pub fn render(handle: WindowHandle<Root>, hub: Entity<BubbleHub>, cx: &mut App) {
    let Ok(path) = std::env::var("PLOP_SNAPSHOT") else { return };
    if std::env::var("PLOP_SNAPSHOT_DEMO").is_ok() {
        let backdrop = if std::env::var("PLOP_APPEARANCE").as_deref() == Ok("dark") { [0x1e, 0x1e, 0x1e] } else { [0xff, 0xff, 0xff] };
        return render_demo(handle, hub, path, backdrop, cx);
    }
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

/// Runs the app without a display or a native window system, for systems other
/// than macOS: GPUI's test platform draws each window with its wgpu renderer
/// (a software Vulkan driver is enough) and its clock is moved on by hand.
#[cfg(not(target_os = "macos"))]
pub fn run_headless() {
    use std::sync::Arc;

    let text = Arc::new(gpui_renderer_wgpu::CosmicTextSystem::new("Inter"));
    let mut cx = gpui::HeadlessAppContext::with_platform(text, Arc::new(()), gpui_platform::current_headless_renderer);
    cx.update(|cx| {
        cx.bind_keys(crate::editor::key_bindings());
        cx.bind_keys(crate::comment_field::key_bindings());
        cx.bind_keys(crate::find_field::key_bindings());
        crate::bind_menu_shortcuts(cx);
        crate::open_document(cx, crate::Wanted::Launch);
    });
    // The snapshots take about ten seconds of the app's own time.
    for _ in 0..400 {
        cx.run_until_parked();
        if std::env::var("PLOP_SNAPSHOT_PROOF").is_ok() {
            // The checker runs on a thread of its own, in real time.
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.advance_clock(Duration::from_millis(50));
    }
    cx.run_until_parked();
}
