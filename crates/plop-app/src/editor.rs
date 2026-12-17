//! The document view: wrapped paragraphs, hidden tags, selection, scrolling and
//! input method support. It edits the raw text and shows the visible text.

use std::ops::Range;
use std::sync::Arc;

use gpui::{
    actions, div, fill, point, prelude::*, px, rgb, size, App, Bounds, ClipboardItem, Context,
    DispatchPhase, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, FontFeatures, PathBuilder, FontStyle, FontWeight, GlobalElementId, Hsla, KeyBinding, LayoutId,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point,
    ScrollEvent, SharedString, Style, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine,
};
use unicode_segmentation::UnicodeSegmentation;

use plop_app::comments;
use plop_app::edges;
use plop_app::highlight;
use plop_app::hit::{self, Row};
use plop_app::lists::{self, Backspace as BackspaceRule, Enter as EnterRule, ListKind};
use plop_app::menu::{ContextState, Format, State};
use plop_app::pending::{self, Event as PendingEvent};
use plop_app::dictionary::Dictionary;
use plop_app::proofing::{self, Mark};
use plop_app::squiggle;
use plop_app::styling::{self, Inline, Pending};
use plop_app::tags::{self, Doc};

use crate::theme::Theme;

actions!(
    editor,
    [
        Backspace, Delete, Left, Right, Up, Down, SelectLeft, SelectRight, SelectUp, SelectDown, SelectAll,
        Home, End, Enter, Paste, Cut, Copy, RevealCodes, Bold, Italic, Heading1, Heading2, Heading3, BodyText,
        BulletedList, NumberedList,
    ]
);

/// Keys for moving and editing. Shortcuts that also appear in the menu bar
/// are bound from the menu data instead.
pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some("Editor");
    vec![
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("cmd-left", Home, ctx),
        KeyBinding::new("cmd-right", End, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("enter", Enter, ctx),
    ]
}

/// What the rest of the app needs to know about the document.
#[derive(Clone, Debug, PartialEq)]
pub enum EditorEvent {
    /// The text was edited: typing, composing, Backspace, Delete, Enter, Cut or
    /// Paste. Moving the caret does not count, because the bubbles are hidden
    /// only while the writer is actively editing. Undo and redo will count too.
    Key,
    /// Extract to Bubble took the selected text out. An edit like `Key`, but
    /// the bubbles stay: nothing was typed, so they have no reason to hide.
    Extracted,
    /// The paragraph positions changed.
    Anchors(Anchors),
    /// What the menu should show for the caret or selection changed.
    Format(Format),
    /// Reveal Codes was toggled, so the visible text changed under Find.
    Revealed,
}

/// Paragraph positions are relative to the unscrolled document. A scroll
/// only changes the visible range and origin shared by all the paragraphs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchors {
    pub visible: Range<usize>,
    pub origin: f32,
    pub rows: Arc<[Anchor]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Anchor {
    pub top: f32,
    pub bottom: f32,
    pub heading: bool,
    pub empty: bool,
}

impl Anchors {
    fn viewport(rows: &Arc<[Anchor]>, scroll: f32, height: f32, top: f32) -> Self {
        Self { visible: rows_between(rows, scroll, scroll + height), origin: top - scroll, rows: rows.clone() }
    }

    pub fn body_rows(&self, range: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        range.filter(|&i| !self.rows[i].heading && !self.rows[i].empty)
    }
}

/// The rows with any part between `top` and `bottom`, measured from the top of
/// the unscrolled document.
fn rows_between(rows: &[Anchor], top: f32, bottom: f32) -> Range<usize> {
    let first = rows.partition_point(|p| p.bottom <= top);
    let end = rows.partition_point(|p| p.top < bottom);
    first..end.max(first)
}

/// The rows to draw. The document view starts `above` pixels below the top of
/// the window and nothing clips it there, so text stays on screen under the
/// title bar until it has left the window.
fn drawn_rows(rows: &[Anchor], scroll: f32, height: f32, above: f32) -> Range<usize> {
    rows_between(rows, scroll - above, scroll + height)
}

/// A press inside the selection. The caret is placed on release, or the
/// text is moved when the pointer went far enough.
struct Press {
    origin: Point<Pixels>,
    at: usize,
    drop: Option<usize>,
}

/// Whether a pointer move is part of a selection drag.
fn still_dragging(pressed: Option<MouseButton>) -> bool {
    pressed == Some(MouseButton::Left)
}

/// What a right-click at `at` should select: the current selection when the
/// click is inside it, otherwise the word there, otherwise just a caret.
fn click_target(text: &str, sel: &Range<usize>, at: usize) -> Range<usize> {
    if !sel.is_empty() && sel.start <= at && at <= sel.end {
        return sel.clone();
    }
    word_at(text, at)
}

/// The word containing byte offset `at`, otherwise a caret there.
fn word_at(text: &str, at: usize) -> Range<usize> {
    text.split_word_bound_indices()
        .find(|(i, seg)| *i <= at && at < i + seg.len() && seg.chars().any(char::is_alphanumeric))
        .map_or(at..at, |(i, seg)| i..i + seg.len())
}

/// What a left press at `at` selects when it is click number `clicks`: the word
/// there for a double click, otherwise nothing special (None).
fn click_selection(text: &str, at: usize, clicks: usize) -> Option<Range<usize>> {
    (clicks == 2).then(|| word_at(text, at))
}

const PARAGRAPH_GAP: f32 = 12.0;

struct ParaLayout {
    vis: Range<usize>,
    /// How far the text is pushed in for a list item, and the marker hanging in that space.
    indent: Pixels,
    marker: Option<(gpui::ShapedLine, Pixels)>,
    top: Pixels,
    height: Pixels,
    line_height: Pixels,
    line: Option<WrappedLine>,
}

/// Scrolling and moving the caret do not change how paragraphs wrap.
#[derive(PartialEq)]
struct LayoutKey {
    width: Pixels,
    font: gpui::Font,
    size: Pixels,
    scale: f32,
    color: Hsla,
    marked: Option<Range<usize>>,
    waiting: Option<(usize, u8)>,
    /// The text starts lower or higher with the editor's top inset.
    top_inset: f32,
}

struct Layout {
    doc: Arc<Doc>,
    key: LayoutKey,
    content_height: Pixels,
    paras: Vec<ParaLayout>,
    rows: Arc<[Anchor]>,
    drawn: Range<usize>,
    bounds: Bounds<Pixels>,
}

pub struct Editor {
    focus: FocusHandle,
    doc: Arc<Doc>,
    sel: Range<usize>,
    reversed: bool,
    /// Where a paragraph wraps, one offset is the end of a line and the start
    /// of the next. This puts the caret at the start of the next.
    caret_below: bool,
    marked: Option<Range<usize>>,
    goal_x: Option<Pixels>,
    layout: Option<Layout>,
    scroll_y: Pixels,
    selecting: bool,
    /// A press inside the selection, waiting to become a click or a drag of the text.
    press: Option<Press>,
    keep_cursor_visible: bool,
    last_anchors: Anchors,
    /// Bold, italic and heading choices made with only a caret, used by the next typed text.
    pending: Pending,
    last_format: Option<Format>,
    /// The text the open comments are about, as visible offsets, painted
    /// behind the text. The document window keeps them current.
    comment_marks: Vec<Range<usize>>,
    /// The matches of Find in Document, as visible offsets, lightly marked.
    find_marks: Vec<Range<usize>>,
    /// Spelling and grammar checking is on for this document.
    proofing: bool,
    /// The problems found, as visible offsets, drawn as squiggles under the text.
    proof_marks: Vec<Mark>,
    /// Words the spell checker leaves alone in this document.
    dictionary: Dictionary,
    /// The visible text the marks belong to, to move them along with an edit.
    proof_vis: String,
    /// When the text last changed, while checking is on.
    proof_edit: Option<std::time::Instant>,
    // Adjacent insertions may share an undo step. Other edits are independent.
    pub typing_span: Option<TypingSpan>,
    /// The last drag-move of text not yet reported: the cut range and where
    /// the text went in the text with it cut out. Taken by `take_move`.
    pending_move: Option<(Range<usize>, usize)>,
    /// Set while Extract to Bubble edits, so the edit is told apart from typing.
    extracting: bool,
    pub theme: Theme,
}

