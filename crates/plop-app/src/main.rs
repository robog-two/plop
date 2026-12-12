mod bubbles;
mod editor;
mod platform;
mod selfcheck;
#[cfg(feature = "snapshot")]
mod snapshot;
mod theme;

use std::path::PathBuf;
use std::time::Duration;

use bubbles::BubbleHub;
use editor::{Editor, EditorEvent};
use gpui::{
    actions, div, font, point, prelude::*, px, size, App, Bounds, Context, Entity, ExternalPaths, FocusHandle,
    Focusable, Menu, MenuItem, Role, TitlebarOptions, Window, WindowBounds, WindowHandle, WindowOptions,
};
use gpui_platform::application;
use plop_app::links::file_name;
use plop_app::paths::{find_sample_package, sources_folder};
use plop_app::strings::{t, tf};
use theme::Theme;

actions!(plop, [Quit]);

pub struct Root {
    editor: Entity<Editor>,
    hub: Option<Entity<BubbleHub>>,
    status: Option<String>,
    package: PathBuf,
    focus: FocusHandle,
}

impl Root {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = Theme::for_appearance(window.appearance());
        let editor = cx.new(|cx| Editor::new(plop_app::sample::DOCUMENT, theme, cx));
        window.focus(&editor.focus_handle(cx), cx);
        cx.subscribe_in(&editor, window, |this, _, event: &EditorEvent, _, cx| {
            let Some(hub) = this.hub.clone() else { return };
            match event {
                EditorEvent::Key => hub.update(cx, |h, cx| h.key_pressed(cx)),
                EditorEvent::Anchors(anchors) => hub.update(cx, |h, cx| h.set_anchors(anchors.clone(), cx)),
            }
        })
        .detach();
        cx.observe_window_bounds(window, |this, _, cx| {
            if let Some(hub) = this.hub.clone() {
                hub.update(cx, |h, cx| h.apply(cx));
            }
        })
        .detach();
        // Links dropped from a browser arrive through the platform code.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            for link in platform::take_dropped_links() {
                this.update(cx, |this, cx| {
                    this.status = Some(tf("drop.link", &[("url", &link)]));
                    cx.notify();
                })
                .ok();
            }
        })
        .detach();
        let exe = std::env::current_exe().unwrap_or_default();
        let package = find_sample_package(
            std::env::var("PLOP_DOCUMENT").ok().as_deref(),
            &exe,
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").as_path(),
            |p| p.exists(),
        );
        Root { editor, hub: None, status: None, package, focus: cx.focus_handle() }
    }

    fn open_sources(&mut self, cx: &mut Context<Self>) {
        let folder = sources_folder(&self.package);
        if folder.is_dir() {
            cx.open_with_system(&folder);
        } else {
            self.status = Some(tf("source.open_failed", &[("path", &folder.display().to_string())]));
            cx.notify();
        }
    }
}

impl Focusable for Root {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        self.editor.update(cx, |e, _| e.theme = theme);
        let button = |id: &'static str, label: String| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label.clone())
                .px_2()
                .py_1()
                .rounded_md()
                .cursor_pointer()
                .hover(move |s| s.bg(theme.button_hover))
                .child(label)
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .font(font(".SystemUIFont"))
            .text_color(theme.text)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.status = Some(tf("drop.file", &[("name", &file_name(path))]));
                    cx.notify();
                }
            }))
            .child(
                div()
                    .id("toolbar")
                    .role(Role::Toolbar)
                    .aria_label(t("accessibility.toolbar"))
                    .h(px(38.))
                    .pl(px(80.))
                    .pr_3()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .text_size(px(13.))
                    .child(button("save", t("toolbar.save")))
                    .child(button("load", t("toolbar.load")))
                    .child(button("export", t("toolbar.export")))
                    .child(button("recents", t("toolbar.recents")))
                    .child(
                        button("sources", t("toolbar.sources")).on_click(cx.listener(|this, _, _, cx| this.open_sources(cx))),
                    ),
            )
            .child(
                div()
                    .id("document")
                    .role(Role::MultilineTextInput)
                    .aria_label(t("accessibility.document"))
                    .flex_1()
                    .min_h_0()
                    .px(px(72.))
                    .child(self.editor.clone()),
            )
            .children(self.status.clone().map(|text| {
                div().h(px(28.)).px(px(72.)).flex().items_center().text_size(px(12.)).text_color(theme.muted).child(text)
            }))
    }
}

/// Runs once the main window exists.
fn after_open(handle: WindowHandle<Root>, cx: &mut App) {
    if let Some(ns) = handle.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten() {
        platform::accept_dropped_links(ns);
    }
    let hub = BubbleHub::start(handle, cx);
    handle
        .update(cx, |root, _, cx| {
            root.hub = Some(hub.clone());
            root.editor.update(cx, |e, cx| e.resend_anchors(cx));
        })
        .ok();
    #[cfg(feature = "snapshot")]
    snapshot::render(handle, cx);
    if std::env::var("PLOP_SELFCHECK").is_ok() {
        selfcheck::run(handle, hub, cx);
    }
}

fn main() {
    application().run(|cx: &mut App| {
        cx.bind_keys(editor::key_bindings());
        cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus(vec![
            Menu::new(t("app.name")).items([MenuItem::action(tf("menu.quit", &[("name", &t("app.name"))]), Quit)]),
            Menu::new(t("menu.view")).items([MenuItem::action(t("menu.reveal_codes"), editor::RevealCodes)]),
        ]);
        let bounds = Bounds::centered(None, size(px(760.), px(620.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some(t("app.name").into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(14.), px(12.))),
                }),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| Root::new(window, cx)),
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
