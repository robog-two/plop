//! The eight bubbles. Each is a small window of its own, attached to the
//! document window, anchored to a paragraph.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    div, font, img, point, prelude::*, px, size, App, Bounds, ClipboardItem, Context, Entity, FontWeight,
    RenderImage, Role, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions,
};
use plop_app::bubble_layout::{expanded, place, Metrics, Mode, Rect, Side};
use plop_app::sample::{passages, Passage};
use plop_app::strings::t;
use plop_app::typing::{TypingGate, RETURN_DELAY};

use crate::editor::Anchor;
use crate::glass::{self, Block};
use crate::platform::{self, NsWindow};
use crate::theme::Theme;
use crate::Root;

/// How many times bubble views were built and how long that took, for the self check.
pub static RENDER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RASTER_COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RASTER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static RENDER_NANOS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub const BUBBLE_COUNT: usize = 8;
const METRICS: Metrics = Metrics { size: 40.0, gap: 8.0, inset: 8.0, spacing: 8.0 };
const CARD_WIDTH: f32 = 300.0;
const CARD_HEIGHT: f32 = 232.0;
/// Space above the document taken by the toolbar.
const TOOLBAR_HEIGHT: f32 = 40.0;

pub struct Bubble {
    pub side: Side,
    pub paragraph: Option<usize>,
    pub passage: Passage,
    pub dismissed: bool,
    pub expanded: bool,
    /// Whether the bubble's paragraph is on screen and the typing gate is open.
    pub shown: bool,
    pub mode: Mode,
    pub rect: Rect,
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
}

impl BubbleHub {
    fn new() -> Self {
        let bubbles = passages()
            .into_iter()
            .take(BUBBLE_COUNT)
            .enumerate()
            .map(|(i, passage)| Bubble {
                side: if i % 2 == 0 { Side::Left } else { Side::Right },
                paragraph: None,
                passage,
                dismissed: false,
                expanded: false,
                shown: false,
                mode: Mode::Outside,
                rect: Rect::new(0.0, 0.0, METRICS.size, METRICS.size),
                window: None,
                handle: None,
            })
            .collect();
        BubbleHub { bubbles, parent: None, anchors: Vec::new(), gate: TypingGate::default(), started: Instant::now() }
    }

    /// Opens the eight bubble windows and attaches them to the document window.
    pub fn start(parent: WindowHandle<Root>, cx: &mut App) -> Entity<BubbleHub> {
        let hub = cx.new(|_| BubbleHub::new());
        let parent_ns = parent.update(cx, |_, window, _| platform::ns_window(window)).ok().flatten();
        hub.update(cx, |h, _| h.parent = parent_ns);
        for index in 0..BUBBLE_COUNT {
            let view_hub = hub.clone();
            let opened = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(0.), px(0.)), size(px(METRICS.size), px(METRICS.size))))),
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

    /// A key was pressed in the document. Bubbles hide now and return one
    /// second after the last key.
    pub fn key_pressed(&mut self, cx: &mut Context<Self>) {
        self.gate.key_pressed(self.now());
        for b in &mut self.bubbles {
            b.expanded = false;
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

    pub fn set_hover(&mut self, index: usize, hovered: bool, cx: &mut Context<Self>) {
        let b = &mut self.bubbles[index];
        if b.expanded != hovered && b.shown {
            b.expanded = hovered;
            self.apply(cx);
        }
    }

    pub fn dismiss(&mut self, index: usize, cx: &mut Context<Self>) {
        self.bubbles[index].dismissed = true;
        self.bubbles[index].expanded = false;
        self.apply(cx);
    }

    pub fn copy(&mut self, index: usize, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.bubbles[index].passage.text.clone()));
    }

    /// Moves and shows or hides every bubble to match the document window,
    /// the scroll position and the typing gate.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(parent) = self.parent else { return };
        let window = platform::frame(parent);
        let screen = platform::screen_area(parent);
        let document = Rect::new(window.x, window.y + TOOLBAR_HEIGHT, window.w, window.h - TOOLBAR_HEIGHT);
        let open = !self.gate.hidden(self.now());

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
            let Some(ns) = b.window else { continue };
            let target = if b.expanded && b.shown {
                expanded(b.side, b.mode, &b.rect, CARD_WIDTH, CARD_HEIGHT, &screen)
            } else {
                b.rect
            };
            if platform::frame(ns) != target {
                platform::set_frame(ns, &target);
            }
            platform::set_visible(ns, b.shown);
        }
        cx.notify();
    }
}

pub struct BubbleView {
    hub: Entity<BubbleHub>,
    index: usize,
    /// The bent text, kept until the size or appearance changes.
    glass: Option<((bool, bool), Arc<RenderImage>)>,
}

impl Render for BubbleView {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        let started = Instant::now();
        let element = self.build(window, cx);
        RENDER_NANOS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        element
    }
}

