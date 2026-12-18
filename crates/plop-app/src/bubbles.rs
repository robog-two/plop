//! The eight bubbles. Each is a small window of its own, attached to the
//! document window, anchored to a paragraph. At rest a bubble is a glass
//! droplet with the passage bent inside it. Under the pointer it grows into a
//! plain popover with the passage as regular text.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    canvas, div, img, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context, DispatchPhase, Entity, FontWeight,
    ObjectFit, RenderImage, Role, ScrollEvent, ScrollHandle, StyledImage, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use plop_app::decor;
use plop_app::motion::{Motion, Shift, State, Vec2};
use plop_app::bubble_shape;
use plop_app::bubble_layout::{expanded, place, Metrics, Mode, Rect, Side, max_popover_height, POPOVER_MAX_HEIGHT, POPOVER_WIDTH};
use plop_app::droplet;
use plop_app::flight;
use plop_app::open_one::{Candidate, OpenOne};
use plop_app::fonts::Weight;
use plop_app::popover::{self, Layout, PASSAGE_LINE, PASSAGE_PT, TITLE_LINE, TITLE_PT};
use plop_app::lens::{self, GlassKey};
use plop_app::sample::{passages, Passage};
use plop_app::related::Related;
use plop_app::strings::t;
use plop_app::transition::{self, inflate, lerp_rect, HoverGate, Transition, DURATION_MS, GRACE_MS};
use plop_index::Searcher;
use plop_app::typing::{TypingGate, RETURN_DELAY};

use crate::editor::Anchors;
use crate::{bubble_cache, card};
use crate::glass::{self, Block};
use crate::platform::{self, NsWindow};
use crate::theme::Theme;
use crate::{Root, TITLE_BAR_HEIGHT};

/// How many times bubble views were built and how long that took, for the self check.
pub static RENDER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RENDER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// How many times a droplet picture was built, and how long that took.
pub static RASTER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static CARD_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static CARD_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RASTER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One entry per bubble view build: which bubble, when (milliseconds since the
/// app started) and how long it took in nanoseconds. For the self check.
pub static FRAME_LOG: std::sync::Mutex<Vec<(usize, f64, u64)>> = std::sync::Mutex::new(Vec::new());
/// How long each call of `apply` took in nanoseconds, with when it was made.
pub static APPLY_LOG: std::sync::Mutex<Vec<(f64, u64)>> = std::sync::Mutex::new(Vec::new());
static EPOCH: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();

pub fn epoch_ms() -> f64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_secs_f64() * 1000.0
}

pub const BUBBLE_COUNT: usize = 8;
/// Bubbles for open comments and extracted bubbles, after the eight for
/// related passages. They are only opened for a real document, not for the
/// sample bubbles.
pub const COMMENT_SLOTS: usize = 6;

/// What a card in the margin is: a comment in yellow, or an extracted bubble
/// in violet. Their ids are counted apart, so the kind is part of the identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    Comment,
    Idea,
}

/// Which card a bubble holds.
pub type CardKey = (CardKind, u64);

/// What a comment bubble shows, as the document hands it over: the paragraph
/// the comment is anchored in, its text and its replies in order. An extracted
/// bubble uses the same card with its text as the body and no replies.
#[derive(Clone, Debug, PartialEq)]
pub struct CommentCard {
    pub kind: CardKind,
    pub id: u64,
    pub row: usize,
    pub body: String,
    pub replies: Vec<String>,
    /// Set while a comment or a reply is being typed.
    pub draft: Option<DraftView>,
}

impl CommentCard {
    pub fn key(&self) -> CardKey {
        (self.kind, self.id)
    }

    /// Whether the two would be drawn the same, wherever they are.
    fn same_content(&self, other: &CommentCard) -> bool {
        self.key() == other.key() && self.body == other.body && self.replies == other.replies && self.draft == other.draft
    }
}

/// The text being typed into a comment bubble. The document window takes the
/// keys, since a bubble never has the keyboard, and hands the text over here.
#[derive(Clone, Debug, PartialEq)]
pub struct DraftView {
    /// A reply, and not the text of a new comment.
    pub reply: bool,
    pub text: String,
    /// Where the caret is, as a byte offset into the text.
    pub caret: usize,
    /// The other end of the selection. Equal to the caret when nothing is selected.
    pub anchor: usize,
}

/// The cards that get a bubble: those in view, nearest the top first, at most
/// `slots`. Cards named in `must` that are in view take a slot first, so a new
/// bubble is never left out because older ones sit at or above its place.
pub fn pick_cards(cards: &[CommentCard], visible: &std::ops::Range<usize>, slots: usize, must: &[CardKey]) -> Vec<CommentCard> {
    let mut on_screen: Vec<&CommentCard> = cards.iter().filter(|c| visible.contains(&c.row)).collect();
    on_screen.sort_by_key(|c| c.row);
    let (first, rest): (Vec<&CommentCard>, Vec<&CommentCard>) = on_screen.into_iter().partition(|c| must.contains(&c.key()));
    let mut picked: Vec<CommentCard> = first.into_iter().chain(rest).take(slots).cloned().collect();
    picked.sort_by_key(|c| c.row);
    picked
}

/// A comment card with its text wrapped and its size worked out.
pub struct CommentFace {
    pub card: CommentCard,
    pub layout: bubble_shape::CommentLayout,
}

/// The sample passages are only for the self check and snapshots. A normal run
/// starts with empty bubbles that show nothing until real passages are found.
fn sample_mode() -> bool {
    std::env::var("PLOP_SELFCHECK").is_ok() || std::env::var("PLOP_SNAPSHOT").is_ok()
}
/// With PLOP_SNAPSHOT_DEMO set, the snapshots also hold comment and extracted
/// bubbles beside the sample passages. See snapshot.rs.
#[cfg(feature = "snapshot")]
fn demo_mode() -> bool {
    std::env::var("PLOP_SNAPSHOT_DEMO").is_ok()
}
#[cfg(not(feature = "snapshot"))]
fn demo_mode() -> bool {
    false
}
const METRICS: Metrics = Metrics { size: 40.0, gap: 8.0, inset: 8.0, spacing: 8.0 };
/// The size of the square the passage is first drawn flat on, in points.
const DROPLET_CANVAS: f32 = 96.0;
/// The height of the fade at the bottom of a comment's text that has more to show.
/// How opaque the fade at the bottom of scrolling text is, so the text under it is hidden.
const FADE_ALPHA: f32 = 0.95;
const FADE_H: f32 = 10.0;
/// What a comment bubble remembers when it shows no comment.
const NO_COMMENT: (CardKey, usize, (usize, usize, u32)) = ((CardKind::Comment, u64::MAX), 0, (0, 0, 0));

/// Transparent room around what is seen, so shadows are not cut off. It is
/// worked out from the shadow constants. The window is this much larger than
/// the bubble on every side, and pointer hover is decided by the inner shape,
/// so it does not widen the hover area.
fn margin() -> f32 {
    popover::margin()
}

pub struct Bubble {
    pub side: Side,
    pub paragraph: Option<usize>,
    pub passage: Arc<Passage>,
    /// The bubble holds a passage. An empty bubble is never shown.
    pub active: bool,
    /// The passage's id in the document's index, and the paragraph text it was
    /// found for, which Dismiss needs.
    pub passage_id: i64,
    pub query: String,
    /// Counts changes of the passage, so pictures made for an older one are dropped.
    pub revision: u64,
    /// Set when the bubble shows a comment and not a related passage.
    pub comment: Option<Arc<CommentFace>>,
    pub dismissed: bool,
    /// Whether the popover is wanted open.
    pub expanded: bool,
    /// Whether the bubble is ready, anchored on screen and allowed by the typing gate.
    pub shown: bool,
    pub mode: Mode,
    /// Where the droplet sits. The open or closed size is kept apart from
    /// this, so movement can be worked out separately.
    pub rect: Rect,
    /// Where the popover goes when open, and the window's frame, which is the
    /// open popover plus the margin while it is open or changing and the
    /// droplet plus the margin otherwise. The window is not resized while it
    /// changes.
    pub open_rect: Rect,
    pub frame: Rect,
    /// How big the droplet is drawn, 0 to 1, around its centre.
    pub scale: f32,
    /// How opaque the droplet is drawn, 0 to 1.
    pub opacity: f32,
    pub hover: HoverGate,
    pub anim: Transition,
    /// Set only by the development snapshots, to hold a moment of the change.
    pub frozen: Option<f32>,
    /// The open popover, worked out once at its final size.
    pub layout: Arc<Layout>,
    ready_revision: Option<u64>,
    view_id: Option<gpui::EntityId>,
    last_draw: Option<DrawState>,
    requested_frame: Option<Rect>,
    visible: bool,
    window: Option<NsWindow>,
    pub handle: Option<WindowHandle<BubbleView>>,
}

/// Screen translation alone does not change a window’s local pixels.
#[derive(PartialEq)]
struct DrawState {
    revision: u64,
    expanded: bool,
    frozen: Option<f32>,
    scale: f32,
    opacity: f32,
    offset: (f32, f32),
    visible: bool,
}

impl Bubble {
    fn pictures_ready(&self) -> bool {
        self.ready_revision == Some(self.revision)
    }

    pub fn window(&self) -> Option<NsWindow> {
        self.window
    }
}

pub struct BubbleHub {
    pub bubbles: Vec<Bubble>,
    parent: Option<NsWindow>,
    anchors: Anchors,
    driver: Option<WindowHandle<Root>>,
    tick_pending: bool,
    gate: TypingGate,
    started: Instant,
    sample: bool,
    /// Where Dismiss is remembered. None until a document with an index is open.
    searcher: Option<Arc<Searcher>>,
    /// Passages dismissed this session, as (paragraph text, passage id), so a
    /// search that was already running cannot bring one back.
    dismissed_here: HashSet<(String, i64)>,
    pub motion: Motion,
    /// Every open comment of the document, in order, with the paragraph it is on.
    comment_cards: Vec<CommentCard>,
    /// The tallest a popover may be on the screen the document is on.
    card_max_height: f32,
    glue: Glue,
    /// Which bubble is open, and which window is in front.
    pub one: OpenOne,
    /// The bubble whose window was last put in front.
    raised: Option<usize>,
    /// New extracted bubbles on their way from the text to the margin.
    flights: Vec<Flight>,
    /// For measuring the text of a comment being written the way it is painted.
    text_system: Option<Arc<gpui::TextSystem>>,
}

/// One extracted bubble floating from the selection it was taken from to its
/// place in the margin.
struct Flight {
    key: CardKey,
    /// Where it starts, in the document window's points.
    from: Vec2,
    /// When it was queued, in milliseconds. A flight that has not taken off
    /// within a couple of seconds is dropped.
    queued: f64,
    /// When it took off, in milliseconds. None until its bubble is on screen.
    started: Option<f64>,
}

