//! The Find in Document panel at the bottom right of the document window: a
//! find field, arrows through the matches, the match count and an "Rp" button
//! that opens a replace field. It is a translucent card like the other cards
//! of the app, and sits above the update notice and the status message.

use gpui::{
    canvas, div, fill, point, prelude::*, px, size, AnyElement, App, Bounds, DispatchPhase, Div, Focusable, Hsla,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Role, SharedString, ShapedLine,
    Stateful, TextAlign, TextRun, Window,
};
use plop_app::comment_input::Input;
use plop_app::find::{self, Step};
use plop_app::find_icon::{self, Seg};
use plop_app::strings::t;

use crate::find_field::Which;
use crate::{bubbles, platform, theme::Theme, update_popup, Root};

/// How see-through the card is. Reduce Transparency makes it opaque.
const CARD_ALPHA: f32 = 0.78;
const ROW_HEIGHT: f32 = 24.0;
const TEXT_SIZE: f32 = 13.0;
/// The room for a field's text: its width less the border and padding.
const TEXT_VIEW_WIDTH: f32 = find::FIELD_WIDTH - 2.0 * (6.0 + 1.0);

/// The text as the field draws it.
fn shape_text(window: &Window, text: &str, color: Hsla) -> ShapedLine {
    if text.is_empty() {
        return ShapedLine::default();
    }
    let run = TextRun {
        len: text.len(), font: plop_app::fonts::default_font(), color, background_color: None, underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(SharedString::from(text.to_string()), px(TEXT_SIZE), &[run], None)
}

/// The byte offset of the character boundary closest to a point `x` pixels
/// right of the start of the field's room, when the text is scrolled by `scroll`.
fn index_at(window: &Window, text: &str, x: Pixels, scroll: f32) -> usize {
    let line = shape_text(window, text, Hsla::default());
    let x = f32::from(x) + scroll;
    find::index_at_x(text, x, |i| line.x_for_index(i).into())
}

/// Draws a field: the selection behind the text, the text or the
/// placeholder, and the caret when nothing is selected.
fn paint_text(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    input: &Input,
    line: ShapedLine,
    placeholder: Option<&str>,
    scroll: Pixels,
    active: bool,
    theme: Theme,
) {
    let line_height = px(16.);
    let top = bounds.origin.y + (bounds.size.height - line_height) / 2.0;
    let left = bounds.origin.x - scroll;
    window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
        if let Some(text) = placeholder {
            let shaped = shape_text(window, text, theme.muted);
            shaped.paint(point(left, top), line_height, TextAlign::Left, None, window, cx).ok();
        } else {
            if input.has_selection() {
                let range = input.selection();
                let (a, b) = (line.x_for_index(range.start), line.x_for_index(range.end));
                let rect = Bounds::new(point(left + a, top), size(b - a, line_height));
                window.paint_quad(fill(rect, theme.selection));
            }
            line.paint(point(left, top), line_height, TextAlign::Left, None, window, cx).ok();
        }
        if active && !input.has_selection() {
            let at = if placeholder.is_some() { px(0.) } else { line.x_for_index(input.cursor()) };
            let caret = Bounds::new(point(left + at, top + px(0.5)), size(px(1.5), px(15.)));
            window.paint_quad(fill(caret, theme.caret));
        }
    });
}

/// A stroked chevron in its box.
fn chevron(segs: Vec<Seg>, size: (f32, f32), color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let at = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(find_icon::STROKE));
            for seg in &segs {
                match *seg {
                    Seg::Move(x, y) => path.move_to(at(x, y)),
                    Seg::Line(x, y) => path.line_to(at(x, y)),
                    Seg::Cubic(a, b, c) => path.cubic_bezier_to(at(c.0, c.1), at(a.0, a.1), at(b.0, b.1)),
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(size.0))
    .h(px(size.1))
}

/// The filled SVG artwork, tinted with the panel's text colour (gpui paints
/// an SVG as a mask in the element's text colour).
fn letters(svg: &'static [u8], color: Hsla) -> impl IntoElement {
    gpui::svg().data(svg).w(px(find_icon::LETTERS_WIDTH)).h(px(find_icon::LETTERS_HEIGHT)).text_color(color)
}

