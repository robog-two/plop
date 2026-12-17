use gpui::{
    canvas, div, list, point, prelude::*, px, Div, FocusHandle, FontWeight, KeyDownEvent,
    ListAlignment, ListOffset, ListState, MouseButton, PathBuilder, Role, SharedString, Stateful,
    Task, Window,
};
#[cfg(target_os = "macos")]
use objc2::{class, msg_send, rc::Retained, runtime::AnyObject};
#[cfg(target_os = "macos")]
use objc2_foundation::NSString;
use std::collections::{HashMap, HashSet};

use plop_app::strings::{t, tf};
use plop_store::HistorySummary;

use crate::{
    history_groups::{consolidate, Entry},
    theme::Theme, Root, TITLE_BAR_HEIGHT,
};

pub(crate) const PANEL_WIDTH: f32 = 340.0;

const ROW_HEIGHT: f32 = 34.0;
const DAY_HEIGHT: f32 = 22.;

pub(crate) struct HistoryPopup {
    pub focus: FocusHandle,
    pub current: i64,
    rows: Vec<Row>,
    entries: Vec<Entry>,
    groups: Vec<Group>,
    expanded: HashSet<i64>,
    items: Vec<Item>,
    lane_spacing: f32,
    graph_width: f32,
    list_scroll: ListState,
}

/// What one list line shows: a single edit (nested inside an open group or
/// not) or a consolidated group.
#[derive(Clone, Copy)]
enum Item {
    Edit(usize, bool),
    Group(usize),
}

struct Group {
    /// Newest member, which names the group while it is open or closed.
    key: i64,
    rows: Vec<usize>,
    count: SharedString,
    range: SharedString,
    graph: GraphRow,
}

