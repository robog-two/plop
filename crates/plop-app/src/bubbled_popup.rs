//! View > Bubbled Text: a panel beside the document, like Resolved Comments,
//! that lists every extracted bubble, shown or dismissed, newest first. Each
//! has a Copy control, and a dismissed one has Restore, which shows it in the
//! margin again.

use gpui::{
    div, prelude::*, px, ClipboardItem, Div, FocusHandle, Focusable, FontWeight, KeyDownEvent, MouseButton, Role,
    SharedString, Stateful, Window,
};
use plop_app::bubbled::BubbledSet;
use plop_app::strings::{t, tf};

use crate::history_popup::{date_formatter, display_date, PANEL_WIDTH};
use crate::{theme::Theme, Root, TITLE_BAR_HEIGHT};

pub(crate) struct BubbledPopup {
    pub focus: FocusHandle,
    rows: Vec<Row>,
}

struct Row {
    id: u64,
    text: SharedString,
    dismissed: bool,
    /// "Extracted Today", when the time is known.
    when: Option<SharedString>,
}

impl BubbledPopup {
    pub fn new(set: &BubbledSet, focus: FocusHandle) -> Self {
        let mut popup = Self { focus, rows: Vec::new() };
        popup.refresh(set);
        popup
    }

    fn refresh(&mut self, set: &BubbledSet) {
        let dates = date_formatter(true);
        self.rows = set
            .newest_first()
            .into_iter()
            .map(|b| {
                let when = Some(display_date(&dates, b.created)).filter(|d| !d.is_empty());
                Row {
                    id: b.id,
                    text: b.text.clone().into(),
                    dismissed: b.dismissed,
                    when: when.map(|when| tf("bubbled.extracted_on", &[("when", &when)]).into()),
                }
            })
            .collect();
    }

    /// Only a dismissed bubble needs a status word.
    fn state_text(row: &Row) -> Option<String> {
        row.dismissed.then(|| t("bubbled.dismissed"))
    }

    fn row(&self, index: usize, theme: Theme, cx: &mut gpui::Context<Root>) -> impl IntoElement {
        let row = &self.rows[index];
        let id = row.id;
        let dismissed = row.dismissed;
        let state = Self::state_text(row);
        let mut label = vec![row.text.to_string()];
        label.extend(state.clone());
        label.extend(row.when.iter().map(|w| w.to_string()));
        let text = row.text.to_string();
        let control = |name: &'static str, text: String, aria: String| {
            div()
                .id((name, index))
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
                .aria_label(aria)
                .child(text)
        };
        div()
            .id(("bubbled-text", index))
            .role(Role::ListItem)
            .aria_label(label.join(", "))
            .w_full()
            .px(px(10.))
            .border_l(px(3.))
            .border_color(theme.idea_edge)
            .pl(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().min_w_0().text_size(px(13.)).when(dismissed, |d| d.text_color(theme.text.opacity(0.78))).child(row.text.clone()))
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
                            .children(state.map(|state| div().truncate().child(state)))
                            .children(row.when.clone().map(|when| div().truncate().child(when))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(2.))
                            .child(
                                control("copy-bubbled", t("bubble.copy"), t("bubbled.copy_label"))
                                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))),
                            )
                            .when(dismissed, |d| {
                                d.child(
                                    control("restore-bubbled", t("bubbled.restore"), t("bubbled.restore_label"))
                                        .on_click(cx.listener(move |this, _, window, cx| this.restore_bubbled(id, window, cx))),
                                )
                            }),
                    ),
            )
    }
}

impl Root {
    pub(crate) fn show_bubbled(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.history = None;
        self.resolved = None;
        let popup = BubbledPopup::new(&self.bubbled, cx.focus_handle());
        window.focus(&popup.focus, cx);
        self.bubbled_popup = Some(popup);
        cx.notify();
    }

    pub(crate) fn close_bubbled(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.bubbled_popup = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    /// Rebuilds the rows of the open panel, if there is one. Anything that
    /// adds, dismisses or restores a bubble calls this.
    pub(crate) fn refresh_bubbled(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(popup) = &mut self.bubbled_popup {
            popup.refresh(&self.bubbled);
            cx.notify();
        }
    }

    /// Shows a dismissed bubble in the margin again, and saves.
    fn restore_bubbled(&mut self, id: u64, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if self.bubbled.restore(id) {
            self.bubbled_dirty = true;
            self.save_bubbled(cx);
        }
        self.refresh_bubbled(cx);
        if let Some(popup) = &self.bubbled_popup {
            // The button that was pressed is gone, so the panel keeps the keys.
            window.focus(&popup.focus, cx);
        }
        self.push_comments(cx);
        cx.notify();
    }

    pub(crate) fn bubbled_popup(&self, theme: Theme, cx: &mut gpui::Context<Self>) -> Option<Stateful<Div>> {
        let popup = self.bubbled_popup.as_ref()?;
        let edge = theme.muted.opacity(0.24);
        let title = t("bubbled.title");
        let list = if popup.rows.is_empty() {
            div()
                .id("bubbled-text-list")
                .flex_1()
                .min_h_0()
                .px(px(18.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .text_center()
                .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).child(t("bubbled.empty")))
                .child(div().text_size(px(12.)).text_color(theme.muted).child(t("bubbled.empty_hint")))
        } else {
            div()
                .id("bubbled-text-list")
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
                .id("bubbled-text")
                .role(Role::Group)
                .aria_label(title.clone())
                .track_focus(&popup.focus)
                .on_key_down(cx.listener(Self::bubbled_key))
                .on_mouse_down_out(cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                    if event.button == MouseButton::Left {
                        this.close_bubbled(window, cx);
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
                // Solid, so Reduce Transparency changes nothing here, and nothing moves.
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
                                .id("bubbled-close")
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
                                .on_click(cx.listener(|this, _, window, cx| this.close_bubbled(window, cx))),
                        ),
                )
                .child(list),
        )
    }

    fn bubbled_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if event.keystroke.key == "escape" {
            self.close_bubbled(window, cx);
            cx.stop_propagation();
        }
    }
}
