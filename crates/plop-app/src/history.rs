use super::*;
use history_popup::HistoryPopup;
use plop_store::HistoryRevision;

impl Root {
    // End the current burst and drain outstanding edits before changing the head.
    // A failed write must leave the only copy of the new text in the editor.
    fn with_history<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce(&mut Store) -> plop_store::Result<T> + Send + 'static,
    ) -> Option<T> {
        self.burst = None;
        if !self.flush(cx) {
            return None;
        }
        match self.writer.as_ref()?.history(work) {
            Ok(value) => Some(value),
            Err(error) => {
                self.status = Some(problem_status("history.failed", &self.package, &error));
                cx.notify();
                None
            }
        }
    }

    pub(super) fn show_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((rows, current)) =
            self.with_history(cx, |store| Ok((store.history_summary()?, store.history_head()?.id)))
        else {
            return;
        };
        self.resolved = None;
        self.bubbled_popup = None;
        let popup = HistoryPopup::new(rows, current, cx.focus_handle());
        window.focus(&popup.focus, cx);
        self.history = Some(popup);
        cx.notify();
    }

    pub(super) fn close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history = None;
        window.focus(&self.editor.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn checkpoint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.with_history(cx, Store::checkpoint).is_some() && self.history.is_some() {
            self.show_history(window, cx);
        }
    }

    pub(super) fn restore_history(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(move |store| store.checkout_revision(id).map(Some), window, cx);
    }

    pub(super) fn navigate(
        &mut self,
        work: impl FnOnce(&mut Store) -> plop_store::Result<Option<HistoryRevision>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Some(revision)) = self.with_history(cx, work) else {
            return;
        };
        if let Some(panel) = &mut self.history {
            panel.current = revision.id;
            panel.scroll_to_current();
        }
        self.editor.update(cx, |editor, cx| {
            editor.restore(&revision.text, window, cx);
            editor.resend_anchors(cx);
        });
        self.sync_comments(cx);
        self.refresh_find(cx);
        self.proof_changed(cx);
        self.last_search = None;
        self.schedule_search(Duration::ZERO, cx);
        cx.notify();
    }
}

#[cfg(all(test, feature = "snapshot"))]
#[test]
fn typing_checkpoint_undo_branch_and_browse_in_the_document() {
    use gpui::{TestAppContext, VisualTestContext};

    let dir = tempfile::tempdir().unwrap();
    let package = dir.path().join("History.plop");
    let store = Store::create(&package).unwrap();
    let mut cx = TestAppContext::single();
    cx.update(|cx| {
        cx.set_global(Documents(Vec::new()));
        cx.set_global(SharedModel(Model::load_in_background(None)));
        cx.bind_keys(editor::key_bindings());
        bind_menu_shortcuts(cx);
    });
    let window = cx.add_window(|window, cx| {
        // Attach the writer after construction to keep the indexer out of this test.
        let start = Start {
            store: None,
            package: package.clone(),
            text: String::new(),
            status: None,
        };
        let mut root = Root::new(window, Wanted::Prepared(start), cx);
        root.writer = Some(Writer::start(store));
        root
    });
    let mut view = VisualTestContext::from_window(window.into(), &cx);
    let raw = |cx: &mut TestAppContext| {
        window
            .update(cx, |root, _, cx| root.editor.read(cx).raw().to_owned())
            .unwrap()
    };
    view.simulate_keystrokes("a b cmd-s c d cmd-z");
    assert_eq!(raw(&mut cx), "ab");
    view.simulate_keystrokes("cmd-shift-z");
    assert_eq!(raw(&mut cx), "abcd");
    view.simulate_keystrokes("cmd-z x");
    view.dispatch_action(DocumentHistory);
    assert_eq!(raw(&mut cx), "abx");
    view.simulate_keystrokes("down");
    assert_eq!(raw(&mut cx), "abcd");
    view.simulate_keystrokes("escape");
    let reopened = Store::open(&package).unwrap();
    assert_eq!(reopened.load_text().unwrap(), "abcd");
    let rows = reopened.history_summary().unwrap();
    assert_eq!(rows.len(), 4);
    assert!(rows[1].checkpoint);
    assert_eq!(rows[2].parent_id, rows[3].parent_id);

    view.simulate_keystrokes("cmd-a cmd-b");
    assert_eq!(raw(&mut cx), "<Bold>abcd</Bold>");
    view.simulate_keystrokes("cmd-z");
    assert_eq!(raw(&mut cx), "abcd");
    view.simulate_keystrokes("cmd-shift-z");
    assert_eq!(reopened.load_text().unwrap(), "<Bold>abcd</Bold>");

    // A period finishes its own sentence even when typing continues immediately.
    view.simulate_keystrokes("cmd-z cmd-a backspace a b . space c d .");
    assert_eq!(raw(&mut cx), "ab. cd.");
    view.simulate_keystrokes("cmd-z");
    assert_eq!(raw(&mut cx), "ab.");
    view.simulate_keystrokes("cmd-z");
    assert_eq!(raw(&mut cx), "");
    view.simulate_keystrokes("cmd-shift-z cmd-shift-z");
    assert_eq!(reopened.load_text().unwrap(), "ab. cd.");
}
