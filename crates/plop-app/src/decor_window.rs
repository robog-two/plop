//! The window decor on screen. See decor.rs for the sizes and the math.
//!
//! The artwork reaches a little past the document window, so it lives in its own
//! small transparent window. GPUI opens it as a pop up, which floats above every
//! app, so it is given a normal level and attached to the document window as a
//! child. That keeps it behind other apps whenever the document is, and AppKit
//! moves it with the document. It can never become the key window, so a click on
//! it cannot take the keyboard from the document. Transparent pixels in a window
//! like this let clicks through to what is underneath.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use image::{Frame, RgbaImage};

use gpui::{
    div, img, point, prelude::*, px, size, App, Bounds, Context, CursorStyle, DragMoveEvent, Entity, Hsla,
    MouseButton, ObjectFit, Render, RenderImage, Role, Subscription, Window, WindowBackgroundAppearance,
    WindowHandle, WindowKind, WindowOptions,
};
use objc2::runtime::{AnyObject, Bool};
use objc2::{class, msg_send};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use plop_app::bubble_layout::Rect;
use plop_app::decor::{self, Point};
use plop_app::decor_raster;
use plop_app::strings::t;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

type NsWindow = *mut AnyObject;

const SVG: &[u8] = include_bytes!("../assets/windowdecor.svg");
/// The white ring around the artwork, its own SVG so it is drawn with the same
/// renderer, and so the same antialiasing, as the artwork. Its canvas is the
/// handle's whole picture; see the comment at the top of that file.
const RING_SVG: &[u8] = include_bytes!("../assets/windowdecor-ring.svg");
/// Both are drawn from their SVGs at this many times the display's pixels,
/// then averaged down in decor_raster.rs, which is what smooths their edges.
const RENDER_SCALE: f32 = 4.0;

/// The handle's picture for a display with this many pixels to the point: the
/// artwork over its white ring, exactly as many pixels as the handle's window
/// has, so nothing is resampled when it is drawn.
fn build_image(cx: &App, scale: f32) -> Option<Arc<RenderImage>> {
    let art = cx.svg_renderer().render_single_frame(SVG, scale * RENDER_SCALE).ok()?;
    let ring = cx.svg_renderer().render_single_frame(RING_SVG, scale * RENDER_SCALE).ok()?;
    let (art_size, ring_size) = (art.size(0), ring.size(0));
    let (art_w, art_h) = (art_size.width.0 as usize, art_size.height.0 as usize);
    let (ring_w, ring_h) = (ring_size.width.0 as usize, ring_size.height.0 as usize);
    let factor = decor_raster::supersample_factor(art_w, decor::art_size().0, scale);
    let (w, h) = decor::handle_size();
    let (px_w, px_h, bytes) = decor_raster::compose(
        &decor_raster::Raster { bytes: art.as_bytes(0)?, w: art_w, h: art_h },
        &decor_raster::Raster { bytes: ring.as_bytes(0)?, w: ring_w, h: ring_h },
        factor,
        w,
        h,
        scale,
    );
    let image = RgbaImage::from_raw(px_w as u32, px_h as u32, bytes)?;
    Some(Arc::new(RenderImage::new(vec![Frame::new(image)])))
}

const NS_WINDOW_ABOVE: isize = 1;
const NS_NORMAL_WINDOW_LEVEL: isize = 0;
const NS_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
const NS_FULL_SCREEN_MASK: usize = 1 << 14;

// AppKit helpers. Rectangles are flipped between AppKit's (origin at the bottom
// left of the primary screen) and ours (origin at the top left).

fn ns_window(window: &Window) -> Option<NsWindow> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else { return None };
    let view = handle.ns_view.as_ptr() as *mut AnyObject;
    let ns_window: NsWindow = unsafe { msg_send![view, window] };
    (!ns_window.is_null()).then_some(ns_window)
}

fn primary_screen_height() -> f64 {
    unsafe {
        let screens: *mut AnyObject = msg_send![class!(NSScreen), screens];
        let first: *mut AnyObject = msg_send![screens, objectAtIndex: 0usize];
        let frame: NSRect = msg_send![first, frame];
        frame.size.height
    }
}

fn flip(frame: NSRect) -> Rect {
    let top = primary_screen_height() - frame.origin.y - frame.size.height;
    Rect::new(frame.origin.x as f32, top as f32, frame.size.width as f32, frame.size.height as f32)
}