/// What the motion was last told, so it is only woken by real changes.
#[derive(Default)]
struct Glue {
    last_step: Option<Instant>,
    window: Option<Rect>,
    view: Option<(f32, f32)>,
    spans: Vec<Option<(f32, f32)>>,
    handle: Option<Rect>,
    pointer: Option<Vec2>,
    /// Scrolling since the last `apply`, in points down the screen.
    scroll: f32,
}

/// Where a paragraph moved on screen between two sets of anchors: the move of
/// the first paragraph that is on screen in both. Zero when the paragraphs
/// themselves changed.
fn scroll_delta(old: &Anchors, new: &Anchors) -> f32 {
    let first = old.visible.start.max(new.visible.start);
    if old.rows.len() != new.rows.len() || first >= old.visible.end.min(new.visible.end) {
        return 0.0;
    }
    (new.origin - old.origin) + (new.rows[first].top - old.rows[first].top)
}

/// Where a bubble that is not shown waits, far from everything, apart from
/// the others so they do not push each other.
fn parked(index: usize) -> Vec2 {
    Vec2::new(-100_000.0, -100_000.0 + 100.0 * index as f32)
}

/// What to do with a bubble's window as a child of the document window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChildChange {
    Add,
    Remove,
    Keep,
}

/// What a window held before a bubble operation, for `should_restore_front`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrontState {
    pub key: bool,
    pub main: bool,
    pub app_active: bool,
}

/// Whether a window that held the front before adding, removing or closing a
/// child window has lost it and must be brought forward again. Those calls can
/// send the parent behind other apps' windows and take its key status while
/// the app stays active. A window that was not in front is left alone, and so
/// is one that is not in front because the user switched apps meanwhile.
pub fn should_restore_front(before: FrontState, after: FrontState) -> bool {
    let was_front = before.app_active && (before.key || before.main);
    was_front && after.app_active && !after.key
}

/// Only a bubble that is shown is a child window. A window capture covers the
/// window and every child, so a hidden bubble must not be one.
pub fn child_change(is_child: bool, visible: bool) -> ChildChange {
    match (is_child, visible) {
        (false, true) => ChildChange::Add,
        (true, false) => ChildChange::Remove,
        _ => ChildChange::Keep,
    }
}

/// What a bubble's window should be: seen or not, and a child of the document
/// window or not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presence {
    pub shown: bool,
    pub child: bool,
}

impl Presence {
    pub fn alpha(self) -> f64 {
        if self.shown { 1.0 } else { 0.0 }
    }

    pub fn ignores_mouse(self) -> bool {
        !self.shown
    }
}

/// The one decision about a bubble's window each frame. A bubble with a place
/// in the document (`member`) is a child even before it is shown: its window
/// must be on screen to draw the pictures it waits for, and it is shown only
/// once they are ready. A bubble parked far away is not a child, so a capture
/// of the window does not stretch to it. `update` says whether the platform is
/// to be told: when the hub's last `flag` differs, or the window is not a child
/// when it should be (or is one when it should not), so the two never drift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowPlan {
    pub presence: Presence,
    pub update: bool,
}

pub fn window_plan(member: bool, pictures_ready: bool, open: bool, gone: bool, flag: bool, is_child: bool) -> WindowPlan {
    let shown = member && open && pictures_ready && !gone;
    let presence = Presence { shown, child: member };
    WindowPlan { presence, update: flag != shown || presence.child != is_child }
}

impl BubbleHub {
    fn new() -> Self {
        let sample = sample_mode();
        let mut samples = if sample { passages() } else { Vec::new() }.into_iter();
        let total = if sample && !demo_mode() { BUBBLE_COUNT } else { BUBBLE_COUNT + COMMENT_SLOTS };
        let bubbles = (0..total)
            .map(|i| {
                let passage = samples.next();
                let active = passage.is_some();
                let passage = passage.unwrap_or(Passage { title: String::new(), text: String::new() });
                let layout = Arc::new(card::layout(&passage.title, &passage.text, POPOVER_MAX_HEIGHT));
                Bubble {
                    side: if i % 2 == 0 { Side::Left } else { Side::Right },
                    paragraph: None,
                    passage: Arc::new(passage),
                    active,
                    passage_id: 0,
                    query: String::new(),
                    revision: 0,
                    comment: None,
                    dismissed: false,
                    expanded: false,
                    shown: false,
                    mode: Mode::Outside,
                    rect: Rect::new(0.0, 0.0, METRICS.size, METRICS.size),
                    open_rect: Rect::new(0.0, 0.0, layout.width, layout.height),
                    frame: Rect::new(0.0, 0.0, METRICS.size, METRICS.size),
                    scale: 1.0,
                    opacity: 1.0,
                    hover: HoverGate::default(),
                    anim: Transition::default(),
                    frozen: None,
                    layout,
                    ready_revision: None,
                    view_id: None,
                    last_draw: None,
                    requested_frame: None,
                    visible: false,
                    window: None,
                    handle: None,
                }
            })
            .collect();
        BubbleHub { bubbles, parent: None, anchors: Anchors::default(), driver: None, tick_pending: false, gate: TypingGate::default(), started: Instant::now(), sample, searcher: None, dismissed_here: HashSet::new(), motion: Motion::new(total), comment_cards: Vec::new(), card_max_height: POPOVER_MAX_HEIGHT, glue: Glue::default(), one: OpenOne::default(), raised: None, flights: Vec::new(), text_system: None }
    }

