//! The parts of macOS that GPUI does not cover: bubble windows that belong to
//! the document window, and dropped web links.
//!
//! GPUI opens a pop up window above every app and on every Space. A bubble
//! window is opened that way, then given a normal level, attached to the
//! document window as a child, and made unable to become the key window.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use gpui::Window;
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel};
use objc2::{class, msg_send, sel};
use objc2_foundation::{NSPoint, NSRange, NSRect, NSSize, NSString};
use plop_app::about::Credits;
use plop_app::bubble_layout::Rect;
use plop_app::links::extract_url;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub type NsWindow = *mut AnyObject;

extern "C" {
    fn object_setClass(object: *mut AnyObject, class: *const AnyClass) -> *const AnyClass;
}

const NS_WINDOW_ABOVE: isize = 1;
const NS_NORMAL_WINDOW_LEVEL: isize = 0;
const NS_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
const NS_TITLED: usize = 1;
const NS_FULL_SIZE_CONTENT: usize = 1 << 15;

const NS_NONACTIVATING_PANEL: usize = 1 << 7;
const NS_DRAG_OPERATION_COPY: usize = 1;

/// The NSWindow behind a GPUI window.
pub fn ns_window(window: &Window) -> Option<NsWindow> {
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

/// Converts between AppKit's rectangles (origin at the bottom left of the
/// primary screen) and ours (origin at the top left).
fn flip(frame: NSRect) -> Rect {
    let top = primary_screen_height() - frame.origin.y - frame.size.height;
    Rect::new(frame.origin.x as f32, top as f32, frame.size.width as f32, frame.size.height as f32)
}

fn to_ns(rect: &Rect) -> NSRect {
    let y = primary_screen_height() - rect.y as f64 - rect.h as f64;
    NSRect::new(NSPoint::new(rect.x as f64, y), NSSize::new(rect.w as f64, rect.h as f64))
}

pub fn frame(window: NsWindow) -> Rect {
    let frame: NSRect = unsafe { msg_send![window, frame] };
    flip(frame)
}

/// Changes a window's frame at once. Only call this when GPUI's App is not
/// borrowed: AppKit tells GPUI about the new size before this returns, and
/// GPUI drops that news when the App is busy, so the window would keep laying
/// out for its old size. Code that runs inside a GPUI update uses
/// `queue_frame` instead.
pub fn set_frame(window: NsWindow, rect: &Rect) {
    let old = frame(window);
    if old == *rect {
        return;
    }
    unsafe {
        if old.w == rect.w && old.h == rect.h {
            let _: () = msg_send![window, setFrameOrigin: to_ns(rect).origin];
        } else {
            let _: () = msg_send![window, setFrame: to_ns(rect), display: Bool::YES, animate: Bool::NO];
        }
    }
}

/// A frame and visibility waiting to be applied to one window.
struct Pending {
    redraw_on_resize: bool,
    window: usize,
    frame: Option<Rect>,
    visible: Option<crate::bubbles::Presence>,
}

thread_local! {
    static PENDING: std::cell::RefCell<Vec<Pending>> = const { std::cell::RefCell::new(Vec::new()) };
}

extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// Asks for a window's frame to change, from outside any GPUI update. The
/// change is made on the main queue, when nothing holds the App, so GPUI hears
/// about every size change. Only the latest request for a window is kept.
pub fn queue_frame(window: NsWindow, rect: &Rect) {
    queue(window, Some(*rect), None);
}

/// Pin the old drawable during resize and let AppKit coalesce the new draw.
pub fn queue_bubble_resize(window: NsWindow, rect: &Rect) {
    queue_frame(window, rect);
    PENDING.with(|p| {
        if let Some(entry) = p.borrow_mut().iter_mut().find(|e| e.window == window as usize) {
            entry.redraw_on_resize = true;
        }
    });
}

// NSViewLayerContentsPlacement. Pin the previous drawable to the corner
// that moves least, so even a retained frame stays on the droplet's side.
fn resize_corner(old: Rect, new: Rect) -> isize {
    let right = (old.right() - new.right()).abs() < (old.x - new.x).abs();
    let bottom = (old.bottom() - new.bottom()).abs() < (old.y - new.y).abs();
    match (right, bottom) {
        (true, false) => 5,   // TopRight
        (true, true) => 7,    // BottomRight
        (false, true) => 9,   // BottomLeft
        (false, false) => 11, // TopLeft
    }
}

fn resize_bubble(window: NsWindow, rect: &Rect) {
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        let views: *mut AnyObject = msg_send![content, subviews];
        let view: *mut AnyObject = msg_send![views, firstObject];
        if view.is_null() {
            return set_frame(window, rect);
        }
        let _: () = msg_send![class!(CATransaction), begin];
        let _: () = msg_send![class!(CATransaction), setDisableActions: Bool::YES];
        let corner = resize_corner(frame(window), *rect);
        let _: () = msg_send![view, setLayerContentsPlacement: corner];
        let _: () = msg_send![window, setFrame: to_ns(rect), display: Bool::NO, animate: Bool::NO];
        // Forcing displayIfNeeded here can exhaust Metal's drawables before
        // this transaction commits, blocking all UI for about a second.
        let layer: *mut AnyObject = msg_send![view, layer];
        if !layer.is_null() {
            let _: () = msg_send![layer, setNeedsDisplay];
        }
        let _: () = msg_send![class!(CATransaction), commit];
    }
}

/// Adds a request to the list. A window already on the list keeps one entry
/// holding the latest frame and the latest visibility. Returns true when the
/// request started a new entry.
fn merge(list: &mut Vec<Pending>, window: usize, frame: Option<Rect>, visible: Option<crate::bubbles::Presence>) -> bool {
    match list.iter_mut().find(|e| e.window == window) {
        Some(entry) => {
            entry.frame = frame.or(entry.frame);
            entry.visible = visible.or(entry.visible);
            false
        }
        None => {
            list.push(Pending { window, frame, visible, redraw_on_resize: false });
            true
        }
    }
}

