//! The menu bar as plain data. The macOS menu bar is built from it, and a
//! window menu on other platforms could be built from the same data.
//! Labels are keys into strings/en.toml.

use crate::lists::ListKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    About,
    Quit,
    Close,
    Minimize,
    Zoom,
    Checkpoint,
    MoveTo,
    DocumentHistory,
    ResolvedComments,
    BubbledText,
    Open,
    ExportMarkdown,
    ExportPdf,
    ExportDocx,
    ExportOdt,
    Sources,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    RevealCodes,
    Find,
    /// Underline spelling and grammar problems in this document.
    SpellingGrammar,
    CountCharacters,
    CountPages,
    CountWords,
    Bold,
    Italic,
    AddComment,
    ReplyToComment,
    ResolveComment,
    ExtractToBubble,
    /// Heading 1 to 3.
    Heading(u8),
    /// Body text, which is heading level 0.
    BodyText,
    BulletedList,
    NumberedList,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Key of the label in the strings file.
    pub label: &'static str,
    pub command: Command,
    /// Keystroke in GPUI's notation, such as "cmd-s".
    pub shortcut: Option<&'static str>,
    pub enabled: bool,
    /// Shown with a checkmark.
    pub checked: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    Item(Item),
    Separator,
    Submenu(Menu),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub label: &'static str,
    pub enabled: bool,
    pub entries: Vec<Entry>,
}

/// What the front document's text looks like at the caret or selection, and
/// whether styling works there at all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    /// False while codes are revealed, because then there is nothing to style.
    pub enabled: bool,
    pub bold: bool,
    pub italic: bool,
    /// 0 for body text, 1 to 3 for headings, None when the lines differ.
    pub heading: Option<u8>,
    /// The kind of list the lines are in, None when the lines differ.
    pub list: Option<ListKind>,
    /// Something is selected, which a comment needs to be about and
    /// Extract to Bubble needs to take out.
    pub selection: bool,
    /// The caret or selection lies inside the text of an open comment.
    pub in_comment: bool,
    /// Spelling and grammar errors are underlined in this document.
    pub proofing: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub document_open: bool,
    pub format: Format,
}

impl State {
    /// A state with no styling information, for tests and for before a document is known.
    pub fn with_document(document_open: bool) -> State {
        State { document_open, format: Format::default() }
    }
}

/// Commands that act on the front document.
fn needs_document(command: Command) -> bool {
    !matches!(command, Command::About | Command::Quit)
}

/// Whether choosing this command from the right-click menu leaves the menu
/// open. True for formatting that can be combined with other formatting, so
/// several can be toggled in one visit, and for the two list kinds, which
/// switch and toggle like Bold and Italic do. Headings are exclusive, and
/// clipboard, comment and every other command close the menu. There is no
/// wildcard on purpose: a new command must be classified here.
/// Future colors and highlights belong in the first arm.
pub fn keeps_menu_open(command: Command) -> bool {
    match command {
        Command::Bold | Command::Italic | Command::BulletedList | Command::NumberedList => true,
        Command::About
        | Command::Quit
        | Command::Close
        | Command::Minimize
        | Command::Zoom
        | Command::Checkpoint
        | Command::MoveTo
        | Command::DocumentHistory
        | Command::ResolvedComments
        | Command::BubbledText
        | Command::Open
        | Command::ExportMarkdown
        | Command::ExportPdf
        | Command::ExportDocx
        | Command::ExportOdt
        | Command::Sources
        | Command::Undo
        | Command::Redo
        | Command::Cut
        | Command::Copy
        | Command::Paste
        | Command::SelectAll
        | Command::RevealCodes
        | Command::Find
        | Command::SpellingGrammar
        | Command::CountCharacters
        | Command::CountPages
        | Command::CountWords
        | Command::AddComment
        | Command::ReplyToComment
        | Command::ResolveComment
        | Command::ExtractToBubble
        | Command::Heading(_)
        | Command::BodyText => false,
    }
}

fn is_format(command: Command) -> bool {
    matches!(
        command,
        Command::Bold | Command::Italic | Command::Heading(_) | Command::BodyText | Command::BulletedList | Command::NumberedList
    )
}

