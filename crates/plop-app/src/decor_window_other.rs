//! The window decor needs native child windows, so it is left out where there
//! are none. See decor_window.rs.

use gpui::{App, Render, WindowHandle};

pub fn attach<V: 'static + Render>(_document: WindowHandle<V>, _cx: &mut App) {}