fn queue(window: NsWindow, frame: Option<Rect>, visible: Option<crate::bubbles::Presence>) {
    let first = PENDING.with(|p| {
        let mut p = p.borrow_mut();
        let was_empty = p.is_empty();
        if merge(&mut p, window as usize, frame, visible) {
            // Keep the window alive until its change is made.
            unsafe {
                let _: *mut AnyObject = msg_send![window, retain];
            }
        }
        was_empty
    });
    if first {
        unsafe { dispatch_async_f(&_dispatch_main_q as *const c_void, std::ptr::null_mut(), flush_pending) };
    }
}

extern "C" fn flush_pending(_: *mut c_void) {
    let list = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    for entry in list {
        let window = entry.window as NsWindow;
        if let Some(rect) = entry.frame {
            if entry.redraw_on_resize {
                resize_bubble(window, &rect);
            } else {
                set_frame(window, &rect);
            }
        }
        if let Some(visible) = entry.visible {
            set_visible_now(window, visible);
        }
        unsafe {
            let _: () = msg_send![window, release];
        }
    }
}

/// The part of the screen holding the window that is free of the menu bar and Dock.
pub fn screen_area(window: NsWindow) -> Rect {
    unsafe {
        let mut screen: *mut AnyObject = msg_send![window, screen];
        if screen.is_null() {
            screen = msg_send![class!(NSScreen), mainScreen];
        }
        let visible: NSRect = msg_send![screen, visibleFrame];
        flip(visible)
    }
}

/// The visible part of the main screen.
pub fn main_screen_area() -> Rect {
    unsafe {
        let screen: *mut AnyObject = msg_send![class!(NSScreen), mainScreen];
        let visible: NSRect = msg_send![screen, visibleFrame];
        flip(visible)
    }
}

pub fn is_key_window(window: NsWindow) -> bool {
    let key: Bool = unsafe { msg_send![window, isKeyWindow] };
    key.as_bool()
}

/// Marks a window so that it can never become the key or main window, and
/// leaves its class alone.
///
/// The obvious way is to give the window a subclass that answers NO, by
/// switching its class with `object_setClass`. That crashes when the window is
/// closed. AppKit watches a window with key value observing (it registers an
/// observer for `_windowLayerContext` on the window itself), and key value
/// observing works by switching the object's class to a hidden subclass. The
/// class switch replaces that hidden subclass, so when the window is released
/// AppKit tries to remove its observer, finds none, and throws. The exception
/// passes through GPUI's `dealloc_window`, which cannot unwind, and the whole
/// process aborts.
///
/// So the class is left alone. The two methods are replaced once on GPUI's own
/// window classes, and answer NO only for windows carrying a tag set here.
pub fn never_key(window: NsWindow) {
    install_key_overrides();
    unsafe {
        let yes: *mut AnyObject = msg_send![class!(NSNumber), numberWithBool: Bool::YES];
        objc_setAssociatedObject(window, &NEVER_KEY_TAG as *const u8 as *const c_void, yes, OBJC_ASSOCIATION_RETAIN);
    }
}

/// Whether `never_key` was called for the window.
pub fn is_never_key(window: NsWindow) -> bool {
    unsafe { !objc_getAssociatedObject(window, &NEVER_KEY_TAG as *const u8 as *const c_void).is_null() }
}

static NEVER_KEY_TAG: u8 = 0;
const OBJC_ASSOCIATION_RETAIN: usize = 0x301;

extern "C" {
    fn objc_setAssociatedObject(object: *mut AnyObject, key: *const c_void, value: *mut AnyObject, policy: usize);
    fn objc_getAssociatedObject(object: *mut AnyObject, key: *const c_void) -> *mut AnyObject;
    fn class_getInstanceMethod(class: *const AnyClass, name: Sel) -> *const c_void;
    fn method_getImplementation(method: *const c_void) -> *const c_void;
    fn method_getTypeEncoding(method: *const c_void) -> *const std::ffi::c_char;
    fn class_replaceMethod(class: *const AnyClass, name: Sel, imp: *const c_void, types: *const std::ffi::c_char) -> *const c_void;
}

type Originals = Vec<(usize, Sel, usize)>;
/// The replaced methods: class, selector and the implementation that was there.
static ORIGINALS: Mutex<Originals> = Mutex::new(Vec::new());

fn original_for(this: &AnyObject, sel: Sel) -> Option<extern "C" fn(&AnyObject, Sel) -> Bool> {
    let originals = ORIGINALS.lock().unwrap();
    let mut class = Some(this.class());
    while let Some(c) = class {
        let found = originals.iter().find(|(k, s, _)| *k == c as *const AnyClass as usize && *s == sel);
        if let Some((_, _, imp)) = found {
            return Some(unsafe { std::mem::transmute::<usize, extern "C" fn(&AnyObject, Sel) -> Bool>(*imp) });
        }
        class = c.superclass();
    }
    None
}

extern "C" fn can_become_key_or_main(this: &AnyObject, sel: Sel) -> Bool {
    if is_never_key(this as *const AnyObject as *mut AnyObject) {
        return Bool::NO;
    }
    original_for(this, sel).map_or(Bool::YES, |original| original(this, sel))
}

/// The implementations of `constrainFrameRect:toScreen:` that were replaced.
static CONSTRAIN_ORIGINALS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

type ConstrainFn = extern "C" fn(&AnyObject, Sel, NSRect, *mut AnyObject) -> NSRect;

/// AppKit moves a window that reaches above the menu bar back down, which
/// would shift a card or the decoration away from where it was put. Windows
/// tagged by `never_key` are left exactly where they are asked to be.
extern "C" fn constrain_frame(this: &AnyObject, sel: Sel, frame: NSRect, screen: *mut AnyObject) -> NSRect {
    if is_never_key(this as *const AnyObject as *mut AnyObject) {
        return frame;
    }
    let originals = CONSTRAIN_ORIGINALS.lock().unwrap();
    let mut class = Some(this.class());
    while let Some(c) = class {
        if let Some((_, imp)) = originals.iter().find(|(k, _)| *k == c as *const AnyClass as usize) {
            let original = unsafe { std::mem::transmute::<usize, ConstrainFn>(*imp) };
            drop(originals);
            return original(this, sel, frame, screen);
        }
        class = c.superclass();
    }
    frame
}