fn item(label: &'static str, command: Command, shortcut: Option<&'static str>, state: State) -> Entry {
    let mut enabled = state.document_open || !needs_document(command);
    if is_format(command) {
        enabled &= state.format.enabled;
    }
    if matches!(command, Command::AddComment | Command::ExtractToBubble) {
        enabled &= state.format.selection;
    }
    if matches!(command, Command::ReplyToComment | Command::ResolveComment) {
        enabled &= state.format.in_comment;
    }
    let f = state.format;
    let checked = enabled
        && match command {
            Command::Bold => f.bold,
            Command::Italic => f.italic,
            Command::Heading(level) => f.heading == Some(level),
            Command::BodyText => f.heading == Some(0),
            Command::BulletedList => f.list == Some(ListKind::Bullet),
            Command::NumberedList => f.list == Some(ListKind::Number),
            Command::SpellingGrammar => f.proofing,
            _ => false,
        };
    Entry::Item(Item { label, command, shortcut, enabled, checked })
}

pub fn menus(state: State) -> Vec<Menu> {
    vec![
        Menu {
            label: "app.name",
            enabled: true,
            entries: vec![
                item("menu.about", Command::About, None, state),
                Entry::Separator,
                item("menu.quit", Command::Quit, Some("cmd-q"), state),
            ],
        },
        Menu {
            label: "menu.file",
            enabled: true,
            entries: vec![
                item("file.checkpoint", Command::Checkpoint, Some("cmd-s"), state),
                item("file.move_to", Command::MoveTo, None, state),
                item("file.open", Command::Open, Some("cmd-o"), state),
                Entry::Submenu(Menu {
                    label: "file.export",
                    enabled: state.document_open,
                    entries: vec![
                        item("file.export_markdown", Command::ExportMarkdown, None, state),
                        item("file.export_pdf", Command::ExportPdf, None, state),
                        item("file.export_docx", Command::ExportDocx, None, state),
                        item("file.export_odt", Command::ExportOdt, None, state),
                    ],
                }),
                Entry::Separator,
                // Open Recent has no entries yet, so the submenu is shown disabled.
                Entry::Submenu(Menu { label: "file.open_recent", enabled: false, entries: vec![] }),
                item("file.sources", Command::Sources, None, state),
                Entry::Separator,
                item("file.close", Command::Close, Some("cmd-w"), state),
            ],
        },
        Menu {
            label: "menu.edit",
            enabled: true,
            entries: vec![
                item("edit.undo", Command::Undo, Some("cmd-z"), state),
                item("edit.redo", Command::Redo, Some("cmd-shift-z"), state),
                Entry::Separator,
                item("history.title", Command::DocumentHistory, None, state),
                Entry::Separator,
                item("edit.cut", Command::Cut, Some("cmd-x"), state),
                item("edit.copy", Command::Copy, Some("cmd-c"), state),
                item("edit.paste", Command::Paste, Some("cmd-v"), state),
                item("edit.select_all", Command::SelectAll, Some("cmd-a"), state),
                Entry::Separator,
                item("comments.add", Command::AddComment, Some("cmd-alt-m"), state),
                item("comments.reply_menu", Command::ReplyToComment, None, state),
                item("comments.resolve_menu", Command::ResolveComment, None, state),
                Entry::Separator,
                item("menu.extract", Command::ExtractToBubble, None, state),
            ],
        },
        Menu {
            label: "menu.format",
            enabled: true,
            entries: vec![
                item("menu.bold", Command::Bold, Some("cmd-b"), state),
                item("menu.italic", Command::Italic, Some("cmd-i"), state),
                Entry::Separator,
                item("menu.heading_1", Command::Heading(1), Some("cmd-alt-1"), state),
                item("menu.heading_2", Command::Heading(2), Some("cmd-alt-2"), state),
                item("menu.heading_3", Command::Heading(3), Some("cmd-alt-3"), state),
                item("menu.text", Command::BodyText, Some("cmd-alt-0"), state),
                Entry::Separator,
                item("menu.bulleted_list", Command::BulletedList, None, state),
                item("menu.numbered_list", Command::NumberedList, None, state),
            ],
        },
        Menu {
            label: "menu.view",
            enabled: true,
            entries: vec![
                item("menu.reveal_codes", Command::RevealCodes, Some("cmd-shift-r"), state),
                Entry::Submenu(Menu {
                    label: "view.count",
                    enabled: state.document_open,
                    entries: vec![
                        item("count.characters", Command::CountCharacters, None, state),
                        item("count.pages", Command::CountPages, None, state),
                        item("count.words", Command::CountWords, None, state),
                    ],
                }),
                item("menu.find", Command::Find, Some("cmd-f"), state),
                item("menu.spelling_grammar", Command::SpellingGrammar, None, state),
                Entry::Separator,
                item("history.title", Command::DocumentHistory, None, state),
                item("comments.resolved_title", Command::ResolvedComments, None, state),
                item("bubbled.title", Command::BubbledText, None, state),
            ],
        },
        Menu {
            label: "menu.window",
            enabled: true,
            entries: vec![
                item("window.minimize", Command::Minimize, Some("cmd-m"), state),
                item("window.zoom", Command::Zoom, None, state),
            ],
        },
    ]
}

