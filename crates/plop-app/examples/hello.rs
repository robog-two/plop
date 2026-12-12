use gpui::{prelude::*, px, rgb, size, App, Bounds, Context, Window, WindowBounds, WindowOptions};
use gpui_platform::application;

struct Hello;

impl Render for Hello {
    fn render(&mut self, _w: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        gpui::div()
            .size_full()
            .bg(rgb(0x303030))
            .text_color(rgb(0xffffff))
            .child("Hello")
    }
}

fn main() {
    application().run(|cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(300.), px(200.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| cx.new(|_| Hello),
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