fn install_key_overrides() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for class_name in [c"GPUIPanel", c"GPUIWindow"] {
            let Some(class) = AnyClass::get(class_name) else { continue };
            unsafe {
                let sel = sel!(constrainFrameRect:toScreen:);
                let method = class_getInstanceMethod(class, sel);
                if !method.is_null() {
                    let original = method_getImplementation(method) as usize;
                    CONSTRAIN_ORIGINALS.lock().unwrap().push((class as *const AnyClass as usize, original));
                    class_replaceMethod(class, sel, constrain_frame as ConstrainFn as *const c_void, method_getTypeEncoding(method));
                }
            }
            for sel in [sel!(canBecomeKeyWindow), sel!(canBecomeMainWindow)] {
                unsafe {
                    let method = class_getInstanceMethod(class, sel);
                    if method.is_null() {
                        continue;
                    }
                    let original = method_getImplementation(method) as usize;
                    ORIGINALS.lock().unwrap().push((class as *const AnyClass as usize, sel, original));
                    class_replaceMethod(
                        class,
                        sel,
                        can_become_key_or_main as extern "C" fn(&AnyObject, Sel) -> Bool as *const c_void,
                        method_getTypeEncoding(method),
                    );
                }
            }
        }
    });
}

/// Takes the title bar, border and rounded corners off a GPUI pop up window.
///
/// GPUI opens every window with a title bar that is hidden, and macOS rounds
/// and clips the corners of such a window, which cuts off the point of the
/// decoration and the corners of a bubble's shadow. A window without a title
/// bar is also left where it is put instead of being moved below the menu bar.
/// The window stays a non activating panel. The frame is set again afterwards,
/// so the content view still fills it.
pub fn make_borderless(window: NsWindow) {
    unsafe {
        let frame: NSRect = msg_send![window, frame];
        let _: () = msg_send![window, setStyleMask: NS_NONACTIVATING_PANEL];
        let _: () = msg_send![window, setFrame: frame, display: Bool::YES, animate: Bool::NO];
    }
}

use crate::bubbles::FrontState;

fn front_state(window: NsWindow) -> FrontState {
    unsafe {
        let main: Bool = msg_send![window, isMainWindow];
        FrontState { key: is_key_window(window), main: main.as_bool(), app_active: is_active_app() }
    }
}