    /// Opens the eight bubble windows and attaches them to the document window.
    pub fn start(parent: WindowHandle<Root>, cx: &mut App) -> Entity<BubbleHub> {
        let hub = cx.new(|_| BubbleHub::new());
        let parent_ns = parent.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten();
        let system = cx.text_system().clone();
        hub.update(cx, |h, _| {
            h.parent = parent_ns;
            h.driver = Some(parent);
            h.text_system = Some(system);
        });
        // The offscreen snapshots lay a window out at the size it was opened
        // with, so they open it as large as it ever gets.
        let (open_w, open_h) = if std::env::var("PLOP_SNAPSHOT").is_ok() {
            (POPOVER_WIDTH + 2.0 * margin(), max_popover_height(platform::main_screen_area().h) + 2.0 * margin())
        } else {
            (METRICS.size + 2.0 * margin(), METRICS.size + 2.0 * margin())
        };
        let count = hub.read(cx).bubbles.len();
        for index in 0..count {
            let view_hub = hub.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(open_w), px(open_h))))),
                    titlebar: None,
                    focus: false,
                    show: false,
                    kind: WindowKind::PopUp,
                    // Child windows never take focus. Let their animations
                    // follow the display instead of the inactive 30 Hz cap.
                    inactive_frame_interval: None,
                    is_movable: false,
                    is_resizable: false,
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                move |_, cx| cx.new(|_| BubbleView { hub: view_hub, index, revision: 0, key: None, pictures: None, pictures_task: None, comment_scroll: ScrollHandle::new(), comment_seen: std::cell::Cell::new(NO_COMMENT), comment_droplet: Default::default(), draft_area: Default::default() }),
            );
            let hub = hub.clone();
            cx.spawn(async move |cx| {
                let handle = opened.await?;
                cx.update(|cx| {
                    let ns = handle.update(cx, |_, window, cx| platform::ns_window(window).map(|ns| (ns, cx.entity_id()))).ok().flatten();
                    if let (Some((ns, view_id)), Some(parent)) = (ns, parent_ns) {
                        platform::attach_bubble(ns, parent);
                        platform::set_visible(ns, Presence { shown: false, child: false });
                        hub.update(cx, |h, cx| {
                            // The bubble was just attached and is still hidden, so it is
                            // not a child window yet; it becomes one when first shown.
                            // The window handle sits above the bubbles that are children,
                            // so no bubble counts as raised until one is brought forward.
                            h.raised = None;
                            h.bubbles[index].view_id = Some(view_id);
                            h.bubbles[index].window = Some(ns);
                            h.bubbles[index].handle = Some(handle);
                            h.apply(cx);
                        });
                    }
                });
                anyhow::Ok(())
            })
            .detach_and_log_err(cx);
        }
        // The pointer is read from the system about thirty times a second. This
        // only looks; frames are asked for when a bubble starts to lean.
        let poll = hub.downgrade();
        cx.spawn(async move |cx| loop {
            cx.background_executor().timer(Duration::from_millis(33)).await;
            if poll.update(cx, |h, cx| { h.poll_pointer(); h.schedule_tick(cx); }).is_err() {
                break;
            }
        })
        .detach();
        hub
    }

    /// Tells the motion where the pointer is, and wakes the frames if a
    /// bubble now has somewhere to go.
    fn poll_pointer(&mut self) {
        let pointer = platform::is_active_app().then(|| {
            let (x, y) = platform::pointer_location();
            Vec2::new(x, y)
        });
        if pointer == self.glue.pointer {
            return;
        }
        self.glue.pointer = pointer;
        self.motion.set_pointer(pointer);
    }

    /// One display callback advances all springs without invalidating every view.
    fn schedule_tick(&mut self, cx: &mut Context<Self>) {
        if self.tick_pending || (self.motion.is_at_rest() && self.flights.is_empty()) {
            return;
        }
        let Some(driver) = self.driver else { return };
        self.tick_pending = true;
        let hub = cx.weak_entity();
        // apply may itself run inside the document's window update.
        cx.defer(move |cx| {
            driver.update(cx, |_, window, _| {
                window.on_next_frame(move |_, cx| {
                    hub.update(cx, |h, cx| {
                        h.tick_pending = false;
                        if h.driver.is_none() || (h.motion.is_at_rest() && h.flights.is_empty()) {
                            h.glue.last_step = None;
                            return;
                        }
                        let now = Instant::now();
                        let dt = h.glue.last_step.replace(now).map_or(Duration::from_millis(16), |t| now - t);
                        h.poll_pointer();
                        h.motion.step(dt);
                        h.apply(cx);
                        if h.motion.is_at_rest() && h.flights.is_empty() {
                            h.glue.last_step = None;
                        }
                    }).ok();
                });
            }).ok();
        });
    }

    fn now(&self) -> Duration {
        self.started.elapsed()
    }

    fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// How far a bubble is from droplet (0) to popover (1).
    pub fn progress(&self, index: usize) -> f32 {
        let b = &self.bubbles[index];
        b.frozen.unwrap_or_else(|| b.anim.progress(self.now_ms()))
    }

    /// Holds a bubble at one moment of the change, for snapshots.
    #[cfg(feature = "snapshot")]
    pub fn freeze(&mut self, index: usize, progress: Option<f32>, cx: &mut Context<Self>) {
        self.bubbles[index].frozen = progress;
        self.apply(cx);
    }

    /// The comment bubble holding a card of this kind, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn card_slot(&self, kind: CardKind) -> Option<usize> {
        (BUBBLE_COUNT..self.bubbles.len()).find(|&i| self.bubbles[i].comment.as_ref().is_some_and(|f| f.card.kind == kind))
    }

    /// Puts a bubble on the other side of the page, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn set_side(&mut self, index: usize, side: Side, cx: &mut Context<Self>) {
        self.bubbles[index].side = side;
        self.apply(cx);
    }

    /// Gives a bubble another passage, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn set_sample(&mut self, index: usize, title: &str, text: &str, cx: &mut Context<Self>) {
        let b = &mut self.bubbles[index];
        b.passage = Arc::new(Passage { title: title.to_string(), text: text.to_string() });
        b.layout = Arc::new(card::layout(title, text, self.card_max_height));
        b.revision += 1;
        self.apply(cx);
    }

    /// A key was pressed in the document. Bubbles hide now and return one
    /// second after the last key.
    pub fn key_pressed(&mut self, cx: &mut Context<Self>) {
        self.gate.key_pressed(self.now());
        for b in &mut self.bubbles {
            b.hover = HoverGate::default();
            // The paragraphs may have moved or changed. What comes back is
            // found again from the new text.
            if !self.sample && b.active && b.comment.is_none() {
                b.active = false;
                b.revision += 1;
            }
        }
        self.apply(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETURN_DELAY + Duration::from_millis(30)).await;
            this.update(cx, |hub, cx| hub.apply(cx)).ok();
        })
        .detach();
    }

    /// The extracted bubble `key` forms at the top left of `selection` (the
    /// text it was taken from, in window points) and floats to its place in
    /// the margin. The flight waits until the bubble is active and shown, and
    /// is dropped after a timeout, so the bubble then just appears there.
    pub fn start_flight(&mut self, key: CardKey, selection: Rect, cx: &mut Context<Self>) {
        if platform::reduce_motion() {
            return;
        }
        // Whether the corner is in view is settled once the window is known.
        self.flights.retain(|f| f.key != key);
        let queued = self.now_ms();
        self.flights.push(Flight { key, from: Vec2::new(selection.x, selection.y), queued, started: None });
        self.apply(cx);
    }

    /// Closes the bubble windows, when the document window closes.
    pub fn close_all(&mut self) {
        self.driver = None;
        self.parent = None;
        for b in &mut self.bubbles {
            if let Some(ns) = b.window.take() {
                platform::close(ns);
            }
        }
    }

    pub fn set_anchors(&mut self, anchors: Anchors, cx: &mut Context<Self>) {
        self.glue.scroll += scroll_delta(&self.anchors, &anchors);
        self.anchors = anchors;
        if self.sample {
            // The sample bubbles go on the first body paragraphs, left and right in turn.
            let mut body = self.anchors.body_rows(0..self.anchors.rows.len());
            for b in self.bubbles.iter_mut().take(BUBBLE_COUNT) {
                b.paragraph = body.next();
            }
        }
        self.assign_comments();
        self.apply(cx);
    }

    /// The pointer came over or left a bubble. Leaving is only counted after a
    /// short grace, so the popover does not close under a pointer that is
    /// heading for Copy or wobbling at the edge.
    pub fn set_hover(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        let now = self.now_ms();
        // A bubble that has shrunk too far at the edge does not react.
        if hovered && (!self.bubbles[index].shown || (!self.bubbles[index].expanded && !self.motion.accepts_pointer(index))) {
            return;
        }
        let opening = self.bubbles[index].expanded && self.progress(index) < 0.5;
        let gate = &mut self.bubbles[index].hover;
        if hovered {
            gate.enter();
        } else {
            if !gate.is_over() {
                return;
            }
            let grace = if opening { 32.0 } else { GRACE_MS };
            gate.leave_after(now, grace);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(grace as u64 + 1)).await;
                this.update(cx, |hub, cx| hub.apply(cx)).ok();
            })
            .detach();
        }
        self.apply(cx);
    }

    pub fn dismiss(&mut self, index: usize, cx: &mut Context<Self>) {
        // An extracted bubble is kept by the document, which stops showing it.
        if let Some(id) = self.bubbles[index].comment.as_ref().filter(|f| f.card.kind == CardKind::Idea).map(|f| f.card.id) {
            return self.dismiss_idea(index, id, cx);
        }
        let b = &mut self.bubbles[index];
        b.dismissed = true;
        b.hover = HoverGate::default();
        b.anim = Transition::default();
        if b.active && !self.sample {
            let (query, id) = (b.query.clone(), b.passage_id);
            self.dismissed_here.insert((query.clone(), id));
            if let Some(searcher) = self.searcher.clone() {
                // Remembered in the document, off the interface thread.
                cx.background_executor().spawn(async move { searcher.dismiss(&query, id).ok() }).detach();
            }
        }
        self.apply(cx);
    }

    /// Sets or removes the searcher Dismiss writes to.
    pub fn set_searcher(&mut self, searcher: Option<Arc<Searcher>>) {
        self.searcher = searcher;
    }

    /// Forgets what the previous document showed.
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.dismissed_here.clear();
        for b in &mut self.bubbles {
            // Comments belong to the document, which hands over its own.
            if b.active && b.comment.is_none() {
                b.active = false;
                b.revision += 1;
            }
            b.hover = HoverGate::default();
            b.expanded = false;
            b.anim = Transition::default();
        }
        self.apply(cx);
    }

    /// Shows the passages found. A bubble the pointer is on keeps its passage,
    /// and the others take the rest in order.
    pub fn set_related(&mut self, found: Vec<(Related, Layout)>, cx: &mut Context<Self>) {
        if self.sample {
            return;
        }
        let mut found: Vec<(Related, Layout)> =
            found.into_iter().filter(|(r, _)| !self.dismissed_here.contains(&(r.query.clone(), r.hit.passage_id))).collect();
        let held: Vec<usize> =
            (0..BUBBLE_COUNT).filter(|&i| self.bubbles[i].active && (self.bubbles[i].expanded || self.one.open() == Some(i))).collect();
        found.retain(|(r, _)| !held.iter().any(|&i| self.bubbles[i].passage_id == r.hit.passage_id));
        // Retain each surviving passage's window, raster and motion state
        // when another paragraph enters or leaves above it.
        let mut slots: Vec<_> = (0..BUBBLE_COUNT).map(|_| None).collect();
        for (i, b) in self.bubbles.iter().enumerate().take(BUBBLE_COUNT) {
            if b.active && !held.contains(&i) {
                if let Some(j) = found.iter().position(|(r, _)| r.hit.passage_id == b.passage_id) {
                    slots[i] = Some(found.remove(j));
                }
            }
        }
        let mut incoming = found.into_iter();
        for i in 0..BUBBLE_COUNT {
            if held.contains(&i) {
                continue;
            }
            let b = &mut self.bubbles[i];
            let Some((r, layout)) = slots[i].take().or_else(|| incoming.next()) else {
                if b.active {
                    b.active = false;
                    b.revision += 1;
                }
                continue;
            };
            let same = b.active && b.passage_id == r.hit.passage_id
                && b.passage.title == r.hit.source_title && b.passage.text == r.hit.text && !b.dismissed;
            b.query = r.query;
            b.paragraph = Some(r.paragraph);
            if same {
                continue;
            }
            b.passage = Arc::new(Passage { title: r.hit.source_title, text: r.hit.text });
            b.passage_id = r.hit.passage_id;
            b.layout = Arc::new(layout.refit(self.card_max_height));
            b.active = true;
            b.dismissed = false;
            b.hover = HoverGate::default();
            b.anim = Transition::default();
            b.revision += 1;
        }
        self.apply(cx);
    }

    /// Takes the open comments of the document, each with the paragraph it is
    /// on. The ones on paragraphs that are on screen get the comment bubbles.
    pub fn set_comments(&mut self, cards: Vec<CommentCard>, cx: &mut Context<Self>) {
        if self.comment_cards == cards {
            return;
        }
        self.comment_cards = cards;
        if self.assign_comments() {
            self.apply(cx);
        }
    }

    /// Gives the comment bubbles to the comments on the paragraphs that are
    /// on screen, in order. A bubble keeps its comment, window and motion
    /// while the comment stays on screen. True when a bubble changed.
    fn assign_comments(&mut self) -> bool {
        if (self.sample && !demo_mode()) || self.bubbles.len() <= BUBBLE_COUNT {
            return false;
        }
        let visible = self.anchors.visible.clone();
        // The ones nearest the top of the document come first, whatever their kind.
        // A comment being written, and a bubble about to fly in, always have a bubble.
        let mut must: Vec<CardKey> = self.flights.iter().map(|f| f.key).collect();
        must.extend(self.comment_cards.iter().filter(|c| c.draft.is_some()).map(|c| c.key()));
        let mut wanted = pick_cards(&self.comment_cards, &visible, COMMENT_SLOTS, &must);
        let mut keep: Vec<Option<CommentCard>> = vec![None; self.bubbles.len()];
        for i in BUBBLE_COUNT..self.bubbles.len() {
            let held = self.bubbles[i].comment.as_ref().map(|f| f.card.key());
            if let Some(j) = held.and_then(|key| wanted.iter().position(|c| c.key() == key)) {
                keep[i] = Some(wanted.remove(j));
            }
        }
        let mut incoming = wanted.into_iter();
        let mut changed = false;
        for i in BUBBLE_COUNT..self.bubbles.len() {
            let b = &mut self.bubbles[i];
            let Some(card) = keep[i].take().or_else(|| incoming.next()) else {
                if b.active || b.comment.is_some() {
                    b.active = false;
                    b.comment = None;
                    b.hover = HoverGate::default();
                    b.anim = Transition::default();
                    b.revision += 1;
                    changed = true;
                }
                continue;
            };
            if b.paragraph != Some(card.row) {
                b.paragraph = Some(card.row);
                changed = true;
            }
            let held_here = b.active && b.comment.as_ref().is_some_and(|f| f.card.key() == card.key());
            if held_here && b.comment.as_ref().is_some_and(|f| f.card.same_content(&card)) {
                continue;
            }
            // Typing changes the comment on every key. It stays open while that
            // goes on, and lets go of the pointer once the writing is over.
            let finished = b.comment.as_ref().is_some_and(|f| f.card.draft.is_some()) && card.draft.is_none();
            let layout = card::comment_layout(&card, self.text_system.as_ref());
            b.comment = Some(Arc::new(CommentFace { card, layout }));
            b.active = true;
            b.dismissed = false;
            if !held_here || finished {
                b.hover = HoverGate::default();
            }
            if !held_here {
                b.anim = Transition::default();
            }
            b.revision += 1;
            // Nothing is drawn from pictures, so the bubble is ready at once.
            b.ready_revision = Some(b.revision);
            changed = true;
        }
        changed
    }

    /// Scrolls the document by a scroll that reached a bubble's window.
    fn scroll_document(&self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let Some(driver) = self.driver else { return };
        driver
            .update(cx, |root, window, cx| root.editor.update(cx, |editor, cx| editor.on_scroll(event, window, cx)))
            .ok();
    }

    /// The comment bubble that has text being typed into it.
    fn writing(&self) -> Option<usize> {
        (BUBBLE_COUNT..self.bubbles.len())
            .find(|&i| self.bubbles[i].active && self.bubbles[i].comment.as_ref().is_some_and(|f| f.card.draft.is_some()))
    }

    /// The Reply button of a comment bubble: the document opens a field below
    /// the replies and takes the keys.
    pub fn reply(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.bubbles[index].comment.as_ref().map(|f| f.card.id) else { return };
        let Some(driver) = self.driver else { return };
        // The document hands its comments back to this hub, so it runs after this update.
        cx.defer(move |cx| {
            driver.update(cx, |root, window, cx| root.start_reply(id, window, cx)).ok();
        });
    }

    /// The text being written in a comment bubble, where a point lies in it.
    fn draft_offset(&self, index: usize, at: (f32, f32)) -> Option<usize> {
        let face = self.bubbles[index].comment.as_ref()?;
        let (draft, view) = (face.layout.draft.as_ref()?, face.card.draft.as_ref()?);
        let system = self.text_system.as_ref()?;
        let measure = card::draft_measure(system, view.reply);
        Some(plop_app::textinput::offset_at_point(&view.text, &draft.ranges, at.0, at.1, bubble_shape::LINE, &measure))
    }

    /// A press on the text being written: the document, which holds the
    /// field, places the caret or selects a word or a paragraph.
    pub fn press_draft(&mut self, index: usize, at: (f32, f32), clicks: usize, extend: bool, cx: &mut Context<Self>) {
        let Some(offset) = self.draft_offset(index, at) else { return };
        let Some(driver) = self.driver else { return };
        cx.defer(move |cx| {
            driver.update(cx, |root, window, cx| root.press_draft(offset, clicks, extend, window, cx)).ok();
        });
    }

    /// The pointer moved with the button down over the text being written.
    pub fn drag_draft(&mut self, index: usize, at: (f32, f32), cx: &mut Context<Self>) {
        let Some(driver) = self.driver else { return };
        let Some(offset) = self.draft_offset(index, at) else { return };
        cx.defer(move |cx| {
            driver.update(cx, |root, _, cx| root.drag_draft(offset, cx)).ok();
        });
    }

    /// The button went up: a drag in the text ends.
    pub fn release_draft(&mut self, cx: &mut Context<Self>) {
        let Some(driver) = self.driver else { return };
        cx.defer(move |cx| {
            driver.update(cx, |root, _, cx| root.release_draft(cx)).ok();
        });
    }

    /// The Resolve button of a comment bubble: the bubble goes at once, and the
    /// document keeps the comment as resolved and saves it.
    pub fn resolve(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(id) = self.bubbles[index].comment.as_ref().map(|f| f.card.id) else { return };
        let Some(driver) = self.driver else { return };
        let b = &mut self.bubbles[index];
        b.dismissed = true;
        b.hover = HoverGate::default();
        b.anim = Transition::default();
        self.apply(cx);
        cx.defer(move |cx| {
            driver.update(cx, |root, window, cx| root.resolve_comment(id, window, cx)).ok();
        });
    }

    /// The Dismiss button of an extracted bubble: the bubble goes at once, and
    /// the document keeps it in the package without showing it.
    fn dismiss_idea(&mut self, index: usize, id: u64, cx: &mut Context<Self>) {
        let Some(driver) = self.driver else { return };
        let b = &mut self.bubbles[index];
        b.dismissed = true;
        b.hover = HoverGate::default();
        b.anim = Transition::default();
        self.apply(cx);
        cx.defer(move |cx| {
            driver.update(cx, |root, _, cx| root.dismiss_bubbled(id, cx)).ok();
        });
    }

    /// Puts the text of a bubble on the clipboard.
    pub fn copy(&mut self, index: usize, cx: &mut Context<Self>) {
        let b = &self.bubbles[index];
        let text = match &b.comment {
            Some(face) => face.card.body.clone(),
            None => b.passage.text.clone(),
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// Moves, resizes and shows or hides every bubble to match the document
    /// window, the scroll position, the typing gate, the pointer and the
    /// change between droplet and popover.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let started = Instant::now();
        self.apply_now(cx);
        if self.sample {
            if let Ok(mut log) = APPLY_LOG.lock() {
                log.push((epoch_ms(), started.elapsed().as_nanos() as u64));
            }
        }
    }

    /// Tells the motion which bubbles are held still (open, or still closing)
    /// and which are not shown.
    fn sync_states(&mut self, member: &[bool], now: f64) {
        for (i, b) in self.bubbles.iter().enumerate() {
            let state = if !member[i] || !b.shown {
                State::Hidden
            } else if b.expanded || self.one.open() == Some(i) || b.frozen.map_or(b.anim.active(now), |p| p > 0.0) {
                State::Open
            } else {
                State::Idle
            };
            self.motion.set_state(i, state);
        }
    }

    /// Decides which bubble is open and puts that one in front. A bubble that
    /// lies under the front card at the pointer is covered and cannot take over,
    /// whatever hover the system reports for its window.
    fn decide_open(&mut self, member: &[bool], now: f64, reduce_motion: bool) {
        let shape = |b: &Bubble| transition::look(b.anim.progress(now), reduce_motion).shape;
        // A card that has closed to a droplet no longer covers anything.
        let bubbles = &self.bubbles;
        self.one.settle(|i| !(bubbles[i].expanded || bubbles[i].frozen.map_or(bubbles[i].anim.active(now), |p| p > 0.0)));
        let covering = self.one.front().filter(|&f| member[f] && self.bubbles[f].shown).and_then(|f| {
            let b = &self.bubbles[f];
            let v = lerp_rect(&b.rect, &b.open_rect, shape(b));
            platform::is_active_app().then(platform::pointer_location).filter(|&(x, y)| x >= v.x && x < v.x + v.w && y >= v.y && y < v.y + v.h).map(|_| f)
        });
        let candidates: Vec<Candidate> = (0..self.bubbles.len())
            .map(|i| Candidate { present: member[i] && self.bubbles[i].shown, covered: covering.is_some_and(|f| f != i) })
            .collect();
        let mut gates: Vec<HoverGate> = self.bubbles.iter().map(|b| b.hover).collect();
        // While a comment is being written its bubble stays open and no other takes over.
        if let Some(writing) = self.writing() {
            for (i, gate) in gates.iter_mut().enumerate() {
                if i == writing {
                    gate.enter();
                } else {
                    *gate = HoverGate::default();
                }
            }
        }
        self.one.decide(&mut gates, &candidates, now);
        for (b, g) in self.bubbles.iter_mut().zip(gates) {
            b.hover = g;
        }
        // Reorder only when the front changes, before the change is drawn.
        if let Some(front) = to_raise(self.raised, self.one.front()) {
            self.raised = Some(front);
            if let Some(ns) = self.bubbles[front].window {
                if let Some(parent) = self.parent {
                    platform::raise_above(ns, parent);
                }
            }
        }
    }

    fn apply_now(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self.parent else { return };
        let window = platform::frame(parent);
        let screen = platform::screen_area(parent);
        // A popover may be as tall as the visible screen allows. A change of
        // screen or Dock lays the popovers out again from their wrapped lines.
        let max_h = max_popover_height(screen.h);
        if max_h != self.card_max_height {
            self.card_max_height = max_h;
            for b in self.bubbles.iter_mut() {
                b.layout = Arc::new(b.layout.refit(max_h));
                // A comment has no pictures to make again.
                if b.comment.is_none() {
                    b.revision += 1;
                }
            }
        }
        let document = Rect::new(window.x, window.y + TITLE_BAR_HEIGHT, window.w, window.h - TITLE_BAR_HEIGHT);
        let open = !self.gate.hidden(self.now());
        let now = self.now_ms();
        let reduce_motion = platform::reduce_motion();

        let mut rests: Vec<Vec2> = (0..self.bubbles.len()).map(parked).collect();
        let mut member = vec![false; self.bubbles.len()];
        let mut spans: Vec<Option<(f32, f32)>> = vec![None; self.bubbles.len()];
        let origin = window.y + self.anchors.origin;
        for side in [Side::Left, Side::Right] {
            let members: Vec<usize> = (0..self.bubbles.len())
                .filter(|&i| {
                    let b = &self.bubbles[i];
                    b.side == side && b.active && !b.dismissed && b.paragraph.is_some_and(|p| self.anchors.visible.contains(&p))
                })
                .collect();
            let tops: Vec<f32> =
                members.iter().map(|&i| origin + self.anchors.rows[self.bubbles[i].paragraph.unwrap()].top).collect();
            let placed = place(side, &document, &screen, &METRICS, &tops, &[]);
            for b in self.bubbles.iter_mut().filter(|b| b.side == side) {
                b.shown = false;
            }
            for (&i, placement) in members.iter().zip(placed) {
                let b = &mut self.bubbles[i];
                b.shown = open && b.pictures_ready();
                b.mode = placement.mode;
                b.rect = placement.rect;
                member[i] = true;
                rests[i] = Vec2::new(placement.rect.x, placement.rect.y);
                let anchor = &self.anchors.rows[b.paragraph.unwrap()];
                spans[i] = Some((origin + anchor.top, origin + anchor.bottom));
            }
        }

        // Tell the motion what changed, and only that, so it can go to sleep.
        let m = &mut self.motion;
        let g = &mut self.glue;
        let handle = decor::handle_rect(&window);
        if g.handle != Some(handle) {
            g.handle = Some(handle);
            m.set_limits(None, vec![handle]);
        }
        m.set_reduce_motion(reduce_motion);
        m.set_typing(!open);
        let view = (document.y, document.y + document.h);
        if g.view != Some(view) {
            g.view = Some(view);
            m.set_visible_area(view.0, view.1);
        }
        if g.spans != spans {
            g.spans = spans.clone();
            m.set_text_spans(&spans);
        }
        m.set_rests(&rests);
        let parent_changed = g.window != Some(window);
        g.window = Some(window);
        // The window moving shifts the rests and nothing else: a bubble keeps
        // its offset to the window at once, with no trail behind it.
        let scrolled = std::mem::take(&mut g.scroll);
        if open && scrolled != 0.0 {
            m.shifted(Shift::Scroll, Vec2::new(0.0, scrolled));
        }
        self.decide_open(&member, now, reduce_motion);
        self.sync_states(&member, now);
        // A bubble held open whose text has gone is let go.
        for i in self.motion.should_close() {
            self.bubbles[i].hover = HoverGate::default();
            self.one.release(i);
        }

        // Where each floating bubble is now. A flight ends when it lands, when
        // its bubble leaves the screen, or at once with Reduce Motion.
        let mut flying: Vec<Option<Vec2>> = vec![None; self.bubbles.len()];
        {
            let (bubbles, motion) = (&self.bubbles, &self.motion);
            let (dx, dy) = (window.x, window.y);
            let view = Rect::new(document.x, document.y, document.w, document.h);
            self.flights.retain_mut(|f| {
                if reduce_motion {
                    return false;
                }
                match f.started {
                    Some(s) if flight::started_expired(s, now) => return false,
                    None if flight::pending_expired(f.queued, now) => return false,
                    _ => {}
                }
                // Its row may not be in the anchors yet: it waits, up to the timeout.
                let Some(i) = bubbles.iter().position(|b| b.active && b.comment.as_ref().is_some_and(|c| c.card.key() == f.key)) else {
                    return true;
                };
                if !member[i] {
                    return f.started.is_none();
                }
                let from = Vec2::new(f.from.x + dx, f.from.y + dy);
                if flight::start_point(&Rect::new(from.x, from.y, 0.0, 0.0), &view).is_none() {
                    return false;
                }
                if !flight::can_attach(true, bubbles[i].shown) {
                    // Waits for the bubble to be on screen.
                    return true;
                }
                let t = ((now - *f.started.get_or_insert(now)) / 1000.0) as f32;
                if flight::finished(t) {
                    return false;
                }
                flying[i] = Some(flight::position(from, motion.position(i), t, f.key.1 as u32));
                true
            });
        }
        let mut changed = false;
        let open_one = self.one.open();
        for (i, b) in self.bubbles.iter_mut().enumerate() {
            if member[i] {
                let p = flying[i].unwrap_or_else(|| self.motion.position(i));
                b.rect = Rect::new(p.x, p.y, b.rect.w, b.rect.h);
                b.scale = self.motion.scale(i);
                b.opacity = self.motion.fade(i);
            }
            let want = b.shown && open_one == Some(i);
            if !b.shown {
                b.anim = Transition::default();
            }
            if b.expanded != want {
                b.expanded = want;
                b.anim.retarget(now, want, reduce_motion);
                changed = true;
            }
            let (card_w, card_h) = match &b.comment {
                Some(face) => (face.layout.width, face.layout.fit(self.card_max_height.min(bubble_shape::MAX_HEIGHT)).height),
                None => (b.layout.width, b.layout.height),
            };
            b.open_rect = expanded(b.side, b.mode, &b.rect, card_w, card_h, &screen);
            // The window gets its open size before the change starts and keeps
            // it until the change is over, so it is never resized in between.
            let moving = b.expanded || b.frozen.map_or(b.anim.active(now), |p| p > 0.0);
            b.frame = inflate(if moving { &b.open_rect } else { &b.rect }, margin());
            let Some(ns) = b.window else { continue };
            // AppKit moves child windows along with their parent. Otherwise
            // remember even pending requests and skip subpixel spring noise.
            let target = Rect { x: b.frame.x.round(), y: b.frame.y.round(), ..b.frame };
            if parent_changed || b.requested_frame != Some(target) {
                let previous = b.requested_frame.filter(|_| !parent_changed).unwrap_or_else(|| platform::frame(ns));
                if (previous.w - target.w).abs() > 1.0 || (previous.h - target.h).abs() > 1.0 {
                    platform::queue_bubble_resize(ns, &target);
                } else if previous != target {
                    platform::queue_frame(ns, &target);
                }
                b.requested_frame = Some(target);
            }
            let gone = member[i] && self.motion.is_gone(i);
            let visible = b.shown && !gone;
            let draw = DrawState {
                revision: b.revision,
                expanded: b.expanded,
                frozen: b.frozen,
                scale: b.scale,
                opacity: b.opacity,
                offset: if moving { (b.rect.x - b.frame.x, b.rect.y - b.frame.y) } else { (margin(), margin()) },
                visible,
            };
            if b.last_draw.as_ref() != Some(&draw) {
                b.last_draw = Some(draw);
                if let Some(id) = b.view_id {
                    App::notify(cx, id);
                }
            }
            let plan = window_plan(member[i], b.pictures_ready(), open, gone, b.visible, platform::is_child(ns));
            let (visible, presence) = (plan.presence.shown, plan.presence);
            if plan.update {
                let changed = visible != b.visible;
                b.visible = visible;
                platform::set_visible(ns, presence);
                if visible && changed {
                    // A bubble added as a child lands in front of the others.
                    self.raised = None;
                }
            }
        }
        self.sync_states(&member, now);
        if changed {
            // Look again when the change is over, to give the window back its small size.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(DURATION_MS as u64 + 60)).await;
                this.update(cx, |hub, cx| hub.apply(cx)).ok();
            })
            .detach();
        }
        self.schedule_tick(cx);
    }
}