#[derive(Clone, Copy)]
pub struct TypingSpan {
    pub start: usize,
    pub end: usize,
    pub period: bool,
}

impl EventEmitter<EditorEvent> for Editor {}

impl Editor {
    pub fn new(raw: &str, theme: Theme, cx: &mut Context<Self>) -> Self {
        Editor {
            focus: cx.focus_handle(),
            doc: Arc::new(tags::parse(&tags::normalize(raw))),
            sel: 0..0,
            reversed: false,
            caret_below: false,
            marked: None,
            goal_x: None,
            layout: None,
            scroll_y: px(0.),
            selecting: false,
            press: None,
            keep_cursor_visible: false,
            last_anchors: Anchors::default(),
            pending: Pending::default(),
            last_format: None,
            comment_marks: Vec::new(),
            find_marks: Vec::new(),
            proofing: false,
            proof_marks: Vec::new(),
            dictionary: Dictionary::default(),
            proof_vis: String::new(),
            proof_edit: None,
            typing_span: None,
            pending_move: None,
            extracting: false,
            theme,
        }
    }

    /// Sends the paragraph positions again, for a listener that joined late.
    pub fn resend_anchors(&mut self, cx: &mut Context<Self>) {
        self.last_anchors = Anchors::default();
        cx.notify();
    }

    pub fn raw(&self) -> &str {
        &self.doc.raw
    }

    /// Puts a whole new text in the editor, as when another document opens.
    /// It does not count as an edit.
    pub fn set_raw(&mut self, raw: &str, cx: &mut Context<Self>) {
        // Checking is off again for every document that opens.
        self.proofing = false;
        self.proof_marks.clear();
        self.proof_edit = None;
        self.load_doc(tags::parse(&tags::normalize(raw)), 0..0, cx);
    }

    fn load_doc(&mut self, doc: Doc, selection: Range<usize>, cx: &mut Context<Self>) {
        self.doc = Arc::new(doc);
        self.follow_proof_edit();
        self.sel = selection;
        self.typing_span = None;
        self.reversed = false;
        self.caret_below = false;
        self.marked = None;
        self.goal_x = None;
        self.scroll_y = px(0.);
        self.keep_cursor_visible = true;
        self.last_anchors = Anchors::default();
        self.pending = pending::after(self.pending, PendingEvent::Reset);
        self.announce_format(cx);
        cx.notify();
    }

    /// Place the caret at the end of the changed range, even for edits in the middle.
    pub fn restore(&mut self, raw: &str, window: &Window, cx: &mut Context<Self>) {
        let doc = Doc::new(raw, self.doc.reveal);
        let selection = if self.doc.vis == doc.vis {
            // A formatting-only undo should leave the styled text selected.
            self.sel.clone()
        } else {
            let suffix: usize = self.doc.vis.chars().rev().zip(doc.vis.chars().rev())
                .take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
            let at = doc.vis.len() - suffix;
            at..at
        };
        self.load_doc(doc, selection, cx);
        window.notify_text_input_changed(&self.focus);
    }

    /// What the Format menu shows for the caret or selection.
    pub fn format(&self) -> Format {
        if self.doc.reveal {
            return Format {
                proofing: self.proofing,
                ..pending::format_for(
                    styling::StyleState { bold: false, italic: false, heading: None, list: None },
                    Pending::default(),
                    true,
                    true,
                )
            };
        }
        let shown = pending::format_for(styling::style_state(&self.doc, &self.sel), self.pending, self.sel.is_empty(), false);
        let in_comment = self.comment_marks.iter().any(|m| comments::covers(m, &self.sel));
        Format { selection: !self.sel.is_empty(), in_comment, proofing: self.proofing, ..shown }
    }

    /// Sets the text ranges to mark as commented on.
    pub fn set_comment_marks(&mut self, marks: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.comment_marks != marks {
            self.comment_marks = marks;
            self.announce_format(cx);
            cx.notify();
        }
    }

    /// Sets the matches of Find in Document to mark lightly.
    pub fn set_find_marks(&mut self, marks: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.find_marks != marks {
            self.find_marks = marks;
            cx.notify();
        }
    }

    pub fn proofing(&self) -> bool {
        self.proofing
    }

    /// Turns the underlining of spelling and grammar problems on or off.
    /// Off drops every mark.
    pub fn set_proofing(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.proofing == on {
            return;
        }
        self.proofing = on;
        self.proof_marks.clear();
        self.proof_edit = None;
        self.proof_vis = if on { self.doc.vis.clone() } else { String::new() };
        self.announce_format(cx);
        cx.notify();
    }

    /// Replaces the problems to underline, with the ones found in the text as it is now.
    pub fn set_proof_marks(&mut self, marks: Vec<Mark>, cx: &mut Context<Self>) {
        let marks = self.dictionary.filter(marks, &self.doc.vis);
        if self.proofing && self.proof_marks != marks {
            self.proof_marks = marks;
            cx.notify();
        }
    }

    /// Sets the document's dictionary and drops the marks it silences.
    pub fn set_dictionary(&mut self, dictionary: Dictionary, cx: &mut Context<Self>) {
        self.dictionary = dictionary;
        let marks = std::mem::take(&mut self.proof_marks);
        self.proof_marks = self.dictionary.filter(marks, &self.proof_vis);
        cx.notify();
    }

    /// The problems drawn now are the ones found for an older text. Moves
    /// them along with an edit and drops the ones the edit touched.
    fn follow_proof_edit(&mut self) {
        if !self.proofing || self.proof_vis == self.doc.vis {
            return;
        }
        let (start, removed, inserted) = comments::edit_between(&self.proof_vis, &self.doc.vis);
        self.proof_marks = proofing::shift_marks(&self.proof_marks, start, removed, inserted);
        self.proof_vis = self.doc.vis.clone();
        self.proof_edit = Some(std::time::Instant::now());
    }