/// Runs an operation that adds, removes, orders in or closes a child window,
/// and puts `parent` back in front if the operation took the front from it.
pub fn with_front_guard<R>(parent: NsWindow, operation: impl FnOnce() -> R) -> R {
    if parent.is_null() {
        return operation();
    }
    let before = front_state(parent);
    let result = operation();
    if crate::bubbles::should_restore_front(before, front_state(parent)) {
        unsafe {
            let _: () = msg_send![parent, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
        }
    }
    result
}

/// Makes a pop up window into a bubble that belongs to `parent`: normal level,
/// behind other apps whenever the parent is, no shadow, and never key or main,
/// so a click cannot take the keyboard from the document.
pub fn attach_bubble(bubble: NsWindow, parent: NsWindow) {
    unsafe {
        never_key(bubble);
        make_borderless(bubble);

        let _: () = msg_send![bubble, setLevel: NS_NORMAL_WINDOW_LEVEL];
        let _: () = msg_send![bubble, setCollectionBehavior: NS_COLLECTION_FULL_SCREEN_AUXILIARY];
        let _: () = msg_send![bubble, setHidesOnDeactivate: Bool::NO];
        let _: () = msg_send![bubble, setBecomesKeyOnlyIfNeeded: Bool::YES];
        let _: () = msg_send![bubble, setFloatingPanel: Bool::NO];
        let _: () = msg_send![bubble, setHasShadow: Bool::NO];
        let _: () = msg_send![bubble, setOpaque: Bool::NO];
        let clear: *mut AnyObject = msg_send![class!(NSColor), clearColor];
        let _: () = msg_send![bubble, setBackgroundColor: clear];
        // A bubble starts hidden, so it is not a child yet: `set_visible`
        // adds it when it is first shown.
        BUBBLE_PARENTS.with(|m| m.borrow_mut().insert(bubble as usize, parent as usize));
        // GPUI opens the window without ordering it in, and only an ordered
        // in window renders and reports occlusion. Adding it as a child orders
        // it in; taking it out again leaves it on screen, hidden by its
        // alpha, and not a child (a capture would stretch to it).
        let _: () = msg_send![bubble, setAlphaValue: 0.0f64];
        with_front_guard(parent, || {
            let _: () = msg_send![parent, addChildWindow: bubble, ordered: NS_WINDOW_ABOVE];
            let _: () = msg_send![parent, removeChildWindow: bubble];
        });
    }
}

thread_local! {
    /// The window each bubble belongs to, kept while the bubble is not a child.
    static BUBBLE_PARENTS: std::cell::RefCell<std::collections::HashMap<usize, usize>> = std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The hub tracks the front child, avoiding a WindowServer order query on hover.
pub fn raise_above(window: NsWindow, parent: NsWindow) {
    unsafe {
        // A hidden bubble is not a child; it is added when it is shown.
        let current: *mut AnyObject = msg_send![window, parentWindow];
        if current.is_null() {
            return;
        }
        // Re-adding a child orders the whole window group; while another app
        // is active that sent the group behind every other app's windows.
        if !is_active_app() {
            return;
        }
        with_front_guard(parent, || {
            let _: () = msg_send![parent, removeChildWindow: window];
            let _: () = msg_send![parent, addChildWindow: window, ordered: NS_WINDOW_ABOVE];
        });
    }
}

/// The app's window numbers from front to back.
pub fn window_order() -> Vec<isize> {
    unsafe {
        let list: *mut AnyObject = msg_send![class!(NSWindow), windowNumbersWithOptions: 0usize];
        if list.is_null() {
            return Vec::new();
        }
        let count: usize = msg_send![list, count];
        (0..count)
            .map(|k| {
                let n: *mut AnyObject = msg_send![list, objectAtIndex: k];
                msg_send![n, integerValue]
            })
            .collect()
    }
}

pub fn window_number(window: NsWindow) -> isize {
    unsafe { msg_send![window, windowNumber] }
}

/// Closes a window that is no longer needed.
pub fn close(window: NsWindow) {
    unsafe {
        let parent: *mut AnyObject = msg_send![window, parentWindow];
        let owner = BUBBLE_PARENTS.with(|m| m.borrow().get(&(window as usize)).copied()).map_or(parent, |p| p as *mut AnyObject);
        with_front_guard(owner, || {
            if !parent.is_null() {
                let _: () = msg_send![parent, removeChildWindow: window];
            }
            let _: () = msg_send![window, close];
        });
        BUBBLE_PARENTS.with(|m| m.borrow_mut().remove(&(window as usize)));
    }
}

/// Shows or hides a bubble without closing it, and adds it to or takes it out
/// of its parent's children. A hidden bubble ignores the mouse.
/// If the window has a frame change waiting, this waits with it, so a window
/// is never shown at the wrong size.
pub fn set_visible(window: NsWindow, visible: crate::bubbles::Presence) {
    let waiting = PENDING.with(|p| p.borrow().iter().any(|e| e.window == window as usize));
    if waiting {
        queue(window, None, Some(visible));
    } else {
        set_visible_now(window, visible);
    }
}

/// Whether the window is a child of another window right now.
pub fn is_child(window: NsWindow) -> bool {
    unsafe {
        let parent: *mut AnyObject = msg_send![window, parentWindow];
        !parent.is_null()
    }
}

/// A hidden bubble is taken out of its parent's children and made transparent.
/// A capture of the window covers the window and all its child windows, so a
/// hidden child, even a transparent one, would stretch the picture.
fn set_visible_now(window: NsWindow, presence: crate::bubbles::Presence) {
    unsafe {
        let parent: *mut AnyObject = msg_send![window, parentWindow];
        let attached = !parent.is_null();
        let owner = BUBBLE_PARENTS.with(|m| m.borrow().get(&(window as usize)).copied()).map_or(parent, |p| p as *mut AnyObject);
                let change = crate::bubbles::child_change(attached, presence.child);
        with_front_guard(owner, || {
        if change == crate::bubbles::ChildChange::Remove && attached {
            // The window stays ordered in, only transparent: ordering it out
            // would stop GPUI's display link and a later add would not bring
            // it back on screen.
            let _: () = msg_send![owner, removeChildWindow: window];
        }
        let _: () = msg_send![window, setAlphaValue: presence.alpha()];
        let _: () = msg_send![window, setIgnoresMouseEvents: Bool::new(presence.ignores_mouse())];
        if change == crate::bubbles::ChildChange::Add && !owner.is_null() {
            let _: () = msg_send![owner, addChildWindow: window, ordered: NS_WINDOW_ABOVE];
        }
        });
    }
}

/// Facts about a window, for the self check.
#[derive(Debug)]
pub struct WindowFacts {
    pub level: isize,
    pub is_key: bool,
    pub can_become_key: bool,
    pub alpha: f64,
    pub ignores_mouse: bool,
    pub has_parent: bool,
    pub child_count: usize,
    pub collection_behavior: usize,
    pub frame: Rect,
    pub style_mask: usize,
    /// The content view's size, in points.
    pub content: (f32, f32),
    /// The size of the view GPUI draws into, in points.
    pub gpui_view: (f32, f32),
}

/// Whether the window has no title bar, border or rounded corners.
pub fn is_borderless(style_mask: usize) -> bool {
    style_mask & (NS_TITLED | NS_FULL_SIZE_CONTENT) == 0
}

pub fn facts(window: NsWindow) -> WindowFacts {
    unsafe {
        let level: isize = msg_send![window, level];
        let can_become_key: Bool = msg_send![window, canBecomeKeyWindow];
        let alpha: f64 = msg_send![window, alphaValue];
        let ignores: Bool = msg_send![window, ignoresMouseEvents];
        let parent: *mut AnyObject = msg_send![window, parentWindow];
        let children: *mut AnyObject = msg_send![window, childWindows];
        let child_count: usize = if children.is_null() { 0 } else { msg_send![children, count] };
        let collection_behavior: usize = msg_send![window, collectionBehavior];
        let style_mask: usize = msg_send![window, styleMask];
        let content_view: *mut AnyObject = msg_send![window, contentView];
        let content_frame: NSRect = msg_send![content_view, frame];
        let views: *mut AnyObject = msg_send![content_view, subviews];
        let view: *mut AnyObject = msg_send![views, firstObject];
        let view_frame: NSRect = if view.is_null() { content_frame } else { msg_send![view, frame] };
        WindowFacts {
            level,
            is_key: is_key_window(window),
            can_become_key: can_become_key.as_bool(),
            alpha,
            ignores_mouse: ignores.as_bool(),
            has_parent: !parent.is_null(),
            child_count,
            collection_behavior,
            frame: frame(window),
            style_mask,
            content: (content_frame.size.width as f32, content_frame.size.height as f32),
            gpui_view: (view_frame.size.width as f32, view_frame.size.height as f32),
        }
    }
}

/// Sends a mouse event to a window's GPUI view, as if the
/// pointer were at `x`, `y` points from the window's top left. `kind` is 5 for
/// a move, 1 for a button press and 2 for a release.
pub fn post_mouse(window: NsWindow, kind: usize, x: f64, y: f64) {
    unsafe {
        let height = frame(window).h as f64;
        let number: isize = msg_send![window, windowNumber];
        let event: *mut AnyObject = msg_send![
            class!(NSEvent),
            mouseEventWithType: kind,
            location: NSPoint::new(x, height - y),
            modifierFlags: 0usize,
            timestamp: 0.0f64,
            windowNumber: number,
            context: std::ptr::null_mut::<AnyObject>(),
            eventNumber: 0isize,
            clickCount: 1isize,
            pressure: 1.0f32
        ];
        // Hand the event to GPUI's view the way AppKit does after hit testing.
        // Sending it to the window would drop it, since no real pointer is involved.
        let content: *mut AnyObject = msg_send![window, contentView];
        let views: *mut AnyObject = msg_send![content, subviews];
        let view: *mut AnyObject = msg_send![views, firstObject];
        match kind {
            5 => {
                let _: () = msg_send![view, mouseMoved: event];
            }
            1 => {
                let _: () = msg_send![view, mouseDown: event];
            }
            _ => {
                let _: () = msg_send![view, mouseUp: event];
            }
        }
    }
}

/// Asks AppKit to make a window key, as a click on it would.
pub fn try_make_key(window: NsWindow) {
    unsafe {
        let _: () = msg_send![window, makeKeyWindow];
    }
}

/// Whether the user turned on Reduce Transparency in Accessibility settings.
pub fn reduce_transparency() -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceTransparency];
        reduce.as_bool()
    }
}