pub struct BubbleView {
    hub: Entity<BubbleHub>,
    index: usize,
    /// The passage revision the pictures below were made for.
    revision: u64,
    /// Appearance and scale of the requested pictures.
    key: Option<GlassKey>,
    pictures: Option<bubble_cache::Pictures>,
    pictures_task: Option<gpui::Task<()>>,
    /// The scroll position of the text of an open comment, and the comment and
    /// number of replies it was last drawn for.
    comment_scroll: ScrollHandle,
    comment_seen: std::cell::Cell<(CardKey, usize, (usize, usize, u32))>,
    /// The glass droplet of a comment or extracted bubble, with what it was made for.
    comment_droplet: std::cell::RefCell<Option<(CommentDropletKey, Arc<RenderImage>)>>,
    /// Where the text being written was last painted, so the pointer can be mapped to a character.
    draft_area: std::rc::Rc<std::cell::Cell<Bounds<gpui::Pixels>>>,
}

type CommentDropletKey = (droplet::Tint, String, GlassKey);

impl Render for BubbleView {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        let element = self.build(window, cx);
        // The offscreen renderer off macOS clears to opaque black, which would
        // show through the clear parts of a bubble, so the page color goes behind it.
        #[cfg(all(feature = "snapshot", not(target_os = "macos")))]
        let element = {
            let page = if std::env::var("PLOP_APPEARANCE").as_deref() == Ok("dark") { 0x1e1e1e } else { 0xffffff };
            div().size_full().bg(gpui::rgb(page)).child(element)
        };
        let took = started.elapsed().as_nanos() as u64;
        static SELFCHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *SELFCHECK.get_or_init(|| std::env::var_os("PLOP_SELFCHECK").is_some()) {
            if let Ok(mut log) = FRAME_LOG.lock() {
                log.push((self.index, epoch_ms(), took));
            }
        }
        RENDER_NANOS.fetch_add(took, std::sync::atomic::Ordering::Relaxed);
        RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        element
    }
}

