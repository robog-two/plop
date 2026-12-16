//! Stand-ins for platform.rs on systems without AppKit. The app is not meant to
//! run on them. They exist so the app builds there and its windows can be
//! drawn offscreen to PNG files (see snapshot.rs). No window has a native
//! handle, so nothing is placed, attached or raised, and every setting reads as
//! its default.

use std::sync::Mutex;

use gpui::Window;
use plop_app::about::Credits;
use plop_app::bubble_layout::Rect;

pub type NsWindow = *mut std::ffi::c_void;

const SCREEN: Rect = Rect { x: 0.0, y: 0.0, w: 1440.0, h: 900.0 };

/// A stand-in for the native window: GPUI's number for the window, which is never zero.
pub fn ns_window(window: &Window) -> Option<NsWindow> {
    Some(window.window_handle().window_id().as_u64() as usize as NsWindow)
}

/// The frames the app asked for. A window nobody has placed is where a
/// document window opens.
static FRAMES: Mutex<Vec<(usize, Rect)>> = Mutex::new(Vec::new());

pub fn frame(window: NsWindow) -> Rect {
    let frames = FRAMES.lock().unwrap();
    frames.iter().find(|(id, _)| *id == window as usize).map_or(Rect { x: 340.0, y: 140.0, w: 760.0, h: 620.0 }, |(_, r)| *r)
}
pub fn queue_frame(window: NsWindow, rect: &Rect) {
    let mut frames = FRAMES.lock().unwrap();
    frames.retain(|(id, _)| *id != window as usize);
    frames.push((window as usize, *rect));
}
pub fn queue_bubble_resize(window: NsWindow, rect: &Rect) {
    queue_frame(window, rect);
}
pub fn screen_area(_window: NsWindow) -> Rect {
    SCREEN
}
pub fn main_screen_area() -> Rect {
    SCREEN
}
pub fn attach_bubble(_bubble: NsWindow, _parent: NsWindow) {}
pub fn raise_above(_window: NsWindow, _parent: NsWindow) {}
pub fn close(_window: NsWindow) {}
pub fn is_child(_window: NsWindow) -> bool {
    false
}

pub fn set_visible(_window: NsWindow, _visible: crate::bubbles::Presence) {}
pub fn reduce_transparency() -> bool {
    false
}
pub fn reduce_motion() -> bool {
    false
}
pub fn pointer_location() -> (f32, f32) {
    (0.0, 0.0)
}
pub fn is_active_app() -> bool {
    false
}
pub fn close_about_if_key() -> bool {
    false
}
pub fn show_about(_credits: &Credits) {}
pub fn take_dropped_links(_window: NsWindow) -> Vec<String> {
    Vec::new()
}
pub fn accept_dropped_links(_window: NsWindow) {}

pub struct PopItem {
    pub title: String,
    pub tag: isize,
    pub enabled: bool,
    pub checked: bool,
    pub symbol: Option<&'static str>,
}

pub enum PopEntry {
    Item(PopItem),
    Separator,
}

pub fn pointer_screen_location() -> (f64, f64) {
    (0.0, 0.0)
}
pub fn pop_up(_entries: &[PopEntry], _at: Option<(f64, f64)>) -> Option<isize> {
    None
}
pub fn is_miniaturized(_window: NsWindow) -> bool {
    false
}
pub fn bring_forward(_window: NsWindow) {}