/// Whether the user turned on Reduce Motion in Accessibility settings.
pub fn reduce_motion() -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let reduce: Bool = msg_send![workspace, accessibilityDisplayShouldReduceMotion];
        reduce.as_bool()
    }
}

/// Where the pointer is on screen, in points from the top left of the primary screen.
pub fn pointer_location() -> (f32, f32) {
    let at: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    (at.x as f32, (primary_screen_height() - at.y) as f32)
}

pub fn is_active_app() -> bool {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let active: Bool = msg_send![app, isActive];
        active.as_bool()
    }
}

pub fn is_file_package(path: &str) -> bool {
    unsafe {
        let workspace: *mut AnyObject = msg_send![class!(NSWorkspace), sharedWorkspace];
        let path = NSString::from_str(path);
        let package: Bool = msg_send![workspace, isFilePackageAtPath: &*path];
        package.as_bool()
    }
}

// The About screen is the standard macOS panel, which takes the icon, name and
// version from the bundle. We add the credits under them.

#[link(name = "AppKit", kind = "framework")]
extern "C" {
    static NSAboutPanelOptionCredits: &'static NSString;
    static NSFontAttributeName: &'static NSString;
    static NSForegroundColorAttributeName: &'static NSString;
    static NSLinkAttributeName: &'static NSString;
    static NSParagraphStyleAttributeName: &'static NSString;
}

const NS_TEXT_ALIGNMENT_CENTER: isize = 1;

/// The credits as AppKit's styled text. The colour is a system one, which
/// follows light and dark mode.
fn styled_credits(credits: &Credits) -> Retained<AnyObject> {
    unsafe {
        let text = NSString::from_str(&credits.text);
        let styled: Allocated<AnyObject> = msg_send![class!(NSMutableAttributedString), alloc];
        let styled: Retained<AnyObject> = msg_send![styled, initWithString: &*text];
        let all = NSRange::new(0, text.length());

        let size: f64 = msg_send![class!(NSFont), smallSystemFontSize];
        let font: Retained<AnyObject> = msg_send![class!(NSFont), systemFontOfSize: size];
        let color: Retained<AnyObject> = msg_send![class!(NSColor), labelColor];
        let paragraph: Retained<AnyObject> = msg_send![class!(NSMutableParagraphStyle), new];
        let _: () = msg_send![&*paragraph, setAlignment: NS_TEXT_ALIGNMENT_CENTER];
        for (name, value) in [
            (NSFontAttributeName, &font),
            (NSForegroundColorAttributeName, &color),
            (NSParagraphStyleAttributeName, &paragraph),
        ] {
            let _: () = msg_send![&*styled, addAttribute: name, value: &**value, range: all];
        }

        for link in &credits.links {
            let url = NSString::from_str(&link.url);
            let url: Option<Retained<AnyObject>> = msg_send![class!(NSURL), URLWithString: &*url];
            let Some(url) = url else { continue };
            let range = NSRange::new(link.start, link.len);
            let _: () = msg_send![&*styled, addAttribute: NSLinkAttributeName, value: &*url, range: range];
        }
        styled
    }
}

/// The About panel once it has been shown, only ever compared with.
static ABOUT_PANEL: AtomicUsize = AtomicUsize::new(0);

/// The panel is the key window right after opening and is never the main one.
/// Anything else is not taken to be the panel.
fn about_panel_among(key: usize, main: usize) -> Option<usize> {
    (key != 0 && key != main).then_some(key)
}

/// Closes the About panel if it is what the keyboard is going to, and says
/// whether it did. A document window stays the main window behind the panel,
/// so without this, Close would close the document.
pub fn close_about_if_key() -> bool {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let key: *mut AnyObject = msg_send![app, keyWindow];
        if key.is_null() || key as usize != ABOUT_PANEL.load(Ordering::Relaxed) {
            return false;
        }
        let _: () = msg_send![key, close];
        true
    }
}

/// Opens the About panel, or brings it forward. Must be called on the main
/// thread.
pub fn show_about(credits: &Credits) {
    unsafe {
        let styled = styled_credits(credits);
        let options: Retained<AnyObject> =
            msg_send![class!(NSDictionary), dictionaryWithObject: &*styled, forKey: NSAboutPanelOptionCredits];
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, orderFrontStandardAboutPanelWithOptions: &*options];
        let key: *mut AnyObject = msg_send![app, keyWindow];
        let main: *mut AnyObject = msg_send![app, mainWindow];
        if let Some(panel) = about_panel_among(key as usize, main as usize) {
            ABOUT_PANEL.store(panel, Ordering::Relaxed);
        }
    }
}

// Dragged links.
//
// GPUI registers its window for file drops only. A drag from a browser carries
// a link instead, so nothing arrives. The window's content view sits above GPUI's
// view in the view tree, and AppKit offers a drag to the views under the pointer
// from the inside out, then to the window. This gives the content view a
// subclass that accepts links and passes file drags on to the window, where GPUI
// handles them as before. It does not touch mouse events.

