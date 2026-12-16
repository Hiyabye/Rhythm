//! Reads refused by backup, restore or update maintenance run again by
//! themselves once it ends. Each refused result arms the one wait, so a
//! refusal that repeats the same message still arms it; the end retries only
//! the reads that still show a refusal, once each. Refused writes are left to
//! the person.

use super::MainWindow;
use crate::{backend::Backend, nav::Page, reader::is_maintenance};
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
            let _ = this.update(cx, |this, cx| this.after_maintenance(cx));
        }));
    }

    fn after_maintenance(&mut self, cx: &mut Context<Self>) {
        self.maintenance_end = None;
        let settings = self
            .error
            .as_ref()
            .is_some_and(|error| error.read && is_maintenance(&error.message));
        if settings {
            // A loaded snapshot rereads the context and 오늘 as well.
            self.load(None, cx);
            return;
        }
        if self.context_error.as_deref().is_some_and(is_maintenance) {
            // The context read reads the status too. 오늘's reads wait for
            // its result, which may report a finished sync that rereads them.
            self.today_after_context = true;
            self.read_context(cx);
            return;
        }
        if self.status_error.as_deref().is_some_and(is_maintenance) {
            self.read_status(cx);
        }
        self.retry_today(cx);
    }

    /// Runs 오늘's refused reads again, while it is the page.
    pub(super) fn retry_today(&self, cx: &mut Context<Self>) {
        if self.page != Page::Today {
            return;
        }
        if let Some((today, _)) = &self.today {
            today.update(cx, |today, cx| today.retry_refused(cx));
        }
    }
}