impl BubbleView {
    /// The passage drawn flat and bent by the lens, as an image of `w` by `h` points.
    fn bent_text(&mut self, open: bool, theme: &Theme, passage: &Passage) -> Option<Arc<RenderImage>> {
        let key = (open, theme.dark);
        if let Some((cached, image)) = &self.glass {
            if *cached == key {
                return Some(image.clone());
            }
        }
        let started = Instant::now();
        let text = theme.text;
        let rgba = |c: gpui::Hsla| {
            let c = gpui::Rgba::from(c);
            [c.r, c.g, c.b, c.a]
        };
        let scale = 2.0;
        let image = if open {
            let blocks = [
                Block { text: &passage.title, x: 14.0, y: 14.0, w: CARD_WIDTH - 28.0, h: 32.0, font_pt: 12.0, line_pt: 15.0, bold: true, rgba: rgba(theme.muted) },
                Block { text: &passage.text, x: 14.0, y: 52.0, w: CARD_WIDTH - 28.0, h: 124.0, font_pt: 13.0, line_pt: 19.0, bold: false, rgba: rgba(text) },
            ];
            let flat = glass::rasterize(CARD_WIDTH, CARD_HEIGHT, scale, &blocks)?;
            glass::to_image(glass::lens_card(&flat, 0.8, 0.6), flat.w, flat.h)?
        } else {
            let canvas = 96.0;
            let blocks = [Block { text: &passage.text, x: 10.0, y: 12.0, w: canvas - 20.0, h: canvas - 24.0, font_pt: 8.5, line_pt: 10.5, bold: false, rgba: rgba(text) }];
            let flat = glass::rasterize(canvas, canvas, scale, &blocks)?;
            let out = (METRICS.size * scale) as usize;
            glass::to_image(glass::lens_bubble(&flat, out), out, out)?
        };
        RASTER_NANOS.fetch_add(started.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        RASTER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.glass = Some((key, image.clone()));
        Some(image)
    }

    fn build(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = Theme::for_appearance(window.appearance());
        let reduce = platform::reduce_transparency();
        let hub = self.hub.clone();
        let index = self.index;
        let (open, passage) = {
            let h = self.hub.read(cx);
            let b = &h.bubbles[index];
            (b.expanded && b.shown, b.passage.clone())
        };
        let image = self.bent_text(open, &theme, &passage);
        let hover_hub = hub.clone();
        let root = div()
            .id(("bubble", index))
            .role(Role::Group)
            .aria_label(t("accessibility.bubble"))
            .size_full()
            .font(font(".SystemUIFont"))
            .text_color(theme.text)
            .on_hover(move |hovered, _, cx| {
                hover_hub.update(cx, |h, cx| h.set_hover(index, *hovered, cx));
            });
        let glint = |left: f32, top: f32, w: f32, h: f32| {
            div().absolute().left(px(left)).top(px(top)).w(px(w)).h(px(h)).rounded_full().bg(theme.glint)
        };
        if !open {
            return root
                .child(
                    div()
                        .relative()
                        .size(px(METRICS.size))
                        .child(
                            div()
                                .absolute()
                                .size_full()
                                .rounded_full()
                                .bg(theme.glass(theme.bubble, reduce))
                                .border_1()
                                .border_color(theme.bubble_border),
                        )
                        .children(image.map(|i| img(gpui::ImageSource::Render(i)).absolute().size_full()))
                        .child(glint(9.0, 4.0, 14.0, 5.0)),
                )
                .into_any_element();
        }
        let button = |id: &'static str, label: String| {
            div()
                .id((id, index))
                .role(Role::Button)
                .aria_label(label.clone())
                .px_2()
                .py_1()
                .rounded_md()
                .text_size(px(12.))
                .cursor_pointer()
                .hover(move |s| s.bg(theme.button_hover))
                .child(label)
        };
        let copy_hub = hub.clone();
        let dismiss_hub = hub;
        root.child(
            div()
                .relative()
                .size_full()
                .rounded(px(16.))
                .overflow_hidden()
                .bg(theme.glass(theme.card, reduce))
                .border_1()
                .border_color(theme.card_border)
                .children(image.map(|i| img(gpui::ImageSource::Render(i)).absolute().size_full()))
                .child(glint(18.0, 3.0, 90.0, 5.0))
                .child(
                    div()
                        .absolute()
                        .left(px(14.))
                        .bottom(px(12.))
                        .flex()
                        .gap_1()
                        .child(button("copy", t("bubble.copy")).on_click(move |_, _, cx| {
                            copy_hub.update(cx, |h, cx| h.copy(index, cx));
                        }))
                        .child(button("dismiss", t("bubble.dismiss")).on_click(move |_, _, cx| {
                            dismiss_hub.update(cx, |h, cx| h.dismiss(index, cx));
                        })),
                ),
        )
        .into_any_element()
    }
}