impl BubbleView {
    /// Build the bent passage on a bitmap at the display's scale.
    fn raster_droplet(key: GlassKey, text: &str, tint: droplet::Tint) -> Option<Arc<RenderImage>> {
        let started = Instant::now();
        let scale = key.scale();
        let pal = droplet::tinted(tint, key.dark, key.solid);
        let diameter = (METRICS.size * scale).round() as usize;
        let margin = (margin() * scale).round() as usize;
        let side = diameter + 2 * margin;
        let [r, g, b] = pal.text;
        let blocks = [Block {
            text,
            x: 10.0,
            y: 12.0,
            w: DROPLET_CANVAS - 20.0,
            h: DROPLET_CANVAS - 24.0,
            font_pt: 8.5,
            line_pt: 10.5,
            weight: Weight::Regular,
            rgba: [r, g, b, 1.0],
        }];
        // Draw the flat text at twice the scale, so shrinking it is smooth.
        let flat = glass::rasterize(DROPLET_CANVAS, DROPLET_CANVAS, scale * 2.0, &blocks)?;
        // A comment's droplet has one bottom corner pinched into a small tail.
        let outline = bubble_shape::Outline::new(key.pinch, METRICS.size / 2.0);
        let text = lens::lens_outline(&flat, diameter, &outline);
        let image = glass::to_image(droplet::render_outlined(&text, diameter, side, &pal, &outline), side, side)?;
        RASTER_NANOS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        RASTER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(image)
    }

    fn prepare_pictures(
        &mut self,
        key: GlassKey,
        passage: &Passage,
        layout: &Arc<Layout>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) {
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let revision = self.revision;
        let text = passage.text.clone();
        let layout = layout.clone();

        // A scale or appearance change also invalidates both pictures.
        let index = self.index;
        if self.pictures.take().is_some() {
            self.hub.update(cx, |hub, cx| {
                hub.bubbles[index].ready_revision = None;
                hub.apply(cx);
            });
        }
        let executor = cx.background_executor().clone();
        let prepared = cx.background_executor().spawn(async move {
            let cache_key = bubble_cache::key(&text, &layout, key);
            if let Some(pictures) = bubble_cache::lookup(cache_key) {
                return Some(pictures);
            }
            let glass = executor.spawn(async move { Self::raster_droplet(key, &text, droplet::Tint::Blue) });
            let card = executor.spawn(async move {
                let started = Instant::now();
                let pictures = card::build(&layout, &theme, key.scale())?;
                CARD_NANOS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
                CARD_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Some(pictures)
            });
            let pictures = (glass.await?, card.await?);
            bubble_cache::store(cache_key, pictures.clone(), &executor);
            Some(pictures)
        });
        self.pictures_task = Some(cx.spawn(async move |this, cx| {
            let Some(pictures) = prepared.await else { return };
            this.update(cx, |view, cx| {
                if view.revision != revision || view.key != Some(key) {
                    return;
                }
                view.hub.update(cx, |hub, cx| {
                    let bubble = &mut hub.bubbles[index];
                    if bubble.revision == revision && bubble.active {
                        view.pictures = Some(pictures);
                        bubble.ready_revision = Some(revision);
                        hub.apply(cx);
                    }
                });
                cx.notify();
            }).ok();
        }));
    }

