//! Reads refused by backup, restore or update maintenance run again by
//! themselves once it ends. Every refused read result arms the one wait, even
//! when its message repeats, and its end runs the manual 다시 시도 once: all
//! the reads are local, so rereading some that did not fail costs little. A
//! refusal that arrives while that runs arms it again, which resolves at once
//! when maintenance is over: at most one more refresh. Refused writes
//! (settings changes, 관심 표시) are never made again.

use super::MainWindow;
use crate::{backend::Backend, reader::is_maintenance};
use gpui_kit::*;

impl MainWindow {
    /// Called for each read result that maintenance refused: the window's
    /// settings, context and status reads, and 오늘's picks and week.
    pub(super) fn retry_after_maintenance(&mut self, cx: &mut Context<Self>) {
        if self.maintenance_end.is_some() {
            return;
        }
        let ended = cx.global::<Backend>().app.maintenance_ended();
        self.maintenance_end = Some(cx.spawn(async move |this, cx| {
            ended.await;
            let _ = this.update(cx, |this, cx| {
                this.maintenance_end = None;
                let settings = this
                    .error
                    .as_ref()
                    .is_some_and(|error| error.read && is_maintenance(&error.message));
                if settings {
                    // The banner's 다시 시도: a loaded snapshot rereads the
                    // context and 오늘 too.
                    this.load(None, cx);
                } else {
                    // 오늘's 다시 시도.
                    this.refresh_context(cx);
                }
            });
        }));
    }
}
