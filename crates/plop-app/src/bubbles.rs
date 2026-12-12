//! The eight bubbles. Each is a small window of its own, attached to the
//! document window, anchored to a paragraph. At rest a bubble is a glass
//! droplet with the passage bent inside it. Under the pointer it grows into a
//! plain popover with the passage as regular text.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, img, point, prelude::*, px, size, App, Bounds, BoxShadow, ClipboardItem, Context, Entity, FontWeight,
    RenderImage, Role, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use plop_app::bubble_layout::{
    expanded, place, popover_height, Metrics, Mode, Rect, Side, POPOVER_BUTTON_GAP, POPOVER_BUTTON_HEIGHT, POPOVER_MAX_HEIGHT, POPOVER_PAD,
    POPOVER_TITLE_GAP, POPOVER_WIDTH,
};
use plop_app::droplet;
use plop_app::fonts::Weight;
use plop_app::lens::{self, GlassKey};
use plop_app::sample::{passages, Passage};
use plop_app::strings::t;
use plop_app::transition::{self, inflate, lerp, lerp_rect, HoverGate, Transition, GRACE_MS};
use plop_app::typing::{TypingGate, RETURN_DELAY};

use crate::editor::Anchor;
use crate::glass::{self, Block};
use crate::platform::{self, NsWindow};
use crate::theme::Theme;
use crate::{Root, TITLE_BAR_HEIGHT};

/// How many times bubble views were built and how long that took, for the self check.
pub static RENDER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RENDER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// How many times a droplet picture was built, and how long that took.
pub static RASTER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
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
const METRICS: Metrics = Metrics { size: 40.0, gap: 8.0, inset: 8.0, spacing: 8.0 };
/// Transparent room around what is seen, so shadows are not cut off. The
/// window is this much larger than the bubble on every side. Pointer hover is
/// decided by the inner shape, so this does not widen the hover area.
const MARGIN: f32 = 24.0;
/// The size of the square the passage is first drawn flat on, in points.
const DROPLET_CANVAS: f32 = 96.0;
const PASSAGE_PT: f32 = 13.5;
const PASSAGE_LINE: f32 = 20.0;
const TITLE_PT: f32 = 11.5;
const TITLE_LINE: f32 = 15.0;

pub struct Bubble {
    pub side: Side,
    pub paragraph: Option<usize>,
    pub passage: Passage,
    pub dismissed: bool,
    /// Whether the popover is wanted open.
    pub expanded: bool,
    /// Whether the bubble's paragraph is on screen and the typing gate is open.
    pub shown: bool,
    pub mode: Mode,
    /// Where the droplet sits. The open or closed size is kept apart from
    /// this, so movement can be worked out separately.
    pub rect: Rect,
    /// What is seen right now, between the droplet and the popover.
    pub visible: Rect,
    /// How big the droplet is drawn, 0 to 1, around its centre.
    pub scale: f32,
    /// How opaque the droplet is drawn, 0 to 1.
    pub opacity: f32,
    pub hover: HoverGate,
    pub anim: Transition,
    /// Set only by the development snapshots, to hold a moment of the change.
    pub frozen: Option<f32>,
    /// The size of the open popover, from the passage.
    pub card_w: f32,
    pub card_h: f32,
    /// The part of the popover that shows the passage.
    pub text_h: f32,
    window: Option<NsWindow>,
    pub handle: Option<WindowHandle<BubbleView>>,
}

impl Bubble {
    pub fn window(&self) -> Option<NsWindow> {
        self.window
    }
}

pub struct BubbleHub {
    pub bubbles: Vec<Bubble>,
    parent: Option<NsWindow>,
    anchors: Vec<Anchor>,
    gate: TypingGate,
    started: Instant,
    ticking: bool,
}

impl BubbleHub {
    fn new() -> Self {
        let inner = POPOVER_WIDTH - 2.0 * POPOVER_PAD;
        let bubbles = passages()
            .into_iter()
            .take(BUBBLE_COUNT)
            .enumerate()
            .map(|(i, passage)| {
                let title_h = glass::measure(&passage.title, inner, TITLE_PT, TITLE_LINE, Weight::Semibold);
                let text_h = glass::measure(&passage.text, inner, PASSAGE_PT, PASSAGE_LINE, Weight::Regular);
                let (card_h, text_h) = popover_height(title_h, text_h);
                Bubble {
                    side: if i % 2 == 0 { Side::Left } else { Side::Right },
                    paragraph: None,
                    passage,
                    dismissed: false,
                    expanded: false,
                    shown: false,
                    mode: Mode::Outside,
                    rect: Rect::new(0.0, 0.0, METRICS.size, METRICS.size),
                    visible: Rect::new(0.0, 0.0, METRICS.size, METRICS.size),
                    scale: 1.0,
                    opacity: 1.0,
                    hover: HoverGate::default(),
                    anim: Transition::default(),
                    frozen: None,
                    card_w: POPOVER_WIDTH,
                    card_h,
                    text_h,
                    window: None,
                    handle: None,
                }
            })
            .collect();
        BubbleHub {
            bubbles,
            parent: None,
            anchors: Vec::new(),
            gate: TypingGate::default(),
            started: Instant::now(),
            ticking: false,
        }
    }

