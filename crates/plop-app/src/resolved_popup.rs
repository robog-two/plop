//! View > Resolved Comments: a panel beside the document, like Document
//! History, that lists the resolved comments, newest first, each with a
//! quiet Reopen control.

use gpui::{
    div, prelude::*, px, Div, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Role,
    SharedString, Stateful, Window,
};
use plop_app::comments::{self, CommentSet};
use plop_app::strings::{t, tf};

use crate::history_popup::{date_formatter, display_date, PANEL_WIDTH};
use crate::{theme::Theme, Root, TITLE_BAR_HEIGHT};

/// The longest quote of the commented text, in characters.
const QUOTE_LENGTH: usize = 90;

pub(crate) struct ResolvedPopup {
    pub focus: FocusHandle,
    rows: Vec<Row>,
}

struct Row {
    id: u64,
    /// The text the comment was about. None when that text was deleted.
    quote: Option<SharedString>,
    body: SharedString,
    replies: Vec<SharedString>,
    /// "Resolved Today", when the time is known.
    resolved: Option<SharedString>,
}

impl ResolvedPopup {
    fn new(set: &CommentSet, text: &str, focus: FocusHandle) -> Self {
        let mut popup = Self { focus, rows: Vec::new() };
        popup.refresh(set, text);
        popup
    }

    fn refresh(&mut self, set: &CommentSet, text: &str) {
        let dates = date_formatter(true);
        self.rows = set
            .resolved_newest_first()
            .into_iter()
            .map(|c| {
                let quote = text.get(c.anchor.clone()).map(|q| comments::quote(q, QUOTE_LENGTH)).filter(|q| !q.is_empty());
                let when = c.resolved_at.map(|at| display_date(&dates, at)).filter(|d| !d.is_empty());
                Row {
                    id: c.id,
                    quote: quote.map(Into::into),
                    body: c.body.clone().into(),
                    replies: c.replies.iter().map(|r| r.body.clone().into()).collect(),
                    resolved: when.map(|when| tf("comments.resolved_on", &[("when", &when)]).into()),
                }
            })
            .collect();
    }