static DROPPED_LINKS: Mutex<Vec<(usize, String)>> = Mutex::new(Vec::new());

/// Links dropped on the given window since the last call. Other windows keep theirs.
pub fn take_dropped_links(window: NsWindow) -> Vec<String> {
    let mut all = DROPPED_LINKS.lock().unwrap();
    let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *all).into_iter().partition(|(w, _)| *w == window as usize);
    *all = rest;
    mine.into_iter().map(|(_, link)| link).collect()
}

const LINK_TYPES: [&str; 3] = ["public.url", "Apple URL pasteboard type", "public.utf8-plain-text"];
const FILE_TYPE: &str = "NSFilenamesPboardType";

unsafe fn pasteboard_string(pasteboard: *mut AnyObject, kind: &str) -> Option<String> {
    let kind = NSString::from_str(kind);
    let text: Option<objc2::rc::Retained<NSString>> = msg_send![pasteboard, stringForType: &*kind];
    text.map(|t| t.to_string())
}

unsafe fn pasteboard_has(pasteboard: *mut AnyObject, kind: &str) -> bool {
    let kind = NSString::from_str(kind);
    let data: *mut AnyObject = msg_send![pasteboard, dataForType: &*kind];
    !data.is_null()
}

/// The link on a pasteboard, if it holds one and no files.
unsafe fn link_on(pasteboard: *mut AnyObject) -> Option<String> {
    if pasteboard_has(pasteboard, FILE_TYPE) {
        return None;
    }
    LINK_TYPES.iter().find_map(|kind| pasteboard_string(pasteboard, kind).and_then(|t| extract_url(&t)))
}

unsafe fn pasteboard_of(info: *mut AnyObject) -> *mut AnyObject {
    msg_send![info, draggingPasteboard]
}

unsafe fn carries_files(info: *mut AnyObject) -> bool {
    pasteboard_has(pasteboard_of(info), FILE_TYPE)
}

extern "C" fn dragging_entered(this: &AnyObject, _: Sel, info: *mut AnyObject) -> usize {
    unsafe {
        if carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            return msg_send![window, draggingEntered: info];
        }
        if link_on(pasteboard_of(info)).is_some() { NS_DRAG_OPERATION_COPY } else { 0 }
    }
}

extern "C" fn dragging_updated(this: &AnyObject, _: Sel, info: *mut AnyObject) -> usize {
    unsafe {
        if carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            return msg_send![window, draggingUpdated: info];
        }
        if link_on(pasteboard_of(info)).is_some() { NS_DRAG_OPERATION_COPY } else { 0 }
    }
}

extern "C" fn dragging_exited(this: &AnyObject, _: Sel, info: *mut AnyObject) {
    unsafe {
        if !info.is_null() && carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            let _: () = msg_send![window, draggingExited: info];
        }
    }
}

extern "C" fn prepare_for_drag(this: &AnyObject, _: Sel, info: *mut AnyObject) -> Bool {
    unsafe {
        if carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            return msg_send![window, prepareForDragOperation: info];
        }
        Bool::new(link_on(pasteboard_of(info)).is_some())
    }
}

extern "C" fn perform_drag(this: &AnyObject, _: Sel, info: *mut AnyObject) -> Bool {
    unsafe {
        if carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            return msg_send![window, performDragOperation: info];
        }
        match link_on(pasteboard_of(info)) {
            Some(link) => {
                let window: *mut AnyObject = msg_send![this, window];
                DROPPED_LINKS.lock().unwrap().push((window as usize, link));
                Bool::YES
            }
            None => Bool::NO,
        }
    }
}

extern "C" fn conclude_drag(this: &AnyObject, _: Sel, info: *mut AnyObject) {
    unsafe {
        if carries_files(info) {
            let window: *mut AnyObject = msg_send![this, window];
            let _: () = msg_send![window, concludeDragOperation: info];
        }
    }
}

/// Lets the window accept dragged web links, as described above.
pub fn accept_dropped_links(window: NsWindow) {
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        let base: &AnyClass = (*content).class();
        // A second document window finds the class already made.
        let class: &AnyClass = match AnyClass::get(c"PlopLinkDropView") {
            Some(class) => class,
            None => {
                let mut builder = ClassBuilder::new(c"PlopLinkDropView", base).expect("class name is free");
                builder.add_method(sel!(draggingEntered:), dragging_entered as extern "C" fn(_, _, _) -> usize);
                builder.add_method(sel!(draggingUpdated:), dragging_updated as extern "C" fn(_, _, _) -> usize);
                builder.add_method(sel!(draggingExited:), dragging_exited as extern "C" fn(_, _, _));
                builder.add_method(sel!(prepareForDragOperation:), prepare_for_drag as extern "C" fn(_, _, _) -> Bool);
                builder.add_method(sel!(performDragOperation:), perform_drag as extern "C" fn(_, _, _) -> Bool);
                builder.add_method(sel!(concludeDragOperation:), conclude_drag as extern "C" fn(_, _, _));
                builder.register()
            }
        };
        object_setClass(content, class as *const AnyClass);

        let types: Vec<_> = LINK_TYPES.iter().map(|t| NSString::from_str(t)).collect();
        let refs: Vec<&NSString> = types.iter().map(|t| &**t).collect();
        let array = objc2_foundation::NSArray::from_slice(&refs);
        let _: () = msg_send![content, registerForDraggedTypes: &*array];
    }
}

/// The types the content view is registered for, for the self check.
pub fn registered_drag_types(window: NsWindow) -> Vec<String> {
    unsafe {
        let content: *mut AnyObject = msg_send![window, contentView];
        let types: *mut AnyObject = msg_send![content, registeredDraggedTypes];
        let count: usize = msg_send![types, count];
        (0..count)
            .map(|i| {
                let item: *mut NSString = msg_send![types, objectAtIndex: i];
                (*item).to_string()
            })
            .collect()
    }
}

