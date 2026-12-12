//! The menu bar as plain data. The macOS menu bar is built from it, and a
//! window menu on other platforms could be built from the same data.
//! Labels are keys into strings/en.toml.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Command {
    Quit,
    Close,
    Minimize,
    Zoom,
    Save,
    Open,
    Export,
    Sources,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    RevealCodes,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    /// Key of the label in the strings file.
    pub label: &'static str,
    pub command: Command,
    /// Keystroke in GPUI's notation, such as "cmd-s".
    pub shortcut: Option<&'static str>,
    pub enabled: bool,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub document_open: bool,
}

/// Commands the prototype does not do yet. They are shown disabled.
fn implemented(command: Command) -> bool {
    !matches!(command, Command::Save | Command::Open | Command::Export | Command::Undo | Command::Redo)
}

/// Commands that act on the front document.
fn needs_document(command: Command) -> bool {
    !matches!(command, Command::Quit)
}

fn item(label: &'static str, command: Command, shortcut: Option<&'static str>, state: State) -> Entry {
    let enabled = implemented(command) && (state.document_open || !needs_document(command));
    Entry::Item(Item { label, command, shortcut, enabled })
}

pub fn menus(state: State) -> Vec<Menu> {
    vec![
        Menu {
            label: "app.name",
            enabled: true,
            entries: vec![item("menu.quit", Command::Quit, Some("cmd-q"), state)],
        },
        Menu {
            label: "menu.file",
            enabled: true,
            entries: vec![
                item("file.save", Command::Save, Some("cmd-s"), state),
                item("file.open", Command::Open, Some("cmd-o"), state),
                item("file.export", Command::Export, None, state),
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
                item("edit.cut", Command::Cut, Some("cmd-x"), state),
                item("edit.copy", Command::Copy, Some("cmd-c"), state),
                item("edit.paste", Command::Paste, Some("cmd-v"), state),
                item("edit.select_all", Command::SelectAll, Some("cmd-a"), state),
            ],
        },
        Menu {
            label: "menu.view",
            enabled: true,
            entries: vec![item("menu.reveal_codes", Command::RevealCodes, Some("cmd-shift-r"), state)],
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
    use super::*;
    use std::collections::HashSet;

    const OPEN: State = State { document_open: true };
    const NONE: State = State { document_open: false };

    fn find(menus: &[Menu], command: Command) -> Item {
        menus.iter().flat_map(items).find(|i| i.command == command).cloned().unwrap()
    }

    #[test]
    fn the_top_level_order_is_app_file_edit_view_window() {
        let labels: Vec<_> = menus(OPEN).iter().map(|m| m.label).collect();
        assert_eq!(labels, vec!["app.name", "menu.file", "menu.edit", "menu.view", "menu.window"]);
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
        assert_eq!(labels, vec!["file.save", "file.open", "file.export", "file.open_recent", "file.sources", "file.close"]);
    }

    #[test]
    fn the_edit_menu_has_the_standard_items() {
        let labels: Vec<_> = items(&menus(OPEN)[2]).iter().map(|i| i.label).collect();
        assert_eq!(labels, vec!["edit.undo", "edit.redo", "edit.cut", "edit.copy", "edit.paste", "edit.select_all"]);
    }

    #[test]
    fn standard_shortcuts_are_used() {
        let m = menus(OPEN);
        for (command, key) in [
            (Command::Save, "cmd-s"),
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
        assert_eq!(commands.len(), unique.len());
        assert_eq!(commands.len(), 15);
    }

    #[test]
    fn only_sources_works_among_the_file_items() {
        let m = menus(OPEN);
        assert!(find(&m, Command::Sources).enabled);
        for c in [Command::Save, Command::Open, Command::Export] {
            assert!(!find(&m, c).enabled, "{c:?}");
        }
        let open_recent = match &m[1].entries[4] {
            Entry::Submenu(menu) => menu.clone(),
            other => panic!("{other:?}"),
        };
        assert!(!open_recent.enabled);
    }

    #[test]
    fn undo_and_redo_are_shown_disabled() {
        let m = menus(OPEN);
        assert!(!find(&m, Command::Undo).enabled);
        assert!(!find(&m, Command::Redo).enabled);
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
    fn document_items_are_disabled_without_a_document_and_quit_stays() {
        let m = menus(NONE);
        for i in m.iter().flat_map(items) {
            assert_eq!(i.enabled, i.command == Command::Quit, "{:?}", i.command);
        }
    }

    #[test]
    fn the_window_menu_has_minimize_and_zoom_and_file_has_close() {
        let m = menus(OPEN);
        let window: Vec<_> = items(&m[4]).iter().map(|i| i.label).collect();
        assert_eq!(window, vec!["window.minimize", "window.zoom"]);
        assert!(items(&m[1]).iter().any(|i| i.command == Command::Close));
    }

    #[test]
    fn label_keys_lists_submenus_too() {
        let keys = label_keys(&menus(OPEN));
        assert!(keys.contains(&"file.open_recent"));
        assert!(keys.contains(&"menu.reveal_codes"));
    }
}
