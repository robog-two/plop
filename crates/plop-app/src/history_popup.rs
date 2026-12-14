use gpui::{
    div, prelude::*, px, uniform_list, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    Role, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window,
};
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
use objc2_foundation::NSString;
use plop_app::strings::{t, tf};
use plop_store::HistorySummary;

use crate::{theme::Theme, Root, TITLE_BAR_HEIGHT};

pub(crate) const PANEL_WIDTH: f32 = 240.0;

const ROW_HEIGHT: f32 = 44.0;
const GRAPH_MIDPOINT: f32 = ROW_HEIGHT / 2.0;

pub(crate) struct HistoryPopup {
    pub focus: FocusHandle,
    pub current: i64,
    rows: Vec<Row>,
    lane_spacing: f32,
    graph_width: f32,
    list_scroll: UniformListScrollHandle,
}

struct Row {
    id: i64,
    title: SharedString,
    date: SharedString,
    checkpoint: bool,
    graph: GraphRow,
}

struct GraphRow {
    /// Lanes connecting this row to the row immediately above and below.
    above: Vec<usize>,
    below: Vec<usize>,
    node: usize,
    /// The parent may already be connected to another branch in another lane.
    joins: Option<usize>,
}

impl HistoryPopup {
    pub fn new(rows: Vec<HistorySummary>, current: i64, focus: FocusHandle) -> Self {
        let mut lanes = Vec::new();
        let mut lane_count = 1;
        let date_formatter = date_formatter();
        let rows: Vec<_> = rows
            .into_iter()
            .rev()
            .map(|revision| {
                let graph = GraphRow::new(&mut lanes, revision.id, revision.parent_id);
                lane_count = lane_count.max(graph.node + 1);
                Row {
                    id: revision.id,
                    title: tf("history.version", &[("id", &revision.id.to_string())]).into(),
                    date: display_date(&date_formatter, revision.created_at).into(),
                    checkpoint: revision.checkpoint,
                    graph,
                }
            })
            .collect();
        let selected = rows.iter().position(|row| row.id == current).unwrap_or(0);
        let list_scroll = UniformListScrollHandle::new();
        list_scroll.scroll_to_item(selected, ScrollStrategy::Nearest);
        let lane_spacing = 13.0_f32.min(96.0 / lane_count as f32);
        Self {
            current,
            rows,
            focus,
            lane_spacing,
            graph_width: 8.0 + lane_spacing * lane_count as f32,
            list_scroll,
        }
    }