    /// Opens the eight bubble windows and attaches them to the document window.
    pub fn start(parent: WindowHandle<Root>, cx: &mut App) -> Entity<BubbleHub> {
        let hub = cx.new(|_| BubbleHub::new());
        let parent_ns = parent.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten();
        hub.update(cx, |h, _| h.parent = parent_ns);
        // The offscreen snapshots lay a window out at the size it was opened
        // with, so they open it as large as it ever gets.
        let (open_w, open_h) = if std::env::var("PLOP_SNAPSHOT").is_ok() {
            (POPOVER_WIDTH + 2.0 * MARGIN, POPOVER_MAX_HEIGHT + 2.0 * MARGIN)
        } else {
            (METRICS.size + 2.0 * MARGIN, METRICS.size + 2.0 * MARGIN)
        };
        for index in 0..BUBBLE_COUNT {
            let view_hub = hub.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(open_w), px(open_h))))),
                    titlebar: None,
                    focus: false,
                    show: false,
                    kind: WindowKind::PopUp,
                    is_movable: false,
                    is_resizable: false,
                    window_background: WindowBackgroundAppearance::Transparent,
                    ..Default::default()
                },
                move |_, cx| cx.new(|_| BubbleView { hub: view_hub, index, glass: None }),
            );
            let hub = hub.clone();
            cx.spawn(async move |cx| {
                let handle = opened.await?;
                cx.update(|cx| {
                    let ns = handle.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten();
                    if let (Some(ns), Some(parent)) = (ns, parent_ns) {
                        platform::attach_bubble(ns, parent);
                        platform::set_visible(ns, false);
                        hub.update(cx, |h, cx| {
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
        hub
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

    /// A key was pressed in the document. Bubbles hide now and return one
    /// second after the last key.
    pub fn key_pressed(&mut self, cx: &mut Context<Self>) {
        self.gate.key_pressed(self.now());
        for b in &mut self.bubbles {
            b.hover = HoverGate::default();
        }
        self.apply(cx);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(RETURN_DELAY + Duration::from_millis(30)).await;
            this.update(cx, |hub, cx| hub.apply(cx)).ok();
        })
        .detach();
    }

    /// Closes the bubble windows, when the document window closes.
    pub fn close_all(&mut self) {
        for b in &mut self.bubbles {
            if let Some(ns) = b.window.take() {
                platform::close(ns);
            }
        }
    }

    pub fn set_anchors(&mut self, anchors: Vec<Anchor>, cx: &mut Context<Self>) {
        self.anchors = anchors;
        // Anchor the bubbles to the first body paragraphs, left and right in turn.
        let body: Vec<usize> =
            self.anchors.iter().enumerate().filter(|(_, a)| !a.heading && !a.empty).map(|(i, _)| i).collect();
        for (i, b) in self.bubbles.iter_mut().enumerate() {
            b.paragraph = body.get(i).copied();
        }
        self.apply(cx);
    }

    /// The pointer came over or left a bubble. Leaving is only counted after a
    /// short grace, so the popover does not close under a pointer that is
    /// heading for Copy or wobbling at the edge.
    pub fn set_hover(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        let now = self.now_ms();
        let gate = &mut self.bubbles[index].hover;
        if hovered {
            gate.enter();
        } else {
            gate.leave(now);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(GRACE_MS as u64 + 20)).await;
                this.update(cx, |hub, cx| hub.apply(cx)).ok();
            })
            .detach();
        }
        self.apply(cx);
    }

    pub fn dismiss(&mut self, index: usize, cx: &mut Context<Self>) {
        let b = &mut self.bubbles[index];
        b.dismissed = true;
        b.hover = HoverGate::default();
        b.anim = Transition::default();
        self.apply(cx);
    }

    pub fn copy(&mut self, index: usize, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.bubbles[index].passage.text.clone()));
    }

    /// Moves, resizes and shows or hides every bubble to match the document
    /// window, the scroll position, the typing gate, the pointer and the
    /// change between droplet and popover.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let started = Instant::now();
        self.apply_now(cx);
        if let Ok(mut log) = APPLY_LOG.lock() {
            log.push((epoch_ms(), started.elapsed().as_nanos() as u64));
        }
    }

    fn apply_now(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self.parent else { return };
        let window = platform::frame(parent);
        let screen = platform::screen_area(parent);
        let document = Rect::new(window.x, window.y + TITLE_BAR_HEIGHT, window.w, window.h - TITLE_BAR_HEIGHT);
        let open = !self.gate.hidden(self.now());
        let now = self.now_ms();
        let reduce_motion = platform::reduce_motion();

        for side in [Side::Left, Side::Right] {
            let members: Vec<usize> = (0..self.bubbles.len())
                .filter(|&i| {
                    let b = &self.bubbles[i];
                    b.side == side && !b.dismissed && b.paragraph.and_then(|p| self.anchors.get(p)).is_some_and(|a| a.top.is_some())
                })
                .collect();
            let tops: Vec<f32> =
                members.iter().map(|&i| window.y + self.anchors[self.bubbles[i].paragraph.unwrap()].top.unwrap()).collect();
            let placed = place(side, &document, &screen, &METRICS, &tops, &[]);
            for b in self.bubbles.iter_mut().filter(|b| b.side == side) {
                b.shown = false;
            }
            for (&i, placement) in members.iter().zip(placed) {
                let b = &mut self.bubbles[i];
                b.shown = open;
                b.mode = placement.mode;
                b.rect = placement.rect;
            }
        }
        for b in &mut self.bubbles {
            let want = b.shown && b.hover.wants_open(now);
            if !b.shown {
                b.anim = Transition::default();
            }
            if b.expanded != want {
                b.expanded = want;
                b.anim.retarget(now, want, reduce_motion);
            }
            let Some(ns) = b.window else { continue };
            let p = b.frozen.unwrap_or_else(|| b.anim.progress(now));
            let look = transition::look(p, reduce_motion);
            let open_rect = expanded(b.side, b.mode, &b.rect, b.card_w, b.card_h, &screen);
            b.visible = lerp_rect(&b.rect, &open_rect, look.shape);
            let target = inflate(&b.visible, MARGIN);
            if platform::frame(ns) != target {
                platform::set_frame(ns, &target);
            }
            platform::set_visible(ns, b.shown);
        }
        self.keep_ticking(cx);
        cx.notify();
    }

    /// While a change is running, look again every frame.
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        let now = self.now_ms();
        let active = self.bubbles.iter().any(|b| b.frozen.is_none() && b.anim.active(now));
        if !active || self.ticking {
            return;
        }
        self.ticking = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |hub, cx| {
                        hub.apply(cx);
                        let active = hub.bubbles.iter().any(|b| b.frozen.is_none() && b.anim.active(hub.now_ms()));
                        if !active {
                            hub.ticking = false;
                        }
                        active
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }
}