fn frame_of(window: NsWindow) -> Rect {
    let frame: NSRect = unsafe { msg_send![window, frame] };
    flip(frame)
}

fn set_frame(window: NsWindow, rect: &Rect) {
    // Called inside GPUI updates, so the change is queued until the App is free.
    crate::platform::queue_frame(window, rect);
}

/// The part of the screen holding the window that is free of the menu bar and Dock.
fn screen_area(window: NsWindow) -> Rect {
    unsafe {
        let mut screen: *mut AnyObject = msg_send![window, screen];
        if screen.is_null() {
            screen = msg_send![class!(NSScreen), mainScreen];
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        flip(visible)
    }
}

fn min_size(window: NsWindow) -> (f32, f32) {
    let min: NSSize = unsafe { msg_send![window, minSize] };
    (decor::MIN_WINDOW_WIDTH.max(min.width as f32), decor::MIN_WINDOW_HEIGHT.max(min.height as f32))
}

fn is_full_screen(window: NsWindow) -> bool {
    let mask: usize = unsafe { msg_send![window, styleMask] };
    mask & NS_FULL_SCREEN_MASK != 0
}

fn pointer_location() -> Point {
    let at: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    Point::new(at.x as f32, (primary_screen_height() - at.y) as f32)
}

fn left_button_down() -> bool {
    let buttons: usize = unsafe { msg_send![class!(NSEvent), pressedMouseButtons] };
    buttons & 1 != 0
}

/// Turns a GPUI pop up into the handle's window, as described at the top.
fn attach_child(handle: NsWindow, parent: NsWindow) {
    unsafe {
        crate::platform::never_key(handle);
        crate::platform::make_borderless(handle);
        let _: () = msg_send![handle, setLevel: NS_NORMAL_WINDOW_LEVEL];
        let _: () = msg_send![handle, setCollectionBehavior: NS_COLLECTION_FULL_SCREEN_AUXILIARY];
        let _: () = msg_send![handle, setHidesOnDeactivate: Bool::NO];
        let _: () = msg_send![handle, setBecomesKeyOnlyIfNeeded: Bool::YES];
        let _: () = msg_send![handle, setFloatingPanel: Bool::NO];
        let _: () = msg_send![handle, setHasShadow: Bool::NO];
        let _: () = msg_send![handle, setOpaque: Bool::NO];
        let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![handle, setBackgroundColor: clear];
        let _: () = msg_send![parent, addChildWindow: handle, ordered: NS_WINDOW_ABOVE];
    }
}

fn set_visible(window: NsWindow, visible: bool) {
    unsafe {
        let _: () = msg_send![window, setAlphaValue: if visible { 1.0f64 } else { 0.0f64 }];
        let _: () = msg_send![window, setIgnoresMouseEvents: Bool::new(!visible)];
    }
}

/// One drag from the top right: the document frame and grab offset at the start.
#[derive(Clone, Copy)]
struct Drag {
    start: Rect,
    grab: Point,
}

/// Moves both windows for a pointer position during a drag.
fn drag_step(parent: NsWindow, handle: NsWindow, drag: &Drag, pointer: Point) -> Rect {
    let limits = decor::resize_limits(&screen_area(parent));
    let frame = decor::resized_frame(&drag.start, drag.grab, pointer, min_size(parent), &limits);
    set_frame(parent, &frame);
    set_frame(handle, &decor::handle_rect(&frame));
    frame
}

/// Keeps the handle on the document's corner, and hidden in full screen.
fn follow(parent: NsWindow, handle: NsWindow) {
    set_frame(handle, &decor::handle_rect(&frame_of(parent)));
    set_visible(handle, !is_full_screen(parent));
}

/// Watches the document window's size and position. It lives as long as the handle does.
struct Follower {
    parent: usize,
    handle: Rc<Cell<usize>>,
}

impl Render for Follower {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct DragPreview;

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The value carried by a drag of the handle.
struct ResizeDrag;

struct Handle {
    image: Arc<RenderImage>,
    /// The display scale `image` was made for.
    scale: f32,
    parent: usize,
    handle: Rc<Cell<usize>>,
    drag: Option<Drag>,
    _follower: Option<Entity<Follower>>,
}

impl Handle {
    fn handle_window(&self) -> NsWindow {
        self.handle.get() as NsWindow
    }

    fn begin(&mut self) {
        let start = frame_of(self.parent as NsWindow);
        self.drag = Some(Drag { start, grab: decor::grab_offset(&start, pointer_location()) });
    }

    fn step(&mut self) {
        let Some(drag) = self.drag else { return };
        if !left_button_down() {
            self.drag = None;
            return;
        }
        drag_step(self.parent as NsWindow, self.handle_window(), &drag, pointer_location());
    }
}

impl Render for Handle {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Moving to a display with another scale needs a picture made for it.
        let scale = window.scale_factor();
        if scale != self.scale {
            if let Some(image) = build_image(cx, scale) {
                self.image = image;
                self.scale = scale;
            }
        }
        div()
            .id("resize_handle")
            .role(Role::Button)
            .aria_label(t("accessibility.resize_window"))
            .size_full()
            .bg(Hsla::transparent_black())
            .cursor(CursorStyle::ResizeUpRightDownLeft)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, _| this.begin()))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .on_drag(ResizeDrag, |_, _, _, cx| cx.new(|_| DragPreview))
            .on_drag_move(cx.listener(|this, _: &DragMoveEvent<ResizeDrag>, _, _| this.step()))
            .child(
                // The picture is the whole handle, artwork at the top right, so its
                // pointed corner is the window's corner.
                div().absolute().top_0().left_0().size_full().child(
                    img(self.image.clone()).object_fit(ObjectFit::Fill).size_full(),
                ),
            )
    }
}