    /// Selects a visible range, as a match of Find in Document, and scrolls
    /// it into view. Ranges that are not on character boundaries are ignored.
    pub fn select_range(&mut self, range: Range<usize>, window: &Window, cx: &mut Context<Self>) {
        if !plop_app::find::range_on_boundaries(&self.doc.vis, &range) {
            return;
        }
        self.sel = range;
        self.reversed = false;
        self.caret_below = false;
        self.goal_x = None;
        self.keep_cursor_visible = true;
        self.pending = pending::after(self.pending, PendingEvent::Moved);
        self.announce_format(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    /// Replaces a visible range through the normal edit path, so the edit is
    /// saved as its own history step and the comments and bubbles follow it
    /// like they follow typing. The caret ends after the new text.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, window: &Window, cx: &mut Context<Self>) {
        if !plop_app::find::range_on_boundaries(&self.doc.vis, &range) {
            return;
        }
        self.replace(range, text, false, PendingEvent::Pasted, window, cx);
    }

    /// Tells the app when the menu checkmarks would change.
    fn announce_format(&mut self, cx: &mut Context<Self>) {
        let format = self.format();
        if self.last_format != Some(format) {
            self.last_format = Some(format);
            cx.emit(EditorEvent::Format(format));
        }
    }

    /// Focus went to something else, so choices made here are dropped.
    pub fn lost_focus(&mut self, cx: &mut Context<Self>) {
        self.pending = pending::after(self.pending, PendingEvent::Reset);
        self.announce_format(cx);
    }

    /// An immutable snapshot for background passage searches.
    pub fn document(&self) -> Arc<Doc> {
        self.doc.clone()
    }

    /// The drag-move done since the last call, if any, as (cut range, offset
    /// the text went to once cut out), so comments can follow the text.
    pub fn take_move(&mut self) -> Option<(Range<usize>, usize)> {
        self.pending_move.take()
    }

    pub fn visible_text(&self) -> &str {
        &self.doc.vis
    }

    pub fn set_scroll_y(&mut self, y: f32, cx: &mut Context<Self>) {
        self.scroll_y = px(y.max(0.));
        cx.notify();
    }

    pub fn is_revealed(&self) -> bool {
        self.doc.reveal
    }

    #[cfg(all(test, feature = "snapshot"))]
    pub fn select_for_test(&mut self, range: Range<usize>) {
        self.sel = range;
    }

    pub fn selection(&self) -> Range<usize> {
        self.sel.clone()
    }

    /// The wrap width the last layout used and the number of wrapped lines, for the self check.
    pub fn wrap_report(&self) -> Option<(f32, usize)> {
        let layout = self.layout.as_ref()?;
        let lines = layout.paras.iter().map(|p| p.line.as_ref().map_or(1, |l| l.wrap_boundaries().len() + 1)).sum();
        Some((layout.bounds.size.width.into(), lines))
    }

    pub fn paragraph_count(&self) -> usize {
        self.doc.paragraphs().len()
    }

    // Selection helpers. Offsets are visible offsets.

    fn cursor(&self) -> usize {
        if self.reversed { self.sel.start } else { self.sel.end }
    }

    fn move_to(&mut self, at: usize, keep_goal: bool, window: &Window, cx: &mut Context<Self>) {
        self.sel = at..at;
        self.reversed = false;
        self.caret_below = false;
        if !keep_goal {
            self.goal_x = None;
        }
        self.keep_cursor_visible = true;
        self.pending = pending::after(self.pending, PendingEvent::Moved);
        self.announce_format(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn select_to(&mut self, at: usize, keep_goal: bool, window: &Window, cx: &mut Context<Self>) {
        self.caret_below = false;
        if self.reversed {
            self.sel.start = at;
        } else {
            self.sel.end = at;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        if !keep_goal {
            self.goal_x = None;
        }
        self.keep_cursor_visible = true;
        self.pending = pending::after(self.pending, PendingEvent::Moved);
        self.announce_format(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn previous_boundary(&self, at: usize) -> usize {
        self.doc.vis.grapheme_indices(true).rev().find_map(|(i, _)| (i < at).then_some(i)).unwrap_or(0)
    }

    fn next_boundary(&self, at: usize) -> usize {
        self.doc.vis.grapheme_indices(true).find_map(|(i, _)| (i > at).then_some(i)).unwrap_or(self.doc.vis.len())
    }

    fn paragraph_of(&self, at: usize) -> Range<usize> {
        let start = self.doc.vis[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.doc.vis[at..].find('\n').map_or(self.doc.vis.len(), |i| at + i);
        start..end
    }

    // Editing.

    /// Replaces a visible range and puts the caret after the new text. Typed
    /// text gets the pending bold, italic and heading choices. Everything else
    /// is plain replacing, and `event` says how it changes the pending choices.
    fn replace(
        &mut self,
        range: Range<usize>,
        text: &str,
        mark: bool,
        event: PendingEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let raw = match event {
            PendingEvent::Typed { .. } => styling::insert_styled(&self.doc, &range, text, self.pending),
            _ => self.doc.replace(range.clone(), text),
        };
        let caret = range.start + text.len();
        self.typing_span = (matches!(event, PendingEvent::Typed { .. }) && range.is_empty() && self.sel.is_empty())
            .then_some(TypingSpan { start: range.start, end: caret, period: text == "." });
        self.finish_edit(raw, caret, (mark && !text.is_empty()).then_some(range.start), event, window, cx);
    }

    /// Takes a new raw text after an edit, puts the caret at `caret` and
    /// sends the edit event. `mark_from` starts the composing mark.
    fn finish_edit(
        &mut self,
        raw: String,
        caret: usize,
        mark_from: Option<usize>,
        event: PendingEvent,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.doc = Arc::new(Doc::new(&raw, self.doc.reveal));
        self.follow_proof_edit();
        let caret = caret.min(self.doc.vis.len());
        self.sel = caret..caret;
        self.reversed = false;
        self.caret_below = false;
        self.marked = mark_from.map(|from| from..caret);
        self.goal_x = None;
        self.keep_cursor_visible = true;
        self.pending = pending::after(self.pending, event);
        self.announce_format(cx);
        window.notify_text_input_changed(&self.focus);
        cx.emit(if self.extracting { EditorEvent::Extracted } else { EditorEvent::Key });
        cx.notify();
    }

    /// Puts a new raw text in place of the current one when the visible text
    /// is the same, as styling does. The selection, its direction and the
    /// scroll position stay as they are. Nothing happens when the text is the same.
    fn apply_style(&mut self, raw: String, cx: &mut Context<Self>) {
        if raw != self.doc.raw {
            self.doc = Arc::new(Doc::new(&raw, self.doc.reveal));
            self.typing_span = None;
            cx.emit(EditorEvent::Key);
        }
        self.announce_format(cx);
        cx.notify();
    }

    /// Styling is off while codes are shown, and while an input method is
    /// composing, because a change then would corrupt the composition.
    fn can_style(&self) -> bool {
        !self.doc.reveal && self.marked.is_none()
    }

    fn style_inline(&mut self, style: Inline, cx: &mut Context<Self>) {
        if !self.can_style() {
            return;
        }
        if self.sel.is_empty() {
            let around = styling::style_state(&self.doc, &self.sel);
            self.pending = pending::choose_inline(self.pending, style, around);
            self.announce_format(cx);
            cx.notify();
        } else {
            let raw = styling::toggle_inline(&self.doc, &self.sel, style);
            self.apply_style(raw, cx);
        }
    }

    fn style_heading(&mut self, level: u8, cx: &mut Context<Self>) {
        if !self.can_style() {
            return;
        }
        if self.sel.is_empty() {
            if self.paragraph_of(self.sel.start).is_empty() {
                // The raw format cannot hold an empty heading, so it waits for the first text.
                self.pending = pending::choose_heading_on_empty_line(self.pending, level);
                self.announce_format(cx);
                cx.notify();
                return;
            }
            self.pending.heading = None;
        }
        let raw = styling::set_heading(&self.doc, &self.sel, level);
        self.apply_style(raw, cx);
    }

    fn bold(&mut self, _: &Bold, _: &mut Window, cx: &mut Context<Self>) {
        self.style_inline(Inline::Bold, cx);
    }

    fn italic(&mut self, _: &Italic, _: &mut Window, cx: &mut Context<Self>) {
        self.style_inline(Inline::Italic, cx);
    }

    fn heading_1(&mut self, _: &Heading1, _: &mut Window, cx: &mut Context<Self>) {
        self.style_heading(1, cx);
    }

    fn heading_2(&mut self, _: &Heading2, _: &mut Window, cx: &mut Context<Self>) {
        self.style_heading(2, cx);
    }

    fn heading_3(&mut self, _: &Heading3, _: &mut Window, cx: &mut Context<Self>) {
        self.style_heading(3, cx);
    }

    fn body_text(&mut self, _: &BodyText, _: &mut Window, cx: &mut Context<Self>) {
        self.style_heading(0, cx);
    }

    /// The list kind of the paragraph holding a visible offset.
    fn list_kind_at(&self, at: usize) -> ListKind {
        if self.doc.reveal {
            return ListKind::None;
        }
        let line = self.doc.vis[..at.min(self.doc.vis.len())].matches('\n').count();
        self.doc.raw.split('\n').nth(line).map_or(ListKind::None, tags::line_list)
    }

    /// Bulleted and numbered lists apply to every paragraph touched, an empty
    /// one included. Choosing the kind they are in takes them out of the list.
    fn style_list(&mut self, chosen: ListKind, cx: &mut Context<Self>) {
        if !self.can_style() {
            return;
        }
        let current = styling::style_state(&self.doc, &self.sel).list;
        let raw = styling::set_list(&self.doc, &self.sel, lists::after_choice(current, chosen));
        self.apply_style(raw, cx);
    }

    fn bulleted_list(&mut self, _: &BulletedList, _: &mut Window, cx: &mut Context<Self>) {
        self.style_list(ListKind::Bullet, cx);
    }

    fn numbered_list(&mut self, _: &NumberedList, _: &mut Window, cx: &mut Context<Self>) {
        self.style_list(ListKind::Number, cx);
    }

    fn delete_selection_or(&mut self, other: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let range = if self.sel.is_empty() { other } else { self.sel.clone() };
        if range.is_empty() {
            window.play_system_bell();
            return;
        }
        self.replace(range, "", false, PendingEvent::Deleted, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor();
        if self.can_style() {
            let at_start = at == self.paragraph_of(at).start;
            if lists::on_backspace(self.list_kind_at(at), at_start, self.sel.is_empty()) == BackspaceRule::RemoveList {
                let raw = styling::set_list(&self.doc, &(at..at), ListKind::None);
                self.apply_style(raw, cx);
                return;
            }
        }
        self.delete_selection_or(self.previous_boundary(at)..at, window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        let at = self.cursor();
        self.delete_selection_or(at..self.next_boundary(at), window, cx);
    }

    fn enter(&mut self, _: &Enter, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_style() {
            let start = self.sel.start;
            let empty = self.paragraph_of(start).is_empty();
            if lists::on_enter(self.list_kind_at(start), empty, self.sel.is_empty()) == EnterRule::EndList {
                let raw = styling::set_list(&self.doc, &(start..start), ListKind::None);
                self.apply_style(raw, cx);
                return;
            }
        }
        self.replace(self.sel.clone(), "\n", false, PendingEvent::Enter, window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else { return };
        let Some(text) = item.text() else { return };
        // Styled text copied in Plop keeps its styles. Anything else is plain.
        let fragment = if self.doc.reveal { None } else { styling::fragment_from_clip(item.metadata().map(|m| m.as_str()), &text) };
        match fragment {
            Some(fragment) => {
                let pasted = styling::insert_fragment(&self.doc, &self.sel, &fragment);
                self.typing_span = None;
                self.finish_edit(pasted.raw, pasted.caret, None, PendingEvent::Pasted, window, cx);
            }
            // Several lines of plain text inside a list item do not all become items.
            None if !self.doc.reveal && text.contains('\n') && self.list_kind_at(self.sel.start) != ListKind::None => {
                let pasted = styling::insert_plain(&self.doc, &self.sel, &text);
                self.typing_span = None;
                self.finish_edit(pasted.raw, pasted.caret, None, PendingEvent::Pasted, window, cx);
            }
            None => self.replace(self.sel.clone(), &text, false, PendingEvent::Pasted, window, cx),
        }
    }

    /// The plain visible text goes on the clipboard so other apps get clean
    /// text. With it goes the styled fragment, for pasting back into Plop.
    fn clipboard_item(&self) -> ClipboardItem {
        let text = self.doc.vis[self.sel.clone()].to_string();
        if self.doc.reveal {
            return ClipboardItem::new_string(text);
        }
        let fragment = styling::copy_fragment(&self.doc, &self.sel);
        ClipboardItem::new_string_with_metadata(text, styling::clip_metadata(&fragment))
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(self.clipboard_item());
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            cx.write_to_clipboard(self.clipboard_item());
            self.replace(self.sel.clone(), "", false, PendingEvent::Deleted, window, cx);
        }
    }

    /// Takes the selected text out of the document as one edit, leaving the
    /// clipboard alone, for Extract to Bubble. Gives back the visible offset
    /// the text was taken from and the text, without the space around it.
    /// None, with nothing changed, while codes are revealed or when nothing but
    /// space is selected.
    pub fn take_selection(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<(usize, String)> {
        if self.doc.reveal || self.sel.is_empty() {
            return None;
        }
        let range = self.sel.clone();
        let text = self.doc.vis[range.clone()].trim().to_string();
        if text.is_empty() {
            return None;
        }
        self.extracting = true;
        self.replace(range.clone(), "", false, PendingEvent::Deleted, window, cx);
        self.extracting = false;
        Some((range.start.min(self.doc.vis.len()), text))
    }

    /// The first line of the selection in window points: where its text is on
    /// screen right now, for the bubble that is about to leave it. None when
    /// nothing is selected or that line is not in view.
    pub fn selection_rect(&self) -> Option<(f32, f32, f32, f32)> {
        if self.sel.is_empty() {
            return None;
        }
        let layout = self.layout.as_ref()?;
        let (start, line_height) = self.point_of(self.sel.start, true)?;
        let (end, _) = self.point_of(self.sel.end, false)?;
        let x = f32::from(layout.bounds.left() + start.x);
        let y = f32::from(layout.bounds.top() + start.y - self.scroll_y);
        let width = if end.y == start.y { f32::from((end.x - start.x).max(px(2.))) } else { f32::from(layout.bounds.size.width) - x };
        let (top, bottom) = (f32::from(layout.bounds.top()), f32::from(layout.bounds.bottom()));
        let height = f32::from(line_height);
        (y + height > top && y < bottom).then_some((x, y, width.max(2.0), height))
    }

    /// Shows or hides the tags, keeping the caret on the same character.
    pub fn toggle_reveal(&mut self, window: &Window, cx: &mut Context<Self>) {
        let raw_start = self.doc.vis_to_raw_insert(self.sel.start);
        let raw_end = self.doc.vis_to_raw_insert(self.sel.end);
        let doc = Doc::new(&self.doc.raw, !self.doc.reveal);
        self.sel = doc.raw_to_vis(raw_start)..doc.raw_to_vis(raw_end);
        self.doc = Arc::new(doc);
        // The checked text is the one without the tags. Its marks come back with a new check.
        self.proof_marks.clear();
        self.proof_vis = self.doc.vis.clone();
        self.reversed = false;
        self.caret_below = false;
        self.marked = None;
        self.goal_x = None;
        self.keep_cursor_visible = true;
        self.pending = pending::after(self.pending, PendingEvent::Reset);
        self.announce_format(cx);
        cx.emit(EditorEvent::Revealed);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn reveal_codes(&mut self, _: &RevealCodes, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_reveal(window, cx);
    }

    // Movement.

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.sel.is_empty() { self.previous_boundary(self.cursor()) } else { self.sel.start };
        self.move_to(to, false, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let to = if self.sel.is_empty() { self.next_boundary(self.sel.end) } else { self.sel.end };
        self.move_to(to, false, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor()), false, window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor()), false, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.doc.vis.len();
        self.reversed = false;
        self.caret_below = false;
        self.pending = pending::after(self.pending, PendingEvent::Moved);
        self.announce_format(cx);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.paragraph_of(self.cursor()).start, false, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.paragraph_of(self.cursor()).end, false, window, cx);
    }

    /// The offset one line up or down, and whether it starts a wrapped line.
    fn vertical_target(&mut self, direction: f32) -> (usize, bool) {
        let at = self.cursor();
        let stay = (at, self.caret_below);
        let Some((p, line_height)) = self.point_of(at, self.caret_below) else { return stay };
        let goal = *self.goal_x.get_or_insert(p.x);
        let Some(layout) = &self.layout else { return stay };
        let Some(i) = layout.paras.iter().position(|p| at >= p.vis.start && at <= p.vis.end) else { return stay };
        let para = &layout.paras[i];
        // A height inside the line above or below, which may be in the next paragraph.
        let y = if direction < 0.0 {
            if p.y - px(1.) >= para.top {
                p.y - px(1.)
            } else if i > 0 {
                layout.paras[i - 1].top + layout.paras[i - 1].height - px(1.)
            } else {
                return (0, false);
            }
        } else if p.y + line_height + px(1.) < para.top + para.height {
            p.y + line_height + px(1.)
        } else if let Some(next) = layout.paras.get(i + 1) {
            next.top + px(1.)
        } else {
            return (self.doc.vis.len(), false);
        };
        self.index_at_content(point(goal, y))
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        let (to, below) = self.vertical_target(-1.0);
        self.move_to(to, true, window, cx);
        self.caret_below = below;
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        let (to, below) = self.vertical_target(1.0);
        self.move_to(to, true, window, cx);
        self.caret_below = below;
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let (to, below) = self.vertical_target(-1.0);
        self.select_to(to, true, window, cx);
        self.caret_below = below;
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let (to, below) = self.vertical_target(1.0);
        self.select_to(to, true, window, cx);
        self.caret_below = below;
    }

    // Mouse. The window sends presses from anywhere in the document area, its
    // side margins included.

    pub fn on_mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.modifiers.control {
            return self.on_context_click(event, window, cx);
        }
        window.focus(&self.focus, cx);
        let (at, below) = self.index_at_window(event.position);
        let inside = at > self.sel.start && at < self.sel.end;
        if inside && event.click_count == 1 && !event.modifiers.shift && self.can_style() {
            self.selecting = false;
            self.press = Some(Press { origin: event.position, at, drop: None });
            return;
        }
        self.selecting = true;
        if let Some(word) = click_selection(&self.doc.vis, at, event.click_count).filter(|w| !w.is_empty()) {
            self.move_to(word.start, false, window, cx);
            self.select_to(word.end, false, window, cx);
        } else if event.modifiers.shift {
            self.select_to(at, false, window, cx);
        } else {
            self.move_to(at, false, window, cx);
        }
        self.caret_below = below;
    }

    /// Right-click or control-click. The selection stays when the click is inside it,
    /// otherwise the word under the pointer or a caret is chosen. No drag starts.
    pub fn on_context_click(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.selecting = false;
        let (at, below) = self.index_at_window(event.position);
        let target = click_target(&self.doc.vis, &self.sel, at);
        if target != self.sel {
            self.move_to(target.start, false, window, cx);
            if !target.is_empty() {
                self.select_to(target.end, false, window, cx);
            } else {
                self.caret_below = below;
            }
        }
        let context = self.context_state(cx);
        let proof = if self.proofing { proofing::menu_for(&self.proof_marks, &self.doc.vis, self.sel.clone(), &self.dictionary) } else { None };
        crate::show_context_menu(window.window_handle(), context, proof, cx);
    }

    /// Applies one suggestion from the right-click menu as a normal edit.
    pub fn apply_proof_fix(&mut self, menu: &proofing::ProofMenu, index: usize, window: &Window, cx: &mut Context<Self>) {
        if let Some((range, text)) = menu.edit(&self.doc.vis, index) {
            self.replace_range(range, &text, window, cx);
        }
    }

    /// What the right-click menu shows for the current selection and clipboard.
    pub fn context_state(&self, cx: &App) -> ContextState {
        let state = State { document_open: true, format: self.format() };
        let clipboard_has_text = cx.read_from_clipboard().and_then(|item| item.text()).is_some();
        ContextState { state, has_selection: !self.sel.is_empty(), clipboard_has_text }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = false;
        let Some(press) = self.press.take() else { return };
        match press.drop {
            None => self.move_to(press.at, false, window, cx),
            Some(at) => {
                let src = self.sel.clone();
                if let Some((raw, moved)) = styling::move_range(&self.doc, &src, at) {
                    self.typing_span = None;
                    self.pending_move = styling::drop_offset(&src, at).map(|to| (src.clone(), to));
                    self.finish_edit(raw, moved.end, None, PendingEvent::Pasted, window, cx);
                    self.sel = moved;
                    window.notify_text_selection_changed(&self.focus);
                }
            }
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(press) = &mut self.press {
            if !still_dragging(event.pressed_button) {
                self.press = None;
                cx.notify();
                return;
            }
            let (o, p) = (press.origin, event.position);
            if press.drop.is_some() || styling::past_drag_threshold((f32::from(o.x), f32::from(o.y)), (f32::from(p.x), f32::from(p.y))) {
                let (at, _) = self.index_at_window(event.position);
                if let Some(press) = &mut self.press {
                    press.drop = Some(at);
                }
                cx.notify();
            }
            return;
        }
        if self.selecting {
            // A release that never arrived must not leave the selection following the pointer.
            if !still_dragging(event.pressed_button) {
                self.selecting = false;
                return;
            }
            let (at, below) = self.index_at_window(event.position);
            self.select_to(at, false, window, cx);
            self.caret_below = below;
        }
    }

    /// Scrolls the document. The window calls this for scrolling anywhere over
    /// the document area, its side margins included.
    pub fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(window.line_height());
        self.scroll_y = scrolled(self.scroll_y, delta.y);
        cx.notify();
    }

    // Layout lookups.

    fn index_at_window(&self, position: Point<Pixels>) -> (usize, bool) {
        let Some(layout) = &self.layout else { return (0, false) };
        let local = point(position.x - layout.bounds.left(), position.y - layout.bounds.top() + self.scroll_y);
        self.index_at_content(local)
    }

    /// Finds the visible offset nearest to a point measured from the top left
    /// of the unscrolled content.
    /// Also says whether the point is on the wrapped line that the offset starts.
    fn index_at_content(&self, local: Point<Pixels>) -> (usize, bool) {
        let Some(layout) = &self.layout else { return (0, false) };
        let span = |p: &ParaLayout| (p.top.into(), (p.top + p.height).into());
        let para = match hit::row_at(&layout.paras, local.y.into(), span) {
            Row::Above => return (0, false),
            Row::Below => return (self.doc.vis.len(), false),
            Row::At(i) => &layout.paras[i],
        };
        let Some(line) = &para.line else { return (para.vis.start, false) };
        let lines = stops_of(line);
        // The height may be just outside the paragraph, in the gap beside it.
        let row = (f32::from(local.y - para.top) / f32::from(para.line_height)).max(0.) as usize;
        let row = row.min(lines.len() - 1);
        let index = hit::closest_stop(&lines[row], (local.x - para.indent).into());
        let starts_line = row > 0 && index == lines[row][0].0;
        (para.vis.start + index.min(para.vis.len()), starts_line)
    }

    /// The position of a visible offset from the top left of the unscrolled
    /// content, and the line height there. At a wrap, `below` picks the start
    /// of the next line over the end of this one.
    fn point_of(&self, at: usize, below: bool) -> Option<(Point<Pixels>, Pixels)> {
        let layout = self.layout.as_ref()?;
        let para = layout.paras.iter().find(|p| at >= p.vis.start && at <= p.vis.end)?;
        let inside = match &para.line {
            Some(line) => place(line, at - para.vis.start, para.line_height, below)?,
            None => point(px(0.), px(0.)),
        };
        Some((point(inside.x + para.indent, para.top + inside.y), para.line_height))
    }

    // Input method offsets. The input method counts UTF-16 units of the visible text.

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.doc.vis.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.doc.vis.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    /// Text from the input method. Empty text outside a composition deletes.
    fn typed_event(&self, text: &str, composing: bool) -> PendingEvent {
        if text.is_empty() && !composing && self.marked.is_none() {
            PendingEvent::Deleted
        } else {
            PendingEvent::Typed { composing }
        }
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.doc.vis[range].to_string())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.range_to_utf16(&self.sel), reversed: self.reversed })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        let event = self.typed_event(new_text, false);
        self.replace(range, new_text, false, event, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked.clone())
            .unwrap_or(self.sel.clone());
        let event = self.typed_event(new_text, true);
        self.replace(range.clone(), new_text, true, event, window, cx);
        if let Some(selected) = new_selected_utf16 {
            let start_utf16 = self.offset_to_utf16(range.start);
            let inserted = new_text.encode_utf16().count();
            let s = start_utf16 + selected.start.min(inserted);
            let e = start_utf16 + selected.end.min(inserted);
            self.sel = self.offset_from_utf16(s)..self.offset_from_utf16(e);
            self.announce_format(cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (start, line_height) = self.point_of(range.start, !range.is_empty() || self.caret_below)?;
        let (end, _) = self.point_of(range.end, range.is_empty() && self.caret_below)?;
        let origin = point(layout.bounds.left() + start.x, layout.bounds.top() + start.y - self.scroll_y);
        let width = if end.y == start.y { (end.x - start.x).max(px(2.)) } else { px(2.) };
        Some(Bounds::new(origin, size(width, line_height)))
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.offset_to_utf16(self.index_at_window(p).0))
    }
}

/// The offsets where the second and later lines of a shaped paragraph begin.
fn wraps_of(line: &WrappedLine) -> Vec<usize> {
    let runs = &line.unwrapped_layout.runs;
    line.wrap_boundaries().iter().map(|w| runs[w.run_ix].glyphs[w.glyph_ix].index).collect()
}

/// Where the caret goes for an offset in a shaped paragraph. At a wrap it is
/// the end of the line, or the start of the next one with `below`.
fn place(line: &WrappedLine, at: usize, line_height: Pixels, below: bool) -> Option<Point<Pixels>> {
    match below.then(|| hit::wrapped_line_at(&wraps_of(line), at)).flatten() {
        Some(row) => Some(point(px(0.), line_height * row as f32)),
        None => line.position_for_index(at, line_height),
    }
}

/// The character boundaries on each wrapped line of a shaped paragraph.
fn stops_of(line: &WrappedLine) -> Vec<Vec<hit::Stop>> {
    let layout = &line.unwrapped_layout;
    let wraps = wraps_of(line);
    let glyphs = layout.runs.iter().flat_map(|run| run.glyphs.iter()).map(|g| (g.index, f32::from(g.position.x)));
    hit::line_stops(glyphs, &wraps, layout.len, layout.width.into())
}

struct EditorElement {
    editor: Entity<Editor>,
}

/// A squiggle ready to stroke: its corners on screen, its color and its width.
struct Squiggle {
    points: Vec<Point<Pixels>>,
    color: Hsla,
    width: f32,
}

struct Prepaint {
    squiggles: Vec<Squiggle>,
    marks: Vec<PaintQuad>,
    selection: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
}

/// How strongly the theme's comment color marks commented text.
const COMMENT_MARK_ALPHA: f32 = 0.35;
const FIND_MARK_ALPHA: f32 = 0.22;

fn hsla_of(c: tags::Rgb) -> Hsla {
    rgb(((c.0 as u32) << 16) | ((c.1 as u32) << 8) | c.2 as u32).into()
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = gpui::relative(1.).into();
        style.size.height = gpui::relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Prepaint {
        let base_size = window.text_style().font_size.to_pixels(window.rem_size());
        let text_style = window.text_style();
        let (doc, theme, marked, waiting) = {
            let e = self.editor.read(cx);
            // A heading chosen on an empty line is not in the text yet. The
            // line is drawn at its height so the caret shows it.
            let waiting = if e.sel.is_empty() { e.pending.heading.map(|level| (e.sel.start, level)) } else { None };
            (e.doc.clone(), e.theme, e.marked.clone(), waiting)
        };

        let (top_inset, _) = window_insets(bounds, window);
        let key = LayoutKey {
            width: bounds.size.width, font: text_style.font(), size: base_size,
            scale: window.scale_factor(), color: theme.text, marked, waiting, top_inset,
        };
        let cached = self.editor.read(cx).layout.as_ref()
            .is_some_and(|l| Arc::ptr_eq(&l.doc, &doc) && l.key == key);
        let new_layout = (!cached).then(|| {
            let paragraphs = doc.paragraphs();
            let kinds: Vec<ListKind> = paragraphs.iter().map(|p| p.list).collect();
            let numbers = lists::numbers(&kinds);
            let marked = &key.marked;
            // Shape each paragraph, wrapped to the width of the view.
            let mut paras = Vec::new();
            let mut rows = Vec::new();
            let mut top = px(edges::text_top(top_inset));
            for (n, p) in paragraphs.into_iter().enumerate() {
                let level = match waiting {
                    Some((at, level)) if p.vis.is_empty() && p.vis.start == at => level,
                    _ => p.heading,
                };
                let weight = level > 0;
                let font_size = base_size * plop_app::fonts::heading_scale(level);
                let line_height = font_size * plop_app::fonts::LINE_HEIGHT;
                let indent = px(lists::indent(p.list, font_size.into()));
                let text = SharedString::from(doc.vis[p.vis.clone()].to_string());
                let runs: Vec<TextRun> = doc
                    .runs_with_mark(p.vis.clone(), marked.as_ref())
                    .into_iter()
                    .map(|(len, style, marked)| {
                        let mut f = text_style.font();
                        if style.bold || weight {
                            f.weight = FontWeight::BOLD;
                        }
                        if style.italic {
                            f.style = FontStyle::Italic;
                        }
                        TextRun {
                            len,
                            font: f,
                            color: style.color.map_or(theme.text, hsla_of),
                            background_color: None,
                            underline: marked.then(|| UnderlineStyle {
                                color: Some(theme.text),
                                thickness: px(1.),
                                wavy: false,
                            }),
                            strikethrough: None,
                        }
                    })
                    .collect();
                let line = if text.is_empty() {
                    None
                } else {
                    window
                        .text_system()
                        .shape_text(text, font_size, &runs, Some(px(lists::text_width(bounds.size.width.into(), indent.into()))), None)
                        .ok()
                        .and_then(|mut v| (!v.is_empty()).then(|| v.remove(0)))
                };
                let height = line.as_ref().map_or(line_height, |l| l.size(line_height).height);
                rows.push(Anchor {
                    top: top.into(), bottom: (top + height).into(),
                    heading: p.heading > 0, empty: p.vis.is_empty(),
                });
                // The marker hangs in the indent, ending a gap before the text.
                let marker = lists::marker(p.list, numbers[n]).map(|m| {
                    let mut f = text_style.font();
                    // Digits of one width, so numbers line up on their dots.
                    f.features = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
                    if weight {
                        f.weight = FontWeight::BOLD;
                    }
                    let run = TextRun {
                        len: m.len(), font: f, color: theme.text, background_color: None, underline: None, strikethrough: None,
                    };
                    let shaped = window.text_system().shape_line(SharedString::from(m), font_size, &[run], None);
                    let x = px(lists::marker_x(indent.into(), shaped.width().into(), font_size.into()));
                    (shaped, x)
                });
                let p_kind = p.list;
                paras.push(ParaLayout { vis: p.vis, indent, marker, top, height, line_height, line });
                top += height + px(lists::gap_after(p_kind, kinds.get(n + 1).copied(), PARAGRAPH_GAP));
            }
            Layout { doc, key, paras, bounds, content_height: top, rows: rows.into(), drawn: 0..0 }
        });

        // Store the layout, then work out scrolling and what to draw.
        let (sel, cursor_at, caret_below) = {
            let e = self.editor.read(cx);
            (e.sel.clone(), e.cursor(), e.caret_below)
        };
        let focused = self.editor.read(cx).focus.is_focused(window);
        let drop_at = self.editor.read(cx).press.as_ref().and_then(|p| p.drop);
        let above = bounds.top() - window.content_mask().bounds.top();
        let scroll_y;
        {
            let editor = self.editor.clone();
            scroll_y = editor.update(cx, |e, cx| {
                if let Some(layout) = new_layout {
                    e.layout = Some(layout);
                }
                let layout = e.layout.as_mut().unwrap();
                layout.bounds = bounds;
                let content_height = layout.content_height;
                let (top_inset, bottom_inset) = window_insets(bounds, window);
                let max = px(edges::edges((content_height - px(edges::text_top(top_inset))).into(), bounds.size.height.into(), top_inset, bottom_inset).max_scroll);
                if e.keep_cursor_visible {
                    e.keep_cursor_visible = false;
                    if let Some((p, lh)) = e.point_of(cursor_at, caret_below) {
                        if p.y < e.scroll_y {
                            e.scroll_y = p.y;
                        } else if p.y + lh > e.scroll_y + bounds.size.height {
                            e.scroll_y = p.y + lh - bounds.size.height;
                        }
                    }
                }
                e.scroll_y = e.scroll_y.clamp(px(0.), max);
                let layout = e.layout.as_mut().unwrap();
                let anchors = Anchors::viewport(&layout.rows, e.scroll_y.into(), bounds.size.height.into(), bounds.top().into());
                layout.drawn = drawn_rows(&layout.rows, e.scroll_y.into(), bounds.size.height.into(), above.into());
                if !Arc::ptr_eq(&e.last_anchors.rows, &layout.rows)
                    || e.last_anchors.visible != anchors.visible || e.last_anchors.origin != anchors.origin
                {
                    e.last_anchors = anchors.clone();
                    cx.emit(EditorEvent::Anchors(anchors));
                }
                e.scroll_y
            });
        }

        // Selection rectangles and the caret.
        let editor = self.editor.read(cx);
        let layout = editor.layout.as_ref().unwrap();
        let mut selection = Vec::new();
        let mut marks = Vec::new();
        let mut squiggles = Vec::new();
        let mut cursor = None;
        let holding = editor.proofing && proofing::holding(editor.proof_edit, std::time::Instant::now());
        let proof_caret = sel.is_empty().then_some(cursor_at);
        for p in &layout.paras[layout.drawn.clone()] {
            let y0 = bounds.top() + p.top - scroll_y;
            // Commented text, behind the selection. Revealed codes have other
            // offsets, and an empty paragraph has no text to mark.
            if let (false, Some(line)) = (editor.doc.reveal, &p.line) {
                let lists = [(&editor.comment_marks, theme.comment.opacity(COMMENT_MARK_ALPHA)), (&editor.find_marks, theme.bar.opacity(FIND_MARK_ALPHA))];
                for (mark, color) in lists.iter().flat_map(|(list, color)| list.iter().map(move |m| (m, *color))) {
                    let (lo, hi) = (mark.start.max(p.vis.start), mark.end.min(p.vis.end));
                    if lo >= hi || !editor.doc.vis.is_char_boundary(lo) || !editor.doc.vis.is_char_boundary(hi) {
                        continue;
                    }
                    let a = place(line, lo - p.vis.start, p.line_height, true).unwrap_or_default();
                    let b = line.position_for_index(hi - p.vis.start, p.line_height).unwrap_or_default();
                    let spans = highlight::line_spans(
                        (a.x.into(), a.y.into()),
                        (b.x.into(), b.y.into()),
                        p.line_height.into(),
                        (bounds.size.width - p.indent).into(),
                    );
                    for span in spans {
                        marks.push(fill(
                            Bounds::new(
                                point(bounds.left() + p.indent + px(span.x0), y0 + px(span.y)),
                                size(px(span.x1 - span.x0), p.line_height),
                            ),
                            color,
                        ));
                    }
                }
            }
            // Squiggles under the problems in this paragraph. Revealed codes show
            // other text than the checked one.
            if let (true, false, Some(line)) = (editor.proofing, editor.doc.reveal, &p.line) {
                let font_size = f32::from(p.line_height) / plop_app::fonts::LINE_HEIGHT;
                for mark in proofing::visible(&editor.proof_marks, &editor.doc.vis, proof_caret, holding) {
                    let (lo, hi) = (mark.range.start.max(p.vis.start), mark.range.end.min(p.vis.end));
                    if lo >= hi {
                        continue;
                    }
                    let a = place(line, lo - p.vis.start, p.line_height, true).unwrap_or_default();
                    let b = line.position_for_index(hi - p.vis.start, p.line_height).unwrap_or_default();
                    let waves = squiggle::waves(
                        (a.x.into(), a.y.into()),
                        (b.x.into(), b.y.into()),
                        p.line_height.into(),
                        font_size,
                        (bounds.size.width - p.indent).into(),
                    );
                    for wave in waves {
                        let corners = squiggle::wave_points(wave, squiggle::amplitude(font_size), squiggle::period(font_size));
                        if corners.len() < 2 {
                            continue;
                        }
                        squiggles.push(Squiggle {
                            points: corners.into_iter().map(|(x, y)| point(bounds.left() + p.indent + px(x), y0 + px(y))).collect(),
                            color: theme.squiggle(mark.spelling),
                            width: squiggle::thickness(font_size),
                        });
                    }
                }
            }
            let lo = sel.start.max(p.vis.start);
            let hi = sel.end.min(p.vis.end);
            if let Some(d) = drop_at.filter(|d| *d >= p.vis.start && *d <= p.vis.end) {
                let at = match &p.line {
                    Some(l) => place(l, d - p.vis.start, p.line_height, false).unwrap_or_default(),
                    None => point(px(0.), px(0.)),
                };
                cursor = Some(fill(
                    Bounds::new(point(bounds.left() + p.indent + at.x, y0 + at.y), size(px(1.5), p.line_height)),
                    theme.caret,
                ));
            }
            if sel.is_empty() {
                if cursor_at >= p.vis.start && cursor_at <= p.vis.end {
                    let at = match &p.line {
                        Some(l) => place(l, cursor_at - p.vis.start, p.line_height, caret_below).unwrap_or_default(),
                        None => point(px(0.), px(0.)),
                    };
                    cursor = Some(fill(
                        Bounds::new(point(bounds.left() + p.indent + at.x, y0 + at.y), size(px(1.5), p.line_height)),
                        theme.caret,
                    ));
                }
            } else if lo <= hi && sel.start <= p.vis.end && sel.end >= p.vis.start {
                let Some(line) = &p.line else {
                    // An empty line inside the selection shows as a small block.
                    selection.push(fill(Bounds::new(point(bounds.left() + p.indent, y0), size(px(6.), p.line_height)), theme.selection));
                    continue;
                };
                // A selection that begins at a wrap begins on the next line.
                let a = place(line, lo - p.vis.start, p.line_height, lo < hi).unwrap_or_default();
                let b = line.position_for_index(hi - p.vis.start, p.line_height).unwrap_or_default();
                let right_edge = bounds.size.width - p.indent;
                let spans = highlight::selection_spans(
                    (a.x.into(), a.y.into()),
                    (b.x.into(), b.y.into()),
                    p.line_height.into(),
                    right_edge.into(),
                );
                for span in spans {
                    selection.push(fill(
                        Bounds::new(
                            point(bounds.left() + p.indent + px(span.x0), y0 + px(span.y)),
                            size(px(span.x1 - span.x0).max(px(2.)), p.line_height),
                        ),
                        theme.selection,
                    ));
                }
            }
        }
        let cursor = if focused { cursor } else { None };
        Prepaint { squiggles, marks, selection, cursor }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut Prepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        // Every move in the window, not just those over the text, so a drag
        // goes on in the margins, over the title bar and outside the window.
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble {
                editor.update(cx, |e, cx| e.on_mouse_move(event, window, cx));
            }
        });
        for quad in prepaint.marks.drain(..) {
            window.paint_quad(quad);
        }
        for quad in prepaint.selection.drain(..) {
            window.paint_quad(quad);
        }
        for sq in prepaint.squiggles.drain(..) {
            let mut path = PathBuilder::stroke(px(sq.width));
            let mut points = sq.points.into_iter();
            if let Some(first) = points.next() {
                path.move_to(first);
            }
            for p in points {
                path.line_to(p);
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, sq.color);
            }
        }
        // Take the layout out while drawing so the editor is not borrowed.
        let (scroll_y, layout) = self.editor.update(cx, |e, _| (e.scroll_y, e.layout.take()));
        if let Some(layout) = &layout {
            for p in &layout.paras[layout.drawn.clone()] {
                let origin = point(bounds.left() + p.indent, bounds.top() + p.top - scroll_y);
                if let Some((marker, x)) = &p.marker {
                    let at = point(bounds.left() + *x, origin.y);
                    marker.paint(at, p.line_height, gpui::TextAlign::Left, None, window, cx).ok();
                }
                if let Some(line) = &p.line {
                    line.paint(origin, p.line_height, gpui::TextAlign::Left, Some(bounds), window, cx).ok();
                }
            }
        }
        if let Some(layout) = &layout {
            self.paint_bars(bounds, scroll_y, layout.content_height, window, cx);
        }
        self.editor.update(cx, |e, _| e.layout = layout);
        if let Some(cursor) = prepaint.cursor.take() {
            window.paint_quad(cursor);
        }
    }
}

impl EditorElement {
    /// The Beginning and End bars: no text, the full width of the window and
    /// flush with its top and bottom edges.
    fn paint_bars(&self, bounds: Bounds<Pixels>, scroll_y: Pixels, content_height: Pixels, window: &mut Window, cx: &mut App) {
        let theme = self.editor.read(cx).theme;
        let view: f32 = bounds.size.height.into();
        let (top_inset, bottom_inset) = window_insets(bounds, window);
        let e = edges::edges((content_height - px(edges::text_top(top_inset))).into(), view, top_inset, bottom_inset);
        let width = window.viewport_size().width;
        for bar in [e.begin, e.end] {
            let Some(top) = edges::on_screen(bar, scroll_y.into(), view, top_inset, bottom_inset) else { continue };
            let rect = Bounds::new(point(px(0.), bounds.top() + px(top)), size(width, px(bar.height)));
            window.paint_quad(fill(rect, theme.bar));
        }
    }
}

/// How far the editor is from the window's top and bottom edges.
fn window_insets(bounds: Bounds<Pixels>, window: &Window) -> (f32, f32) {
    let top: f32 = bounds.top().into();
    let bottom: f32 = (window.viewport_size().height - bounds.bottom()).into();
    (top.max(0.0), bottom.max(0.0))
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("editor")
            .key_context("Editor")
            .track_focus(&self.focus)
            .size_full()
            .font(plop_app::fonts::default_font())
            .text_size(px(17.))
            .text_color(self.theme.text)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::reveal_codes))
            .on_action(cx.listener(Self::bold))
            .on_action(cx.listener(Self::italic))
            .on_action(cx.listener(Self::bulleted_list))
            .on_action(cx.listener(Self::numbered_list))
            .on_action(cx.listener(Self::heading_1))
            .on_action(cx.listener(Self::heading_2))
            .on_action(cx.listener(Self::heading_3))
            .on_action(cx.listener(Self::body_text))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(EditorElement { editor: cx.entity() })
    }
}

