//! The signed notice feed of the `sogang_notices` extension (공지 피드 in the
//! 게시판 pane); the sync itself is [`crate::feed`].

use super::App;
use crate::{
    extensions::NOTICES,
    feed::transport::HttpsTransport,
    operation_gate::EXITING,
    storage::{feed::FeedStatus, with_store},
};
use std::{future::Future, sync::atomic::Ordering, task::Poll};

const OFF: &str = "서강대학교 공지 기능이 꺼져 있습니다.";

pub struct Feed<'a>(pub(super) &'a App);

impl Feed<'_> {
    /// The feed's age, how the last sync ended and the boards the server keeps
    /// failing on.
    pub async fn status(&self) -> Result<FeedStatus, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::FeedStatus)?;
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        if !with_store(&app.store, |s| s.enabled(NOTICES))? {
            return Err(OFF.into());
        }
        app.feed.status(&app.store)
    }

    /// 지금 받기: syncs now, or waits for the sync already running.
    pub async fn sync(&self) -> Result<FeedStatus, String> {
        #[cfg(any(test, feature = "test-support"))]
        self.0.test_call(super::TestCall::FeedSync)?;
        let app = self.0;
        let _lease = app.operation_gate.shared().await?;
        let exiting = || app.maintenance_shutdown.load(Ordering::Acquire);
        if exiting() {
            return Err(EXITING.into());
        }
        if !with_store(&app.store, |s| s.enabled(NOTICES))? {
            return Err(OFF.into());
        }
        let transport = HttpsTransport::new(app.user_agent);
        let mut run = std::pin::pin!(app.feed.run(&app.store, &app.data_root, &transport));
        // The first poll takes the feed's job slot before any await. Exit sets
        // its flag before it cancels that slot, so a sync that took the slot
        // after exit's cancellation sees the flag here and is cancelled too.
        let started = std::future::poll_fn(|cx| Poll::Ready(run.as_mut().poll(cx))).await;
        let ran = match started {
            Poll::Ready(ran) => ran?,
            Poll::Pending => {
                if exiting() {
                    app.feed.cancel();
                }
                run.await?
            }
        };
        if !ran {
            app.feed.wait().await;
        }
        app.feed.status(&app.store)
    }
}
