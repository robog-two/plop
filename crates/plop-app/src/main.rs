mod bubble_cache;
mod bubbles;
mod card;
mod comment_field;
#[cfg(target_os = "macos")]
mod decor_window;
#[cfg(not(target_os = "macos"))]
#[path = "decor_window_other.rs"]
mod decor_window;
mod editor;
mod exporting;
mod field_keys;
mod find_field;
mod find_panel;
#[cfg(all(test, feature = "snapshot"))]
mod format_check;
#[cfg(target_os = "macos")]
mod glass;
#[cfg(not(target_os = "macos"))]
#[path = "glass_other.rs"]
mod glass;
mod history;
mod history_groups;
mod history_popup;
mod bubbled_popup;
mod resolved_popup;
mod update_popup;
#[cfg(all(test, feature = "snapshot"))]
mod key_events_check;
#[cfg(target_os = "macos")]
mod platform;
#[cfg(not(target_os = "macos"))]
#[path = "platform_other.rs"]
mod platform;
#[cfg(target_os = "macos")]
mod selfcheck;
#[cfg(feature = "snapshot")]
mod snapshot;
mod theme;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bubbles::BubbleHub;
use comment_field::{CommentField, FieldEvent, Kind as CommentKind};
use editor::{Editor, EditorEvent};
use gpui::{
    actions, div, point, prelude::*, px, size, Action, App, Bounds, Context, Entity, ExternalPaths,
    FocusHandle, Focusable, KeyBinding, Role, TitlebarOptions, Window, WindowBounds, WindowControlArea,
    PathPromptOptions, WindowHandle, WindowOptions, CursorStyle, MouseButton,
};
use gpui_platform::application;
use plop_app::export::file::Kind;
use plop_app::bubbled::{self, BubbledSet};
use plop_app::comments::{self, CommentSet};
use plop_app::links::file_name;
use plop_app::menu::{self, Command, Entry};
use plop_app::paths::sources_folder;
use plop_app::reopen::{reopen_action, DocumentWindow, ReopenAction};
use plop_app::related::{self, DocIndex, Model, ModelStatus};
use plop_app::typing::RETURN_DELAY;
use plop_index::db::ErrorKind;
use plop_index::Progress;
use plop_app::session;
use plop_app::writer::{problem_text, Writer};
use plop_store::{Store, StoreError};
use plop_app::strings::{t, tf};
use theme::Theme;

actions!(plop, [About, Quit, Close, Minimize, Zoom, Checkpoint, MoveTo, DocumentHistory, ResolvedComments, BubbledText, Open, ExportMarkdown, ExportPdf, ExportDocx, ExportOdt, CountCharacters, CountPages, CountWords, FindInDocument, Sources, Undo, Redo, AddComment, ReplyToComment, ResolveComment, ExtractToBubble, ToggleSpellingGrammar]);

/// A period belongs to this undo step and leaves no step open for the next key.
fn extend_typing(burst: &mut Option<(Instant, usize)>, span: Option<editor::TypingSpan>, now: Instant) -> bool {
    let previous = burst.take();
    let Some(span) = span else { return false };
    if !span.period {
        *burst = Some((now, span.end));
    }
    previous.is_some_and(|(last, caret)| span.start == caret && now - last < RETURN_DELAY)
}

pub struct Root {
    id: gpui::EntityId,
    editor: Entity<Editor>,
    /// This document's window, which link drops are matched to.
    ns_window: Option<platform::NsWindow>,
    hub: Option<Entity<BubbleHub>>,
    status: Option<String>,
    /// The status is a count message, which goes away on typing or after a while.
    count_notice: Option<plop_app::count::CountNotice>,
    /// The status line is showing a failed save, which a good save clears.
    save_failed: bool,
    package: PathBuf,
    support: PathBuf,
    /// None when nothing can be written, such as in the self check.
    writer: Option<Writer>,
    /// The text has changed since it was last sent to the writer.
    dirty: bool,
    edit_count: u64,
    burst: Option<(Instant, usize)>,
    history: Option<history_popup::HistoryPopup>,
    resolved: Option<resolved_popup::ResolvedPopup>,
    bubbled_popup: Option<bubbled_popup::BubbledPopup>,
    /// A newer release found at launch, until it is dismissed.
    update_notice: Option<update_popup::UpdateNotice>,
    update_fade: plop_app::transition::Transition,
    pending: Vec<Receiver<Result<i64, StoreError>>>,
    shown_title: String,
    close_warned: bool,
    focus: FocusHandle,
    /// The language model, loading in the background.
    model: Model,
    model_seen: bool,
    model_problem: Option<String>,
    /// The open document's indexer and searcher. None in the self check, when
    /// nothing could be written, and while a package is moving.
    index: Option<DocIndex>,
    moving: bool,
    anchors: editor::Anchors,
    // Only one worker per document measures text or runs the model at a time.
    search_worker: Arc<futures::lock::Mutex<card::LayoutCache>>,
    // Replacing this invalidates pending timers, worker jobs and replies.
    search_ticket: Arc<()>,
    last_key: Option<Instant>,
    /// The paragraphs of the last search, to see whether scrolling changed them.
    last_search: Option<Vec<usize>>,
    refresh_wanted: bool,
    last_refresh: Instant,
    index_status: Option<String>,
    indexing: related::InProgress,
    index_failures: Vec<String>,
    /// The document's comments, with the visible text their anchors were last
    /// adjusted against.
    comments: CommentSet,
    /// Takes the keys while a comment or a reply is being written. The bubble
    /// shows the text.
    field: Entity<CommentField>,
    /// The keys and text of the Find in Document panel, which keeps its text while closed.
    find: Entity<find_field::FindField>,
    find_open: bool,
    /// The replace field is open.
    find_replace: bool,
    /// Where the panel was drawn last (right, bottom, width), for outside clicks.
    find_right: f32,
    find_bottom: f32,
    find_width: f32,
    /// The matches of the search text in the visible text, and the one selected.
    find_matches: Vec<std::ops::Range<usize>>,
    find_current: Option<usize>,
    find_fade: plop_app::transition::Transition,
    comment_text: String,
    /// The comments changed and are not yet in the package.
    comments_dirty: bool,
    /// Words the spell checker leaves alone in this document, kept in the package.
    dictionary: plop_app::dictionary::Dictionary,
    dictionary_dirty: bool,
    /// The bubbles extracted from the text, kept in the package like the comments.
    bubbled: BubbledSet,
    /// The extracted bubbles changed and are not yet in the package.
    bubbled_dirty: bool,
    /// Fades the status message and its glow in and out.
    status_fade: plop_app::transition::Transition,
    /// The message last shown, kept while it fades out.
    status_shown: String,
    /// Spelling and grammar checking: off for every document that opens.
    proof: plop_app::proofing::State,
    proof_worker: Option<plop_app::proof_worker::Worker>,
}

/// Which document a new window opens.
enum Wanted {
    /// What the app opens at launch: the last document, or the untitled one.
    Launch,
    /// A new blank document, from the Dock.
    Blank,
    /// A document that was already checked and opened.
    Prepared(Start),
    /// A blank document that explains why the wanted one did not open.
    Failed(String),
    /// A package chosen by `open_document`, with a message for the status line.
    At(PathBuf, Option<String>),
}

/// What the app opens with.
struct Start {
    store: Option<Store>,
    package: PathBuf,
    text: String,
    status: Option<String>,
}

/// Now, in seconds since 1970, as comments are dated.
fn unix_seconds() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

fn problem_status(key: &str, package: &Path, error: &StoreError) -> String {
    let name = session::display_name(package);
    tf(key, &[("name", &name), ("problem", &problem_text(error))])
}

/// True when an untitled package holds no text, no sources and no edits.
fn untitled_is_empty(path: &Path) -> bool {
    let Ok(store) = Store::open(path) else { return false };
    store.load_text().is_ok_and(|t| t.is_empty())
        && store.revision().is_ok_and(|r| r == 0)
        && std::fs::read_dir(store.sources_folder()).is_ok_and(|mut d| d.next().is_none())
}

/// Opens the package the system asked for, or says why it cannot be. Nothing
/// on disk changes when it cannot.
fn prepare_document(path: &Path, support: &Path) -> Result<Start, String> {
    let fail = |error: &StoreError| problem_status("open.failed", path, error);
    if !plop_app::opening::has_plop_ending(path) {
        return Err(fail(&StoreError::NotAPackage(path.to_path_buf())));
    }
    let store = Store::open(path).map_err(|e| fail(&e))?;
    let text = store.load_text().map_err(|e| fail(&e))?;
    session::write_last(support, path).ok();
    Ok(Start { store: Some(store), package: path.to_path_buf(), text, status: None })
}

/// The package a Dock reopen starts with. One that is open or on its way to
/// being open in another window is not free.
fn blank_choice(support: &Path, taken: &[PathBuf]) -> PathBuf {
    session::blank_package(support, |p| p.exists(), |p| {
        !taken.iter().any(|o| plop_app::opening::same_document(o, p)) && untitled_is_empty(p)
    })
}