/// The scroll position after a scroll step. It stops at the top here, and the
/// next layout stops it at the bottom.
fn scrolled(scroll_y: Pixels, delta_y: Pixels) -> Pixels {
    (scroll_y - delta_y).max(px(0.))
}

#[cfg(test)]
mod tests {
    use super::{click_selection, click_target, drawn_rows, px, scrolled, still_dragging, Anchor, Anchors, Arc, MouseButton};

    #[test]
    fn double_click_selects_the_word_under_the_pointer() {
        let t = "héllo wörld, don't go";
        assert_eq!(click_selection(t, 2, 2), Some(0..6));
        assert_eq!(click_selection(t, 8, 2), Some(7..13));
        assert_eq!(click_selection(t, 15, 2), Some(15..20));
        assert_eq!(click_selection(t, 19, 2), Some(15..20));
        assert_eq!(click_selection(t, 21, 2), Some(21..23));
        assert_eq!(click_selection(t, 23, 2), Some(23..23));
    }

    #[test]
    fn double_click_off_a_word_is_a_caret() {
        let t = "ab  cd, e";
        assert_eq!(click_selection(t, 3, 2), Some(3..3));
        assert_eq!(click_selection(t, 6, 2), Some(6..6));
        assert_eq!(click_selection(t, 9, 2), Some(9..9));
        assert_eq!(click_selection("", 0, 2), Some(0..0));
    }