pub struct BubbleView {
    hub: Entity<BubbleHub>,
    index: usize,
    /// The droplet picture, kept until the appearance, transparency setting
    /// or screen scale changes.
    glass: Option<(GlassKey, Arc<RenderImage>)>,
}

impl Render for BubbleView {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        let element = self.build(window, cx);
        let took = started.elapsed().as_nanos() as u64;
        if let Ok(mut log) = FRAME_LOG.lock() {
            log.push((self.index, epoch_ms(), took));
        }
        RENDER_NANOS.fetch_add(took, std::sync::atomic::Ordering::Relaxed);
        RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        element
    }
}

impl BubbleView {
    /// The droplet with the passage bent inside it, drawn at the window's own
    /// scale factor and built again only when its key changes.
    fn droplet_image(&mut self, key: GlassKey, passage: &Passage) -> Option<Arc<RenderImage>> {
        if let Some((cached, image)) = &self.glass {
            if *cached == key {
                return Some(image.clone());
            }
        }
        let started = Instant::now();
        let scale = key.scale();
        let pal = droplet::palette(key.dark, key.solid);
        let diameter = (METRICS.size * scale).round() as usize;
        let margin = (MARGIN * scale).round() as usize;
        let side = diameter + 2 * margin;
        let [r, g, b] = pal.text;
        let blocks = [Block {
            text: &passage.text,
            x: 10.0,
            y: 12.0,
            w: DROPLET_CANVAS - 20.0,
            h: DROPLET_CANVAS - 24.0,
            font_pt: 8.5,
            line_pt: 10.5,
            rgba: [r, g, b, 1.0],
        }];
        // Draw the flat text at twice the scale, so shrinking it is smooth.
        let flat = glass::rasterize(DROPLET_CANVAS, DROPLET_CANVAS, scale * 2.0, &blocks)?;
        let text = lens::lens_bubble(&flat, diameter);
        let image = glass::to_image(droplet::render(&text, diameter, side, &pal), side, side)?;
        RASTER_NANOS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        RASTER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.glass = Some((key, image.clone()));
        Some(image)
    }