fn start_document(support: &Path, wanted: PathBuf) -> Start {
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

fn index_open_failed(package: &Path, error: &plop_index::IndexError) -> String {
    tf("source.index_failed", &[("name", &session::display_name(package)), ("detail", &error.to_string())])
}

/// Says in plain words why a file could not be added.
fn failure_text(error: &ErrorKind, name: &str) -> String {
    match error {
        ErrorKind::Unsupported(ext) if ext.is_empty() => tf("source.unsupported_unknown", &[("name", name)]),
        ErrorKind::Unsupported(ext) => tf("source.unsupported", &[("extension", ext)]),
        ErrorKind::NoText => tf("source.no_text", &[("name", name)]),
        ErrorKind::Unreadable => tf("source.unreadable", &[("name", name)]),
        ErrorKind::Embed => tf("source.index_file_failed", &[("name", name)]),
        ErrorKind::Protected => tf("source.protected", &[("name", name)]),
        ErrorKind::Locked => tf("source.locked", &[("name", name)]),
        ErrorKind::TooLarge => tf("source.too_large", &[("name", name)]),
    }
}

/// Set once the launch check for a newer release has started.
struct UpdateChecked;
impl gpui::Global for UpdateChecked {}

fn sample_mode() -> bool {
    std::env::var("PLOP_SELFCHECK").is_ok() || std::env::var("PLOP_SNAPSHOT").is_ok()
}

impl Root {
    fn new(window: &mut Window, wanted: Wanted, cx: &mut Context<Self>) -> Self {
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
            #[allow(unused_mut)]
            let mut text = plop_app::sample::DOCUMENT.to_string();
            // Development snapshots can show the spelling and grammar squiggles.
            #[cfg(feature = "snapshot")]
            if std::env::var("PLOP_SNAPSHOT_PROOF").is_ok() {
                text.insert_str(0, "This sentance has a speling mistake and an grammar problem, and the paragraph is written long enough that it must wrap onto a second line so a squiggle can cross the wrap, with enviroment misspeled near the end of that line. Their going to the store, and we was happy about it.\n\n");
            }
            Start { store: None, package, text, status: None }
        } else {
            match wanted {
                Wanted::Prepared(start) => start,
                Wanted::At(package, message) => {
                    let mut start = start_document(&support, package);
                    start.status = message.or(start.status);
                    start
                }
                // open_document turns these into At before the window exists.
                Wanted::Launch | Wanted::Blank | Wanted::Failed(_) => start_document(&support, session::untitled_package(&support)),
            }
        };
        let editor = cx.new(|cx| Editor::new(&start.text, theme, cx));
        window.focus(&editor.focus_handle(cx), cx);
        cx.subscribe_in(&editor, window, |this, _, event: &EditorEvent, window, cx| {
            if let EditorEvent::Format(format) = event {
                // Only the front document decides what the menu shows.
                if window.is_window_active() {
                    install_menus(cx, true, *format);
                }
                return;
            }
            if matches!(event, EditorEvent::Key | EditorEvent::Extracted) {
                this.edited(cx);
                this.clear_count(true, cx);
            }
            if matches!(event, EditorEvent::Revealed) {
                this.refresh_find(cx);
                this.proof_changed(cx);
                return;
            }
            let Some(hub) = this.hub.clone() else { return };
            match event {
                EditorEvent::Key => hub.update(cx, |h, cx| h.key_pressed(cx)),
                // Nothing was typed, so the other bubbles stay as they are.
                EditorEvent::Extracted => {}
                EditorEvent::Anchors(anchors) => {
                    this.anchors = anchors.clone();
                    this.push_comments(cx);
                    hub.update(cx, |h, cx| h.set_anchors(anchors.clone(), cx));
                    this.scrolled(cx);
                }
                EditorEvent::Format(_) | EditorEvent::Revealed => {}
            }
        })
        .detach();
        let field = cx.new(CommentField::new);
        cx.subscribe_in(&field, window, |this, _, event: &FieldEvent, window, cx| match event {
            FieldEvent::Changed => this.push_comments(cx),
            FieldEvent::Submit => this.end_draft(true, window, cx),
            FieldEvent::Cancel => this.end_draft(false, window, cx),
        })
        .detach();
        let find = cx.new(find_field::FindField::new);
        cx.subscribe_in(&find, window, |this, _, event: &find_field::FindEvent, window, cx| match event {
            find_field::FindEvent::Query => this.search_changed(window, cx),
            find_field::FindEvent::Redraw => cx.notify(),
            find_field::FindEvent::Step(way) => this.step_find(*way, window, cx),
            find_field::FindEvent::Replace => this.replace_current(window, cx),
            find_field::FindEvent::Switch => this.switch_find(window, cx),
            find_field::FindEvent::Close => this.close_find(window, cx),
        })
        .detach();
        // Clicking in the document while writing posts what was typed. Switching
        // to another app only takes the keyboard for a while, and the field waits.
        let field_focus = field.read(cx).focus().clone();
        cx.on_focus_out(&field_focus, window, |this, _, window, cx| {
            if window.is_window_active() {
                this.end_draft(true, window, cx);
            }
        })
        .detach();
        // Choices made with a caret only belong to this text, so leaving it drops them.
        let focus = editor.focus_handle(cx);
        cx.on_focus_out(&focus, window, |this, _, _, cx| this.editor.update(cx, |e, cx| e.lost_focus(cx))).detach();
        // When this window comes to the front the Format menu shows its text.
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let format = this.editor.read(cx).format();
                install_menus(cx, true, format);
            }
        })
        .detach();
        if window.is_window_active() {
            let format = editor.read(cx).format();
            install_menus(cx, true, format);
        }
        cx.observe_window_bounds(window, |this, _, cx| {
            if let Some(hub) = this.hub.clone() {
                hub.update(cx, |h, cx| h.apply(cx));
            }
        })
        .detach();
        // The first window asks, on another thread, whether a newer release exists.
        // It stays silent on any failure. Trial runs can turn the request off.
        if !sample_mode() && std::env::var_os("PLOP_NO_UPDATE_CHECK").is_none() && !cx.has_global::<UpdateChecked>() {
            cx.set_global(UpdateChecked);
            let found = update_popup::check_in_background();
            cx.spawn(async move |this, cx| {
                if let Ok(Some(release)) = found.await {
                    this.update(cx, |this, cx| this.show_update(release, cx)).ok();
                }
            })
            .detach();
        }
        // Links dropped from a browser arrive through the platform code. The
        // same loop collects the answers of saves running on the writer thread.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            for link in this.read_with(cx, |this, _| this.ns_window).ok().flatten().map(platform::take_dropped_links).unwrap_or_default() {
                this.update(cx, |this, cx| {
                    this.status = Some(tf("drop.link", &[("url", &link)]));
                    this.save_failed = false;
                    cx.notify();
                })
                .ok();
            }
            this.update(cx, |this, cx| {
                this.collect_saves(cx);
                this.collect_index(cx);
                this.save_comments(cx);
                this.save_bubbled(cx);
                this.save_dictionary(cx);
            })
            .ok();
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
            // Quitting waits for the indexer, so the database is closed properly.
            drop(this.close_index(cx));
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
                hub.update(cx, |h, _| {
                    h.set_searcher(None);
                    h.close_all();
                });
            }
            if let Some(index) = root.index.take() {
                index.close_in_background();
            }
            // Other documents keep their menu items and bubbles.
            let id = root.id;
            let left = cx.update_global(|docs: &mut Documents, _| {
                docs.0.retain(|d| d.id != id);
                !docs.0.is_empty()
            });
            let format = if left { front_format(cx) } else { menu::Format::default() };
            install_menus(cx, left, format);
        })
        .detach();
        let writer = start.store.map(Writer::start);
        let comments = if writer.is_some() && !sample_mode() { comments::load(&start.package) } else { CommentSet::new() };
        let dictionary = if writer.is_some() && !sample_mode() { plop_app::dictionary::load(&start.package) } else { Default::default() };
        editor.update(cx, |e, cx| e.set_dictionary(dictionary.clone(), cx));
        let bubbled = if writer.is_some() && !sample_mode() { bubbled::load(&start.package) } else { BubbledSet::new() };
        #[cfg(feature = "snapshot")]
        let (comments, bubbled) = snapshot::demo_sets(comments, bubbled);
        let comment_text = editor.read(cx).visible_text().to_string();
        let save_failed = false;
        // The model loads on its own thread, so the window opens at once.
        let model_dir = if sample_mode() {
            None
        } else {
            related::model_dir(std::env::current_exe().ok().as_deref(), std::env::current_dir().ok().as_deref())
        };
        // One model serves every document window.
        let model = match cx.try_global::<SharedModel>() {
            Some(shared) => shared.0.clone(),
            None => {
                let model = Model::load_in_background(model_dir);
                cx.set_global(SharedModel(model.clone()));
                model
            }
        };
        let mut status = start.status;
        #[cfg(feature = "snapshot")]
        if std::env::var("PLOP_SNAPSHOT_DEMO").is_ok() {
            status = Some(snapshot::DEMO_STATUS.to_string());
        }
        // Development snapshots can show the notice without asking the network.
        #[cfg(feature = "snapshot")]
        let update_notice = std::env::var("PLOP_SNAPSHOT_UPDATE").is_ok().then(|| {
            let url = plop_app::update::RELEASE_PREFIX.to_string() + "releases";
            update_popup::UpdateNotice::new(plop_app::update::Release { version: plop_app::update::Version(9, 9, 9), url }, cx)
        });
        #[cfg(not(feature = "snapshot"))]
        let update_notice = None;
        // A snapshot can also show the Bubbled Text panel.
        #[cfg(feature = "snapshot")]
        let bubbled_popup = std::env::var("PLOP_SNAPSHOT_BUBBLED").is_ok().then(|| bubbled_popup::BubbledPopup::new(&bubbled, cx.focus_handle()));
        #[cfg(not(feature = "snapshot"))]
        let bubbled_popup = None;
        let index = if writer.is_some() && !sample_mode() {
            match DocIndex::open(&start.package, &model) {
                Ok(index) => Some(index),
                Err(error) => {
                    status.get_or_insert_with(|| index_open_failed(&start.package, &error));
                    None
                }
            }
        } else {
            None
        };
        let mut root = Root {
            id: cx.entity_id(),
            ns_window: platform::ns_window(window),
            editor,
            hub: None,
            status,
            save_failed,
            package: start.package,
            support,
            writer,
            dirty: false,
            edit_count: 0,
            burst: None,
            history: None,
            resolved: None,
            bubbled_popup,
            update_notice,
            update_fade: Default::default(),
            pending: Vec::new(),
            shown_title: String::new(),
            close_warned: false,
            focus: cx.focus_handle(),
            model,
            model_seen: sample_mode(),
            model_problem: None,
            index,
            moving: false,
            anchors: editor::Anchors::default(),
            search_worker: Default::default(),
            search_ticket: Arc::new(()),
            last_key: None,
            last_search: None,
            refresh_wanted: true,
            last_refresh: Instant::now(),
            index_status: None,
            indexing: Default::default(),
            index_failures: Vec::new(),
            comments,
            field,
            find,
            find_open: false,
            find_replace: false,
            find_right: 0.0,
            find_bottom: 0.0,
            find_width: 0.0,
            find_matches: Vec::new(),
            find_current: None,
            find_fade: Default::default(),
            comment_text,
            comments_dirty: false,
            dictionary,
            dictionary_dirty: false,
            bubbled,
            bubbled_dirty: false,
            status_fade: Default::default(),
            status_shown: String::new(),
            proof: Default::default(),
            proof_worker: None,
            count_notice: None,
        };
        root.register(window.window_handle(), cx);
        #[cfg(feature = "snapshot")]
        if std::env::var("PLOP_SNAPSHOT_PROOF").is_ok() {
            root.toggle_proofing(cx);
        }
        // Development snapshots can show the Find panel: 1 for Find, 2 with Replace open.
        #[cfg(feature = "snapshot")]
        if let Ok(mode) = std::env::var("PLOP_SNAPSHOT_FIND") {
            root.find.update(cx, |f, _| f.set_texts("the", "that"));
            root.find_open = true;
            root.find_replace = mode == "2";
            root.refresh_find(cx);
        }
        root
    }

    /// Records this document's window and package for the whole app.
    fn register(&self, window: gpui::AnyWindowHandle, cx: &mut App) {
        let (id, package) = (self.id, self.package.clone());
        cx.update_global(|docs: &mut Documents, _| {
            match docs.0.iter_mut().find(|d| d.id == id) {
                Some(d) => d.package = package,
                None => docs.0.push(OpenDoc { id, window, package }),
            }
        });
    }

    /// Sets the package the window shows and tells the app.
    fn set_package(&mut self, package: PathBuf, cx: &mut Context<Self>) {
        self.package = package;
        let (id, package) = (self.id, self.package.clone());
        cx.update_global(|docs: &mut Documents, _| {
            if let Some(d) = docs.0.iter_mut().find(|d| d.id == id) {
                d.package = package;
            }
        });
    }

    /// What the status line says. A save or open problem comes first, then
    /// what the indexer is doing and what failed, then a model problem.
    fn status_line(&self) -> Option<String> {
        if let Some(text) = &self.status {
            return Some(text.clone());
        }
        let parts: Vec<String> = self.index_status.iter().chain(self.index_failures.iter()).cloned().collect();
        if parts.is_empty() {
            self.model_problem.clone()
        } else {
            Some(parts.join(". "))
        }
    }

    /// Gives the bubbles the searcher of the open document.
    fn attach_searcher(&mut self, cx: &mut Context<Self>) {
        let searcher = self.index.as_ref().map(|i| i.searcher());
        if let Some(hub) = self.hub.clone() {
            hub.update(cx, |h, _| h.set_searcher(searcher));
        }
        self.refresh_wanted = true;
    }

    /// Lets go of the document's indexer and searcher and empties the bubbles,
    /// so the package can be moved or another one opened. The caller closes the
    /// index, which can take as long as a batch.
    #[must_use]
    fn close_index(&mut self, cx: &mut Context<Self>) -> Option<DocIndex> {
        self.search_ticket = Arc::new(());
        if let Some(hub) = self.hub.clone() {
            hub.update(cx, |h, cx| {
                h.set_searcher(None);
                h.clear(cx);
            });
        }
        self.index_status = None;
        self.indexing.clear();
        self.index_failures.clear();
        self.last_search = None;
        self.search_worker = Default::default();
        self.index.take()
    }

    /// Starts the indexer and searcher for the current package.
    fn start_index(&mut self, cx: &mut Context<Self>) {
        if sample_mode() || self.writer.is_none() || self.index.is_some() {
            return;
        }
        match DocIndex::open(&self.package, &self.model) {
            Ok(index) => {
                self.index = Some(index);
                self.attach_searcher(cx);
            }
            Err(error) => {
                self.status = Some(index_open_failed(&self.package, &error));
                self.save_failed = false;
                cx.notify();
            }
        }
    }

    /// Files were dropped on the window. Every one is added.
    fn add_sources(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(first) = paths.first() else { return };
        let name = file_name(first);
        self.index_failures.clear();
        match &self.index {
            Some(index) => {
                index.add_files(&paths);
                // Shown until the indexer says what it took.
                self.index_status = self.indexing.status().or_else(|| {
                    Some(match paths.len() {
                        1 => tf("source.indexing", &[("name", &name)]),
                        n => tf("source.indexing_many", &[("count", &n.to_string())]),
                    })
                });
            }
            None if self.moving => self.index_failures.push(tf("source.wait", &[("name", &name)])),
            None => self.index_failures.push(tf("source.no_document", &[("name", &name)])),
        }
        cx.notify();
    }

    /// Takes what the indexer reports, and starts a refresh of the bubbles when
    /// new passages are ready.
    fn collect_index(&mut self, cx: &mut Context<Self>) {
        let before = (self.index_status.clone(), self.index_failures.clone(), self.model_problem.clone());
        if !self.model_seen {
            match self.model.status() {
                ModelStatus::Loading => {}
                ModelStatus::Ready => {
                    self.model_seen = true;
                    self.refresh_wanted = true;
                }
                ModelStatus::Failed(why) => {
                    self.model_seen = true;
                    self.model_problem = Some(tf("model.failed", &[("detail", &why)]));
                }
            }
        }
        let reports = self.index.as_ref().map(|i| i.poll()).unwrap_or_default();
        for report in reports {
            match report {
                Progress::Queued { source_id, name } => {
                    self.indexing.queued(source_id, name);
                    self.index_status = self.indexing.status();
                }
                Progress::Duplicate { name } => self.fail_source(tf("source.duplicate", &[("name", &name)])),
                Progress::Scanning { source_id, name, done, total } => {
                    self.indexing.scanning(source_id, name, done, total);
                    self.index_status = self.indexing.status();
                }
                Progress::Extracted { source_id, .. } => {
                    if self.indexing.scanned(source_id) {
                        self.index_status = self.indexing.status();
                    }
                    self.refresh_wanted = true;
                }
                Progress::Embedded { .. } => self.refresh_wanted = true,
                // A source left the index: refresh now so its bubbles go.
                Progress::Removed { source_id, .. } => {
                    if self.indexing.gone(source_id) {
                        self.index_status = self.indexing.status();
                    }
                    self.refresh_wanted = true;
                    self.last_refresh = Instant::now().checked_sub(Duration::from_secs(2)).unwrap_or_else(Instant::now);
                }
                Progress::Failed { source_id, name, error } => {
                    if source_id.is_some_and(|id| self.indexing.gone(id)) {
                        self.index_status = self.indexing.status();
                    }
                    self.fail_source(failure_text(&error, &name));
                }
                Progress::EmbedFailed { detail } => self.fail_source(tf("source.embed_failed", &[("detail", &detail)])),
                Progress::Idle => {
                    self.indexing.clear();
                    self.index_status = None;
                    self.refresh_wanted = true;
                }
            }
        }
        let typing = self.last_key.is_some_and(|k| k.elapsed() < RETURN_DELAY + Duration::from_millis(150));
        if self.refresh_wanted && !typing && self.last_refresh.elapsed() >= Duration::from_millis(1500) && self.model_seen {
            self.refresh_wanted = false;
            self.last_refresh = Instant::now();
            self.last_search = None;
            self.schedule_search(Duration::from_millis(50), cx);
        }
        if before != (self.index_status.clone(), self.index_failures.clone(), self.model_problem.clone()) {
            cx.notify();
        }
    }

    fn fail_source(&mut self, text: String) {
        if !self.index_failures.contains(&text) {
            self.index_failures.push(text);
        }
    }

    // Edits invalidate last_search separately. Pixel-only scrolling needs
    // neither document text nor a new timer.
    fn visible_rows(&self) -> Vec<usize> {
        self.anchors.body_rows(self.anchors.visible.clone()).collect()
    }

    fn scrolled(&mut self, cx: &mut Context<Self>) {
        if self.index.is_none() {
            return;
        }
        let rows = self.visible_rows();
        if self.last_search.as_ref() == Some(&rows) {
            return;
        }
        self.last_search = Some(rows);
        let wait = self.last_key.map_or(Duration::ZERO, |k| (RETURN_DELAY + Duration::from_millis(50)).saturating_sub(k.elapsed()));
        self.schedule_search(wait.max(Duration::from_millis(8)), cx);
    }

    /// Looks for passages after `delay`, unless something newer is asked for
    /// or the text changes first.
    fn schedule_search(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.search_ticket = Arc::new(());
        let seen = Arc::downgrade(&self.search_ticket);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                if seen.strong_count() != 0 {
                    this.search(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Searches for the visible paragraphs off the interface thread and hands
    /// the answer to the bubbles, if it is still current.
    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(index) = &self.index else { return };
        if self.model.status() != ModelStatus::Ready {
            return;
        }
        let rows = self.visible_rows();
        let doc = self.editor.read(cx).document();
        self.last_search = Some(rows.clone());
        let seen = Arc::downgrade(&self.search_ticket);
        let searcher = index.searcher();
        let ticket = seen.clone();
        let worker = self.search_worker.clone();
        let task = cx.background_executor().spawn(async move {
            let mut layouts = worker.lock().await;
            let current = || ticket.strong_count() != 0;
            if !current() {
                return Ok(Vec::new());
            }
            let mut lines = doc.vis.split('\n').enumerate();
            let paragraphs = rows.iter().filter_map(|&row| {
                lines.find(|(i, _)| *i == row).map(|(i, text)| (i, text.to_owned()))
            }).collect();
            let paragraphs = related::worth_searching(paragraphs);
            let found = related::find_while_current(&searcher, &paragraphs, current)?;
            let mut prepared = Vec::new();
            for r in found {
                if !current() {
                    break;
                }
                let layout = layouts.get(&r.hit.source_title, &r.hit.text);
                prepared.push((r, layout));
            }
            Ok::<_, plop_index::IndexError>(prepared)
        });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            this.update(cx, |this, cx| {
                if seen.strong_count() == 0 {
                    return;
                }
                let (Ok(found), Some(hub)) = (found, this.hub.clone()) else {
                    this.last_search = None;
                    return;
                };
                hub.update(cx, |h, cx| h.set_related(found, cx));
            })
            .ok();
        })
        .detach();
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

    /// Drops the count message when the writer edited or it has been up long enough.
    fn clear_count(&mut self, edited: bool, cx: &mut Context<Self>) {
        let Some(notice) = &self.count_notice else { return };
        if notice.should_clear(self.status.as_deref(), bubbles::epoch_ms(), edited) {
            self.status = None;
            self.count_notice = None;
            cx.notify();
        }
    }

    /// Persist each edit, grouping contiguous typing until a period or pause.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.dirty = true;
        self.edit_count += 1;
        self.close_warned = false;
        let now = Instant::now();
        let extend = extend_typing(&mut self.burst, self.editor.read(cx).typing_span, now);
        self.send_text(extend, cx);
        self.sync_comments(cx);
        self.refresh_find(cx);
        self.proof_changed(cx);
        // Bubbles return one second after the last edit, with passages found
        // for the new text.
        self.last_key = Some(Instant::now());
        self.last_search = None;
        self.schedule_search(RETURN_DELAY + Duration::from_millis(50), cx);
    }

    /// The Spelling & Grammar Errors item in the View menu.
    fn toggle_proofing(&mut self, cx: &mut Context<Self>) {
        let on = self.proof.toggle();
        self.editor.update(cx, |e, cx| e.set_proofing(on, cx));
        if on {
            self.proof_worker = Some(plop_app::proof_worker::Worker::start());
            self.schedule_proof(Duration::ZERO, cx);
        } else {
            // Dropping the worker ends its thread and forgets what it found.
            self.proof_worker = None;
        }
        cx.notify();
    }

    /// The visible text changed. Checking waits for half a second of quiet.
    fn proof_changed(&mut self, cx: &mut Context<Self>) {
        if !self.proof.on {
            return;
        }
        self.proof.edited(Instant::now());
        if let Some(worker) = &self.proof_worker {
            worker.set_latest(self.proof.revision);
        }
        self.schedule_proof(plop_app::proofing::QUIET, cx);
    }

    /// Checks the text after `delay`, unless it changes again first, on the
    /// worker thread. Only an answer for the text as it still is gets drawn.
    fn schedule_proof(&mut self, delay: Duration, cx: &mut Context<Self>) {
        let revision = self.proof.revision;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let job = this
                .update(cx, |this, cx| {
                    let now = Instant::now();
                    if !this.proof.accepts(revision) || !plop_app::proofing::quiet_enough(this.proof.last_edit, now) {
                        return None;
                    }
                    let editor = this.editor.read(cx);
                    // Revealed codes are not the text to check.
                    if editor.document().reveal {
                        return None;
                    }
                    let doc = editor.document();
                    let paragraphs: Vec<_> = doc.paragraphs().into_iter().map(|p| p.vis).collect();
                    let pieces = plop_app::proofing::pieces(&doc.vis, &paragraphs);
                    this.proof_worker.as_ref().map(|w| w.check(revision, doc.vis.clone(), pieces))
                })
                .ok()
                .flatten();
            let Some(answer) = job else { return };
            let Ok(Some(marks)) = answer.await else { return };
            this.update(cx, |this, cx| {
                if this.proof.accepts(revision) {
                    this.editor.update(cx, |e, cx| e.set_proof_marks(marks, cx));
                }
            })
            .ok();
            // Once the caret's word is no longer held back, draw it too.
            cx.background_executor().timer(plop_app::proofing::CARET_HOLD).await;
            this.update(cx, |this, cx| {
                if this.proof.accepts(revision) {
                    this.editor.update(cx, |_, cx| cx.notify());
                }
            })
            .ok();
        })
        .detach();
    }

    /// Keeps the comments on their text after an edit, and shows them again
    /// beside the paragraphs they are now on.
    fn sync_comments(&mut self, cx: &mut Context<Self>) {
        let moved = self.editor.update(cx, |e, _| e.take_move());
        if self.editor.read(cx).visible_text() != self.comment_text {
            let now = self.editor.read(cx).visible_text().to_string();
            // A drag-move relocates the comments with the text, when it is
            // exactly what changed; anything else is read as one edit.
            let moved = moved.filter(|(src, to)| {
                src.end <= self.comment_text.len()
                    && self.comment_text.is_char_boundary(src.start)
                    && self.comment_text.is_char_boundary(src.end)
                    && {
                        let mut t = self.comment_text.clone();
                        let piece: String = t.drain(src.clone()).collect();
                        *to <= t.len() && t.is_char_boundary(*to) && {
                            t.insert_str(*to, &piece);
                            t == now
                        }
                    }
            });
            let before = self.comments.clone();
            let before_bubbled = self.bubbled.clone();
            if let Some((src, to)) = moved {
                self.comments.move_range(&src, to);
                self.bubbled.move_range(&src, to);
            } else {
                let (start, removed, inserted) = comments::edit_between(&self.comment_text, &now);
                self.comments.resolve_deleted(start, removed, unix_seconds());
                self.comments.apply_edit(start, removed, inserted);
                self.bubbled.apply_edit(start, removed, inserted);
            }
            if self.comments != before {
                self.comments_dirty = true;
            }
            if self.bubbled != before_bubbled {
                self.bubbled_dirty = true;
            }
            self.comment_text = now;
            // Quotes in the open Resolved Comments panel follow the text.
            self.refresh_resolved(cx);
        }
        self.push_comments(cx);
    }

    /// Hands the open comments to the bubbles, each with its paragraph, and
    /// their text to the editor to mark.
    fn push_comments(&self, cx: &mut Context<Self>) {
        let marks = self.comments.marks();
        self.editor.update(cx, |e, cx| e.set_comment_marks(marks, cx));
        let Some(hub) = self.hub.clone() else { return };
        let text = self.editor.read(cx).visible_text();
        let writing = self.field.read(cx).draft().map(|d| (d.id, d.kind == CommentKind::Reply, d.input.text().to_string(), d.input.cursor(), d.input.anchor()));
        let cards: Vec<bubbles::CommentCard> = self
            .comments
            .active()
            .into_iter()
            .map(|c| bubbles::CommentCard {
                kind: bubbles::CardKind::Comment,
                id: c.id,
                row: comments::row_of(text, c.anchor.start),
                body: c.body.clone(),
                replies: c.replies.iter().map(|r| r.body.clone()).collect(),
                draft: writing
                    .as_ref()
                    .filter(|(id, ..)| *id == c.id)
                    .map(|(_, reply, text, caret, anchor)| bubbles::DraftView { reply: *reply, text: text.clone(), caret: *caret, anchor: *anchor }),
            })
            .collect();
        // An extracted bubble sits beside the paragraph it was taken from.
        let ideas = self.bubbled.active().into_iter().map(|b| bubbles::CommentCard {
            kind: bubbles::CardKind::Idea,
            id: b.id,
            row: comments::row_of(text, b.anchor.start),
            body: b.text.clone(),
            replies: Vec::new(),
            draft: None,
        });
        let cards: Vec<bubbles::CommentCard> = cards.into_iter().chain(ideas).collect();
        hub.update(cx, |h, cx| h.set_comments(cards, cx));
    }

    /// Extract to Bubble: the selected text leaves the document, as one edit
    /// that can be undone, and becomes a bubble beside the spot it was at.
    /// The bubble is saved before the shorter text is.
    fn extract_to_bubble(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Anything being written is posted first, and may change the selection's offsets.
        self.end_draft(true, window, cx);
        // Spots are brought up to date before the edit, so only this edit moves them.
        self.sync_comments(cx);
        // Where the text is on screen, before it leaves, for the bubble to start from.
        let corner = self.editor.read(cx).selection_rect();
        let Some((at, text)) = self.editor.update(cx, |editor, cx| editor.take_selection(window, cx)) else { return };
        // The editor's own notice of the edit comes later. Moving the spots now
        // puts the new bubble after the edit, so the notice finds nothing to do.
        self.sync_comments(cx);
        let id = self.bubbled.add(at..at, &text, unix_seconds());
        self.bubbled_dirty = true;
        self.save_bubbled(cx);
        self.refresh_bubbled(cx);
        self.push_comments(cx);
        // The new bubble floats over from the text it was taken from.
        if let (Some(hub), Some((x, y, w, h))) = (self.hub.clone(), corner) {
            hub.update(cx, |h_, cx| h_.start_flight((bubbles::CardKind::Idea, id), plop_app::bubble_layout::Rect::new(x, y, w, h), cx));
        }
    }

    /// The Dismiss button of an extracted bubble. The bubble stays in the package.
    fn dismiss_bubbled(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.bubbled.dismiss(id) {
            self.bubbled_dirty = true;
            self.save_bubbled(cx);
        }
        self.refresh_bubbled(cx);
        self.push_comments(cx);
    }

    /// Writes the document's dictionary when it changed, as the comments are.
    /// True when nothing is left unsaved.
    fn save_dictionary(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.dictionary_dirty || self.writer.is_none() || self.moving {
            return !self.dictionary_dirty;
        }
        match plop_app::dictionary::save(&self.package, &self.dictionary) {
            Ok(()) => {
                self.dictionary_dirty = false;
                true
            }
            Err(error) => {
                self.show_failure(&StoreError::from(error), cx);
                false
            }
        }
    }

    /// Adds a word to the document's dictionary, or takes it out. Added words
    /// lose their squiggles at once. Removed words come back with a new check,
    /// which the worker answers from what it remembers.
    fn change_dictionary(&mut self, word: &str, add: bool, cx: &mut Context<Self>) {
        let changed = if add { self.dictionary.add(word) } else { self.dictionary.remove(word) };
        if !changed {
            return;
        }
        self.dictionary_dirty = true;
        self.save_dictionary(cx);
        let dictionary = self.dictionary.clone();
        self.editor.update(cx, |e, cx| e.set_dictionary(dictionary, cx));
        if !add && self.proof.on {
            self.proof.revision += 1;
            if let Some(worker) = &self.proof_worker {
                worker.set_latest(self.proof.revision);
            }
            self.schedule_proof(Duration::ZERO, cx);
        }
        cx.notify();
    }

    /// Writes the extracted bubbles when they changed, as the comments are.
    /// True when nothing is left unsaved.
    fn save_bubbled(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.bubbled_dirty || self.writer.is_none() || self.moving {
            return !self.bubbled_dirty;
        }
        match bubbled::save(&self.package, &self.bubbled) {
            Ok(()) => {
                self.bubbled_dirty = false;
                true
            }
            Err(error) => {
                self.show_failure(&StoreError::from(error), cx);
                false
            }
        }
    }

    /// Add Comment: a comment on the selected text, with its bubble open and
    /// the keys going to its text field.
    fn add_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Anything being written is posted first, and may change the selection's offsets.
        self.end_draft(true, window, cx);
        if self.editor.read(cx).is_revealed() {
            return;
        }
        let selection = self.editor.read(cx).selection();
        if selection.is_empty() {
            return;
        }
        self.sync_comments(cx);
        // The field would take the keys with no bubble to show them.
        let row = comments::row_of(self.editor.read(cx).visible_text(), selection.start);
        if !self.anchors.visible.contains(&row) {
            return;
        }
        let id = self.comments.add(selection, "", unix_seconds());
        self.field.update(cx, |field, cx| field.begin(id, CommentKind::New, window, cx));
        self.push_comments(cx);
    }

    /// The open comment the caret or selection is inside, for the Edit menu
    /// commands. None while codes are revealed, or when its bubble is not on
    /// screen to show a reply field. With several, the most recently created.
    fn comment_at_caret(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        // Anything being written is posted first, and may change the offsets.
        self.end_draft(true, window, cx);
        if self.editor.read(cx).is_revealed() {
            return None;
        }
        self.sync_comments(cx);
        let id = self.comments.at(&self.editor.read(cx).selection())?;
        let row = comments::row_of(self.editor.read(cx).visible_text(), self.comments.get(id)?.anchor.start);
        self.anchors.visible.contains(&row).then_some(id)
    }

    /// The Reply button of a comment bubble: a field for the reply opens below the replies.
    fn start_reply(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.end_draft(true, window, cx);
        if self.comments.get(id).map_or(true, |c| c.resolved) {
            return;
        }
        self.field.update(cx, |field, cx| field.begin(id, CommentKind::Reply, window, cx));
        self.push_comments(cx);
    }

    /// The Resolve button of a comment bubble. The comment stays in the set.
    fn resolve_comment(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.end_draft(true, window, cx);
        if self.comments.resolve(id, unix_seconds()) {
            self.comments_dirty = true;
            self.save_comments(cx);
        }
        // A panel that is open lists the comment just resolved.
        self.refresh_resolved(cx);
        self.push_comments(cx);
    }

    /// Ends what is being written. With `post` and some text it becomes the
    /// comment or the reply, and every change is saved. A new comment with no
    /// text is taken away again. The keys go back to the document unless the
    /// user already moved to something else.
    /// A press on the text of a comment being written, from its bubble.
    pub(crate) fn press_draft(&mut self, at: usize, clicks: usize, extend: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |f, cx| f.press(at, clicks, extend, window, cx));
    }

    pub(crate) fn drag_draft(&mut self, at: usize, cx: &mut Context<Self>) {
        self.field.update(cx, |f, cx| f.drag_to(at, cx));
    }

    pub(crate) fn release_draft(&mut self, cx: &mut Context<Self>) {
        if self.field.read(cx).dragging() {
            self.field.update(cx, |f, _| f.end_drag());
        }
    }

    fn end_draft(&mut self, post: bool, window: &mut Window, cx: &mut Context<Self>) {
        let had_keys = self.field.read(cx).focus().is_focused(window);
        let Some(draft) = self.field.update(cx, |field, cx| field.finish(cx)) else { return };
        let text = draft.input.text().trim().to_string();
        let post = post && !text.is_empty();
        let changed = match (draft.kind, post) {
            (CommentKind::New, true) => self.comments.set_body(draft.id, &text),
            (CommentKind::Reply, true) => self.comments.reply(draft.id, &text, unix_seconds()),
            // The empty comment was never written to the package, unless something else saved it.
            (CommentKind::New, false) => self.comments.delete(draft.id) && comments::comments_file(&self.package).exists(),
            (CommentKind::Reply, false) => false,
        };
        if had_keys {
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        if changed {
            self.comments_dirty = true;
            self.save_comments(cx);
        }
        self.push_comments(cx);
        cx.notify();
    }

    /// Writes the comments when they changed. A failure is shown like a failed
    /// save of the text and tried again. True when nothing is left unsaved.
    fn save_comments(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.comments_dirty || self.writer.is_none() || self.moving {
            return !self.comments_dirty;
        }
        match comments::save(&self.package, &self.comments) {
            Ok(()) => {
                self.comments_dirty = false;
                true
            }
            Err(error) => {
                self.show_failure(&StoreError::from(error), cx);
                false
            }
        }
    }

    fn schedule_retry(&self, cx: &mut Context<Self>) {
        let seen = self.edit_count;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETRY_DELAY).await;
            this.update(cx, |this, cx| {
                if this.edit_count == seen {
                    this.send_text(false, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Hands the text to the writer thread without waiting for the disk.
    fn send_text(&mut self, extend: bool, cx: &mut Context<Self>) {
        if !self.dirty {
            return;
        }
        let Some(writer) = &self.writer else { return };
        let answer = writer.edit(self.editor.read(cx).raw().to_string(), extend);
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
            Err(TryRecvError::Disconnected) => {
                failure = Some(plop_app::writer::disconnected());
                false
            }
        });
        if let Some(error) = failure {
            // The text stays in the window, and the write is tried again.
            self.dirty = true;
            self.show_failure(&error, cx);
            self.edit_count += 1;
            self.schedule_retry(cx);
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
            if !matches!(answer.recv(), Ok(Ok(_))) {
                self.dirty = true;
            }
        }
        self.send_text(false, cx);
        let mut ok = self.save_comments(cx);
        ok &= self.save_bubbled(cx);
        ok &= self.save_dictionary(cx);
        for answer in std::mem::take(&mut self.pending) {
            match answer.recv().unwrap_or_else(|_| Err(plop_app::writer::disconnected())) {
                Ok(_) => {}
                Err(error) => {
                    self.dirty = true;
                    self.show_failure(&error, cx);
                    ok = false;
                }
            }
        }
        if ok && self.save_failed {
            self.status = None;
            self.save_failed = false;
            cx.notify();
        }
        ok
    }

    fn prompt_move(&mut self, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let documents = home.join("Documents");
        let folder = if documents.is_dir() { documents } else { home };
        let suggested = format!("{}.plop", self.title());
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
        let mut closing = None;
        if self.writer.is_some() {
            // Nothing may hold plop.db open while the folder moves, so the
            // indexer stops and the connections close first. They start again
            // afterwards.
            closing = self.close_index(cx);
            self.moving = true;
        }
        let Some(writer) = &self.writer else {
            // Nothing could be written before, so the package is made here.
            match Store::create(&target.path) {
                Ok(store) => {
                    let writer = Writer::start(store);
                    self.pending.push(writer.save(text));
                    self.writer = Some(writer);
                    self.dirty = false;
                    self.set_package(target.path, cx);
                    session::write_last(&self.support, &self.package).ok();
                    self.status = None;
                    self.save_failed = false;
                    self.start_index(cx);
                    cx.notify();
                }
                Err(error) => self.move_failed(&target.path, &error, cx),
            }
            return;
        };
        self.pending.push(writer.save(text));
        self.dirty = false;
        // The writer thread waits for the index to close, not the window.
        if let Some(index) = closing {
            index.stop();
            writer.run(move || index.close());
        }
        let moved = writer.move_to(&target.path, target.replace);
        let path = target.path;
        cx.spawn(async move |this, cx| {
            let result = cx.background_executor().spawn(async move { moved.recv() }).await;
            this.update(cx, |this, cx| {
                this.moving = false;
                match result {
                    Ok(Ok(())) => {
                        this.set_package(path, cx);
                        session::write_last(&this.support, &this.package).ok();
                        this.status = None;
                        this.save_failed = false;
                        cx.notify();
                    }
                    Ok(Err(error)) => this.move_failed(&path, &error, cx),
                    Err(_) => {}
                }
                // At the new place when it moved, at the old one when it did not.
                this.start_index(cx);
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
        // A document open in another window is brought forward, not opened twice.
        let others = other_documents(self.id, cx);
        let paths: Vec<PathBuf> = others.iter().map(|(_, p)| p.clone()).collect();
        if plop_app::opening::same_document(&path, &self.package) || is_pending(&path, cx) {
            return;
        }
        if let plop_app::opening::OpenAction::Focus(i) = plop_app::opening::open_action(&path, &paths) {
            session::write_last(&self.support, &paths[i]).ok();
            bring_to_front(others[i].0, cx);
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
        // The old document's indexer finishes on a thread of its own. It has a
        // different database from the new one, so nothing waits for it.
        if let Some(index) = self.close_index(cx) {
            index.close_in_background();
        }
        if let Some(old) = self.writer.take() {
            old.close();
        }
        self.burst = None;
        self.history = None;
        self.resolved = None;
        self.bubbled_popup = None;
        self.writer = Some(Writer::start(store));
        self.set_package(path, cx);
        self.dirty = false;
        self.edit_count += 1;
        self.status = None;
        self.save_failed = false;
        session::write_last(&self.support, &self.package).ok();
        // Another document starts with checking off.
        self.proof.reset();
        self.proof_worker = None;
        self.editor.update(cx, |e, cx| {
            e.set_raw(&text, cx);
            e.resend_anchors(cx);
        });
        // Anything being written belonged to the old document.
        self.field.update(cx, |field, cx| field.finish(cx));
        self.comments = if self.writer.is_some() { comments::load(&self.package) } else { CommentSet::new() };
        self.comments_dirty = false;
        // So does the dictionary of words the spell checker leaves alone.
        self.dictionary = if self.writer.is_some() { plop_app::dictionary::load(&self.package) } else { Default::default() };
        self.dictionary_dirty = false;
        let dictionary = self.dictionary.clone();
        self.editor.update(cx, |e, cx| e.set_dictionary(dictionary, cx));
        // The extracted bubbles belong to the package too. Keeping the old
        // ones would write them into the new document.
        self.bubbled = if self.writer.is_some() { bubbled::load(&self.package) } else { BubbledSet::new() };
        self.bubbled_dirty = false;
        self.comment_text = self.editor.read(cx).visible_text().to_string();
        self.push_comments(cx);
        self.start_index(cx);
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

impl Root {
    /// The status message at the bottom center, over a soft glow. It floats
    /// above the text and never takes clicks. It is fixed to the bottom edge
    /// of the window, so scrolling the document never moves it.
    fn status_overlay(&mut self, theme: Theme, window: &mut Window) -> Option<gpui::AnyElement> {
        use plop_app::status_glow as glow;
        let line = self.status_line();
        let now = bubbles::epoch_ms();
        let reduce_motion = platform::reduce_motion();
        self.status_fade.retarget(now, line.is_some(), reduce_motion);
        if let Some(text) = &line {
            if *text != self.status_shown {
                self.status_shown = text.clone();
            }
        }
        let progress = self.status_fade.progress(now);
        if self.status_fade.active(now) {
            window.request_animation_frame();
        }
        if progress <= 0.0 && line.is_none() {
            self.status_shown.clear();
            return None;
        }
        let panel_open = self.history.is_some() || self.resolved.is_some() || self.bubbled_popup.is_some();
        let size = window.viewport_size();
        let window_width: f32 = size.width.into();
        // Side room for the message: 72 points, less in a narrow window so the text keeps its space.
        let status_pad = (0.1 * window_width).min(72.0);
        let text_width = glow::estimate_text_width(self.status_shown.chars().count());
        let layers = glow::crescent(window_width, text_width, platform::reduce_transparency());
        let outer = layers.first().map_or(glow::BAND_HEIGHT, |l| l.height - l.sink);
        let shapes = layers.into_iter().map(|l| {
            div()
                .absolute()
                .bottom(px(-l.sink))
                .left(px((window_width - l.width) / 2.0))
                .w(px(l.width))
                .h(px(l.height))
                .rounded(px(l.height / 2.0))
                .bg(theme.background.opacity(l.alpha))
        });
        Some(
            div()
                .absolute()
                .left_0()
                .bottom_0()
                .w_full()
                .h(px(outer.max(glow::BAND_HEIGHT + glow::TEXT_LIFT)))
                .opacity(progress)
                .child(div().absolute().inset_0().overflow_hidden().children(shapes))
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom(px(glow::TEXT_LIFT))
                        .w_full()
                        .px(px(status_pad))
                        .when(panel_open, |row| row.pr(px(history_popup::PANEL_WIDTH + 24.)))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_center()
                                .text_size(px(glow::FONT_SIZE))
                                .text_color(theme.text)
                                .child(self.status_shown.clone()),
                        ),
                )
                .into_any_element(),
        )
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
        let status = self.status_overlay(theme, window);
        let update_notice = self.update_popup(theme, window, cx);
        let find_panel = self.find_panel(theme, window, cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .font(plop_app::fonts::default_font())
            .text_color(theme.text)
            .on_action(cx.listener(|this, _: &Sources, _, cx| this.open_sources(cx)))
            .on_action(cx.listener(|this, _: &FindInDocument, window, cx| this.open_find(window, cx)))
            .relative()
            .capture_any_mouse_down(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| this.press_outside_find(event.position, window, cx)))
            .on_key_down(cx.listener(Self::update_escape))
            .on_action(cx.listener(|this, _: &MoveTo, _, cx| {
                if !sample_mode() && !this.moving { this.prompt_move(cx); }
            }))
            .on_action(cx.listener(|this, _: &AddComment, window, cx| this.add_comment(window, cx)))
            .on_action(cx.listener(|this, _: &ExtractToBubble, window, cx| this.extract_to_bubble(window, cx)))
            .on_action(cx.listener(|this, _: &ReplyToComment, window, cx| {
                if let Some(id) = this.comment_at_caret(window, cx) {
                    this.start_reply(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ResolveComment, window, cx| {
                if let Some(id) = this.comment_at_caret(window, cx) {
                    this.resolve_comment(id, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSpellingGrammar, _, cx| this.toggle_proofing(cx)))
            .on_action(cx.listener(|this, _: &Checkpoint, window, cx| this.checkpoint(window, cx)))
            .on_action(cx.listener(|this, _: &DocumentHistory, window, cx| this.show_history(window, cx)))
            .on_action(cx.listener(|this, _: &ResolvedComments, window, cx| this.show_resolved(window, cx)))
            .on_action(cx.listener(|this, _: &BubbledText, window, cx| this.show_bubbled(window, cx)))
            .on_action(cx.listener(|this, _: &Undo, window, cx| this.navigate(Store::undo, window, cx)))
            .on_action(cx.listener(|this, _: &Redo, window, cx| this.navigate(Store::redo, window, cx)))
            .on_action(cx.listener(|this, _: &Open, window, cx| {
                if this.history.is_some() { this.close_history(window, cx); }
                if this.resolved.is_some() { this.close_resolved(window, cx); }
                if this.bubbled_popup.is_some() { this.close_bubbled(window, cx); }
                this.open(cx);
            }))
            .on_action(cx.listener(|this, _: &ExportMarkdown, _, cx| this.export(Kind::Markdown, cx)))
            .on_action(cx.listener(|this, _: &ExportPdf, _, cx| this.export(Kind::Pdf, cx)))
            .on_action(cx.listener(|this, _: &ExportDocx, _, cx| this.export(Kind::Docx, cx)))
            .on_action(cx.listener(|this, _: &ExportOdt, _, cx| this.export(Kind::Odt, cx)))
            .on_action(cx.listener(|this, _: &CountCharacters, _, cx| this.show_count(plop_app::count::characters_message, plop_app::count::characters, cx)))
            .on_action(cx.listener(|this, _: &CountPages, _, cx| {
                this.show_count(plop_app::count::pages_message, |raw| plop_app::count::pages_estimate(raw, plop_app::export::pdf::Paper::current()), cx)
            }))
            .on_action(cx.listener(|this, _: &CountWords, _, cx| this.show_count(plop_app::count::words_message, plop_app::count::words, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.add_sources(paths.paths().to_vec(), cx)))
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
                    .when(self.history.is_some() || self.resolved.is_some() || self.bubbled_popup.is_some(), |doc| doc.pr(px(history_popup::PANEL_WIDTH + 24.)))
                    // Presses and scrolling are handled here and not on the editor,
                    // so the side margins select and scroll too.
                    .cursor(CursorStyle::IBeam)
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, event, window, cx| {
                        this.editor.update(cx, |editor, cx| editor.on_mouse_down(event, window, cx));
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, event, window, cx| {
                        this.editor.update(cx, |editor, cx| editor.on_context_click(event, window, cx));
                    }))
                    .on_scroll(cx.listener(|this, event, window, cx| {
                        this.editor.update(cx, |editor, cx| editor.on_scroll(event, window, cx));
                    }))
                    .child(self.editor.clone()),
            )
            .children(status)
            .children(self.history_popup(theme, cx))
            .children(self.resolved_popup(theme, cx))
            .children(self.bubbled_popup(theme, cx))
            .children(update_notice)
            .children(find_panel)
            .child(self.field.clone())
            .child(self.find.clone())
    }
}

const RETRY_DELAY: Duration = Duration::from_secs(1);

pub const TITLE_BAR_HEIGHT: f32 = 38.0;

fn action_for(command: Command) -> Box<dyn Action> {
    match command {
        Command::About => Box::new(About),
        Command::Quit => Box::new(Quit),
        Command::Close => Box::new(Close),
        Command::Minimize => Box::new(Minimize),
        Command::Zoom => Box::new(Zoom),
        Command::Checkpoint => Box::new(Checkpoint),
        Command::MoveTo => Box::new(MoveTo),
        Command::DocumentHistory => Box::new(DocumentHistory),
        Command::ResolvedComments => Box::new(ResolvedComments),
        Command::BubbledText => Box::new(BubbledText),
        Command::Open => Box::new(Open),
        Command::ExportMarkdown => Box::new(ExportMarkdown),
        Command::ExportPdf => Box::new(ExportPdf),
        Command::ExportDocx => Box::new(ExportDocx),
        Command::ExportOdt => Box::new(ExportOdt),
        Command::CountCharacters => Box::new(CountCharacters),
        Command::CountPages => Box::new(CountPages),
        Command::CountWords => Box::new(CountWords),
        Command::Find => Box::new(FindInDocument),
        Command::SpellingGrammar => Box::new(ToggleSpellingGrammar),
        Command::Sources => Box::new(Sources),
        Command::Undo => Box::new(Undo),
        Command::Redo => Box::new(Redo),
        Command::Cut => Box::new(editor::Cut),
        Command::Copy => Box::new(editor::Copy),
        Command::Paste => Box::new(editor::Paste),
        Command::SelectAll => Box::new(editor::SelectAll),
        Command::RevealCodes => Box::new(editor::RevealCodes),
        Command::Bold => Box::new(editor::Bold),
        Command::Italic => Box::new(editor::Italic),
        Command::AddComment => Box::new(AddComment),
        Command::ReplyToComment => Box::new(ReplyToComment),
        Command::ResolveComment => Box::new(ResolveComment),
        Command::ExtractToBubble => Box::new(ExtractToBubble),
        Command::Heading(1) => Box::new(editor::Heading1),
        Command::Heading(2) => Box::new(editor::Heading2),
        Command::Heading(_) => Box::new(editor::Heading3),
        Command::BodyText => Box::new(editor::BodyText),
        Command::BulletedList => Box::new(editor::BulletedList),
        Command::NumberedList => Box::new(editor::NumberedList),
    }
}

/// Runs on the front document window, or the newest one when no window of ours is in front.
fn on_front_window(cx: &mut App, f: impl FnOnce(&mut Window)) {
    if let Some(window) = message_window(cx) {
        window.update(cx, |_, window, _| f(window)).ok();
    }
}

fn label(key: &str) -> String {
    if key == "menu.quit" || key == "menu.about" {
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
                checked: i.checked,
                disabled: !i.enabled,
            },
        })
        .collect();
    gpui::Menu { name: label(menu.label).into(), items, disabled: !menu.enabled }
}

/// The menu bar as last installed, so it is only rebuilt when it would change.
struct ShownMenu(menu::State);
impl gpui::Global for ShownMenu {}

fn install_menus(cx: &mut App, document_open: bool, format: menu::Format) {
    let state = menu::State { document_open, format };
    if cx.try_global::<ShownMenu>().is_some_and(|shown| shown.0 == state) {
        return;
    }
    cx.set_global(ShownMenu(state));
    // This can run inside a menu item's own action, while AppKit still uses the
    // old menu. Replacing it waits for a later turn, and uses the latest state.
    cx.spawn(async move |cx| {
        cx.update(|cx| {
            let latest = cx.try_global::<ShownMenu>().map_or(state, |shown| shown.0);
            let menus = menu::menus(latest);
            cx.set_menus(menus.iter().map(to_gpui).collect::<Vec<_>>());
        });
    })
    .detach();
}

/// What a row of the right-click menu does when chosen.
#[derive(Clone, Copy)]
enum Choice {
    None,
    Command(Command),
    Fix(usize),
    Add,
    Remove,
}

/// Shows the right-click menu for a window, after the current update is over,
/// then runs the chosen command on that window with the same actions as the menu bar.
fn show_context_menu(window: gpui::AnyWindowHandle, context: menu::ContextState, proof: Option<plop_app::proofing::ProofMenu>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let mut context = context;
        // Reopening in place keeps the menu where it was, and nothing animates.
        let at = platform::pointer_screen_location();
        loop {
            let mut commands = Vec::new();
            let mut entries = Vec::new();
            // What is wrong with the marked text and how to fix it comes first.
            if let Some(proof) = &proof {
                use plop_app::proofing::Line;
                let word = proof.original.as_str();
                for line in proof.lines() {
                    let (title, choice, enabled) = match line {
                        Line::Key(key) => (label(key), None, false),
                        Line::Text(text) => (text, None, false),
                        Line::Add => (label("proof.add_word"), Some(Choice::Add), true),
                        Line::Remove => (label("proof.remove_word"), Some(Choice::Remove), true),
                        Line::Fix(i) => {
                            let fix = &proof.fixes[i];
                            let title = if fix.is_empty() { tf("proof.remove", &[("word", word)]) } else { fix.clone() };
                            (title, Some(Choice::Fix(i)), true)
                        }
                    };
                    entries.push(platform::PopEntry::Item(platform::PopItem {
                        title,
                        tag: commands.len() as isize,
                        enabled,
                        checked: false,
                        symbol: None,
                    }));
                    commands.push(choice.unwrap_or(Choice::None));
                }
                entries.push(platform::PopEntry::Separator);
                commands.push(Choice::None);
            }
            for entry in menu::context_menu(context) {
                match entry {
                    Entry::Item(i) => {
                        let symbol = match i.command {
                            Command::Bold => Some("bold"),
                            Command::Italic => Some("italic"),
                            _ => None,
                        };
                        entries.push(platform::PopEntry::Item(platform::PopItem {
                            title: label(i.label),
                            tag: commands.len() as isize,
                            enabled: i.enabled,
                            checked: i.checked,
                            symbol,
                        }));
                        commands.push(Choice::Command(i.command));
                    }
                    _ => {
                        entries.push(platform::PopEntry::Separator);
                        commands.push(Choice::None);
                    }
                }
            }
            // No App borrow is held here, so the menu's own event loop is safe.
            // Escape or a click elsewhere ends it with no choice.
            let Some(tag) = platform::pop_up(&entries, Some(at)) else { return };
            let command = match usize::try_from(tag).ok().and_then(|i| commands.get(i).copied()) {
                Some(Choice::Command(command)) => command,
                Some(Choice::Fix(index)) => {
                    if let Some(proof) = proof.clone() {
                        cx.update(|cx| {
                            window
                                .downcast::<Root>()
                                .and_then(|w| w.update(cx, |root, window, cx| root.editor.update(cx, |e, cx| e.apply_proof_fix(&proof, index, window, cx))).ok())
                        });
                    }
                    return;
                }
                Some(choice @ (Choice::Add | Choice::Remove)) => {
                    if let Some(word) = proof.as_ref().map(|p| p.original.clone()) {
                        let add = matches!(choice, Choice::Add);
                        cx.update(|cx| {
                            window.downcast::<Root>().and_then(|w| w.update(cx, |root, _, cx| root.change_dictionary(&word, add, cx)).ok())
                        });
                    }
                    return;
                }
                _ => return,
            };
            let keep_open = menu::keeps_menu_open(command);
            let (sender, done) = futures::channel::oneshot::channel();
            cx.update(|cx| {
                // A window closed during tracking just fails to update.
                window.update(cx, |_, window, cx| window.dispatch_action(action_for(command), cx)).ok();
                if keep_open {
                    // The window runs the action in a deferred step. This one is queued
                    // after it, so it reads the state once the action has completed.
                    cx.defer(move |cx| {
                        let next = window
                            .downcast::<Root>()
                            .and_then(|w| w.read(cx).ok().map(|root| root.editor.read(cx).context_state(cx)));
                        sender.send(next).ok();
                    });
                }
            });
            if !keep_open {
                return;
            }
            let next = done.await.ok().flatten();
            match next {
                Some(next) => context = next,
                None => return,
            }
        }
    })
    .detach();
}

/// What the Format menu should show for the front document, when it can be read.
fn front_format(cx: &App) -> menu::Format {
    message_window(cx)
        .and_then(|w| w.downcast::<Root>())
        .and_then(|w| w.read(cx).ok().map(|root| root.editor.read(cx).format()))
        .unwrap_or_default()
}

fn bind_menu_shortcuts(cx: &mut App) {
    let menus = menu::menus(menu::State::with_document(true));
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
            root.attach_searcher(cx);
            root.editor.update(cx, |e, cx| e.resend_anchors(cx));
        })
        .ok();
    decor_window::attach(handle, cx);
    #[cfg(feature = "snapshot")]
    snapshot::render(handle, hub.clone(), cx);
    #[cfg(target_os = "macos")]
    if std::env::var("PLOP_SELFCHECK").is_ok() {
        selfcheck::run(handle, hub, cx);
    }
}

/// How many document windows have been asked for but are not yet set up.
struct Opening(usize);
impl gpui::Global for Opening {}

struct SharedModel(Model);
impl gpui::Global for SharedModel {}

/// One open document window and the package it shows.
struct OpenDoc {
    id: gpui::EntityId,
    window: gpui::AnyWindowHandle,
    package: PathBuf,
}

/// Packages whose windows have been asked for but do not exist yet. A request
/// for one of these has nothing more to do: the window is on its way.
#[derive(Default)]
struct Pending(Vec<PathBuf>);
impl gpui::Global for Pending {}

fn is_pending(path: &Path, cx: &App) -> bool {
    cx.try_global::<Pending>().is_some_and(|p| p.0.iter().any(|q| plop_app::opening::same_document(path, q)))
}

/// Every open document, in the order the windows were made.
#[derive(Default)]
struct Documents(Vec<OpenDoc>);
impl gpui::Global for Documents {}

/// The packages of the open documents.
fn open_packages(cx: &App) -> Vec<PathBuf> {
    cx.try_global::<Documents>().map(|d| d.0.iter().map(|d| d.package.clone()).collect()).unwrap_or_default()
}

/// The windows and packages of the open documents other than `id`.
fn other_documents(id: gpui::EntityId, cx: &App) -> Vec<(gpui::AnyWindowHandle, PathBuf)> {
    cx.try_global::<Documents>()
        .map(|d| d.0.iter().filter(|d| d.id != id).map(|d| (d.window, d.package.clone())).collect())
        .unwrap_or_default()
}

/// Brings a document window forward, from the Dock if it was minimized.
fn bring_to_front(window: gpui::AnyWindowHandle, cx: &mut App) {
    window
        .update(cx, |_, window, _| {
            if let Some(ns) = platform::ns_window(window) {
                platform::bring_forward(ns);
            }
            window.activate_window();
        })
        .ok();
}

/// Opens one document window.
fn open_document(cx: &mut App, wanted: Wanted) {
    if !cx.has_global::<Documents>() {
        cx.set_global(Documents::default());
    }
    // The package is fixed now and reserved, so a request that comes before
    // the window exists sees it as taken. The reservation is released once the
    // window is up, or when it fails.
    let support = session::support_dir(
        std::env::var(session::SUPPORT_ENV).ok().as_deref(),
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    );
    let mut taken = open_packages(cx);
    taken.extend(cx.try_global::<Pending>().map(|p| p.0.clone()).unwrap_or_default());
    let wanted = match wanted {
        Wanted::Launch => {
            let explicit = std::env::var("PLOP_DOCUMENT").ok();
            Wanted::At(session::start_package(explicit.as_deref(), session::read_last(&support), &support), None)
        }
        Wanted::Blank => Wanted::At(blank_choice(&support, &taken), None),
        Wanted::Failed(message) => Wanted::At(blank_choice(&support, &taken), Some(message)),
        other => other,
    };
    let reserved = match &wanted {
        Wanted::Prepared(start) => Some(start.package.clone()),
        Wanted::At(package, _) => Some(package.clone()),
        _ => None,
    };
    if let Some(package) = &reserved {
        if !cx.has_global::<Pending>() {
            cx.set_global(Pending::default());
        }
        cx.update_global(|p: &mut Pending, _| p.0.push(package.clone()));
    }
    let opening = cx.try_global::<Opening>().map_or(0, |o| o.0);
    cx.set_global(Opening(opening + 1));
    let format = front_format(cx);
    install_menus(cx, true, format);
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
        move |window, cx| cx.new(|cx| Root::new(window, wanted, cx)),
    );
    cx.spawn(async move |cx| {
        let result = window.await;
        cx.update(|cx| {
            let opening = cx.try_global::<Opening>().map_or(1, |o| o.0);
            cx.set_global(Opening(opening.saturating_sub(1)));
            if let Some(package) = &reserved {
                cx.update_global(|p: &mut Pending, _| {
                    if let Some(i) = p.0.iter().position(|q| q == package) {
                        p.0.remove(i);
                    }
                });
            }
            if let Ok(handle) = result {
                after_open(handle, cx);
            }
        });
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// The document window that shows a message: the front one, else the newest.
fn message_window(cx: &App) -> Option<gpui::AnyWindowHandle> {
    let docs = cx.try_global::<Documents>()?;
    let front = cx.active_window().filter(|a| docs.0.iter().any(|d| d.window == *a));
    front.or_else(|| docs.0.last().map(|d| d.window))
}

/// Opens each document the system asked for, in its own window.
fn open_files(paths: Vec<PathBuf>, cx: &mut App) {
    let support = session::support_dir(
        std::env::var(session::SUPPORT_ENV).ok().as_deref(),
        std::env::var_os("HOME").map(PathBuf::from).as_deref(),
    );
    for path in paths {
        if is_pending(&path, cx) {
            continue;
        }
        let docs: Vec<(gpui::AnyWindowHandle, PathBuf)> =
            cx.try_global::<Documents>().map(|d| d.0.iter().map(|d| (d.window, d.package.clone())).collect()).unwrap_or_default();
        let packages: Vec<PathBuf> = docs.iter().map(|(_, p)| p.clone()).collect();
        match plop_app::opening::open_action(&path, &packages) {
            plop_app::opening::OpenAction::Focus(i) => {
                session::write_last(&support, &docs[i].1).ok();
                bring_to_front(docs[i].0, cx);
            }
            plop_app::opening::OpenAction::Open | plop_app::opening::OpenAction::Refuse => match prepare_document(&path, &support) {
                Ok(start) => open_document(cx, Wanted::Prepared(start)),
                Err(message) => match message_window(cx).and_then(|w| w.downcast::<Root>()) {
                    // The message goes to a document that is already open, so no blank window is left behind.
                    Some(window) => {
                        window
                            .update(cx, |root, _, cx| {
                                root.status = Some(message);
                                root.save_failed = false;
                                cx.notify();
                            })
                            .ok();
                    }
                    None => open_document(cx, Wanted::Failed(message)),
                },
            },
        }
    }
    cx.activate(true);
}

/// The Dock icon was clicked, or the app was opened again, with the app running.
fn handle_reopen(cx: &mut App) {
    let handles: Vec<WindowHandle<Root>> = cx.windows().into_iter().filter_map(|w| w.downcast::<Root>()).collect();
    let documents: Vec<DocumentWindow> = handles
        .iter()
        .map(|h| {
            let ns = h.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten();
            DocumentWindow { minimized: ns.is_some_and(platform::is_miniaturized) }
        })
        .collect();
    let opening = cx.try_global::<Opening>().is_some_and(|o| o.0 > 0);
    match reopen_action(&documents, opening) {
        ReopenAction::OpenBlank => open_document(cx, Wanted::Blank),
        ReopenAction::Restore(i) | ReopenAction::Focus(i) => {
            handles[i]
                .update(cx, |_, window, _| {
                    if let Some(ns) = platform::ns_window(window) {
                        platform::bring_forward(ns);
                    }
                    window.activate_window();
                })
                .ok();
        }
        ReopenAction::Nothing => {}
    }
    cx.activate(true);
}

fn main() {
    // Off macOS the app only draws its windows to PNG files, with no display.
    #[cfg(all(feature = "snapshot", not(target_os = "macos")))]
    if std::env::var("PLOP_SNAPSHOT").is_ok() {
        return snapshot::run_headless();
    }
    let app = application();
    app.on_reopen(handle_reopen);
    // macOS hands over the documents to open before the app finishes launching
    // when a document starts it, and any time after when the app is running.
    // The callback has no app context, so the files wait in a channel.
    let (sender, files) = futures::channel::mpsc::unbounded::<Vec<String>>();
    app.on_open_urls(move |urls| {
        sender.unbounded_send(urls).ok();
    });
    app.run(|cx: &mut App| {
        cx.bind_keys(editor::key_bindings());
        cx.bind_keys(comment_field::key_bindings());
        cx.bind_keys(find_field::key_bindings());
        bind_menu_shortcuts(cx);
        // The panel opens after this update, when GPUI holds no borrow.
        cx.on_action(|_: &About, cx| {
            cx.spawn(async move |_| platform::show_about(&plop_app::about::credits())).detach();
        });
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Close, cx| {
            if !platform::close_about_if_key() {
                on_front_window(cx, |w| w.remove_window());
            }
        });
        cx.on_action(|_: &Minimize, cx| on_front_window(cx, |w| w.minimize_window()));
        cx.on_action(|_: &Zoom, cx| on_front_window(cx, |w| w.zoom_window()));
        let mut files = files;
        // Files that came with the launch are read first, so only they open.
        let mut first = Vec::new();
        while let Ok(urls) = files.try_recv() {
            first.extend(plop_app::opening::urls_to_paths(&urls));
        }
        if first.is_empty() {
            open_document(cx, Wanted::Launch);
        } else {
            open_files(first, cx);
        }
        cx.activate(true);
        cx.spawn(async move |cx| {
            use futures::StreamExt;
            while let Some(urls) = files.next().await {
                let paths = plop_app::opening::urls_to_paths(&urls);
                cx.update(|cx| open_files(paths, cx));
            }
        })
        .detach();
    });
}

#[test]
fn continuous_typing_groups_until_a_pause_period_or_other_edit() {
    let mut burst = None;
    let mut now = Instant::now();
    let key = |start, period| Some(editor::TypingSpan { start, end: start + 1, period });
    for i in 0..20 {
        assert_eq!(extend_typing(&mut burst, key(i, false), now), i != 0);
        now += RETURN_DELAY / 2;
    }
    assert!(extend_typing(&mut burst, key(20, true), now));
    assert!(!extend_typing(&mut burst, key(21, false), now));
    now += RETURN_DELAY;
    assert!(!extend_typing(&mut burst, key(22, false), now));
    assert!(!extend_typing(&mut burst, key(0, false), now));
    assert!(!extend_typing(&mut burst, None, now));
    assert!(!extend_typing(&mut burst, key(1, false), now));
}
