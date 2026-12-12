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

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use bubbles::BubbleHub;
use editor::{Editor, EditorEvent};
use gpui::{
    actions, div, point, prelude::*, px, size, Action, App, Bounds, Context, Entity, ExternalPaths,
    FocusHandle, Focusable, KeyBinding, Role, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    PathPromptOptions, WindowHandle, WindowOptions,
};
use gpui_platform::application;
use plop_app::links::file_name;
use plop_app::menu::{self, Command, Entry};
use plop_app::paths::sources_folder;
use plop_app::session;
use plop_app::writer::{problem_text, Writer};
use plop_store::{Store, StoreError};
use plop_app::strings::{t, tf};
use theme::Theme;

actions!(plop, [Quit, Close, Minimize, Zoom, Save, Open, Export, Sources, Undo, Redo]);

pub struct Root {
    editor: Entity<Editor>,
    hub: Option<Entity<BubbleHub>>,
    status: Option<String>,
    /// The status line is showing a failed save, which a good save clears.
    save_failed: bool,
    package: PathBuf,
    support: PathBuf,
    /// None when nothing can be written, such as in the self check.
    writer: Option<Writer>,
    /// The text has changed since it was last sent to the writer.
    dirty: bool,
    edit_count: u64,
    pending: Vec<Receiver<Result<i64, StoreError>>>,
    shown_title: String,
    close_warned: bool,
    focus: FocusHandle,
}

/// What the app opens with.
struct Start {
    store: Option<Store>,
    package: PathBuf,
    text: String,
    status: Option<String>,
}

fn problem_status(key: &str, package: &Path, error: &StoreError) -> String {
    let name = session::display_name(package);
    tf(key, &[("name", &name), ("problem", &problem_text(error))])
}

fn start_document(support: &Path, explicit: Option<&str>) -> Start {
    let wanted = session::start_package(explicit, session::read_last(support), support);
    let mut status = None;
    let opened = if !wanted.exists() && session::is_untitled(&wanted, support) {
        Store::create(&wanted)
    } else {
        Store::open(&wanted)
    };
    let (store, package) = match opened {
        Ok(store) => (Ok(store), wanted),
        Err(error) => {
            // Nothing is changed on disk. A new untitled document takes over.
            status = Some(problem_status("open.start_failed", &wanted, &error));
            let fresh = session::fresh_untitled(support, |p| p.exists());
            (Store::create(&fresh), fresh)
        }
    };
    match store {
        Ok(store) => {
            let text = store.load_text().unwrap_or_default();
            session::write_last(support, &package).ok();
            Start { store: Some(store), package, text, status }
        }
        Err(error) => {
            let status = Some(tf("open.create_failed", &[("problem", &problem_text(&error))]));
            Start { store: None, package, text: String::new(), status }
        }
    }
}

fn sample_mode() -> bool {
    std::env::var("PLOP_SELFCHECK").is_ok() || std::env::var("PLOP_SNAPSHOT").is_ok()
}