/// What the right-click menu needs to know beyond the menu bar state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ContextState {
    pub state: State,
    pub has_selection: bool,
    pub clipboard_has_text: bool,
}

/// The right-click menu: Bold and Italic, then the heading choices, then the
/// two lists, then Cut, Copy and Paste. It reuses the menu bar rules, with a few more.
pub fn context_menu(c: ContextState) -> Vec<Entry> {
    let state = c.state;
    let mut entries = vec![
        item("menu.bold", Command::Bold, None, state),
        item("menu.italic", Command::Italic, None, state),
        Entry::Separator,
        item("menu.heading_1", Command::Heading(1), None, state),
        item("menu.heading_2", Command::Heading(2), None, state),
        item("menu.heading_3", Command::Heading(3), None, state),
        item("menu.text", Command::BodyText, None, state),
        Entry::Separator,
        item("menu.bulleted_list", Command::BulletedList, None, state),
        item("menu.numbered_list", Command::NumberedList, None, state),
        Entry::Separator,
        item("edit.cut", Command::Cut, None, state),
        item("edit.copy", Command::Copy, None, state),
        item("edit.paste", Command::Paste, None, state),
        Entry::Separator,
        item("comments.add", Command::AddComment, None, state),
        item("menu.extract", Command::ExtractToBubble, None, state),
    ];
    for e in &mut entries {
        if let Entry::Item(i) = e {
            match i.command {
                Command::Cut | Command::Copy => i.enabled &= c.has_selection,
                Command::Paste => i.enabled &= c.clipboard_has_text,
                _ => {}
            }
        }
    }
    entries
}

/// Every item in a menu, submenus included.
pub fn items(menu: &Menu) -> Vec<&Item> {
    menu.entries
        .iter()
        .flat_map(|e| match e {
            Entry::Item(i) => vec![i],
            Entry::Separator => vec![],
            Entry::Submenu(m) => items(m),
        })
        .collect()
}