impl Root {
    /// Cmd+F: shows the panel and puts the caret in the find field.
    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.find_open = true;
        self.find.update(cx, |f, cx| {
            f.activate(Which::Find, window, cx);
            f.select_all_of(Which::Find, cx);
        });
        self.refresh_find(cx);
        if self.find_current.is_none() {
            self.select_from_caret(window, cx);
        }
        cx.notify();
    }

    /// Escape: hides the panel, keeps the text for next time and gives the
    /// keyboard back to the document.
    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.find_open {
            return;
        }
        self.find_open = false;
        self.find_matches.clear();
        self.find_current = None;
        self.editor.update(cx, |e, cx| e.set_find_marks(Vec::new(), cx));
        if self.find.read(cx).focus().contains_focused(window, cx) {
            window.focus(&self.editor.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// A press anywhere in the window closes the panel unless it lands on the
    /// panel. The press goes on to its target, so the click that closes the
    /// panel also places the caret.
    pub(crate) fn press_outside_find(&mut self, position: gpui::Point<Pixels>, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.find_open {
            return;
        }
        let size = window.viewport_size();
        let inside = find::click_on_panel(
            (position.x.into(), position.y.into()),
            (size.width.into(), size.height.into()),
            self.find_right,
            self.find_bottom,
            self.find_width,
        );
        if !inside {
            self.close_find(window, cx);
        }
    }

    /// Finds the matches again in the document as it is now. The current
    /// match is the one that is selected, if any.
    pub(crate) fn refresh_find(&mut self, cx: &mut gpui::Context<Self>) {
        if !self.find_open {
            return;
        }
        let doc = self.editor.read(cx).document();
        self.find_matches = find::find_in_doc(&doc, self.find.read(cx).query());
        let selected = self.editor.read(cx).selection();
        self.find_current = self.find_matches.iter().position(|m| *m == selected);
        let marks = self.find_matches.clone();
        self.editor.update(cx, |e, cx| e.set_find_marks(marks, cx));
        cx.notify();
    }

    fn go_to_match(&mut self, index: Option<usize>, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let Some(range) = index.and_then(|i| self.find_matches.get(i).cloned()) else { return };
        self.find_current = index;
        self.editor.update(cx, |e, cx| e.select_range(range, window, cx));
        cx.notify();
    }

    /// Selects the first match at or after the caret.
    fn select_from_caret(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let caret = self.editor.read(cx).selection().start;
        let first = find::first_from(&self.find_matches, caret);
        self.go_to_match(first, window, cx);
    }

    /// The search text changed.
    pub(crate) fn search_changed(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.refresh_find(cx);
        self.select_from_caret(window, cx);
    }

    /// The arrows, Return and Shift+Return.
    pub(crate) fn step_find(&mut self, way: Step, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.refresh_find(cx);
        let total = self.find_matches.len();
        let next = match self.find_current {
            Some(_) => find::step(self.find_current, total, way),
            // No match is selected: go on from the caret instead of the ends.
            None => {
                let at = self.editor.read(cx).selection();
                match way {
                    Step::Next => find::first_from(&self.find_matches, at.end),
                    Step::Previous => {
                        self.find_matches.iter().rposition(|m| m.end <= at.start).or(total.checked_sub(1))
                    }
                }
            }
        };
        self.go_to_match(next, window, cx);
    }

    /// The "Rp" button: replaces the current match and moves to the next.
    /// With no current match it selects one first.
    pub(crate) fn replace_current(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.refresh_find(cx);
        let Some(range) = self.find_current.and_then(|i| self.find_matches.get(i).cloned()) else {
            self.select_from_caret(window, cx);
            return;
        };
        let text = self.find.read(cx).replacement().to_string();
        let resume = find::resume_at(&range, text.len());
        // The normal edit path: history, comments and bubbles follow it.
        self.editor.update(cx, |e, cx| e.replace_range(range, &text, window, cx));
        self.refresh_find(cx);
        let next = find::first_from(&self.find_matches, resume);
        self.go_to_match(next, window, cx);
    }

    /// Opens or closes the replace field.
    fn toggle_replace(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        self.find_replace = !self.find_replace;
        let which = if self.find_replace { Which::Replace } else { Which::Find };
        self.find.update(cx, |f, cx| f.activate(which, window, cx));
        cx.notify();
    }

    /// Tab goes to the other field while Replace is open.
    pub(crate) fn switch_find(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if !self.find_replace {
            return;
        }
        let other = if self.find.read(cx).active() == Which::Find { Which::Replace } else { Which::Find };
        self.find.update(cx, |f, cx| {
            f.activate(other, window, cx);
            f.select_all_of(other, cx);
        });
    }

    /// A text field of the panel, drawn from the field's text, selection and
    /// caret. The text is shaped here and the same way for the mouse, so a
    /// click lands on the character that was drawn there.
    fn find_text_box(&self, which: Which, theme: Theme, window: &Window, cx: &mut gpui::Context<Self>) -> Stateful<Div> {
        let field_entity = self.find.clone();
        let field = self.find.read(cx);
        let input = field.input(which).clone();
        let active = field.active() == which && field.focus().is_focused(window);
        let area = field.areas[crate::find_field::FindField::slot(which)].clone();
        let slot = crate::find_field::FindField::slot(which);
        let (id, label, placeholder) = match which {
            Which::Find => ("find-text", "find.field_label", "find.placeholder"),
            Which::Replace => ("find-replace-text", "find.replace_field_label", "find.replace_placeholder"),
        };
        // Keep the caret in view when the text is wider than the field.
        let shaped = shape_text(window, input.text(), theme.text);
        let scroll = find::scroll_to_show(
            field.scroll[slot].get(),
            shaped.x_for_index(input.cursor()).into(),
            shaped.width().into(),
            TEXT_VIEW_WIDTH,
        );
        field.scroll[slot].set(scroll);
        let placeholder = input.text().is_empty().then(|| t(placeholder));
        let scroll_px = px(scroll);
        let move_entity = field_entity.clone();
        let up_entity = field_entity.clone();
        let paint_area = area.clone();
        let text = div()
            .w_full()
            .h_full()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        paint_area.set(bounds);
                        paint_text(window, cx, bounds, &input, shaped.clone(), placeholder.as_deref(), scroll_px, active, theme);
                        // A drag goes on outside the field until the button is released.
                        let (area, entity) = (paint_area.clone(), move_entity.clone());
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase != DispatchPhase::Capture || event.pressed_button != Some(MouseButton::Left) {
                                return;
                            }
                            // Only the field being dragged maps the pointer, with its own origin and scroll.
                            if entity.read(cx).dragging() != Some(which) {
                                return;
                            }
                            let x = event.position.x - area.get().origin.x;
                            entity.update(cx, |f, cx| {
                                let scroll = f.scroll[slot].get();
                                f.drag_to(|_, input| index_at(window, input.text(), x, scroll), cx);
                            });
                        });
                        let entity = up_entity.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, cx| {
                            if entity.read(cx).dragging().is_some() {
                                entity.update(cx, |f, _| f.end_drag());
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            );
        div()
            .id(id)
            .role(Role::TextInput)
            .aria_label(t(label))
            .w(px(find::FIELD_WIDTH))
            .h(px(ROW_HEIGHT))
            .flex_none()
            .px(px(6.))
            .relative()
            .rounded(px(6.))
            .text_size(px(13.))
            .bg(theme.button.opacity(0.45))
            .border_1()
            .border_color(if active { theme.bar.opacity(0.7) } else { theme.muted.opacity(0.18) })
            .cursor_text()
            .child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let field = this.find.read(cx);
                    let x = event.position.x - field.areas[slot].get().origin.x;
                    let scroll = field.scroll[slot].get();
                    let at = index_at(window, field.input(which).text(), x, scroll);
                    let extend = event.modifiers.shift && field.active() == which;
                    this.find.update(cx, |f, cx| f.press(which, at, event.click_count, extend, window, cx));
                }),
            )
    }

    pub(crate) fn find_panel(&mut self, theme: Theme, window: &mut Window, cx: &mut gpui::Context<Self>) -> Option<Stateful<Div>> {
        // The card fades in, or just appears when Reduce Motion is on.
        let now = bubbles::epoch_ms();
        self.find_fade.retarget(now, self.find_open, platform::reduce_motion());
        let progress = self.find_fade.progress(now);
        if self.find_fade.active(now) {
            window.request_animation_frame();
        }
        if !self.find_open && progress <= 0.0 {
            return None;
        }
        let window_width: f32 = window.viewport_size().width.into();
        let panel_open = self.history.is_some() || self.resolved.is_some() || self.bubbled_popup.is_some();
        let bottom = find::bottom_offset(self.update_notice.is_some(), self.status_line().is_some());
        let alpha = if platform::reduce_transparency() { 1.0 } else { CARD_ALPHA };
        let label = find::count_label(self.find_current, self.find_matches.len(), self.find.read(cx).query().is_empty());
        let button = |id: &'static str, aria: String, icon: AnyElement| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(aria)
                .w(px(find::BUTTON_WIDTH))
                .h(px(ROW_HEIGHT))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |s| s.bg(theme.button))
                .child(icon)
        };
        let chevron_size = (4.5, 9.0);
        let replace_open = self.find_replace;
        let right = update_popup::right_offset(panel_open);
        let width = find::panel_width(replace_open, !label.is_empty(), window_width);
        (self.find_right, self.find_bottom, self.find_width) = (right, bottom, width);
        Some(
            div()
                .id("find-panel")
                .role(Role::Group)
                .aria_label(t("find.panel_label"))
                .absolute()
                .right(px(right))
                .bottom(px(bottom))
                .w(px(width))
                .h(px(find::PANEL_HEIGHT))
                .occlude()
                .opacity(progress)
                .flex()
                .items_center()
                .gap(px(find::PANEL_GAP))
                .px(px(find::PANEL_PAD))
                .bg(theme.card.opacity(alpha))
                .border_1()
                .border_color(theme.muted.opacity(0.24))
                .rounded(px(10.))
                .shadow_md()
                .text_color(theme.text)
                .child(self.find_text_box(Which::Find, theme, window, cx))
                .when(replace_open, |p| p.child(self.find_text_box(Which::Replace, theme, window, cx)))
                .child(
                    button("find-previous", t("find.previous_label"), chevron(find_icon::chevron(false), chevron_size, theme.text).into_any_element())
                        .on_click(cx.listener(|this, _, window, cx| this.step_find(Step::Previous, window, cx))),
                )
                .child(
                    button("find-next", t("find.next_label"), chevron(find_icon::chevron(true), chevron_size, theme.text).into_any_element())
                        .on_click(cx.listener(|this, _, window, cx| this.step_find(Step::Next, window, cx))),
                )
                .when(!label.is_empty(), |p| {
                    p.child(
                        div()
                            .w(px(find::COUNT_WIDTH))
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme.muted)
                            .text_center()
                            .whitespace_nowrap()
                            .child(label),
                    )
                })
                .when(replace_open, |p| {
                    p.child(
                        button("find-replace", t("find.replace_label"), letters(find_icon::REPLACE_SVG, theme.text).into_any_element())
                            .on_click(cx.listener(|this, _, window, cx| this.replace_current(window, cx))),
                    )
                })
                .child(if replace_open {
                    button("find-close-replace", t("find.close_replace_label"), letters(find_icon::RETURN_SVG, theme.text).into_any_element())
                } else {
                    button("find-show-replace", t("find.show_replace_label"), letters(find_icon::REPLACE_SVG, theme.text).into_any_element())
                }
                .on_click(cx.listener(|this, _, window, cx| this.toggle_replace(window, cx)))),
        )
    }
}