    fn build(&mut self, window: &mut gpui::Window, _cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = Theme::current(window);
        let reduce_transparency = platform::reduce_transparency();
        let reduce_motion = platform::reduce_motion();
        let hub = self.hub.clone();
        let index = self.index;
        let (p, passage, card_w, card_h, text_h, scale, opacity, visible) = {
            let h = hub.read(_cx);
            let b = &h.bubbles[index];
            (h.progress(index), b.passage.clone(), b.card_w, b.card_h, b.text_h, b.scale, b.opacity, b.visible)
        };
        let look = transition::look(p, reduce_motion);
        let (vis_w, vis_h) = (visible.w, visible.h);
        let (win_w, win_h) = (vis_w + 2.0 * MARGIN, vis_h + 2.0 * MARGIN);

        let image = if look.droplet > 0.0 {
            self.droplet_image(GlassKey::new(theme.dark, reduce_transparency, window.scale_factor()), &passage)
        } else {
            None
        };

        let hover_hub = hub.clone();
        let radius = lerp(METRICS.size / 2.0, 10.0, look.shape).min(vis_w.min(vis_h) / 2.0);
        let (shadow_a, soft_a) = if theme.dark { (0.55, 0.35) } else { (0.20, 0.12) };
        let shadow = |dy: f32, blur: f32, a: f32| BoxShadow {
            color: gpui::hsla(0.0, 0.0, 0.0, a),
            offset: point(px(0.), px(dy)),
            blur_radius: px(blur),
            spread_radius: px(0.),
            inset: false,
        };

        let surface = div()
            .absolute()
            .size_full()
            .rounded(px(radius))
            .bg(theme.card)
            .opacity(look.surface)
            .shadow(vec![shadow(6.0, 20.0, shadow_a), shadow(1.0, 3.0, soft_a)]);

        // The picture stands in for the passage, so its text is the passage.
        let (dw, dh) = (win_w * scale, win_h * scale);
        let droplet = div()
            .id(("droplet", index))
            .role(Role::Image)
            .aria_label(passage.text.clone())
            .absolute()
            .left(px((win_w - dw) / 2.0 - MARGIN))
            .top(px((win_h - dh) / 2.0 - MARGIN))
            .w(px(dw))
            .h(px(dh))
            .opacity(look.droplet * opacity)
            .children(image.map(|i| img(gpui::ImageSource::Render(i)).size_full()));

        let button = |id: &'static str, label: String| {
            div()
                .id((id, index))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .h(px(POPOVER_BUTTON_HEIGHT))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .bg(theme.button)
                .text_size(px(12.))
                .text_color(theme.text)
                .cursor_pointer()
                .hover(|s| s.opacity(0.75))
                .child(label)
        };
        let copy_hub = hub.clone();
        let dismiss_hub = hub;
        let content = (look.text > 0.0).then(|| {
            div()
                .absolute()
                .left(px(0.))
                .top(px(0.))
                .w(px(card_w))
                .h(px(card_h))
                .p(px(POPOVER_PAD))
                .flex()
                .flex_col()
                .opacity(look.text)
                .text_color(theme.text)
                .child(
                    div()
                        .mb(px(POPOVER_TITLE_GAP))
                        .text_size(px(TITLE_PT))
                        .line_height(px(TITLE_LINE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted)
                        .child(passage.title.clone()),
                )
                .child(
                    div()
                        .id(("passage", index))
                        .h(px(text_h))
                        .flex_shrink_0()
                        .overflow_y_scroll()
                        .text_size(px(PASSAGE_PT))
                        .line_height(px(PASSAGE_LINE))
                        .child(passage.text.clone()),
                )
                .child(
                    div()
                        .mt(px(POPOVER_BUTTON_GAP))
                        .flex()
                        .gap(px(8.))
                        .child(button("copy", t("bubble.copy")).on_click(move |_, _, cx| {
                            copy_hub.update(cx, |h, cx| h.copy(index, cx));
                        }))
                        .child(button("dismiss", t("bubble.dismiss")).on_click(move |_, _, cx| {
                            dismiss_hub.update(cx, |h, cx| h.dismiss(index, cx));
                        })),
                )
        });
        let clip = div().absolute().size_full().rounded(px(radius)).overflow_hidden().children(content);

        div()
            .id(("bubble", index))
            .role(Role::Group)
            .aria_label(t("accessibility.bubble"))
            .w(px(win_w))
            .h(px(win_h))
            .font(plop_app::fonts::default_font())
            .text_color(theme.text)
            .child(
                div()
                    .id(("visible", index))
                    .absolute()
                    .left(px(MARGIN))
                    .top(px(MARGIN))
                    .w(px(vis_w))
                    .h(px(vis_h))
                    .on_hover(move |hovered, _, cx| {
                        hover_hub.update(cx, |h, cx| h.set_hover(index, *hovered, cx));
                    })
                    .child(surface)
                    .child(droplet)
                    .child(clip),
            )
            .into_any_element()
    }
}
