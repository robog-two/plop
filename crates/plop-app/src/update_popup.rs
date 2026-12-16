//! A small notice that a newer Plop has been released. It sits at the bottom
//! right as a calm card in the style of the side panels, never takes the
//! keyboard from the document, and appears once per released version.

use gpui::{div, Focusable, prelude::*, px, Div, FocusHandle, FontWeight, KeyDownEvent, Role, Stateful, Window};
use plop_app::strings::t;
use plop_app::update::{self, Release};

use crate::history_popup::PANEL_WIDTH;
use crate::{bubbles, platform, theme::Theme, Root};

pub(crate) struct UpdateNotice {
    focus: FocusHandle,
    release: Release,
}

impl UpdateNotice {
    pub(crate) fn new(release: Release, cx: &mut gpui::Context<Root>) -> Self {
        Self { focus: cx.focus_handle(), release }
    }
}

const CARD_WIDTH: f32 = 300.0;

/// Right offset of the notice: at the corner, or left of an open side panel.
pub(crate) fn right_offset(panel_open: bool) -> f32 {
    if panel_open { PANEL_WIDTH + 28.0 } else { 16.0 }
}

impl Root {
    pub(crate) fn show_update(&mut self, release: Release, cx: &mut gpui::Context<Self>) {
        // One notice at a time, and the first one found stands.
        if self.update_notice.is_none() {
            self.update_notice = Some(UpdateNotice::new(release, cx));
            cx.notify();
        }
    }

    /// Closes the notice and remembers its version, so it is not shown again.
    pub(crate) fn dismiss_update(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(notice) = self.update_notice.take() else { return };
        // A failed write only means the notice may come back at the next launch.
        update::write_dismissed(&self.support, notice.release.version).ok();
        self.update_fade = Default::default();
        if notice.focus.contains_focused(window, cx) {
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    fn open_release_page(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if let Some(notice) = &self.update_notice {
            cx.open_url(&notice.release.url);
        }
        self.dismiss_update(window, cx);
    }

    /// Escape closes the notice from anywhere in the window, unless a panel
    /// or the comment field has its own use for the key.
    pub(crate) fn update_escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if event.keystroke.key == "escape" && self.update_notice.is_some() && self.history.is_none() && self.resolved.is_none() && self.bubbled_popup.is_none() {
            self.dismiss_update(window, cx);
            cx.stop_propagation();
        }
    }

    pub(crate) fn update_popup(&mut self, theme: Theme, window: &mut Window, cx: &mut gpui::Context<Self>) -> Option<Stateful<Div>> {
        let notice = self.update_notice.as_ref()?;
        let now = bubbles::epoch_ms();
        // The card fades in, or just appears when Reduce Motion is on. It is
        // opaque already, so Reduce Transparency changes nothing here.
        self.update_fade.retarget(now, true, platform::reduce_motion());
        let progress = self.update_fade.progress(now);
        if self.update_fade.active(now) {
            window.request_animation_frame();
        }
        let panel_open = self.history.is_some() || self.resolved.is_some() || self.bubbled_popup.is_some();
        let message = t("update.message");
        let edge = theme.muted.opacity(0.24);
        let button = |id: &'static str, label: String, aria: String| {
            div()
                .id(id)
                .role(Role::Button)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .px(px(10.))
                .py(px(4.))
                .rounded(px(6.))
                .text_size(px(12.))
                .focus_visible(move |s| s.bg(theme.selection))
                .aria_label(aria)
                .child(label)
        };
        Some(
            div()
                .id("update-notice")
                .role(Role::Group)
                .aria_label(t("update.popup_label"))
                .track_focus(&notice.focus)
                .on_key_down(cx.listener(Self::update_escape))
                .absolute()
                .right(px(right_offset(panel_open)))
                .bottom(px(16.))
                .w(px(CARD_WIDTH))
                .occlude()
                .opacity(progress)
                .flex()
                .flex_col()
                .gap(px(12.))
                .p(px(14.))
                .bg(theme.card)
                .border_1()
                .border_color(edge)
                .rounded(px(10.))
                .shadow_md()
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(message))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.))
                        .child(
                            button("update-dismiss", t("update.dismiss"), t("update.dismiss_label"))
                                .text_color(theme.muted)
                                .hover(move |s| s.bg(theme.button))
                                .on_click(cx.listener(|this, _, window, cx| this.dismiss_update(window, cx))),
                        )
                        .child(
                            button("update-whats-new", t("update.whats_new"), t("update.whats_new_label"))
                                .font_weight(FontWeight::MEDIUM)
                                .bg(theme.button)
                                .hover(move |s| s.bg(theme.selection))
                                .on_click(cx.listener(|this, _, window, cx| this.open_release_page(window, cx))),
                        ),
                ),
        )
    }
}

/// Runs the launch check once for the whole app, on its own thread, and
/// returns what to show. None on any failure, with nothing said.
pub(crate) fn check_in_background() -> futures::channel::oneshot::Receiver<Option<Release>> {
    let (sender, receiver) = futures::channel::oneshot::channel();
    let support = plop_app::session::support_dir(
        std::env::var(plop_app::session::SUPPORT_ENV).ok().as_deref(),
        std::env::var_os("HOME").map(std::path::PathBuf::from).as_deref(),
    );
    std::thread::spawn(move || {
        let current = env!("CARGO_PKG_VERSION");
        let found = update::fetch(current).and_then(|body| {
            update::decide(&body, current, update::read_dismissed(&support).as_deref())
        });
        sender.send(found).ok();
    });
    receiver
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notice_moves_left_of_an_open_panel() {
        assert_eq!(right_offset(false), 16.0);
        assert_eq!(right_offset(true), PANEL_WIDTH + 28.0);
    }
}