thread_local! {
    /// The document window, the handle window and the handle's GPUI window, for the self check.
    static ATTACHED: std::cell::RefCell<Option<(usize, usize, gpui::AnyWindowHandle)>> = const { std::cell::RefCell::new(None) };
}

/// Self check: one drag step from the document's top right corner by the given
/// distance, as the handle does. Returns the frame it asked for.
pub fn check_drag(dx: f32, dy: f32) -> Option<Rect> {
    let (parent, handle, _) = ATTACHED.with(|a| *a.borrow())?;
    let (parent, handle) = (parent as NsWindow, handle as NsWindow);
    let start = frame_of(parent);
    let drag = Drag { start, grab: Point::new(3.0, 2.0) };
    let target = Point::new(start.right() + 3.0 + dx, start.y + 2.0 + dy);
    Some(drag_step(parent, handle, &drag, target))
}

/// Self check: the handle's GPUI window.
pub fn check_handle() -> Option<(NsWindow, gpui::AnyWindowHandle)> {
    ATTACHED.with(|a| *a.borrow()).map(|(_, h, w)| (h as NsWindow, w))
}

/// Adds the handle to a document window. Call once for each document window.
pub fn attach<V: 'static + Render>(document: WindowHandle<V>, cx: &mut App) {
    let Some(parent) = document.update(cx, |_, window, _| ns_window(window)).ok().flatten() else { return };
    let scale = document.update(cx, |_, window, _| window.scale_factor()).unwrap_or(2.0);
    let Some(image) = build_image(cx, scale) else {
        eprintln!("window decor artwork failed to load");
        return;
    };
    let parent_ptr = parent as usize;
    let handle_cell = Rc::new(Cell::new(0usize));

    let wanted = decor::handle_rect(&frame_of(parent));
    let bounds = Bounds { origin: point(px(wanted.x), px(wanted.y)), size: size(px(wanted.w), px(wanted.h)) };
    let opened = cx.open_window(
        WindowOptions {
            window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
            titlebar: None,
            focus: false,
            show: true,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        },
        {
            let handle_cell = handle_cell.clone();
            move |_, cx| {
                cx.new(|_| Handle { image, scale, parent: parent_ptr, handle: handle_cell, drag: None, _follower: None })
            }
        },
    );
    cx.spawn(async move |cx| {
        let handle_window = opened.await?;
        cx.update(|cx| finish(document, handle_window, parent_ptr, handle_cell, cx));
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

/// Attaches the handle's window to the document once it exists.
fn finish<V: 'static + Render>(
    document: WindowHandle<V>,
    handle_window: WindowHandle<Handle>,
    parent_ptr: usize,
    handle_cell: Rc<Cell<usize>>,
    cx: &mut App,
) {
    let parent = parent_ptr as NsWindow;
    let Some(handle) = handle_window.update(cx, |_, window, _| ns_window(window)).ok().flatten() else { return };
    handle_cell.set(handle as usize);
    ATTACHED.with(|a| *a.borrow_mut() = Some((parent_ptr, handle as usize, handle_window.into())));
    attach_child(handle, parent);
    follow(parent, handle);

    // Follow every resize and move of the document.
    let follower = document
        .update(cx, |_, window, cx| {
            cx.new(|cx| {
                cx.observe_window_bounds(window, |this: &mut Follower, _, _| {
                    follow(this.parent as NsWindow, this.handle.get() as NsWindow);
                })
                .detach();
                Follower { parent: parent_ptr, handle: handle_cell.clone() }
            })
        })
        .ok();
    if let Some(follower) = follower {
        handle_window.update(cx, |view, _, _| view._follower = Some(follower)).ok();
    }

    // The handle goes away with its document.
    if let Ok(root) = document.entity(cx) {
        let subscription: Subscription = cx.observe_release(&root, move |_, cx| {
            handle_window.update(cx, |_, window, _| window.remove_window()).ok();
        });
        subscription.detach();
    }

    if std::env::var_os("PLOP_DECOR_CHECK").is_some() {
        check(handle_window, parent, handle, cx);
    }
}

/// Development aid. With PLOP_DECOR_CHECK set, reports the handle window's
/// state and runs a drag through the same code a real drag uses, then quits.
/// With PLOP_DECOR_SNAPSHOT also set, draws the handle to that PNG file.
fn check(
    handle_window: WindowHandle<Handle>,
    parent: NsWindow,
    handle: NsWindow,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        cx.background_executor().timer(std::time::Duration::from_millis(1200)).await;
        cx.update(|_| {
            let level: isize = unsafe { msg_send![handle, level] };
            let can_key: Bool = unsafe { msg_send![handle, canBecomeKeyWindow] };
            let parent_of: *mut AnyObject = unsafe { msg_send![handle, parentWindow] };
            let behavior: usize = unsafe { msg_send![handle, collectionBehavior] };
            let alpha: f64 = unsafe { msg_send![handle, alphaValue] };
            let doc = frame_of(parent);
            println!("decor level={level} can_become_key={} has_parent={} behavior={behavior} alpha={alpha}", can_key.as_bool(), parent_of == parent);
            println!("decor document={doc:?}");
            println!("decor handle={:?} expected={:?}", frame_of(handle), decor::handle_rect(&doc));

            let facts = crate::platform::facts(handle);
            let wanted = decor::handle_rect(&doc);
            println!(
                "decor style_mask={} borderless={} frame_matches={} content={:?} gpui_view={:?} fills={}",
                facts.style_mask,
                crate::platform::is_borderless(facts.style_mask),
                facts.frame == wanted,
                facts.content,
                facts.gpui_view,
                facts.content == (facts.frame.w, facts.frame.h) && facts.gpui_view == facts.content
            );
        });
        // Drag steps are queued, so each is read back after the main queue has run it.
        let doc = cx.update(|_| frame_of(parent));
        let drag = Drag { start: doc, grab: Point::new(3.0, 2.0) };
        let steps = [
            ("drag", Point::new(doc.right() + 3.0 + 80.0, doc.y + 2.0 - 50.0)),
            ("shrink to minimum", Point::new(0.0, 5000.0)),
            ("max", Point::new(5000.0, -5000.0)),
        ];
        for (name, target) in steps {
            let frame = cx.update(|_| drag_step(parent, handle, &drag, target));
            cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
            let (document, grip) = cx.update(|_| (frame_of(parent), frame_of(handle)));
            println!(
                "decor {name}: asked {frame:?} document {document:?} handle {grip:?} on_corner={}",
                grip == decor::handle_rect(&document) && document == frame
            );
        }
        cx.update(|cx| {
            #[cfg(feature = "snapshot")]
            if let Ok(path) = std::env::var("PLOP_DECOR_SNAPSHOT") {
                let result = handle_window.update(cx, |_, window, _| window.render_to_image());
                match result {
                    Ok(Ok(image)) => {
                        image.save(&path).ok();
                    }
                    other => eprintln!("decor snapshot failed: {:?}", other.map(|r| r.map(|_| ()))),
                }
            }
            let _ = handle_window;
            cx.quit();
        });
    })
    .detach();
}