    #[test]
    fn other_click_counts_are_left_alone() {
        assert_eq!(click_selection("word", 1, 1), None);
        assert_eq!(click_selection("word", 1, 3), None);
    }

    #[test]
    fn a_drag_lasts_only_while_the_left_button_is_held() {
        assert!(still_dragging(Some(MouseButton::Left)));
        assert!(!still_dragging(Some(MouseButton::Right)));
        assert!(!still_dragging(None));
    }

    #[test]
    fn a_paragraph_is_drawn_until_it_has_left_the_window() {
        let rows: Vec<Anchor> = (0..4).map(|i| Anchor {
            top: i as f32 * 100., bottom: i as f32 * 100. + 80., heading: false, empty: false,
        }).collect();
        // The first paragraph is above the view but still under the title bar.
        assert_eq!(drawn_rows(&rows, 90., 200., 38.), 0..3);
        // Its bottom has now passed the top of the window.
        assert_eq!(drawn_rows(&rows, 118., 200., 38.), 1..4);
        // A paragraph is drawn as soon as its top enters at the bottom.
        assert_eq!(drawn_rows(&rows, 0., 100., 38.), 0..1);
        assert_eq!(drawn_rows(&rows, 1., 100., 38.), 0..2);
    }

    #[test]
    fn a_scroll_step_moves_the_document_and_stops_at_the_top() {
        assert_eq!(scrolled(px(100.), px(-30.)), px(130.));
        assert_eq!(scrolled(px(100.), px(30.)), px(70.));
        assert_eq!(scrolled(px(10.), px(30.)), px(0.));
    }