/// Every label key used, menus and submenus included.
pub fn label_keys(menus: &[Menu]) -> Vec<&'static str> {
    fn walk(menu: &Menu, out: &mut Vec<&'static str>) {
        out.push(menu.label);
        for e in &menu.entries {
            match e {
                Entry::Item(i) => out.push(i.label),
                Entry::Separator => {}
                Entry::Submenu(m) => walk(m, out),
            }
        }
    }
    let mut out = Vec::new();
    for m in menus {
        walk(m, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn combinable_inline_formats_keep_the_context_menu_open() {
        assert!(keeps_menu_open(Command::Bold));
        assert!(keeps_menu_open(Command::Italic));
    }

    #[test]
    fn both_list_commands_keep_the_context_menu_open() {
        assert!(keeps_menu_open(Command::BulletedList));
        assert!(keeps_menu_open(Command::NumberedList));
    }

    #[test]
    fn headings_clipboard_and_comments_close_the_context_menu() {
        for c in [
            Command::Heading(1),
            Command::Heading(2),
            Command::Heading(3),
            Command::BodyText,
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::AddComment,
            Command::ExtractToBubble,
        ] {
            assert!(!keeps_menu_open(c), "{c:?}");
        }
    }

    #[test]
    fn every_context_menu_command_is_classified_and_only_inline_formats_and_lists_stay_open() {
        for i in context(true, true, State::with_document(true)) {
            let inline = matches!(i.command, Command::Bold | Command::Italic | Command::BulletedList | Command::NumberedList);
            assert_eq!(keeps_menu_open(i.command), inline, "{:?}", i.command);
        }
    }

    use super::*;
    use std::collections::HashSet;

    const OPEN: State = State { document_open: true, format: Format { enabled: true, bold: false, italic: false, heading: Some(0), list: Some(ListKind::None), selection: false, in_comment: false, proofing: false } };
    const NONE: State = State { document_open: false, format: Format { enabled: false, bold: false, italic: false, heading: None, list: None, selection: false, in_comment: false, proofing: false } };

    fn find(menus: &[Menu], command: Command) -> Item {
        menus.iter().flat_map(items).find(|i| i.command == command).cloned().unwrap()
    }

    #[test]
    fn the_top_level_order_is_app_file_edit_format_view_window() {
        let labels: Vec<_> = menus(OPEN).iter().map(|m| m.label).collect();
        assert_eq!(labels, vec!["app.name", "menu.file", "menu.edit", "menu.format", "menu.view", "menu.window"]);
    }

    #[test]
    fn the_app_menu_starts_with_about_and_ends_with_quit() {
        let app = &menus(NONE)[0];
        assert!(matches!(&app.entries[0], Entry::Item(i) if i.command == Command::About && i.enabled));
        assert_eq!(app.entries[1], Entry::Separator);
        assert!(matches!(&app.entries[2], Entry::Item(i) if i.command == Command::Quit));
    }

    #[test]
    fn the_file_menu_holds_the_five_words_in_order() {
        let file = &menus(OPEN)[1];
        let labels: Vec<_> = file
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item(i) => Some(i.label),
                Entry::Submenu(m) => Some(m.label),
                Entry::Separator => None,
            })
            .collect();
        assert_eq!(labels, vec!["file.checkpoint", "file.move_to", "file.open", "file.export", "file.open_recent", "file.sources", "file.close"]);
    }

    #[test]
    fn the_edit_menu_has_the_standard_items() {
        let labels: Vec<_> = items(&menus(OPEN)[2]).iter().map(|i| i.label).collect();
        assert_eq!(labels, vec!["edit.undo", "edit.redo", "history.title", "edit.cut", "edit.copy", "edit.paste", "edit.select_all", "comments.add", "comments.reply_menu", "comments.resolve_menu", "menu.extract"]);
    }

    #[test]
    fn standard_shortcuts_are_used() {
        let m = menus(OPEN);
        for (command, key) in [
            (Command::Checkpoint, "cmd-s"),
            (Command::Open, "cmd-o"),
            (Command::Undo, "cmd-z"),
            (Command::Redo, "cmd-shift-z"),
            (Command::Cut, "cmd-x"),
            (Command::Copy, "cmd-c"),
            (Command::Paste, "cmd-v"),
            (Command::SelectAll, "cmd-a"),
            (Command::Quit, "cmd-q"),
            (Command::Close, "cmd-w"),
            (Command::Minimize, "cmd-m"),
            (Command::AddComment, "cmd-alt-m"),
        ] {
            assert_eq!(find(&m, command).shortcut, Some(key), "{command:?}");
        }
    }

    #[test]
    fn no_shortcut_is_used_twice() {
        let m = menus(OPEN);
        let keys: Vec<_> = m.iter().flat_map(items).filter_map(|i| i.shortcut).collect();
        let unique: HashSet<_> = keys.iter().collect();
        assert_eq!(keys.len(), unique.len());
    }

    #[test]
    fn every_command_appears_once() {
        let m = menus(OPEN);
        let commands: Vec<_> = m.iter().flat_map(items).map(|i| i.command).collect();
        let unique: HashSet<_> = commands.iter().collect();
        // Document History is deliberately in both the Edit and View menus.
        assert_eq!(commands.len(), unique.len() + 1);
        assert_eq!(commands.iter().filter(|c| **c == Command::DocumentHistory).count(), 2);
        assert_eq!(commands.len(), 41);
    }

    #[test]
    fn spelling_and_grammar_is_a_check_item_in_the_view_menu_after_find() {
        let m = menus(OPEN);
        let view: Vec<_> = items(&m[4]).iter().map(|i| i.command).collect();
        let find = view.iter().position(|c| *c == Command::Find).unwrap();
        assert_eq!(view[find + 1], Command::SpellingGrammar);
        for (on, checked) in [(false, false), (true, true)] {
            let state = State { format: Format { proofing: on, ..OPEN.format }, ..OPEN };
            let item = items(&menus(state)[4]).into_iter().find(|i| i.command == Command::SpellingGrammar).cloned().unwrap();
            assert_eq!((item.label, item.enabled, item.checked), ("menu.spelling_grammar", true, checked));
        }
    }

    #[test]
    fn spelling_and_grammar_needs_a_document_and_is_not_checked_without_one() {
        let state = State { format: Format { proofing: true, ..NONE.format }, ..NONE };
        let item = items(&menus(state)[4]).into_iter().find(|i| i.command == Command::SpellingGrammar).cloned().unwrap();
        assert!(!item.enabled && !item.checked);
    }

    #[test]
    fn document_history_is_in_both_the_edit_and_view_menus() {
        let m = menus(OPEN);
        for (index, name) in [(2, "edit"), (4, "view")] {
            let history: Vec<_> = items(&m[index]).into_iter().filter(|i| i.command == Command::DocumentHistory).collect();
            assert_eq!(history.len(), 1, "{name}");
            assert_eq!(history[0].label, "history.title", "{name}");
            assert_eq!(history[0].shortcut, None, "{name}");
            assert!(history[0].enabled, "{name}");
        }
    }

    #[test]
    fn resolved_comments_and_bubbled_text_are_in_the_view_menu_after_document_history() {
        let m = menus(OPEN);
        let view: Vec<_> = items(&m[4]).iter().map(|i| (i.label, i.command, i.shortcut, i.enabled)).collect();
        assert_eq!(
            view[6..],
            [
                ("history.title", Command::DocumentHistory, None, true),
                ("comments.resolved_title", Command::ResolvedComments, None, true),
                ("bubbled.title", Command::BubbledText, None, true),
            ]
        );
        assert!(!find(&menus(NONE), Command::ResolvedComments).enabled);
        assert!(!find(&menus(NONE), Command::BubbledText).enabled);
    }

    #[test]
    fn checkpoint_open_and_sources_work() {
        let m = menus(OPEN);
        for c in [Command::Checkpoint, Command::MoveTo, Command::Open, Command::Sources] {
            assert!(find(&m, c).enabled, "{c:?}");
        }
        let open_recent = match &m[1].entries[5] {
            Entry::Submenu(menu) => menu.clone(),
            other => panic!("{other:?}"),
        };
        assert!(!open_recent.enabled);
    }

    #[test]
    fn export_offers_markdown_and_pdf_with_a_document() {
        for (state, on) in [(OPEN, true), (NONE, false)] {
            let export = match &menus(state)[1].entries[3] {
                Entry::Submenu(menu) => menu.clone(),
                other => panic!("{other:?}"),
            };
            assert_eq!((export.label, export.enabled), ("file.export", on));
            let inside: Vec<_> = items(&export).iter().map(|i| (i.label, i.command, i.enabled)).collect();
            assert_eq!(
                inside,
                vec![
                    ("file.export_markdown", Command::ExportMarkdown, on),
                    ("file.export_pdf", Command::ExportPdf, on),
                    ("file.export_docx", Command::ExportDocx, on),
                    ("file.export_odt", Command::ExportOdt, on),
                ]
            );
        }
    }

    #[test]
    fn count_submenu_sits_after_reveal_codes_and_needs_a_document() {
        for (state, on) in [(OPEN, true), (NONE, false)] {
            let view = &menus(state)[4];
            assert_eq!(view.label, "menu.view");
            assert!(matches!(&view.entries[0], Entry::Item(i) if i.command == Command::RevealCodes));
            let count = match &view.entries[1] {
                Entry::Submenu(menu) => menu.clone(),
                other => panic!("{other:?}"),
            };
            assert_eq!((count.label, count.enabled), ("view.count", on));
            let inside: Vec<_> = items(&count).iter().map(|i| (i.label, i.command, i.shortcut, i.enabled)).collect();
            assert_eq!(
                inside,
                vec![
                    ("count.characters", Command::CountCharacters, None, on),
                    ("count.pages", Command::CountPages, None, on),
                    ("count.words", Command::CountWords, None, on),
                ]
            );
            assert!(matches!(&view.entries[2], Entry::Item(i) if i.command == Command::Find));
            assert!(matches!(&view.entries[3], Entry::Item(i) if i.command == Command::SpellingGrammar));
            assert_eq!(view.entries[4], Entry::Separator);
            assert!(matches!(&view.entries[5], Entry::Item(i) if i.command == Command::DocumentHistory));
        }
        for c in [Command::CountCharacters, Command::CountPages, Command::CountWords] {
            assert!(!keeps_menu_open(c));
        }
    }

    #[test]
    fn find_is_in_the_view_menu_with_cmd_f_and_needs_a_document() {
        for (state, on) in [(OPEN, true), (NONE, false)] {
            let view = &menus(state)[4];
            let find = items(view).into_iter().find(|i| i.command == Command::Find).unwrap();
            assert_eq!((find.label, find.shortcut, find.enabled, find.checked), ("menu.find", Some("cmd-f"), on, false));
        }
        assert!(!keeps_menu_open(Command::Find));
    }

    #[test]
    fn history_commands_work_with_a_document() {
        let m = menus(OPEN);
        assert!(find(&m, Command::DocumentHistory).enabled);
        assert!(find(&m, Command::Undo).enabled);
        assert!(find(&m, Command::Redo).enabled);
    }

    #[test]
    fn add_comment_is_in_the_edit_menu_and_needs_a_selection() {
        let m = menus(OPEN);
        assert!(items(&m[2]).iter().any(|i| i.command == Command::AddComment));
        assert!(!find(&m, Command::AddComment).enabled);
        let selected = State { document_open: true, format: Format { selection: true, ..OPEN.format } };
        assert!(find(&menus(selected), Command::AddComment).enabled);
        let no_document = State { document_open: false, format: Format { selection: true, ..NONE.format } };
        assert!(!find(&menus(no_document), Command::AddComment).enabled);
    }

    #[test]
    fn extract_to_bubble_is_last_in_the_edit_menu_without_a_shortcut_and_needs_a_selection() {
        let m = menus(OPEN);
        let last = items(&m[2]).into_iter().last().unwrap();
        assert_eq!((last.label, last.command, last.shortcut), ("menu.extract", Command::ExtractToBubble, None));
        assert!(!find(&m, Command::ExtractToBubble).enabled);
        let selected = State { document_open: true, format: Format { selection: true, ..OPEN.format } };
        assert!(find(&menus(selected), Command::ExtractToBubble).enabled);
        let no_document = State { document_open: false, format: Format { selection: true, ..NONE.format } };
        assert!(!find(&menus(no_document), Command::ExtractToBubble).enabled);
        // A comment at the caret does not make it available.
        let caret = State { document_open: true, format: Format { in_comment: true, ..OPEN.format } };
        assert!(!find(&menus(caret), Command::ExtractToBubble).enabled);
    }

    #[test]
    fn the_context_menu_has_extract_to_bubble_after_add_comment_that_needs_a_selection() {
        let find_extract = |sel: bool| {
            let state = State { document_open: true, format: Format { selection: sel, ..OPEN.format } };
            let all = context(sel, true, state);
            assert_eq!(all[all.len() - 2].command, Command::AddComment);
            let last = all.last().unwrap();
            assert_eq!(last.command, Command::ExtractToBubble);
            last.enabled
        };
        assert!(find_extract(true));
        assert!(!find_extract(false));
    }

    #[test]
    fn reply_and_resolve_are_in_the_edit_menu_without_shortcuts_and_need_a_comment_at_the_caret() {
        let m = menus(OPEN);
        let edit: Vec<_> = items(&m[2]).iter().map(|i| (i.label, i.command, i.shortcut)).collect();
        assert_eq!(
            edit[edit.len() - 3..edit.len() - 1],
            [
                ("comments.reply_menu", Command::ReplyToComment, None),
                ("comments.resolve_menu", Command::ResolveComment, None),
            ]
        );
        for c in [Command::ReplyToComment, Command::ResolveComment] {
            assert!(!find(&m, c).enabled, "{c:?}");
            let inside = State { document_open: true, format: Format { in_comment: true, ..OPEN.format } };
            assert!(find(&menus(inside), c).enabled, "{c:?}");
            let no_document = State { document_open: false, format: Format { in_comment: true, ..NONE.format } };
            assert!(!find(&menus(no_document), c).enabled, "{c:?}");
        }
        // A comment does not need a selection, and Add Comment does not need a comment.
        let caret = State { document_open: true, format: Format { in_comment: true, selection: false, ..OPEN.format } };
        assert!(!find(&menus(caret), Command::AddComment).enabled);
    }

    #[test]
    fn editing_items_work_with_a_document() {
        let m = menus(OPEN);
        for c in [
            Command::Cut,
            Command::Copy,
            Command::Paste,
            Command::SelectAll,
            Command::RevealCodes,
            Command::Sources,
            Command::Close,
            Command::Minimize,
            Command::Zoom,
        ] {
            assert!(find(&m, c).enabled, "{c:?}");
        }
    }

    #[test]
    fn document_items_are_disabled_without_a_document_and_about_and_quit_stay() {
        let m = menus(NONE);
        for i in m.iter().flat_map(items) {
            assert_eq!(i.enabled, matches!(i.command, Command::About | Command::Quit), "{:?}", i.command);
        }
    }

    #[test]
    fn the_window_menu_has_minimize_and_zoom_and_file_has_close() {
        let m = menus(OPEN);
        let window: Vec<_> = items(&m[5]).iter().map(|i| i.label).collect();
        assert_eq!(window, vec!["window.minimize", "window.zoom"]);
        assert!(items(&m[1]).iter().any(|i| i.command == Command::Close));
    }

    #[test]
    fn label_keys_lists_submenus_too() {
        let keys = label_keys(&menus(OPEN));
        assert!(keys.contains(&"file.open_recent"));
        assert!(keys.contains(&"menu.reveal_codes"));
    }

    fn format_items(state: State) -> Vec<Item> {
        items(&menus(state)[3]).into_iter().cloned().collect()
    }

    #[test]
    fn the_format_menu_has_the_nine_entries_in_order() {
        let m = menus(OPEN);
        assert_eq!(m[3].label, "menu.format");
        let entries: Vec<_> = m[3]
            .entries
            .iter()
            .map(|e| match e {
                Entry::Item(i) => (i.label, i.shortcut),
                Entry::Separator => ("", None),
                Entry::Submenu(_) => panic!("no submenu"),
            })
            .collect();
        assert_eq!(
            entries,
            vec![
                ("menu.bold", Some("cmd-b")),
                ("menu.italic", Some("cmd-i")),
                ("", None),
                ("menu.heading_1", Some("cmd-alt-1")),
                ("menu.heading_2", Some("cmd-alt-2")),
                ("menu.heading_3", Some("cmd-alt-3")),
                ("menu.text", Some("cmd-alt-0")),
                ("", None),
                ("menu.bulleted_list", None),
                ("menu.numbered_list", None),
            ]
        );
    }

    #[test]
    fn format_items_follow_the_format_state() {
        let state = State { document_open: true, format: Format { enabled: true, bold: true, italic: false, heading: Some(2), list: Some(ListKind::None), selection: false, in_comment: false, proofing: false } };
        let checked: Vec<_> = format_items(state).iter().filter(|i| i.checked).map(|i| i.command).collect();
        assert_eq!(checked, vec![Command::Bold, Command::Heading(2)]);
        assert!(format_items(state).iter().all(|i| i.enabled));
    }

    #[test]
    fn body_text_is_checked_for_level_zero_and_nothing_for_mixed_lines() {
        let mut state = OPEN;
        let checked = |s: State| format_items(s).iter().filter(|i| i.checked).map(|i| i.command).collect::<Vec<_>>();
        assert_eq!(checked(state), vec![Command::BodyText]);
        state.format.heading = None;
        assert!(checked(state).is_empty());
    }

    #[test]
    fn format_items_are_disabled_and_unchecked_while_codes_are_revealed() {
        let state = State { document_open: true, format: Format { enabled: false, bold: true, italic: true, heading: Some(1), list: Some(ListKind::None), selection: false, in_comment: false, proofing: false } };
        for i in format_items(state) {
            assert!(!i.enabled && !i.checked, "{:?}", i.command);
        }
        // Other document items stay on.
        assert!(menus(state).iter().flat_map(items).any(|i| i.command == Command::Paste && i.enabled));
    }

    #[test]
    fn format_items_are_disabled_without_a_document() {
        for i in format_items(NONE) {
            assert!(!i.enabled && !i.checked, "{:?}", i.command);
        }
    }

    fn context(has_selection: bool, clipboard_has_text: bool, state: State) -> Vec<Item> {
        context_menu(ContextState { state, has_selection, clipboard_has_text })
            .into_iter()
            .filter_map(|e| match e {
                Entry::Item(i) => Some(i),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_context_menu_has_the_expected_order() {
        let entries = context_menu(ContextState { state: OPEN, has_selection: true, clipboard_has_text: true });
        let labels: Vec<_> = entries
            .iter()
            .map(|e| match e {
                Entry::Item(i) => i.label,
                _ => "",
            })
            .collect();
        assert_eq!(
            labels,
            vec![
                "menu.bold", "menu.italic", "", "menu.heading_1", "menu.heading_2", "menu.heading_3", "menu.text", "",
                "menu.bulleted_list", "menu.numbered_list", "", "edit.cut", "edit.copy", "edit.paste", "", "comments.add", "menu.extract"
            ]
        );
    }

    #[test]
    fn cut_and_copy_need_a_selection_and_paste_needs_text() {
        let enabled = |sel, clip| -> Vec<bool> {
            context(sel, clip, OPEN).iter().filter(|i| matches!(i.command, Command::Cut | Command::Copy | Command::Paste)).map(|i| i.enabled).collect()
        };
        assert_eq!(enabled(false, false), vec![false, false, false]);
        assert_eq!(enabled(true, false), vec![true, true, false]);
        assert_eq!(enabled(false, true), vec![false, false, true]);
    }

    #[test]
    fn the_context_menu_has_add_comment_that_needs_a_selection() {
        let find_add = |sel: bool| {
            let state = State { document_open: true, format: Format { selection: sel, ..OPEN.format } };
            context(sel, true, state).into_iter().find(|i| i.command == Command::AddComment).unwrap().enabled
        };
        assert!(find_add(true));
        assert!(!find_add(false));
    }

    #[test]
    fn the_context_menu_checks_the_current_style() {
        let state = State { document_open: true, format: Format { enabled: true, bold: true, italic: false, heading: Some(2), list: Some(ListKind::None), selection: false, in_comment: false, proofing: false } };
        let checked: Vec<_> = context(true, true, state).iter().filter(|i| i.checked).map(|i| i.command).collect();
        assert_eq!(checked, vec![Command::Bold, Command::Heading(2)]);
    }

    #[test]
    fn style_items_are_disabled_while_codes_are_revealed_but_clipboard_items_stay() {
        let state = State { document_open: true, format: Format { enabled: false, bold: true, italic: true, heading: Some(1), list: Some(ListKind::None), selection: false, in_comment: false, proofing: false } };
        for i in context(true, true, state) {
            // Add Comment and Extract to Bubble need a selection in the state, which this one lacks.
            let style = matches!(i.command, Command::Bold | Command::Italic | Command::Heading(_) | Command::BodyText | Command::BulletedList | Command::NumberedList | Command::AddComment | Command::ExtractToBubble);
            assert_eq!(i.enabled, !style, "{:?}", i.command);
            assert!(!i.checked || !style);
        }
    }

    fn list_state(list: Option<ListKind>) -> State {
        State { document_open: true, format: Format { list, ..OPEN.format } }
    }

    #[test]
    fn the_list_items_are_checked_for_their_kind_only() {
        let checked = |s: State| format_items(s).iter().filter(|i| i.checked).map(|i| i.command).collect::<Vec<_>>();
        assert_eq!(checked(list_state(Some(ListKind::Bullet))), vec![Command::BodyText, Command::BulletedList]);
        assert_eq!(checked(list_state(Some(ListKind::Number))), vec![Command::BodyText, Command::NumberedList]);
        assert_eq!(checked(list_state(Some(ListKind::None))), vec![Command::BodyText]);
        assert_eq!(checked(list_state(None)), vec![Command::BodyText]);
    }

    #[test]
    fn the_list_items_follow_the_format_enabled_flag_in_both_menus() {
        let off = State { document_open: true, format: Format { enabled: false, list: Some(ListKind::Bullet), ..OPEN.format } };
        for i in format_items(off).iter().filter(|i| matches!(i.command, Command::BulletedList | Command::NumberedList)) {
            assert!(!i.enabled && !i.checked, "{:?}", i.command);
        }
        let on = context(true, true, list_state(Some(ListKind::Number)));
        let lists: Vec<_> = on.iter().filter(|i| matches!(i.command, Command::BulletedList | Command::NumberedList)).map(|i| (i.command, i.enabled, i.checked)).collect();
        assert_eq!(lists, vec![(Command::BulletedList, true, false), (Command::NumberedList, true, true)]);
    }
}