    fn build(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = Theme::current(window);
        let reduce_transparency = platform::reduce_transparency();
        let reduce_motion = platform::reduce_motion();
        let hub = self.hub.clone();
        let index = self.index;
        let m = margin();
        let (p, side, active, populated, passage, layout, rect, open_rect, frame, native, scale, opacity, comment) = {
            let h = hub.read(cx);
            let b = &h.bubbles[index];
            if self.revision != b.revision {
                self.revision = b.revision;
                self.key = None;
                self.pictures = None;
                self.pictures_task = None;
            }
            let active = b.frozen.is_none() && b.anim.active(h.now_ms());
            (h.progress(index), b.side, active, b.active, b.passage.clone(), b.layout.clone(), b.rect, b.open_rect, b.frame, b.window, b.scale, b.opacity, b.comment.clone())
        };
        // The change is driven by the display's own frames, not by a timer.
        if active {
            window.request_animation_frame();
        }
        if comment.is_none() {
            // The next comment starts at the top, whatever card id it has.
            self.comment_seen.set(NO_COMMENT);
            self.comment_scroll.set_offset(point(px(0.0), px(0.0)));
        }
        if let Some(face) = comment {
            let max_h = hub.read(cx).card_max_height.min(bubble_shape::MAX_HEIGHT);
            return self.build_comment(window, theme, &face, side, max_h, p, (rect, open_rect, frame, native), (scale, opacity), hub);
        }
        if populated {
            let key = GlassKey::new(theme.dark, reduce_transparency, window.scale_factor());
            self.prepare_pictures(key, &passage, &layout, theme, cx);
        }
        // During either resize, GPUI can still be drawing the previous
        // viewport. In particular, the last closing frame must continue to
        // offset the droplet from the large window's origin.
        let viewport = window.viewport_size();
        let resizing = (viewport.width - px(frame.w)).abs() > px(1.)
            || (viewport.height - px(frame.h)).abs() > px(1.);
        let frame = native.filter(|_| resizing).map_or(frame, platform::frame);
        let p = if viewport.width <= px(rect.w + 2.0 * m + 1.0) { 0.0 } else { p };
        let look = transition::look(p, reduce_motion);

        // Everything is placed in the window's own points. The popover is laid
        // out once at its final size and only its picture is scaled.
        let visible = lerp_rect(&rect, &open_rect, look.shape);
        let (vx, vy) = (visible.x - frame.x, visible.y - frame.y);
        let (sx, sy) = (visible.w / layout.width, visible.h / layout.height);
        let hover_hub = hub.clone();

        // The droplet's picture stays where the bubble is and keeps its size, and
        // is scaled about its centre when the bubble scrolls in or out.
        let (win_w, win_h) = (rect.w + 2.0 * m, rect.h + 2.0 * m);
        let (dw, dh) = (win_w * scale, win_h * scale);
        let (rx, ry) = (rect.x - frame.x, rect.y - frame.y);
        let droplet = div()
            .id(("droplet", index))
            .role(Role::Image)
            .aria_label(passage.text.clone())
            .absolute()
            .left(px(rx - m + (win_w - dw) / 2.0))
            .top(px(ry - m + (win_h - dh) / 2.0))
            .w(px(dw))
            .h(px(dh))
            .opacity(look.droplet * opacity)
            .children(self.pictures.as_ref().filter(|_| look.droplet > 0.0).map(|(image, _)| img(image.clone()).size_full()));

        // The finished popover's pictures, scaled as a whole: face, shadow,
        // buttons and text together. Fill the interpolated bounds even when
        // they have a different aspect ratio from the finished popover.
        let (pw, ph) = layout.picture();
        let picture = |image: Arc<RenderImage>, opacity: f32| {
            div()
                .absolute()
                .left(px(vx - m * sx))
                .top(px(vy - m * sy))
                .w(px(pw * sx))
                .h(px(ph * sy))
                .opacity(opacity)
                .child(img(image).object_fit(ObjectFit::Fill).size_full())
        };
        let live = look.text > 0.0 && p >= 1.0;
        let (face, content) = match &self.pictures {
            Some((_, c)) => (
                Some(picture(c.face.clone(), look.surface)),
                // The picture of the text stands in until the live text is
                // there, which is only at full size.
                (!live).then(|| picture(c.content.clone(), look.text)),
            ),
            None => (None, None),
        };

        let live_content = live.then(|| self.live_content(index, &layout, &passage.text, &theme, hub.clone(), m));
        let (scroll_hub, scroll_layout) = (hub.clone(), layout.clone());

        div()
            .id(("bubble", index))
            .role(Role::Group)
            .aria_label(t("accessibility.bubble"))
            .w(px(frame.w))
            .h(px(frame.h))
            .font(plop_app::fonts::default_font())
            .text_color(theme.text)
            .child(
                // Only this shape counts as the bubble for the pointer.
                div()
                    .id(("visible", index))
                    .absolute()
                    .left(px(vx))
                    .top(px(vy))
                    .w(px(visible.w))
                    .h(px(visible.h))
                    .on_hover(move |hovered, _, cx| {
                        hover_hub.update(cx, |h, cx| h.set_hover(index, *hovered, cx));
                    }),
            )
            .child(droplet)
            .children(face)
            .children(content)
            .children(live_content)
            // A bubble has its own window, so scrolling over it, or over the
            // clear room around it, is passed on to the document. A passage
            // with more to show keeps it. The listener is on the window, not
            // on an element: the window moves with the document while macOS
            // goes on sending the gesture to it, so the pointer can end up
            // outside it.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                            let at = event.position;
                            let passage = live && scroll_layout.passage_takes_scroll(at.x.into(), at.y.into());
                            if phase == DispatchPhase::Bubble && !passage {
                                scroll_hub.update(cx, |h, cx| h.scroll_document(event, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element()
    }

    /// A comment bubble: a yellow droplet that grows into a card with the
    /// comment and its replies as live text. Its bottom corner away from the page is cinched, on both the card and the droplet.
    /// An extracted bubble is drawn the same way in violet, with its text and
    /// Copy and Dismiss, and with every corner rounded alike.
    #[allow(clippy::too_many_arguments)]
    fn build_comment(
        &self,
        window: &mut gpui::Window,
        theme: Theme,
        face: &CommentFace,
        side: Side,
        max_h: f32,
        p: f32,
        (rect, open_rect, frame, native): (Rect, Rect, Rect, Option<NsWindow>),
        (scale, opacity): (f32, f32),
        hub: Entity<BubbleHub>,
    ) -> gpui::AnyElement {
        let index = self.index;
        let m = margin();
        let reduce_motion = platform::reduce_motion();
        let solid_glass = platform::reduce_transparency();
        // As for the other bubbles, the window may still have the old size for a frame.
        let viewport = window.viewport_size();
        let resizing = (viewport.width - px(frame.w)).abs() > px(1.) || (viewport.height - px(frame.h)).abs() > px(1.);
        let frame = native.filter(|_| resizing).map_or(frame, platform::frame);
        let p = if viewport.width <= px(rect.w + 2.0 * m + 1.0) { 0.0 } else { p };
        let look = transition::look(p, reduce_motion);
        let visible = lerp_rect(&rect, &open_rect, look.shape);
        let (vx, vy) = (visible.x - frame.x, visible.y - frame.y);
        // Scrolling in or out shrinks the droplet about its centre. An open
        // card is never scaled.
        let (scale, opacity) = if look.shape > 0.0 { (1.0, 1.0) } else { (scale, opacity) };
        let (fw, fh) = (visible.w * scale, visible.h * scale);
        let (fx, fy) = (vx + (visible.w - fw) / 2.0, vy + (visible.h - fh) / 2.0);
        let usual = transition::lerp(rect.w / 2.0, popover::RADIUS, look.shape);
        // An extracted bubble is violet with an ordinary rounded shape. Only a
        // comment is yellow with the cinched corner.
        let idea = face.card.kind == CardKind::Idea;
        let (c_face, c_text, c_top, c_bottom) =
            if idea { (theme.idea, theme.idea_text, theme.idea_top, theme.idea_bottom) } else { (theme.comment, theme.comment_text, theme.comment_top, theme.comment_bottom) };
        let (c_edge, c_glow) = if idea { (theme.idea_edge, theme.idea_glow) } else { (theme.comment_edge, theme.comment_glow) };
        // The face is see-through, tinted yellow or violet, like the glass of the other bubbles.
        let (alpha_top, alpha_bottom) = bubble_shape::face_alphas(theme.dark);
        let r = if idea { bubble_shape::plain_radii(fw, fh, usual) } else { bubble_shape::comment_radii(fw, fh, usual, side) };
        let (hover_hub, reply_hub, resolve_hub) = (hub.clone(), hub.clone(), hub.clone());
        let scroll_hub = hub.clone();
        // At rest the bubble is the same fisheye glass droplet as the other
        // bubbles, in yellow or violet, with the start of its text bent inside.
        let tint = if idea { droplet::Tint::Violet } else { droplet::Tint::Yellow };
        let rest_text = face.card.body.clone();
        let droplet_picture = (look.droplet > 0.0).then(|| {
            let pinch = if idea { bubble_shape::Pinch::None } else { bubble_shape::Pinch::away_from_page(side) };
            let key = GlassKey::new(theme.dark, solid_glass, window.scale_factor()).pinched(pinch);
            let want = (tint, rest_text.clone(), key);
            let mut cached = self.comment_droplet.borrow_mut();
            if cached.as_ref().map(|(k, _)| k) != Some(&want) {
                *cached = Self::raster_droplet(key, &rest_text, tint).map(|image| (want, image));
            }
            cached.as_ref().map(|(_, image)| image.clone())
        });
        let (win_w, win_h) = (rect.w + 2.0 * m, rect.h + 2.0 * m);
        let (dw, dh) = (win_w * scale, win_h * scale);
        let (rx, ry) = (rect.x - frame.x, rect.y - frame.y);
        let droplet = div()
            .id(("droplet", index))
            .role(Role::Image)
            .aria_label(rest_text)
            .absolute()
            .left(px(rx - m + (win_w - dw) / 2.0))
            .top(px(ry - m + (win_h - dh) / 2.0))
            .w(px(dw))
            .h(px(dh))
            .opacity(look.droplet * opacity)
            .children(droplet_picture.flatten().map(|image| img(image).size_full()));
        let line = |text: &String| {
            div()
                .w(px(bubble_shape::text_width()))
                .h(px(bubble_shape::LINE))
                .overflow_hidden()
                .text_size(px(bubble_shape::TEXT_PT))
                .line_height(px(bubble_shape::LINE))
                .whitespace_nowrap()
                .child(text.clone())
        };
        let layout = &face.layout;
        let fit = layout.fit(max_h);
        // The comment is heavier than its replies, and they are set apart by space alone.
        // A comment that is still being written has no text of its own yet.
        let body_weight = if idea { FontWeight::NORMAL } else { FontWeight::MEDIUM };
        let body = (!layout.body.is_empty()).then(|| div().font_weight(body_weight).children(layout.body.iter().map(line)));
        // What is being typed, with its hint while it is empty, and the caret.
        let field = layout.draft.as_ref().map(|draft| {
            let reply = face.card.draft.as_ref().is_some_and(|d| d.reply);
            let (weight, hint, label) = if reply {
                (FontWeight::NORMAL, t("comments.reply_placeholder"), t("comments.reply_field_label"))
            } else {
                (FontWeight::MEDIUM, t("comments.placeholder"), t("comments.field_label"))
            };
            let caret = div()
                .absolute()
                .left(px(draft.caret_x))
                .top(px(draft.caret_line as f32 * bubble_shape::LINE + 1.0))
                .w(px(1.5))
                .h(px(bubble_shape::LINE - 2.0))
                .bg(c_text);
            let lines = div()
                .when(draft.placeholder, |s| s.opacity(0.7))
                .children(draft.lines.iter().map(|text| line(&if draft.placeholder { hint.clone() } else { text.clone() })));
            // The selected text is shaded behind the letters.
            let shading = draft.selection.iter().map(|&(row, x0, x1)| {
                div()
                    .absolute()
                    .left(px(x0))
                    .top(px(row as f32 * bubble_shape::LINE))
                    .w(px(x1 - x0))
                    .h(px(bubble_shape::LINE))
                    .bg(theme.selection)
            });
            // The mouse places the caret and selects, from the same shaping as the paint.
            let (area, down_hub, move_hub, up_hub) = (self.draft_area.clone(), hub.clone(), hub.clone(), hub.clone());
            let (down_area, move_area) = (area.clone(), area.clone());
            let tracker = canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    area.set(bounds);
                    let (hub, area) = (move_hub.clone(), move_area.clone());
                    window.on_mouse_event(move |event: &gpui::MouseMoveEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && event.pressed_button == Some(gpui::MouseButton::Left) {
                            let at = event.position - area.get().origin;
                            hub.update(cx, |h, cx| h.drag_draft(index, (at.x.into(), at.y.into()), cx));
                        }
                    });
                    let hub = up_hub.clone();
                    window.on_mouse_event(move |_: &gpui::MouseUpEvent, _, _, cx| {
                        hub.update(cx, |h, cx| h.release_draft(cx));
                    });
                },
            )
            .absolute()
            .size_full();
            div()
                .id(("draft", index))
                .role(Role::TextInput)
                .aria_label(label)
                .relative()
                .font_weight(weight)
                .cursor_text()
                .on_mouse_down(gpui::MouseButton::Left, move |event: &gpui::MouseDownEvent, _, cx| {
                    let at = event.position - down_area.get().origin;
                    let (at, clicks, extend) = ((at.x.into(), at.y.into()), event.click_count, event.modifiers.shift);
                    down_hub.update(cx, |h, cx| h.press_draft(index, at, clicks, extend, cx));
                })
                .child(tracker)
                .children(shading)
                .child(lines)
                .children(draft.selection.is_empty().then_some(caret))
        });
        // Quiet text buttons, like the ones on the other bubbles.
        let controls = layout.controls.then(|| {
            let hover = if theme.dark { gpui::hsla(0.0, 0.0, 1.0, 0.12) } else { gpui::hsla(0.0, 0.0, 0.0, 0.07) };
            let button = |id: &'static str, text: String, name: String| {
                div()
                    .id((id, index))
                    .role(Role::Button)
                    .aria_label(name)
                    .h(px(bubble_shape::CONTROL_H))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded(px(popover::BUTTON_RADIUS))
                    .text_size(px(popover::BUTTON_PT))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(text)
            };
            let row = div().h(px(bubble_shape::CONTROL_H)).flex().flex_row().gap(px(4.0));
            if idea {
                // The same two buttons the related passages have.
                let [copy, dismiss] = card::button_labels();
                row.child(button("copy", copy, t("bubbled.copy_label")).on_click(move |_, _, cx| {
                    reply_hub.update(cx, |h, cx| h.copy(index, cx));
                }))
                .child(button("dismiss", dismiss, t("bubbled.dismiss_label")).on_click(move |_, _, cx| {
                    resolve_hub.update(cx, |h, cx| h.dismiss(index, cx));
                }))
            } else {
                row.child(button("reply", t("comments.reply"), t("comments.reply_label")).on_click(move |_, _, cx| {
                    reply_hub.update(cx, |h, cx| h.reply(index, cx));
                }))
                .child(button("resolve", t("comments.resolve"), t("comments.resolve_label")).on_click(move |_, _, cx| {
                    resolve_hub.update(cx, |h, cx| h.resolve(index, cx));
                }))
            }
        });
        // The text sits in an area of its own that scrolls when it is longer than
        // the area. The buttons are below that area, inside the bubble. A short
        // fade at the bottom shows that there is more.
        let solid = platform::reduce_transparency();
        let overflows = layout.content_h > fit.body_h + 0.5;
        let (text_scrolls, body_h) = (overflows && look.text > 0.0, fit.body_h);
        let scroll = self.comment_scroll.clone();
        let seen = self.comment_seen.get();
        let replies = layout.replies.len();
        let draft_key = layout.draft.as_ref().map_or((0, 0, 0), |d| (d.lines.len(), d.caret_line, d.caret_x.to_bits()));
        let same = seen.0 == face.card.key();
        let changed = same && (replies > seen.1 || draft_key != seen.2);
        self.comment_seen.set((face.card.key(), replies, draft_key));
        if !same {
            scroll.set_offset(point(px(0.0), px(0.0)));
        } else if replies > seen.1 {
            scroll.scroll_to_bottom();
        } else if let (Some(d), true) = (layout.draft.as_ref(), overflows) {
            // The line being typed stays in view; otherwise the user's own
            // scrolling is left alone.
            let top = layout.content_h - d.lines.len() as f32 * bubble_shape::LINE + d.caret_line as f32 * bubble_shape::LINE;
            let now = -f32::from(scroll.offset().y);
            let to = bubble_shape::scroll_for_caret(now, top, top + bubble_shape::LINE + FADE_H, fit.body_h, layout.content_h + FADE_H, changed);
            if (to - now).abs() > 0.01 {
                scroll.set_offset(point(px(0.0), px(-to)));
            }
        }
        let scrolled = div()
            .w(px(bubble_shape::text_width()))
            .flex()
            .flex_col()
            .gap(px(bubble_shape::GAP))
            .children(body)
            .children(layout.replies.iter().map(|reply| div().children(reply.iter().map(line))))
            .children(field)
            // Room under the last line, so the fade never covers it.
            .when(overflows, |s| s.child(div().h(px(FADE_H)).flex_none()));
        let area = div()
            .id(("comment-text", index))
            .absolute()
            .left(px(bubble_shape::PAD))
            .top(px(bubble_shape::PAD))
            .w(px(bubble_shape::text_width()))
            .h(px(fit.body_h))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .child(scrolled);
        let fade = overflows.then(|| {
            // Start from the face's gradient colour at this height, so no band shows.
            let at = |y: f32| {
                let t = (y / fh.max(1.0)).clamp(0.0, 1.0);
                let (a, c) = (c_top, c_bottom);
                if solid {
                    c_face
                } else {
                    // Text scrolls under the fade, so it is less see-through than the face.
                    gpui::hsla(transition::lerp(a.h, c.h, t), transition::lerp(a.s, c.s, t), transition::lerp(a.l, c.l, t), FADE_ALPHA)
                }
            };
            let bottom = at(bubble_shape::PAD + fit.body_h);
            let top = at(bubble_shape::PAD + fit.body_h - FADE_H);
            div()
                .absolute()
                .left(px(bubble_shape::PAD))
                .top(px(bubble_shape::PAD + fit.body_h - FADE_H))
                .w(px(bubble_shape::text_width()))
                .h(px(FADE_H))
                .bg(gpui::linear_gradient(180.0, gpui::linear_color_stop(top.opacity(0.0), 0.0), gpui::linear_color_stop(bottom, 1.0)))
        });
        let controls = controls.map(|c| {
            div()
                .absolute()
                .left(px(bubble_shape::PAD))
                .top(px(bubble_shape::PAD + fit.body_h + if fit.body_h > 0.0 { bubble_shape::GAP } else { 0.0 }))
                .w(px(bubble_shape::text_width()))
                .child(c)
        });
        let text = div().absolute().size_full().opacity(look.text).child(area).children(fade).children(controls);
        // Glossy glass in yellow or violet: a soft gradient, a bright band along the top
        // and a light rim. With Reduce Transparency it is one solid color.
        let sheen = |a: f32| gpui::hsla(0.0, 0.0, 1.0, bubble_shape::sheen_alpha(a, theme.dark));
        let face_fill: gpui::Background = if solid {
            c_face.into()
        } else {
            gpui::linear_gradient(180.0, gpui::linear_color_stop(c_top.opacity(alpha_top), 0.0), gpui::linear_color_stop(c_bottom.opacity(alpha_bottom), 1.0))
        };
        // Pale light gathered along the bottom, as in the other bubbles.
        let glow = (!solid).then(|| {
            let h = (fh * bubble_shape::GLOW_REACH).max(0.0);
            div()
                .absolute()
                .left(px(1.0))
                .bottom(px(1.0))
                .w(px((fw - 2.0).max(0.0)))
                .h(px(h))
                .rounded_br(px((r.bottom_right - 1.0).max(0.0)))
                .rounded_bl(px((r.bottom_left - 1.0).max(0.0)))
                .bg(gpui::linear_gradient(180.0, gpui::linear_color_stop(c_glow.opacity(0.0), 0.0), gpui::linear_color_stop(c_glow.opacity(bubble_shape::glow_alpha(theme.dark)), 1.0)))
        });
        let gloss = (!solid).then(|| {
            div()
                .absolute()
                .left(px(1.0))
                .top(px(1.0))
                .w(px((fw - 2.0).max(0.0)))
                .h(px(((fh - 2.0) * bubble_shape::GLOSS_REACH).max(0.0)))
                .rounded_tl(px((r.top_left - 1.0).max(0.0)))
                .rounded_tr(px((r.top_right - 1.0).max(0.0)))
                .bg(gpui::linear_gradient(180.0, gpui::linear_color_stop(sheen(bubble_shape::GLOSS_TOP_ALPHA), 0.0), gpui::linear_color_stop(sheen(bubble_shape::GLOSS_BOTTOM_ALPHA), 1.0)))
        });
        let mut card = div()
            .absolute()
            .left(px(fx))
            .top(px(fy))
            .w(px(fw))
            .h(px(fh))
            .bg(face_fill)
            .border_1()
            .border_color(sheen(if solid { 0.25 } else { 0.55 }))
            .rounded_tl(px(r.top_left))
            .rounded_tr(px(r.top_right))
            .rounded_br(px(r.bottom_right))
            .rounded_bl(px(r.bottom_left))
            .shadow_md()
            .overflow_hidden()
            .opacity(opacity * look.surface)
            .children(glow)
            .children(gloss)
            .children((look.text > 0.0).then_some(text));
        if !solid {
            // The edge bends light like the rim of a droplet: a deeper tint
            // fading inward, with a thin bright line just inside the top.
            let mut shadows = vec![
                gpui::BoxShadow::new(px(0.0), px(4.0), gpui::hsla(0.0, 0.0, 0.0, 0.1)).blur_radius(px(6.0)).spread_radius(px(-1.0)),
                gpui::BoxShadow::new(px(0.0), px(2.0), gpui::hsla(0.0, 0.0, 0.0, 0.1)).blur_radius(px(4.0)).spread_radius(px(-2.0)),
            ];
            shadows.push(gpui::BoxShadow::new(px(0.0), px(0.0), c_edge.opacity(bubble_shape::rim_alpha(theme.dark))).blur_radius(px(bubble_shape::RIM_BLUR)).inset());
            shadows.push(gpui::BoxShadow::new(px(0.0), px(1.0), sheen(0.6)).blur_radius(px(1.5)).inset());
            card.style().box_shadow = Some(shadows);
        }
        div()
            .id(("bubble", index))
            .role(Role::Group)
            .aria_label(if idea { t("bubbled.bubble") } else { t("comments.bubble") })
            .w(px(frame.w))
            .h(px(frame.h))
            .font(plop_app::fonts::default_font())
            .text_color(c_text)
            .child(
                // Only this shape counts as the bubble for the pointer.
                div().id(("visible", index)).absolute().left(px(vx)).top(px(vy)).w(px(visible.w)).h(px(visible.h)).on_hover(
                    move |hovered, _, cx| {
                        hover_hub.update(cx, |h, cx| h.set_hover(index, *hovered, cx));
                    },
                ),
            )
            .child(droplet)
            .child(card)
            // Scrolling over the bubble's window scrolls the document.
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &ScrollEvent, phase, _, cx| {
                            // Text with more to show keeps the scroll over its area.
                            let (x, y): (f32, f32) = (event.position.x.into(), event.position.y.into());
                            let (left, top) = (fx + bubble_shape::PAD, fy + bubble_shape::PAD);
                            let over_text = text_scrolls
                                && x >= left
                                && x < left + bubble_shape::text_width()
                                && y >= top
                                && y < top + body_h;
                            if phase == DispatchPhase::Bubble && !over_text {
                                scroll_hub.update(cx, |h, cx| h.scroll_document(event, cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
            .into_any_element()
    }

    /// The text and buttons as real text, at full size, laid out with the
    /// line breaks worked out once.
    fn live_content(
        &self,
        index: usize,
        layout: &Layout,
        full_text: &str,
        theme: &Theme,
        hub: Entity<BubbleHub>,
        m: f32,
    ) -> gpui::Div {
        let line = |text: &str, pt: f32, height: f32| {
            div().h(px(height)).text_size(px(pt)).line_height(px(height)).whitespace_nowrap().child(text.to_string())
        };
        let title = div()
            .absolute()
            .left(px(m + plop_app::bubble_layout::POPOVER_PAD + 0.5))
            .top(px(m + layout.title_y))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.muted)
            .children(layout.title.iter().map(|l| line(l, TITLE_PT, TITLE_LINE)));
        // The whole passage is here, and scrolls when it is longer than its area.
        let passage = div()
            .id(("passage", index))
            .role(Role::Group)
            .aria_label(full_text.to_string())
            .absolute()
            // AppKit and GPUI place a line half a point apart; this lines the live text up with the picture.
            .left(px(m + plop_app::bubble_layout::POPOVER_PAD - 0.5))
            .top(px(m + layout.passage_y + 0.5))
            .w(px(Layout::text_width()))
            .h(px(layout.passage_h))
            .overflow_y_scroll()
            .children(layout.passage.iter().map(|l| line(l, PASSAGE_PT, PASSAGE_LINE)));
        let labels = card::button_labels();
        let button = |id: &'static str, n: usize, label: String| {
            let b = layout.buttons[n];
            div()
                .id((id, index))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .absolute()
                .left(px(m + b.x))
                .top(px(m + b.y))
                .w(px(b.w))
                .h(px(b.h))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(popover::BUTTON_RADIUS))
                .text_size(px(popover::BUTTON_PT))
                .cursor_pointer()
                .hover(|s| s.bg(gpui::hsla(0.0, 0.0, 0.0, 0.07)))
                .child(label)
        };
        let copy_hub = hub.clone();
        let dismiss_hub = hub;
        let [copy, dismiss] = labels;
        div()
            .absolute()
            .left(px(0.))
            .top(px(0.))
            .size_full()
            .child(title)
            .child(passage)
            .child(button("copy", 0, copy).on_click(move |_, _, cx| {
                copy_hub.update(cx, |h, cx| h.copy(index, cx));
            }))
            .child(button("dismiss", 1, dismiss).on_click(move |_, _, cx| {
                dismiss_hub.update(cx, |h, cx| h.dismiss(index, cx));
            }))
    }
}

