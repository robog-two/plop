//! The File menu's Export items: asks where to save, writes away from the
//! interface thread and reports a problem in the status line. The document and
//! its save state are only read.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{Context, EntityId};
use plop_app::export::file::{export, suggested_name, Kind};
use plop_app::session;
use plop_app::strings::t;

use crate::Root;

/// The problem each window's last export reported, so that an export that
/// works can take it away again.
#[derive(Default)]
struct Problems(HashMap<EntityId, String>);
impl gpui::Global for Problems {}

impl Root {
    pub(crate) fn export(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let documents = home.join("Documents");
        let folder = match self.package.parent() {
            Some(parent) if !session::is_untitled(&self.package, &self.support) => parent.to_path_buf(),
            _ if documents.is_dir() => documents,
            _ => home,
        };
        // Taken now, so it is this document even if the window changes while
        // the panel is open.
        let raw = self.editor.read(cx).raw().to_string();
        let answer = cx.prompt_for_new_path(&folder, Some(&suggested_name(&self.title(), kind)));
        cx.spawn(async move |this, cx| {
            let result = match answer.await {
                Ok(Ok(Some(path))) => cx.background_executor().spawn(async move { export(&raw, &path, kind) }).await,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(_)) => Err(t("save.panel_failed")),
            };
            this.update(cx, |this, cx| this.export_done(result, cx)).ok();
        })
        .detach();
    }

    /// Says a count of the front document in the status line.
    pub(crate) fn show_count(&mut self, say: fn(usize) -> String, count: impl FnOnce(&str) -> usize, cx: &mut Context<Self>) {
        let n = count(self.editor.read(cx).raw());
        let text = say(n);
        let notice = plop_app::count::CountNotice::new(&text, crate::bubbles::epoch_ms());
        let since = notice.since();
        self.status = Some(text);
        self.count_notice = Some(notice);
        self.save_failed = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(plop_app::count::NOTICE_MS as u64)).await;
            this.update(cx, |this, cx| {
                // A newer count has its own timer.
                if this.count_notice.as_ref().is_some_and(|n| n.since() == since) {
                    this.clear_count(false, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn export_done(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        let id = self.id;
        let earlier = cx.default_global::<Problems>().0.remove(&id);
        match result {
            Ok(()) => {
                if earlier.is_some() && self.status == earlier {
                    self.status = None;
                    self.save_failed = false;
                }
            }
            Err(problem) => {
                cx.default_global::<Problems>().0.insert(id, problem.clone());
                self.status = Some(problem);
                // Like a save problem, it goes away with the next good save.
                self.save_failed = true;
            }
        }
        cx.notify();
    }
}
