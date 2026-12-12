mod bubbles;
mod card;
mod editor;
mod glass;
#[cfg(all(test, feature = "snapshot"))]
mod key_events_check;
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
    actions, div, point, prelude::*, px, size, Action, App, Bounds, Context, Entity, ExternalPaths,
    FocusHandle, Focusable, KeyBinding, Role, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    WindowHandle, WindowOptions,
};
use gpui_platform::application;
use plop_app::links::file_name;
use plop_app::menu::{self, Command, Entry};
use plop_app::paths::{find_sample_package, sources_folder};
use plop_app::strings::{t, tf};
use theme::Theme;

actions!(plop, [Quit, Close, Minimize, Zoom, Save, Open, Export, Sources, Undo, Redo]);

pub struct Root {
    editor: Entity<Editor>,
    hub: Option<Entity<BubbleHub>>,
    status: Option<String>,
    package: PathBuf,
    focus: FocusHandle,
}

impl Root {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = Theme::current(window);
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
        // When the document closes, its bubbles close and document menu items switch off.
        cx.on_release(|root, cx| {
            if let Some(hub) = root.hub.take() {
                hub.update(cx, |h, _| h.close_all());
            }
            install_menus(cx, false);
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
        let theme = Theme::current(window);
        self.editor.update(cx, |e, _| e.theme = theme);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .font(plop_app::fonts::default_font())
            .text_color(theme.text)
            .on_action(cx.listener(|this, _: &Sources, _, cx| this.open_sources(cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.status = Some(tf("drop.file", &[("name", &file_name(path))]));
                    cx.notify();
                }
            }))
            // The title bar area. It is empty and keeps the window draggable, and
            // it keeps text clear of the close, minimize and zoom buttons.
            .child(div().h(px(TITLE_BAR_HEIGHT)).w_full().flex_shrink_0().window_control_area(WindowControlArea::Drag))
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

pub const TITLE_BAR_HEIGHT: f32 = 38.0;

fn action_for(command: Command) -> Box<dyn Action> {
    match command {
        Command::Quit => Box::new(Quit),
        Command::Close => Box::new(Close),
        Command::Minimize => Box::new(Minimize),
        Command::Zoom => Box::new(Zoom),
        Command::Save => Box::new(Save),
        Command::Open => Box::new(Open),
        Command::Export => Box::new(Export),
        Command::Sources => Box::new(Sources),
        Command::Undo => Box::new(Undo),
        Command::Redo => Box::new(Redo),
        Command::Cut => Box::new(editor::Cut),
        Command::Copy => Box::new(editor::Copy),
        Command::Paste => Box::new(editor::Paste),
        Command::SelectAll => Box::new(editor::SelectAll),
        Command::RevealCodes => Box::new(editor::RevealCodes),
    }
}

fn on_front_window(cx: &mut App, f: impl FnOnce(&mut Window)) {
    if let Some(window) = cx.active_window() {
        window.update(cx, |_, window, _| f(window)).ok();
    }
}

fn label(key: &str) -> String {
    if key == "menu.quit" {
        tf(key, &[("name", &t("app.name"))])
    } else {
        t(key)
    }
}

fn to_gpui(menu: &menu::Menu) -> gpui::Menu {
    let items = menu
        .entries
        .iter()
        .map(|entry| match entry {
            Entry::Separator => gpui::MenuItem::separator(),
            Entry::Submenu(m) => gpui::MenuItem::submenu(to_gpui(m)),
            Entry::Item(i) => gpui::MenuItem::Action {
                name: label(i.label).into(),
                action: action_for(i.command),
                os_action: None,
                checked: false,
                disabled: !i.enabled,
            },
        })
        .collect();
    gpui::Menu { name: label(menu.label).into(), items, disabled: !menu.enabled }
}

fn install_menus(cx: &mut App, document_open: bool) {
    let menus = menu::menus(menu::State { document_open });
    cx.set_menus(menus.iter().map(to_gpui).collect::<Vec<_>>());
}

fn bind_menu_shortcuts(cx: &mut App) {
    let menus = menu::menus(menu::State { document_open: true });
    let bindings: Vec<KeyBinding> = menus
        .iter()
        .flat_map(menu::items)
        .filter_map(|i| {
            let key = i.shortcut?;
            KeyBinding::load(key, action_for(i.command), None, false, None, cx).ok()
        })
        .collect();
    cx.bind_keys(bindings);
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
    snapshot::render(handle, hub.clone(), cx);
    if std::env::var("PLOP_SELFCHECK").is_ok() {
        selfcheck::run(handle, hub, cx);
    }
}

fn main() {
    application().run(|cx: &mut App| {
        cx.bind_keys(editor::key_bindings());
        bind_menu_shortcuts(cx);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Close, cx| on_front_window(cx, |w| w.remove_window()));
        cx.on_action(|_: &Minimize, cx| on_front_window(cx, |w| w.minimize_window()));
        cx.on_action(|_: &Zoom, cx| on_front_window(cx, |w| w.zoom_window()));
        install_menus(cx, true);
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