impl Root {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = Theme::current(window);
        let support = session::support_dir(
            std::env::var(session::SUPPORT_ENV).ok().as_deref(),
            std::env::var_os("HOME").map(PathBuf::from).as_deref(),
        );
        let explicit = std::env::var("PLOP_DOCUMENT").ok();
        let start = if sample_mode() {
            // The sample document and its bubbles are only for the self check
            // and the snapshots. Nothing is written.
            let package = session::start_package(explicit.as_deref(), None, &support);
            Start { store: None, package, text: plop_app::sample::DOCUMENT.to_string(), status: None }
        } else {
            start_document(&support, explicit.as_deref())
        };
        let editor = cx.new(|cx| Editor::new(&start.text, theme, cx));
        window.focus(&editor.focus_handle(cx), cx);
        cx.subscribe_in(&editor, window, |this, _, event: &EditorEvent, _, cx| {
            if matches!(event, EditorEvent::Key) {
                this.edited(cx);
            }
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
        // Links dropped from a browser arrive through the platform code. The
        // same loop collects the answers of saves running on the writer thread.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            for link in platform::take_dropped_links() {
                this.update(cx, |this, cx| {
                    this.status = Some(tf("drop.link", &[("url", &link)]));
                    this.save_failed = false;
                    cx.notify();
                })
                .ok();
            }
            this.update(cx, |this, cx| this.collect_saves(cx)).ok();
        })
        .detach();
        // The window closing, and the app quitting, write what is not yet on disk.
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |root, cx| {
                if root.flush(cx) || root.close_warned {
                    true
                } else {
                    // The first failed attempt keeps the window open so the
                    // message is seen. Closing again closes it.
                    root.close_warned = true;
                    false
                }
            })
            .unwrap_or(true)
        });
        cx.on_app_quit(|this, cx| {
            this.flush(cx);
            async {}
        })
        .detach();
        // When the document closes, its bubbles close and document menu items switch off.
        cx.on_release(|root, cx| {
            if let Some(writer) = root.writer.take() {
                if root.dirty {
                    writer.save(root.editor.read(cx).raw().to_string());
                }
                writer.close();
            }
            if let Some(hub) = root.hub.take() {
                hub.update(cx, |h, _| h.close_all());
            }
            install_menus(cx, false);
        })
        .detach();
        let writer = start.store.map(Writer::start);
        let save_failed = false;
        Root {
            editor,
            hub: None,
            status: start.status,
            save_failed,
            package: start.package,
            support,
            writer,
            dirty: false,
            edit_count: 0,
            pending: Vec::new(),
            shown_title: String::new(),
            close_warned: false,
            focus: cx.focus_handle(),
        }
    }

    fn title(&self) -> String {
        if session::is_untitled(&self.package, &self.support) {
            t("document.untitled")
        } else {
            session::display_name(&self.package)
        }
    }

    fn show_failure(&mut self, error: &StoreError, cx: &mut Context<Self>) {
        self.status = Some(problem_status("save.failed", &self.package, error));
        self.save_failed = true;
        cx.notify();
    }

    /// The text changed. A write follows one second after the last edit.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.edit_count += 1;
        self.close_warned = false;
        self.schedule_write(cx);
    }

    fn schedule_write(&self, cx: &mut Context<Self>) {
        let seen = self.edit_count;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AUTOSAVE_DELAY).await;
            this.update(cx, |this, cx| {
                if this.edit_count == seen {
                    this.send_text(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Hands the text to the writer thread without waiting for the disk.
    fn send_text(&mut self, cx: &mut Context<Self>) {
        if !self.dirty {
            return;
        }
        let Some(writer) = &self.writer else { return };
        let answer = writer.save(self.editor.read(cx).raw().to_string());
        self.pending.push(answer);
        self.dirty = false;
    }

    fn collect_saves(&mut self, cx: &mut Context<Self>) {
        let mut failure = None;
        let mut saved = false;
        self.pending.retain(|answer| match answer.try_recv() {
            Ok(Ok(_)) => {
                saved = true;
                false
            }
            Ok(Err(error)) => {
                failure = Some(error);
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        });
        if let Some(error) = failure {
            // The text stays in the window, and the write is tried again.
            self.dirty = true;
            self.show_failure(&error, cx);
            self.edit_count += 1;
            self.schedule_write(cx);
        } else if saved && self.save_failed && self.pending.is_empty() && !self.dirty {
            self.status = None;
            self.save_failed = false;
            cx.notify();
        }
    }

    /// Writes everything and waits for the disk. True when nothing is left unsaved.
    fn flush(&mut self, cx: &mut Context<Self>) -> bool {
        if self.writer.is_none() {
            return true;
        }
        for answer in std::mem::take(&mut self.pending) {
            if let Ok(Err(_)) = answer.recv() {
                self.dirty = true;
            }
        }
        self.send_text(cx);
        let mut ok = true;
        for answer in std::mem::take(&mut self.pending) {
            match answer.recv() {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => {
                    self.dirty = true;
                    self.show_failure(&error, cx);
                    ok = false;
                }
                Err(_) => {}
            }
        }
        if ok && self.save_failed {
            self.status = None;
            self.save_failed = false;
            cx.notify();
        }
        ok
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        if sample_mode() {
            return;
        }
        if self.writer.is_none() || session::is_untitled(&self.package, &self.support) {
            self.save_as(cx);
        } else {
            self.dirty = true;
            self.flush(cx);
        }
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let documents = home.join("Documents");
        let folder = if documents.is_dir() { documents } else { home };
        let suggested = format!("{}.plop", t("document.untitled"));
        let answer = cx.prompt_for_new_path(&folder, Some(&suggested));
        cx.spawn(async move |this, cx| {
            let chosen = match answer.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(_)) => {
                    this.update(cx, |this, cx| {
                        this.status = Some(t("save.panel_failed"));
                        this.save_failed = false;
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            this.update(cx, |this, cx| this.move_package(chosen, cx)).ok();
        })
        .detach();
    }

    fn move_failed(&mut self, target: &Path, error: &StoreError, cx: &mut Context<Self>) {
        self.status = Some(problem_status("save.move_failed", target, error));
        self.save_failed = true;
        cx.notify();
    }

    /// Moves the package to the place the writer chose, keeping the text.
    fn move_package(&mut self, chosen: PathBuf, cx: &mut Context<Self>) {
        let target = session::save_target(&chosen, chosen.exists(), plop_store::is_package(&chosen));
        if target.blocked {
            let error = StoreError::Exists(target.path.clone());
            self.move_failed(&target.path, &error, cx);
            return;
        }
        let text = self.editor.read(cx).raw().to_string();
        let Some(writer) = &self.writer else {
            // Nothing could be written before, so the package is made here.
            match Store::create(&target.path) {
                Ok(store) => {
                    let writer = Writer::start(store);
                    self.pending.push(writer.save(text));
                    self.writer = Some(writer);
                    self.dirty = false;
                    self.package = target.path;
                    session::write_last(&self.support, &self.package).ok();
                    self.status = None;
                    self.save_failed = false;
                    cx.notify();
                }
                Err(error) => self.move_failed(&target.path, &error, cx),
            }
            return;
        };
        self.pending.push(writer.save(text));
        self.dirty = false;
        let moved = writer.move_to(&target.path, target.replace);
        let path = target.path;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { moved.recv() }).await;
            this.update(cx, |this, cx| match result {
                Ok(Ok(())) => {
                    this.package = path;
                    session::write_last(&this.support, &this.package).ok();
                    this.status = None;
                    this.save_failed = false;
                    cx.notify();
                }
                Ok(Err(error)) => this.move_failed(&path, &error, cx),
                Err(_) => {}
            })
            .ok();
        })
        .detach();
    }

    fn open(&mut self, cx: &mut Context<Self>) {
        if sample_mode() {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            // A .plop is a folder, and the panel may treat it as a plain one.
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(t("file.open").into()),
        });
        cx.spawn(async move |this, cx| {
            let chosen = match answer.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) | Err(_) => None,
                Ok(Err(_)) => {
                    this.update(cx, |this, cx| {
                        this.status = Some(t("open.panel_failed"));
                        this.save_failed = false;
                        cx.notify();
                    })
                    .ok();
                    return;
                }
            };
            if let Some(path) = chosen {
                this.update(cx, |this, cx| this.open_package(path, cx)).ok();
            }
        })
        .detach();
    }

    fn open_package(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if path == self.package {
            return;
        }
        let opened = if plop_store::is_package(&path) {
            Store::open(&path)
        } else {
            Err(StoreError::NotAPackage(path.clone()))
        };
        let store = match opened {
            Ok(store) => store,
            Err(error) => {
                self.status = Some(problem_status("open.failed", &path, &error));
                self.save_failed = false;
                cx.notify();
                return;
            }
        };
        let text = match store.load_text() {
            Ok(text) => text,
            Err(error) => {
                self.status = Some(problem_status("open.failed", &path, &error));
                self.save_failed = false;
                cx.notify();
                return;
            }
        };
        // The current document goes to disk first. If that fails it stays open.
        if !self.flush(cx) {
            return;
        }
        if let Some(old) = self.writer.take() {
            old.close();
        }
        self.writer = Some(Writer::start(store));
        self.package = path;
        self.dirty = false;
        self.edit_count += 1;
        self.status = None;
        self.save_failed = false;
        session::write_last(&self.support, &self.package).ok();
        self.editor.update(cx, |e, cx| {
            e.set_raw(&text, cx);
            e.resend_anchors(cx);
        });
        cx.notify();
    }

    fn open_sources(&mut self, cx: &mut Context<Self>) {
        let folder = sources_folder(&self.package);
        if folder.is_dir() {
            cx.open_with_system(&folder);
        } else {
            self.status = Some(tf("source.open_failed", &[("path", &folder.display().to_string())]));
            self.save_failed = false;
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
        let title = self.title();
        if title != self.shown_title {
            window.set_window_title(&title);
            self.shown_title = title;
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .font(plop_app::fonts::default_font())
            .text_color(theme.text)
            .on_action(cx.listener(|this, _: &Sources, _, cx| this.open_sources(cx)))
            .on_action(cx.listener(|this, _: &Save, _, cx| this.save(cx)))
            .on_action(cx.listener(|this, _: &Open, _, cx| this.open(cx)))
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

const AUTOSAVE_DELAY: Duration = Duration::from_secs(1);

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
