//! What to do when the Dock icon is clicked while the app is already running.
//! The decision is made from the app's own record of document windows, not from
//! macOS's idea of visible windows, which the bubble and decoration windows
//! can skew.

/// What the app knows about one open document window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DocumentWindow {
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReopenAction {
    /// Open one new blank document.
    OpenBlank,
    /// Bring the minimized document at this index back.
    Restore(usize),
    /// Bring the visible document at this index forward.
    Focus(usize),
    /// A document is already on its way.
    Nothing,
}

/// `opening` is true while a document window has been asked for but is not yet
/// in the record, so quick repeated clicks do not each open a blank.
pub fn reopen_action(documents: &[DocumentWindow], opening: bool) -> ReopenAction {
    if let Some(i) = documents.iter().position(|d| !d.minimized) {
        return ReopenAction::Focus(i);
    }
    if !documents.is_empty() {
        return ReopenAction::Restore(0);
    }
    if opening {
        ReopenAction::Nothing
    } else {
        ReopenAction::OpenBlank
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: DocumentWindow = DocumentWindow { minimized: false };
    const HIDDEN: DocumentWindow = DocumentWindow { minimized: true };

    #[test]
    fn no_document_opens_a_blank() {
        assert_eq!(reopen_action(&[], false), ReopenAction::OpenBlank);
    }

    #[test]
    fn a_document_on_its_way_is_not_doubled() {
        assert_eq!(reopen_action(&[], true), ReopenAction::Nothing);
    }

    #[test]
    fn minimized_document_is_restored_not_replaced() {
        assert_eq!(reopen_action(&[HIDDEN], false), ReopenAction::Restore(0));
    }

    #[test]
    fn visible_document_is_brought_forward() {
        assert_eq!(reopen_action(&[HIDDEN, SHOWN], false), ReopenAction::Focus(1));
        assert_eq!(reopen_action(&[SHOWN], true), ReopenAction::Focus(0));
    }
}