struct Row {
    id: i64,
    title: SharedString,
    loading: Option<Task<()>>,
    day: Option<SharedString>,
    time: SharedString,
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
        let dates = date_formatter(true);
        let times = date_formatter(false);
        let mut previous_day = String::new();
        let stamps: Vec<(i64, i64)> = rows.iter().map(|r| (r.created_at, r.id)).collect();
        let rows: Vec<_> = rows
            .into_iter()
            .rev()
            .map(|revision| {
                let graph = GraphRow::new(&mut lanes, revision.id, revision.parent_id);
                lane_count = lane_count.max(graph.node + 1);
                let date = display_date(&dates, revision.created_at);
                let day = (date != previous_day).then(|| date.clone().into());
                previous_day = date;
                Row {
                    id: revision.id,
                    title: tf("history.version", &[("id", &revision.id.to_string())]).into(),
                    loading: None,
                    day,
                    time: display_date(&times, revision.created_at).into(),
                    checkpoint: revision.checkpoint,
                    graph,
                }
            })
            .collect();
        let index: HashMap<i64, usize> = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let entries = consolidate(&stamps, now);
        let groups: Vec<Group> = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Group { ids, newest, oldest } => {
                    let members: Vec<usize> = ids.iter().filter_map(|id| index.get(id).copied()).collect();
                    let first = members.iter().copied().min()?;
                    let last = members.iter().copied().max()?;
                    let start = display_date(&times, *oldest);
                    let (from_day, to_day) =
                        (display_date(&dates, *oldest), display_date(&dates, *newest));
                    let range = if from_day == to_day {
                        tf("history.range", &[("start", &start), ("end", &display_date(&times, *newest))])
                    } else {
                        tf(
                            "history.range",
                            &[
                                ("start", &format!("{from_day} {start}")),
                                ("end", &format!("{to_day} {}", display_date(&times, *newest))),
                            ],
                        )
                    };
                    Some(Group {
                        key: ids[0],
                        rows: members.clone(),
                        count: tf("history.group", &[("count", &members.len().to_string())]).into(),
                        range: range.into(),
                        graph: GraphRow {
                            above: rows[first].graph.above.clone(),
                            below: rows[last].graph.below.clone(),
                            node: 0,
                            joins: None,
                        },
                    })
                }
                Entry::Edit(_) => None,
            })
            .collect();
        let lane_spacing = 20.0_f32.min(96.0 / lane_count as f32);
        let mut popup = Self {
            current,
            rows,
            entries,
            groups,
            expanded: HashSet::new(),
            items: Vec::new(),
            focus,
            lane_spacing,
            graph_width: 31. + lane_spacing * (lane_count - 1) as f32,
            list_scroll: ListState::new(0, ListAlignment::Top, px(ROW_HEIGHT)),
        };
        popup.items = popup.build_items();
        let selected = popup.item_for(current).unwrap_or(0);
        popup.list_scroll = ListState::new(popup.items.len(), ListAlignment::Top, px(ROW_HEIGHT));
        popup.list_scroll.scroll_to(ListOffset {
            item_ix: selected,
            offset_in_item: px(0.),
        });
        popup
    }

    /// The visible lines for the current expansion state, newest first.
    fn build_items(&self) -> Vec<Item> {
        let by_id: HashMap<i64, usize> =
            self.rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let mut items = Vec::new();
        let mut group = 0;
        for entry in &self.entries {
            match entry {
                Entry::Edit(id) => items.extend(by_id.get(id).map(|&row| Item::Edit(row, false))),
                Entry::Group { .. } => {
                    let info = &self.groups[group];
                    items.push(Item::Group(group));
                    if self.expanded.contains(&info.key) {
                        items.extend(info.rows.iter().map(|&row| Item::Edit(row, true)));
                    }
                    group += 1;
                }
            }
        }
        items
    }

    /// The line showing this edit, or else the group that holds it.
    fn item_for(&self, id: i64) -> Option<usize> {
        let row = self.rows.iter().position(|row| row.id == id)?;
        self.items.iter().position(|item| match *item {
            Item::Edit(r, _) => r == row,
            Item::Group(g) => {
                !self.expanded.contains(&self.groups[g].key) && self.groups[g].rows.contains(&row)
            }
        })
    }

    pub fn scroll_to_current(&self) {
        if let Some(index) = self.item_for(self.current) {
            self.list_scroll.scroll_to_reveal_item(index);
        }
    }

    /// Opens or closes a group in place, keeping the scroll position.
    fn toggle(&mut self, group: usize) {
        let Some(at) = self.items.iter().position(|i| matches!(i, Item::Group(g) if *g == group))
        else {
            return;
        };
        let key = self.groups[group].key;
        let old = if self.expanded.contains(&key) { 1 + self.groups[group].rows.len() } else { 1 };
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
        self.items = self.build_items();
        let new = if self.expanded.contains(&key) { 1 + self.groups[group].rows.len() } else { 1 };
        self.list_scroll.splice(at..at + old, new);
    }

    fn group_row(
        &self,
        index: usize,
        group: usize,
        theme: Theme,
        cx: &mut gpui::Context<Root>,
    ) -> gpui::AnyElement {
        let info = &self.groups[group];
        let open = self.expanded.contains(&info.key);
        let label = format!("{}, {}", info.count, info.range);
        div()
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .child(
                div()
                    .id(("history-row", index))
                    .role(Role::Button)
                    .aria_label(label)
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .pl(px(self.graph_width + 8.))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(theme.button.opacity(0.44)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(panel) = &mut this.history {
                            panel.toggle(group);
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(theme.muted)
                            .whitespace_nowrap()
                            .child(info.count.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(theme.muted)
                            .whitespace_nowrap()
                            .child(info.range.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(px(10.))
                            .text_size(px(13.))
                            .text_color(theme.muted)
                            .child(t(if open { "history.open" } else { "history.closed" })),
                    ),
            )
            .child(info.graph.render(
                self.lane_spacing,
                self.graph_width,
                0.,
                theme,
                false,
                false,
                false,
            ))
            .into_any_element()
    }

    fn row(
        &mut self,
        index: usize,
        writer: Option<&crate::Writer>,
        theme: Theme,
        cx: &mut gpui::Context<Root>,
    ) -> gpui::AnyElement {
        let (row_index, nested) = match self.items[index] {
            Item::Edit(row, nested) => (row, nested),
            Item::Group(group) => return self.group_row(index, group, theme, cx),
        };
        let row = &mut self.rows[row_index];
        let id = row.id;
        if let Some(writer) = writer.filter(|_| row.loading.is_none()) {
            let read = writer.read_history(move |store| store.history_texts(id));
            // Dropping the panel cancels pending reads and their callbacks.
            row.loading = Some(cx.spawn(async move |this, cx| {
                let Ok(Ok((parent, text))) = read.await else {
                    return;
                };
                let title = cx
                    .background_executor()
                    .spawn(async move { excerpt(parent.as_deref(), &text) })
                    .await;
                this.update(cx, |this, cx| {
                    if let Some(panel) = &mut this.history {
                        panel.rows[row_index].title = title.into();
                        cx.notify();
                    }
                })
                .ok();
            }));
        }
        let current = self.current == id;
        let mut label = Vec::new();
        if current {
            label.push(t("history.current"));
        }
        if row.checkpoint {
            label.push(t("history.checkpoint"));
        }
        if let Some(day) = &row.day {
            label.push(day.to_string());
        }
        label.push(row.time.to_string());
        label.push(row.title.to_string());
        let top = if row.day.is_some() { DAY_HEIGHT } else { 0. };
        let inset = self.graph_width + 8. + if nested { 12. } else { 0. };
        div()
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT + top))
            .when_some(row.day.clone(), |wrapper, day| {
                wrapper.child(
                    div()
                        .h(px(DAY_HEIGHT))
                        .pl(px(inset))
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .text_color(theme.muted)
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(day),
                )
            })
            .child(
                div()
                    .id(("history-row", index))
                    .role(Role::ListBoxOption)
                    .aria_label(label.join(", "))
                    .aria_selected(current)
                    .h(px(ROW_HEIGHT))
                    .w_full()
                    .pl(px(inset))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(7.))
                    .cursor_pointer()
                    .when(current, |div| {
                        div.bg(theme.selection)
                            .text_color(theme.caret)
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!current, |div| {
                        div.hover(move |s| s.bg(theme.button.opacity(0.44)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if !current {
                            this.restore_history(id, window, cx);
                        }
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_middle()
                            .child(row.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .whitespace_nowrap()
                            .when(!current, |d| d.text_color(theme.muted))
                            .child(row.time.clone()),
                    ),
            )
            .child(row.graph.render(
                self.lane_spacing,
                self.graph_width,
                top,
                theme,
                current,
                row.checkpoint,
                true,
            ))
            .into_any_element()
    }
}

fn excerpt(parent: Option<&str>, text: &str) -> String {
    use plop_app::tags::parse;
    let before = parse(parent.unwrap_or_default()).vis;
    let after = parse(text).vis;
    if before == after {
        return t(if parent.is_none() {
            "history.empty"
        } else {
            "history.format"
        });
    }
    // Compare visible characters before normalizing whitespace. Prefix and
    // suffix must never overlap, even when the user repeats the same word.
    fn common(a: impl Iterator<Item = char>, b: impl Iterator<Item = char>) -> usize {
        a.zip(b)
            .take_while(|(x, y)| x == y)
            .map(|(x, _)| x.len_utf8())
            .sum()
    }
    let start = common(before.chars(), after.chars());
    let end = after.len() - common(before[start..].chars().rev(), after[start..].chars().rev());
    let inserted = &after[start..end];
    if inserted.is_empty() {
        return t("history.deleted");
    }
    let title = inserted.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        t("history.spacing")
    } else {
        title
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
        top: f32,
        theme: Theme,
        current: bool,
        checkpoint: bool,
        marker: bool,
    ) -> impl IntoElement {
        let above = self.above.clone();
        let below = self.below.clone();
        let node = self.node;
        let joins = self.joins;
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                // All paths and markers share one coordinate system. The upper
                // rails continue through the day heading when present.
                let at = |lane: usize, y: f32| {
                    bounds.origin + point(px(19. + lane as f32 * spacing), px(y))
                };
                let mid = top + ROW_HEIGHT / 2.;
                let bottom = top + ROW_HEIGHT;
                let center = at(node, mid);
                let mut rail = PathBuilder::stroke(px(1.5));
                for lane in above {
                    rail.move_to(at(lane, 0.));
                    rail.line_to(at(lane, mid));
                }
                for lane in below {
                    rail.move_to(at(lane, mid));
                    rail.line_to(at(lane, bottom));
                }
                if let Some(lane) = joins {
                    rail.move_to(center);
                    rail.cubic_bezier_to(at(lane, bottom), at(node, bottom), at(lane, mid));
                }
                if let Ok(path) = rail.build() {
                    window.paint_path(path, theme.muted.opacity(0.65));
                }
                let draw = |radius: f32, color: gpui::Hsla, window: &mut Window| {
                    let r = px(radius);
                    if checkpoint {
                        let mut shape = PathBuilder::fill();
                        shape.move_to(center + point(px(0.), -r));
                        shape.line_to(center + point(r, px(0.)));
                        shape.line_to(center + point(px(0.), r));
                        shape.line_to(center + point(-r, px(0.)));
                        shape.close();
                        if let Ok(path) = shape.build() {
                            window.paint_path(path, color);
                        }
                    } else {
                        let bounds =
                            gpui::Bounds::new(center - point(r, r), gpui::size(r * 2., r * 2.));
                        window.paint_quad(gpui::fill(bounds, color).corner_radii(r));
                    }
                };
                if !marker {
                    return;
                }
                let radius = spacing.min(if checkpoint { 14. } else { 10. }) / 2.;
                if current {
                    draw(radius + 3., theme.caret, window);
                    draw(radius + 2., theme.card, window);
                    draw(radius, theme.caret, window);
                } else {
                    draw(
                        radius,
                        if checkpoint { theme.caret } else { theme.muted },
                        window,
                    );
                    if radius > 1.5 {
                        draw(
                            radius - if checkpoint { 1.8 } else { 1. },
                            theme.card,
                            window,
                        );
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(width))
        .h(px(ROW_HEIGHT + top))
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
                                .text_size(px(18.))
                                .line_height(px(16.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(theme.button))
                                .focus_visible(move |s| s.bg(theme.selection))
                                .aria_label(close)
                                .child(t("history.close_icon"))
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
                        .px(px(8.))
                        .py(px(4.))
                        .child(
                            list(
                                history.list_scroll.clone(),
                                cx.processor(move |this, index, _, cx| match &mut this.history {
                                    Some(history) => {
                                        history.row(index, this.writer.as_ref(), theme, cx)
                                    }
                                    None => div().into_any_element(),
                                }),
                            )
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

#[cfg(target_os = "macos")]
pub(crate) fn date_formatter(day: bool) -> Retained<AnyObject> {
    unsafe {
        let formatter: Retained<AnyObject> = msg_send![class!(NSDateFormatter), new];
        let _: () = msg_send![&*formatter, setDateStyle: if day { 2_usize } else { 0 }]; // NSDateFormatterMediumStyle
        let _: () = msg_send![&*formatter, setTimeStyle: usize::from(!day)]; // NSDateFormatterShortStyle
        let _: () =
            msg_send![&*formatter, setDoesRelativeDateFormatting: objc2::runtime::Bool::new(day)];
        formatter
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn display_date(formatter: &AnyObject, seconds: i64) -> String {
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

/// Elsewhere dates are written in UTC, day or time of day.
#[cfg(not(target_os = "macos"))]
pub(crate) fn date_formatter(day: bool) -> bool {
    day
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn display_date(day: &bool, seconds: i64) -> String {
    if seconds == 0 {
        return String::new();
    }
    let days = seconds.div_euclid(86400);
    let rest = seconds.rem_euclid(86400);
    if !*day {
        return format!("{}:{:02}", rest / 3600, rest % 3600 / 60);
    }
    // Civil date from days since 1970-01-01.
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserted_text_is_visible_and_only_the_excerpt_is_trimmed() {
        assert_eq!(
            excerpt(Some("海🚢"), "海<Bold>  ça\n\t&amp;  波 </Bold>🚢"),
            "ça & 波"
        );
        assert_eq!(excerpt(Some("ha"), "haha"), "ha");
        assert_eq!(excerpt(Some("a b"), "a  b"), t("history.spacing"));
        assert_eq!(excerpt(Some("a b"), "a"), t("history.deleted"));
        assert_eq!(excerpt(Some("a"), "<Bold>a</Bold>"), t("history.format"));
        assert_eq!(excerpt(None, ""), t("history.empty"));
        assert_eq!(excerpt(None, "  First  draft.  "), "First draft.");
    }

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