    pub fn scroll_to_current(&self) {
        if let Some(index) = self.rows.iter().position(|row| row.id == self.current) {
            self.list_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    fn row(&self, index: usize, theme: Theme, cx: &gpui::Context<Root>) -> Stateful<Div> {
        let row = &self.rows[index];
        let id = row.id;
        let current = self.current == id;
        let dot_color = if current { theme.caret } else { theme.muted };
        let label = if row.checkpoint {
            Some(t("history.checkpoint"))
        } else if current {
            Some(t("history.current"))
        } else {
            None
        };
        div()
            .id(("history-row", index))
            .role(Role::ListBoxOption)
            .aria_selected(current)
            .h(px(ROW_HEIGHT))
            .w_full()
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .when(current, |div| div.bg(theme.selection))
            .when(!current, |div| {
                div.hover(move |s| s.bg(theme.button.opacity(0.44)))
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                if !current {
                    this.restore_history(id, window, cx);
                }
            }))
            .child(row.graph.render(
                self.lane_spacing,
                self.graph_width,
                dot_color,
                theme,
                current,
                row.checkpoint,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .truncate()
                                    .child(row.title.clone()),
                            )
                            .when_some(label, |div, label| {
                                div.child(
                                    gpui::div()
                                        .text_size(px(10.5))
                                        .text_color(theme.muted)
                                        .whitespace_nowrap()
                                        .child(label),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .truncate()
                            .child(row.date.clone()),
                    ),
            )
    }
}

impl GraphRow {
    fn new(lanes: &mut Vec<Option<i64>>, id: i64, parent: Option<i64>) -> Self {
        let occupied = |lanes: &[Option<i64>]| {
            lanes
                .iter()
                .enumerate()
                .filter_map(|(lane, id)| id.map(|_| lane))
                .collect()
        };
        let above = occupied(lanes);
        let node = lanes
            .iter()
            .position(|entry| *entry == Some(id))
            .unwrap_or_else(|| {
                lanes.iter().position(Option::is_none).unwrap_or_else(|| {
                    lanes.push(None);
                    lanes.len() - 1
                })
            });
        lanes[node] = None;
        let joins = parent.and_then(|parent| lanes.iter().position(|entry| *entry == Some(parent)));
        if joins.is_none() {
            lanes[node] = parent;
        }
        while lanes.last() == Some(&None) {
            lanes.pop();
        }
        Self {
            above,
            below: occupied(lanes),
            node,
            joins,
        }
    }

    fn render(
        &self,
        spacing: f32,
        width: f32,
        dot_color: gpui::Hsla,
        theme: Theme,
        current: bool,
        checkpoint: bool,
    ) -> Div {
        let center = |lane| 5.0 + lane as f32 * spacing;
        let line = theme.muted.opacity(0.47);
        let half_line = |lane, top| {
            div()
                .absolute()
                .top(px(top))
                .left(px(center(lane) - 0.5))
                .w(px(1.))
                .h(px(GRAPH_MIDPOINT))
                .bg(line)
        };
        let dot_size = spacing.min(if current || checkpoint { 8. } else { 6. });
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(ROW_HEIGHT))
            .children(self.above.iter().map(|&lane| half_line(lane, 0.)))
            .children(
                self.below
                    .iter()
                    .map(|&lane| half_line(lane, GRAPH_MIDPOINT)),
            )
            .children(self.joins.map(|lane| {
                let from = center(self.node);
                let to = center(lane);
                div()
                    .absolute()
                    .left(px(from.min(to)))
                    .top(px(GRAPH_MIDPOINT - 0.5))
                    .w(px((from - to).abs() + 0.5))
                    .h(px(1.))
                    .bg(line)
            }))
            .child(
                div()
                    .absolute()
                    .left(px(center(self.node) - dot_size / 2.))
                    .top(px(GRAPH_MIDPOINT - dot_size / 2.))
                    .size(px(dot_size))
                    .when(checkpoint, |dot| dot.rounded(px(1.)))
                    .when(!checkpoint, |dot| dot.rounded_full())
                    .bg(dot_color),
            )
    }
}

impl Root {
    pub(crate) fn history_popup(
        &self,
        theme: Theme,
        cx: &mut gpui::Context<Self>,
    ) -> Option<Stateful<Div>> {
        let history = self.history.as_ref()?;
        let edge = theme.muted.opacity(0.24);
        let title = t("history.title");
        let close = t("history.close");
        Some(
            div()
                .id("document-history")
                .role(Role::Group)
                .aria_label(title.clone())
                .track_focus(&history.focus)
                .on_key_down(cx.listener(Self::history_key))
                .on_mouse_down_out(
                    cx.listener(|this, event: &gpui::MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left {
                            this.close_history(window, cx);
                        }
                    }),
                )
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
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(px(13.))
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .id("history-close")
                                .role(Role::Button)
                                .focusable()
                                .tab_stop(true)
                                .cursor_pointer()
                                .px(px(8.))
                                .py(px(4.))
                                .text_size(px(11.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(theme.button))
                                .focus_visible(move |s| s.bg(theme.selection))
                                .child(close)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_history(window, cx)
                                })),
                        ),
                )
                .child(
                    div()
                        .id("history-version-list")
                        .role(Role::ListBox)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .px(px(6.))
                        .py(px(6.))
                        .child(
                            uniform_list(
                                "history-revisions",
                                history.rows.len(),
                                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                                    this.history.as_ref().map_or_else(Vec::new, |history| {
                                        range.map(|index| history.row(index, theme, cx)).collect()
                                    })
                                }),
                            )
                            .track_scroll(&history.list_scroll)
                            .flex_1()
                            .min_h_0(),
                        ),
                ),
        )
    }

    fn history_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if event.keystroke.key == "escape" {
            self.close_history(window, cx);
            cx.stop_propagation();
            return;
        }
        let Some(history) = &self.history else { return };
        let Some(selected) = history
            .rows
            .iter()
            .position(|row| row.id == history.current)
        else {
            return;
        };
        let next = match event.keystroke.key.as_str() {
            "up" => selected.saturating_sub(1),
            "down" => (selected + 1).min(history.rows.len().saturating_sub(1)),
            _ => return,
        };
        if next != selected {
            self.restore_history(history.rows[next].id, window, cx);
        }
        cx.stop_propagation();
    }
}

fn date_formatter() -> Retained<AnyObject> {
    unsafe {
        let formatter: Retained<AnyObject> = msg_send![class!(NSDateFormatter), new];
        let _: () = msg_send![&*formatter, setDateStyle: 2_usize]; // NSDateFormatterMediumStyle
        let _: () = msg_send![&*formatter, setTimeStyle: 1_usize]; // NSDateFormatterShortStyle
        formatter
    }
}

fn display_date(formatter: &AnyObject, seconds: i64) -> String {
    if seconds == 0 {
        return String::new();
    }
    unsafe {
        let date: Retained<AnyObject> =
            msg_send![class!(NSDate), dateWithTimeIntervalSince1970: seconds as f64];
        let label: Retained<NSString> = msg_send![formatter, stringFromDate: &*date];
        label.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_history_shares_one_lane() {
        let mut lanes = Vec::new();
        let tip = GraphRow::new(&mut lanes, 2, Some(1));
        assert_eq!(tip.node, 0);
        assert!(tip.above.is_empty());
        assert_eq!(tip.below, vec![0]);

        let middle = GraphRow::new(&mut lanes, 1, Some(0));
        assert_eq!(middle.node, 0);
        assert_eq!(middle.above, vec![0]);
        assert_eq!(middle.below, vec![0]);
        assert_eq!(middle.joins, None);

        let root = GraphRow::new(&mut lanes, 0, None);
        assert_eq!(root.above, vec![0]);
        assert!(root.below.is_empty());
    }

    #[test]
    fn sibling_branches_join_on_their_common_parent_lane() {
        let mut lanes = Vec::new();
        let first_tip = GraphRow::new(&mut lanes, 13, Some(10));
        let second_tip = GraphRow::new(&mut lanes, 12, Some(11));
        let second_base = GraphRow::new(&mut lanes, 11, Some(10));
        let common_parent = GraphRow::new(&mut lanes, 10, None);

        assert_eq!(first_tip.node, 0);
        assert_eq!(second_tip.node, 1);
        assert_eq!(second_tip.above, vec![0]);
        assert_eq!(second_tip.below, vec![0, 1]);
        assert_eq!(second_base.node, 1);
        assert_eq!(second_base.above, vec![0, 1]);
        assert_eq!(second_base.below, vec![0]);
        assert_eq!(second_base.joins, Some(0));
        assert_eq!(common_parent.node, 0);
        assert!(common_parent.below.is_empty());
    }
}