/// Sends a drag with the given link through the same code AppKit calls, using
/// a stand in for the drag. This checks the pasteboard handling, not the
/// routing of a real drag.
pub fn simulate_link_drop(window: NsWindow, link: &str, files: bool) -> (usize, bool) {
    unsafe {
        let pasteboard: *mut AnyObject = msg_send![class!(NSPasteboard), pasteboardWithUniqueName];
        let _: isize = msg_send![pasteboard, clearContents];
        let kind = NSString::from_str(LINK_TYPES[0]);
        let text = NSString::from_str(link);
        let _: Bool = msg_send![pasteboard, setString: &*text, forType: &*kind];
        if files {
            let kind = NSString::from_str(FILE_TYPE);
            let bytes = NSString::from_str("[]");
            let _: Bool = msg_send![pasteboard, setString: &*bytes, forType: &*kind];
        }
        FAKE_PASTEBOARD.store(pasteboard as usize, std::sync::atomic::Ordering::SeqCst);
        let class = fake_dragging_info_class();
        let info: *mut AnyObject = msg_send![class as *const AnyClass as *mut AnyObject, new];
        let content: *mut AnyObject = msg_send![window, contentView];
        let operation: usize = msg_send![content, draggingEntered: info];
        let accepted: Bool = if operation != 0 || !files { msg_send![content, performDragOperation: info] } else { Bool::NO };
        (operation, accepted.as_bool())
    }
}

static FAKE_PASTEBOARD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

extern "C" fn fake_pasteboard(_: &AnyObject, _: Sel) -> *mut AnyObject {
    FAKE_PASTEBOARD.load(std::sync::atomic::Ordering::SeqCst) as *mut AnyObject
}

fn fake_dragging_info_class() -> &'static AnyClass {
    static CLASS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let class = *CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"PlopFakeDraggingInfo", class!(NSObject)).expect("class name is free");
        unsafe { builder.add_method(sel!(draggingPasteboard), fake_pasteboard as extern "C" fn(_, _) -> *mut AnyObject) };
        builder.register() as *const AnyClass as usize
    });
    unsafe { &*(class as *const AnyClass) }
}

// The right-click menu.
//
// A native NSMenu is built, shown at the pointer, and the chosen tag is
// returned once tracking ends. Showing it runs a nested event loop, so the
// caller must not hold any GPUI borrow.

pub struct PopItem {
    pub title: String,
    /// Handed back when the item is chosen.
    pub tag: isize,
    pub enabled: bool,
    pub checked: bool,
    /// An SF Symbol name. Leading items that have one are shown as an icon row where AppKit allows.
    pub symbol: Option<&'static str>,
}

pub enum PopEntry {
    Item(PopItem),
    Separator,
}

static PICKED: Mutex<Option<isize>> = Mutex::new(None);

extern "C" fn menu_picked(_: &AnyObject, _: Sel, sender: *mut AnyObject) {
    let tag: isize = unsafe { msg_send![sender, tag] };
    *PICKED.lock().unwrap() = Some(tag);
}

fn menu_target_class() -> &'static AnyClass {
    static CLASS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let mut builder = ClassBuilder::new(c"PlopMenuTarget", class!(NSObject)).expect("class name is free");
        unsafe { builder.add_method(sel!(picked:), menu_picked as extern "C" fn(_, _, _)) };
        builder.register() as *const AnyClass as usize
    });
    unsafe { &*(*class as *const AnyClass) }
}

fn yes_no(on: bool) -> Bool {
    if on {
        Bool::YES
    } else {
        Bool::NO
    }
}

unsafe fn responds(object: &AnyObject, selector: Sel) -> bool {
    let answer: Bool = msg_send![object, respondsToSelector: selector];
    answer.as_bool()
}

unsafe fn make_item(item: &PopItem, target: &AnyObject, icon: bool) -> Retained<AnyObject> {
    let it: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
    let title = NSString::from_str(&item.title);
    let _: () = msg_send![&*it, setTitle: &*title];
    let _: () = msg_send![&*it, setToolTip: &*title];
    let _: () = msg_send![&*it, setAction: sel!(picked:)];
    let _: () = msg_send![&*it, setTarget: target];
    let _: () = msg_send![&*it, setTag: item.tag];
    let _: () = msg_send![&*it, setEnabled: yes_no(item.enabled)];
    let state: isize = if item.checked { 1 } else { 0 };
    let _: () = msg_send![&*it, setState: state];
    if let (true, Some(symbol)) = (icon, item.symbol) {
        let name = NSString::from_str(symbol);
        let image: Option<Retained<AnyObject>> =
            msg_send![class!(NSImage), imageWithSystemSymbolName: &*name, accessibilityDescription: &*title];
        let _: () = msg_send![&*it, setImage: image.as_deref()];
    }
    it
}

/// Where the pointer is, in screen coordinates, to reopen a menu in the same place.
pub fn pointer_screen_location() -> (f64, f64) {
    let at: NSPoint = unsafe { msg_send![class!(NSEvent), mouseLocation] };
    (at.x, at.y)
}