    fn row(&self, index: usize, theme: Theme, cx: &mut gpui::Context<Root>) -> impl IntoElement {
        let row = &self.rows[index];
        let id = row.id;
        let mut label: Vec<String> = Vec::new();
        label.extend(row.quote.iter().map(|q| q.to_string()));
        label.push(row.body.to_string());
        label.extend(row.replies.iter().map(|r| r.to_string()));
        label.extend(row.resolved.iter().map(|w| w.to_string()));
        div()
            .id(("resolved-comment", index))
            .role(Role::ListItem)
            .aria_label(label.join(", "))
            .w_full()
            .px(px(10.))
            .border_l(px(3.))
            .border_color(theme.comment_edge)
            .pl(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .when_some(row.quote.clone(), |d, quote| {
                d.child(div().min_w_0().text_size(px(12.)).text_color(theme.muted).child(quote))
            })
            .child(div().min_w_0().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(row.body.clone()))
            .children(row.replies.iter().map(|reply| {
                div().min_w_0().pl(px(12.)).text_size(px(13.)).text_color(theme.text.opacity(0.78)).child(reply.clone())
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .truncate()
                            .children(row.resolved.clone()),
                    )
                    .child(
                        div()
                            .id(("reopen-comment", index))
                            .role(Role::Button)
                            .focusable()
                            .tab_stop(true)
                            .cursor_pointer()
                            .flex_none()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .text_size(px(12.))
                            .text_color(theme.muted)
                            .hover(move |s| s.bg(theme.button))
                            .focus_visible(move |s| s.bg(theme.selection))
                            .aria_label(t("comments.reopen_label"))
                            .child(t("comments.reopen"))
                            .on_click(cx.listener(move |this, _, window, cx| this.reopen_comment(id, window, cx))),
                    ),
            )
    }
}

impl Root {
    pub(crate) fn show_resolved(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        // Anchors are brought up to date with the text before they are quoted.
        self.sync_comments(cx);
        self.history = None;
        self.bubbled_popup = None;
        let text = self.editor.read(cx).visible_text().to_string();
        let popup = ResolvedPopup::new(&self.comments, &text, cx.focus_handle());
        window.focus(&popup.focus, cx);
        self.resolved = Some(popup);
        cx.notify();
    }

    pub(crate) fn close_resolved(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.resolved = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    /// Rebuilds the rows of the open panel, if there is one, from the comments
    /// and the text as they are now. Anything that changes either calls this.
    pub(crate) fn refresh_resolved(&mut self, cx: &mut gpui::Context<Self>) {
        if self.resolved.is_none() {
            return;
        }
        let text = self.editor.read(cx).visible_text().to_string();
        if let Some(popup) = &mut self.resolved {
            popup.refresh(&self.comments, &text);
        }
        cx.notify();
    }

    /// Returns a comment to the margin as an open comment, and saves.
    fn reopen_comment(&mut self, id: u64, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.comments.reopen(id) {
            self.comments_dirty = true;
            self.save_comments(cx);
        }
        self.refresh_resolved(cx);
        if let Some(popup) = &self.resolved {
            // The button that was pressed is gone, so the panel keeps the keys.
            window.focus(&popup.focus, cx);
        }
        self.push_comments(cx);
        cx.notify();
    }

    pub(crate) fn resolved_popup(&self, theme: Theme, cx: &mut gpui::Context<Self>) -> Option<Stateful<Div>> {
        let popup = self.resolved.as_ref()?;
        let edge = theme.muted.opacity(0.24);
        let title = t("comments.resolved_title");
        let list = if popup.rows.is_empty() {
            div()
                .id("resolved-comment-list")
                .flex_1()
                .min_h_0()
                .px(px(18.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .text_center()
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(t("comments.resolved_empty")))
                .child(div().text_size(px(12.)).text_color(theme.muted).child(t("comments.resolved_empty_hint")))
        } else {
            div()
                .id("resolved-comment-list")
                .role(Role::List)
                .aria_label(title.clone())
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(22.))
                .children((0..popup.rows.len()).map(|index| popup.row(index, theme, cx)))
        };
        Some(
            div()
                .id("resolved-comments")
                .role(Role::Group)
                .aria_label(title.clone())
                .track_focus(&popup.focus)
                .on_key_down(cx.listener(Self::resolved_key))
                .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button == MouseButton::Left {
                        this.close_resolved(window, cx);
                    }
                }))
                .absolute()
                .top(px(TITLE_BAR_HEIGHT + 6.))
                .right(px(12.))
                .bottom(px(12.))
                .w(px(PANEL_WIDTH))
                .occlude()
                .flex()
                .flex_col()
                .bg(theme.card)
                .border_1()
                .border_color(edge)
                .rounded(px(10.))
                .shadow_md()
                .overflow_hidden()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .flex_shrink_0()
                        .px(px(11.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(edge)
                        .child(div().font_weight(FontWeight::MEDIUM).text_size(px(13.)).truncate().child(title))
                        .child(
                            div()
                                .id("resolved-close")
                                .role(Role::Button)
                                .focusable()
                                .tab_stop(true)
                                .cursor_pointer()
                                .px(px(8.))
                                .py(px(4.))
                                .text_size(px(18.))
                                .line_height(px(16.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(theme.button))
                                .focus_visible(move |s| s.bg(theme.selection))
                                .aria_label(t("history.close"))
                                .child(t("history.close_icon"))
                                .on_click(cx.listener(|this, _, window, cx| this.close_resolved(window, cx))),
                        ),
                )
                .child(list),
        )
    }

    fn resolved_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if event.keystroke.key == "escape" {
            self.close_resolved(window, cx);
            cx.stop_propagation();
        }
    }
}