/// The bubble whose window has to be brought to the front, if any.
fn to_raise(raised: Option<usize>, front: Option<usize>) -> Option<usize> {
    front.filter(|&f| raised != Some(f))
}

#[cfg(test)]
mod tests {
    fn st(key: bool, main: bool, app_active: bool) -> FrontState {
        FrontState { key, main, app_active }
    }

    #[test]
    fn front_is_restored_only_when_a_front_window_lost_key_in_an_active_app() {
        assert!(should_restore_front(st(true, true, true), st(false, false, true)));
        assert!(should_restore_front(st(false, true, true), st(false, true, true)));
        assert!(!should_restore_front(st(true, true, true), st(true, true, true)));
        assert!(!should_restore_front(st(false, false, true), st(false, false, true)));
        assert!(!should_restore_front(st(true, true, false), st(false, false, false)));
        assert!(!should_restore_front(st(true, true, true), st(false, false, false)));
    }

    fn idea(id: u64, row: usize) -> CommentCard {
        CommentCard { kind: CardKind::Idea, id, row, body: String::new(), replies: Vec::new(), draft: None }
    }

    #[test]
    fn a_new_bubble_at_a_crowded_place_still_gets_a_slot() {
        let mut cards: Vec<CommentCard> = (1..=COMMENT_SLOTS as u64).map(|i| idea(i, 2)).collect();
        cards.push(idea(99, 2));
        let picked = pick_cards(&cards, &(0..10), COMMENT_SLOTS, &[(CardKind::Idea, 99)]);
        assert_eq!(picked.len(), COMMENT_SLOTS);
        assert!(picked.iter().any(|c| c.id == 99));
    }

