mod decor_window;
mod editor;
#[cfg(feature = "snapshot")]
mod snapshot;
mod theme;

use editor::{Editor, EditorEvent};
use gpui::{
    div, prelude::*, px, size, App, Bounds, Context, Entity, Focusable, Window, WindowBounds, WindowHandle,
    WindowOptions, TitlebarOptions, point,
};
use gpui_platform::application;
use plop_app::strings::t;
use theme::Theme;

struct Root {
    editor: Entity<Editor>,
    status: Option<String>,
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        self.editor.update(cx, |e, _| e.theme = theme);
        let button = |label: String| {
            div().px_2().py_1().rounded_md().hover(move |s| s.bg(theme.button_hover)).child(label)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.text)
            .child(
                div()
                    .h(px(38.))
                    .pl(px(80.))
                    .pr_3()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_size(px(13.))
                    .child(button(t("toolbar.save")))
                    .child(button(t("toolbar.load")))
                    .child(button(t("toolbar.export")))
                    .child(button(t("toolbar.recents")))
                    .child(button(t("toolbar.sources"))),
            )
            .child(div().flex_1().px(px(72.)).pb_3().child(self.editor.clone()))
    }
}

/// Runs once the main window exists.
fn after_open(handle: WindowHandle<Root>, cx: &mut App) {
    decor_window::attach(handle, cx);
    #[cfg(feature = "snapshot")]
    snapshot::render(handle, cx);
    let _ = cx;
}

fn main() {
    application().run(|cx: &mut App| {
        cx.bind_keys(editor::key_bindings());
        let bounds = Bounds::centered(None, size(px(760.), px(620.)), cx);
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some(t("app.name").into()),
                        appears_transparent: true,
                        traffic_light_position: Some(point(px(14.), px(12.))),
                    }),
                    ..Default::default()
                },
                |window, cx| {
                    let theme = Theme::for_appearance(window.appearance());
                    let editor = cx.new(|cx| Editor::new(plop_app::sample::DOCUMENT, theme, cx));
                    window.focus(&editor.focus_handle(cx), cx);
                    cx.new(|cx| {
                        cx.subscribe_in(&editor, window, |_: &mut Root, _, _: &EditorEvent, _, _| {}).detach();
                        Root { editor, status: None }
                    })
                },
            );
        cx.spawn(async move |cx| {
            let handle = window.await?;
            cx.update(|cx| after_open(handle, cx));
            anyhow::Ok(())
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