/// Shows the menu at `at`, or at the pointer, and returns the tag of the chosen item, or
/// None when it was dismissed. Must be called with no GPUI update in progress.
pub fn pop_up(entries: &[PopEntry], at: Option<(f64, f64)>) -> Option<isize> {
    unsafe {
        let target: Retained<AnyObject> = msg_send![menu_target_class(), new];
        let menu: Retained<AnyObject> = msg_send![class!(NSMenu), new];
        // Our own enabled state is used, not AppKit's guess from the responder chain.
        let _: () = msg_send![&*menu, setAutoenablesItems: Bool::NO];

        // The icon row is the first run of items with a symbol. Notes before it are plain rows.
        let first = entries.iter().position(|e| matches!(e, PopEntry::Item(i) if i.symbol.is_some())).unwrap_or(entries.len());
        let palette_len = entries[first..].iter().take_while(|e| matches!(e, PopEntry::Item(i) if i.symbol.is_some())).count();
        let mut index = 0;
        if palette_len > 0 {
            // The palette presentation style needs macOS 14.
            let palette: Retained<AnyObject> = msg_send![class!(NSMenu), new];
            if responds(&palette, sel!(setPresentationStyle:)) {
                let style: isize = 1;
                let _: () = msg_send![&*palette, setPresentationStyle: style];
                if responds(&palette, sel!(setSelectionMode:)) {
                    let any: isize = 2;
                    let _: () = msg_send![&*palette, setSelectionMode: any];
                }
                let _: () = msg_send![&*palette, setAutoenablesItems: Bool::NO];
                for entry in &entries[first..first + palette_len] {
                    if let PopEntry::Item(item) = entry {
                        let it = make_item(item, &target, true);
                        let _: () = msg_send![&*palette, addItem: &*it];
                    }
                }
                for entry in &entries[..first] {
                    let it: Retained<AnyObject> = match entry {
                        PopEntry::Item(item) => make_item(item, &target, false),
                        PopEntry::Separator => msg_send![class!(NSMenuItem), separatorItem],
                    };
                    let _: () = msg_send![&*menu, addItem: &*it];
                }
                let holder: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
                let _: () = msg_send![&*holder, setSubmenu: &*palette];
                let _: () = msg_send![&*menu, addItem: &*holder];
                index = first + palette_len;
            }
        }
        // Plain items, with checkmarks, for anything not shown in the palette.
        for entry in &entries[index..] {
            let it: Retained<AnyObject> = match entry {
                PopEntry::Item(item) => make_item(item, &target, false),
                PopEntry::Separator => msg_send![class!(NSMenuItem), separatorItem],
            };
            let _: () = msg_send![&*menu, addItem: &*it];
        }

        *PICKED.lock().unwrap() = None;
        let at = match at {
            Some((x, y)) => NSPoint::new(x, y),
            None => msg_send![class!(NSEvent), mouseLocation],
        };
        // The window that is key before the menu opens must still be in front
        // when it closes (tracking ends before the chosen action runs).
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let front: *mut AnyObject = msg_send![app, keyWindow];
        with_front_guard(front, || {
            let _: Bool = msg_send![&*menu, popUpMenuPositioningItem: None::<&AnyObject>, atLocation: at, inView: None::<&AnyObject>];
        });
        // The target stays alive until tracking has ended.
        drop(menu);
        drop(target);
        PICKED.lock().unwrap().take()
    }
}

pub fn is_miniaturized(window: NsWindow) -> bool {
    unsafe {
        let m: Bool = msg_send![window, isMiniaturized];
        m.as_bool()
    }
}

/// Brings a window back from the Dock if it was minimized, and makes it the key window.
pub fn bring_forward(window: NsWindow) {
    unsafe {
        if is_miniaturized(window) {
            let _: () = msg_send![window, deminiaturize: std::ptr::null_mut::<AnyObject>()];
        }
        let _: () = msg_send![window, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resizing_anchors_the_same_corner_in_both_directions() {
        let small = Rect::new(500., 300., 100., 100.);
        for (x, y, corner) in [(240., 300., 5), (500., 300., 11), (240., 155., 7), (500., 155., 9)] {
            let large = Rect::new(x, y, 360., 245.);
            assert_eq!(resize_corner(small, large), corner);
            assert_eq!(resize_corner(large, small), corner);
        }
    }

    #[test]
    fn the_latest_frame_wins_and_a_window_has_one_entry() {
        let mut list = Vec::new();
        assert!(merge(&mut list, 1, Some(Rect::new(0.0, 0.0, 10.0, 10.0)), None));
        assert!(merge(&mut list, 2, Some(Rect::new(5.0, 5.0, 10.0, 10.0)), None));
        assert!(!merge(&mut list, 1, Some(Rect::new(0.0, 0.0, 99.0, 10.0)), None));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].frame, Some(Rect::new(0.0, 0.0, 99.0, 10.0)));
    }

    /// The value of one attribute at a place in the styled text.
    fn attribute(styled: &AnyObject, name: &NSString, at: usize) -> Option<Retained<AnyObject>> {
        let none = std::ptr::null_mut::<NSRange>();
        unsafe { msg_send![styled, attribute: name, atIndex: at, effectiveRange: none] }
    }

    fn description(object: &AnyObject) -> String {
        let text: Retained<NSString> = unsafe { msg_send![object, description] };
        text.to_string()
    }

    #[test]
    fn the_about_credits_carry_links_and_an_adaptive_colour() {
        let credits = plop_app::about::credits();
        let styled = styled_credits(&credits);
        let color: Retained<AnyObject> = unsafe { msg_send![class!(NSColor), labelColor] };
        for at in 0..credits.text.encode_utf16().count() {
            let link = credits.links.iter().find(|l| (l.start..l.start + l.len).contains(&at));
            let found = attribute(&styled, unsafe { NSLinkAttributeName }, at);
            assert_eq!(found.map(|u| description(&u)), link.map(|l| l.url.clone()), "at {at}");
            let found = attribute(&styled, unsafe { NSForegroundColorAttributeName }, at).unwrap();
            assert_eq!(description(&found), description(&color), "at {at}");
        }
    }

    #[test]
    fn only_a_key_window_that_is_not_main_is_taken_for_the_about_panel() {
        assert_eq!(about_panel_among(2, 1), Some(2));
        assert_eq!(about_panel_among(2, 0), Some(2));
        assert_eq!(about_panel_among(1, 1), None);
        assert_eq!(about_panel_among(0, 1), None);
    }

    #[test]
    fn visibility_waits_with_the_frame_and_does_not_erase_it() {
        let mut list = Vec::new();
        merge(&mut list, 1, Some(Rect::new(0.0, 0.0, 10.0, 10.0)), None);
        merge(&mut list, 1, None, Some(crate::bubbles::Presence { shown: true, child: true }));
        assert_eq!(list[0].frame, Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
        assert_eq!(list[0].visible, Some(crate::bubbles::Presence { shown: true, child: true }));
    }
}