    #[test]
    fn without_a_new_bubble_the_nearest_the_top_win() {
        let cards = vec![idea(1, 5), idea(2, 1), idea(3, 3)];
        let picked = pick_cards(&cards, &(0..10), 2, &[]);
        assert_eq!(picked.iter().map(|c| c.id).collect::<Vec<_>>(), vec![2, 3]);
    }

    use super::*;

    #[test]
    fn a_bubble_not_yet_raised_is_brought_in_front_of_the_window_handle() {
        // Nothing is raised at the start, so the first bubble to open is
        // brought above the blue resize handle in the document's corner.
        assert_eq!(to_raise(None, Some(9)), Some(9));
        assert_eq!(to_raise(Some(9), Some(9)), None);
        assert_eq!(to_raise(Some(3), Some(9)), Some(9));
        assert_eq!(to_raise(Some(3), None), None);
    }

    #[test]
    fn a_reused_bubble_waits_for_its_own_pictures() {
        let mut hub = BubbleHub::new();
        let bubble = &mut hub.bubbles[0];
        assert!(!bubble.pictures_ready());
        bubble.ready_revision = Some(bubble.revision);
        assert!(bubble.pictures_ready());
        bubble.revision += 1;
        assert!(!bubble.pictures_ready());
    }

    fn anchors(visible: std::ops::Range<usize>, origin: f32) -> Anchors {
        let rows = (0..3).map(|i| crate::editor::Anchor {
            top: i as f32 * 60., bottom: i as f32 * 60. + 40., heading: false, empty: false,
        }).collect();
        Anchors { rows, visible, origin }
    }

    #[test]
    fn scrolling_is_the_move_of_the_first_paragraph_on_screen() {
        let old = anchors(0..2, 40.);
        let new = anchors(1..3, 30.);
        assert_eq!(scroll_delta(&old, &new), -10.);
        assert_eq!(scroll_delta(&old, &anchors(2..3, -100.)), 0.);
    }

    #[test]
    fn a_changed_number_of_paragraphs_is_not_scrolling() {
        let old = anchors(0..2, 50.);
        let mut new = anchors(0..2, 10.);
        new.rows = old.rows[..2].into();
        assert_eq!(scroll_delta(&old, &new), 0.);
    }

    #[test]
    fn a_member_whose_pictures_are_not_ready_is_a_child_so_it_can_draw() {
        // The 0.4.5 bug: no blue bubble could draw its pictures, so none was ever shown.
        let plan = window_plan(true, false, true, false, false, false);
        assert_eq!(plan.presence, Presence { shown: false, child: true });
        assert_eq!(plan.presence.alpha(), 0.0);
        assert!(plan.presence.ignores_mouse());
        assert!(plan.update, "it is added although nothing is shown yet");
    }

    #[test]
    fn a_parked_bubble_is_not_a_child_and_a_ready_member_is_shown() {
        let parked = window_plan(false, true, true, false, false, false);
        assert_eq!(parked.presence, Presence { shown: false, child: false });
        assert!(!parked.update);
        let ready = window_plan(true, true, true, false, false, false);
        assert_eq!(ready.presence, Presence { shown: true, child: true });
        assert_eq!(ready.presence.alpha(), 1.0);
        assert!(!ready.presence.ignores_mouse());
        assert!(ready.update);
        assert!(!window_plan(true, true, true, false, true, true).update);
    }

    #[test]
    fn a_bubble_leaving_the_document_is_taken_out_of_the_children() {
        let plan = window_plan(false, true, true, false, true, true);
        assert_eq!(plan.presence, Presence { shown: false, child: false });
        assert!(plan.update);
    }

    #[test]
    fn a_gone_or_typing_member_is_hidden_but_stays_a_child() {
        assert_eq!(window_plan(true, true, true, true, true, true).presence, Presence { shown: false, child: true });
        assert_eq!(window_plan(true, true, false, false, true, true).presence, Presence { shown: false, child: true });
    }

    #[test]
    fn window_plan_keeps_its_invariants_over_every_combination() {
        for bits in 0..64u32 {
            let [member, ready, open, gone, flag, child] = [0, 1, 2, 3, 4, 5].map(|k| bits >> k & 1 == 1);
            let plan = window_plan(member, ready, open, gone, flag, child);
            if member && !ready {
                assert!(plan.presence.child, "pictures pending and member implies child");
            }
            if !member {
                assert!(!plan.presence.child && !plan.presence.shown, "not a member is not a child");
            }
            if plan.presence.shown {
                assert!(plan.presence.child);
            }
            // After the update the window and the flag agree, so nothing more is asked.
            assert!(!window_plan(member, ready, open, gone, plan.presence.shown, plan.presence.child).update);
        }
    }

    #[test]
    fn only_shown_bubbles_are_children() {
        assert_eq!(child_change(false, true), ChildChange::Add);
        assert_eq!(child_change(true, false), ChildChange::Remove);
        assert_eq!(child_change(true, true), ChildChange::Keep);
        assert_eq!(child_change(false, false), ChildChange::Keep);
    }

    #[test]
    fn parked_bubbles_are_far_and_apart() {
        assert!(parked(0).y < -50_000.0);
        assert!(parked(1).y - parked(0).y >= 100.0);
    }

    #[test]
    fn the_motion_sleeps_once_the_bubbles_are_placed() {
        let mut m = Motion::new(2);
        m.set_rests(&[Vec2::new(10.0, 10.0), Vec2::new(10.0, 80.0)]);
        m.set_state(0, State::Idle);
        m.set_pointer(Some(Vec2::new(60.0, 30.0)));
        assert!(!m.is_at_rest());
        for _ in 0..120 {
            m.step(Duration::from_millis(16));
        }
        m.set_pointer(None);
        for _ in 0..120 {
            m.step(Duration::from_millis(16));
        }
        assert!(m.is_at_rest());
        assert_eq!(m.position(0), Vec2::new(10.0, 10.0));
    }
}
