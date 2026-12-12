//! Development aid. With PLOP_SNAPSHOT set to a file path, the app draws its
//! own window to that PNG file through GPUI's offscreen renderer and quits.
//! It reads no pixels from the screen.

use std::time::Duration;

use gpui::{App, WindowHandle};

use crate::Root;

pub fn render(handle: WindowHandle<Root>, cx: &mut App) {
    let Ok(path) = std::env::var("PLOP_SNAPSHOT") else { return };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_millis(1500)).await;
        cx.update(|cx| {
            let result = handle.update(cx, |_, window, _| window.render_to_image());
            match result {
                Ok(Ok(image)) => {
                    image.save(&path).ok();
                }
                other => eprintln!("snapshot failed: {:?}", other.map(|r| r.map(|_| ()))),
            }
            cx.quit();
        });
    })
    .detach();
}