    #[test]
    fn a_click_inside_the_selection_keeps_it() {
        assert_eq!(click_target("one two three", &(2..9), 5), 2..9);
        assert_eq!(click_target("one two three", &(2..9), 9), 2..9);
    }

    #[test]
    fn scrolling_reuses_rows_and_excludes_paragraphs_touching_the_edges() {
        let rows: Arc<[_]> = (0..4).map(|i| Anchor {
            top: i as f32 * 30., bottom: i as f32 * 30. + 20., heading: i == 1, empty: false,
        }).collect();
        let viewport = Anchors::viewport(&rows, 20., 70., 5.);
        assert!(Arc::ptr_eq(&viewport.rows, &rows));
        assert_eq!(viewport.origin, -15.);
        assert_eq!(viewport.visible, 1..3);
        assert_eq!(viewport.body_rows(viewport.visible.clone()).collect::<Vec<_>>(), vec![2]);
        assert_eq!(Anchors::viewport(&rows, 19., 72., 5.).visible, 0..4);
    }

    #[test]
    fn a_click_on_a_word_outside_the_selection_selects_the_word() {
        assert_eq!(click_target("one two three", &(0..0), 5), 4..7);
        assert_eq!(click_target("one two three", &(0..3), 9), 8..13);
    }

    #[test]
    fn whitespace_and_empty_lines_put_the_caret_there() {
        assert_eq!(click_target("one two", &(0..0), 3), 3..3);
        assert_eq!(click_target("one\n\ntwo", &(0..0), 4), 4..4);
        assert_eq!(click_target("one", &(0..0), 3), 3..3);
    }

    #[test]
    fn words_with_multibyte_letters_and_apostrophes_stay_whole() {
        assert_eq!(click_target("a caf\u{e9} b", &(0..0), 4), 2..7);
        assert_eq!(click_target("don't go", &(0..0), 2), 0..5);
    }
}
