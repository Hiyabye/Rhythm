//! The settings panes the window owns while they are open, and their
//! save notices.

use super::MainWindow;
use crate::studium::settings::{PaneEvent as StudiumSettingsEvent, StudiumSettingsPane};
use crate::{
    nav::{Page, Pane, Route},
    settings::{
        ai::{self, AiPane},
        boards::{BoardsEvent, SourcesPane},
        feed::{FeedEvent, FeedPane},
        mail::{self as mail_pane, MailPane},
        personalization::{self, PersonalizationPane},
        proactive::{PaneEvent, Part, ProactivePane},
    },
};
use gpui_kit::*;
use rhythm_core::extensions;

/// 게시판 (공지 피드 and the boards of `sogang_notices`) or 사이버캠퍼스
/// (the boards of `cybercampus`), made when the pane opens.
pub(crate) struct BoardPanes {
    pane: Pane,
    pub(crate) feed: Option<Entity<FeedPane>>,
    pub(crate) sources: Entity<SourcesPane>,
    /// The Cybercampus pane's 자동 확인 section while `proactive` is on
    /// (#742 C5).
    pub(crate) sync: Option<(Entity<ProactivePane>, Subscription)>,
    _subscriptions: Vec<Subscription>,
}

/// 알림·백그라운드's background and notifications parts.
pub(crate) struct ProactivePanes {
    pub(crate) background: Entity<ProactivePane>,
    pub(crate) notifications: Entity<ProactivePane>,
    _subscriptions: Vec<Subscription>,
}

impl MainWindow {
    /// Makes 알림·백그라운드's parts when the pane opens, drops them when it
    /// closes, and hands them the clock setting.
    pub(super) fn sync_proactive(&mut self, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Notifications)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.proactive = None;
            return;
        }
        let clock = self.clock();
        let panes = self.proactive.get_or_insert_with(|| {
            let [background, notifications] = [Part::Background, Part::Notifications]
                .map(|part| cx.new(|cx| ProactivePane::new(part, false, clock, cx)));
            let subscriptions = [&background, &notifications]
                .into_iter()
                .map(|pane| {
                    cx.subscribe(pane, |this, _, event: &PaneEvent, cx| {
                        this.proactive_event(event, cx)
                    })
                })
                .collect();
            ProactivePanes {
                background,
                notifications,
                _subscriptions: subscriptions,
            }
        });
        let (background, notifications) = (panes.background.clone(), panes.notifications.clone());
        for pane in [&background, &notifications] {
            pane.update(cx, |pane, cx| pane.set_clock(clock, cx));
        }
    }

    pub(crate) fn proactive_panes(&self) -> Option<&ProactivePanes> {
        self.proactive.as_ref()
    }

    /// Makes 개인화 when its pane opens and drops it when it closes.
    pub(super) fn sync_personalization(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Personalization)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.personalization = None;
            return;
        }
        if self.personalization.is_none() {
            let pane = cx.new(|cx| PersonalizationPane::new(false, window, cx));
            let subscription = cx.subscribe(&pane, |this, _, event, cx| {
                this.personalization_event(event, cx)
            });
            self.personalization = Some((pane, subscription));
        }
    }

    pub(crate) fn personalization_pane(&self) -> Option<&Entity<PersonalizationPane>> {
        self.personalization.as_ref().map(|(pane, _)| pane)
    }

    /// Whether a pane's save notice shows: its settings page is open, or
    /// the setup flow, which holds the only panes alive while it shows.
    fn shows_notice_of(&self, page: Page) -> bool {
        self.setup.is_some() || (self.page == page && self.reader.is_none())
    }

    pub(crate) fn personalization_event(
        &mut self,
        event: &personalization::PaneEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            personalization::PaneEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Personalization)) {
                    self.set_notice(notice.clone());
                }
            }
        }
        cx.notify();
    }

    /// Makes AI when its pane opens and drops it when it closes.
    pub(super) fn sync_ai(&mut self, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Ai)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.ai = None;
            return;
        }
        if self.ai.is_none() {
            let pane = cx.new(AiPane::new);
            let subscription = cx.subscribe(&pane, |this, _, event, cx| this.ai_event(event, cx));
            self.ai = Some((pane, subscription));
        }
    }

    pub(crate) fn ai_pane(&self) -> Option<&Entity<AiPane>> {
        self.ai.as_ref().map(|(pane, _)| pane)
    }

    /// Makes 메일 when its pane opens, drops it when it closes, and hands it
    /// the clock setting.
    pub(super) fn sync_mail_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Mail)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.mail_pane = None;
            return;
        }
        let clock = self.clock();
        let (pane, _) = self.mail_pane.get_or_insert_with(|| {
            let pane = cx.new(|cx| MailPane::new(clock, window, cx));
            let subscription = cx.subscribe(&pane, |this, _, event, cx| {
                match event {
                    mail_pane::PaneEvent::Notice(notice) => {
                        if this.shows_notice_of(Page::Settings(Pane::Mail)) {
                            this.set_notice(notice.clone());
                        }
                    }
                    mail_pane::PaneEvent::Added => {
                        if this.shows_notice_of(Page::Settings(Pane::Mail)) {
                            this.set_notice(Some(mail_pane::ADDED.into()));
                            this.notice_action = Some(super::NoticeAction::Mail);
                        }
                    }
                    mail_pane::PaneEvent::Open(pane) => this.open_settings(*pane, cx),
                }
                cx.notify();
            });
            (pane, subscription)
        });
        pane.update(cx, |pane, cx| pane.set_clock(clock, cx));
    }

    pub(crate) fn mail_pane(&self) -> Option<&Entity<MailPane>> {
        self.mail_pane.as_ref().map(|(pane, _)| pane)
    }

    /// Makes 설정 › 열람실 when its pane opens, drops it when it closes, and
    /// hands it the clock and the 알림·백그라운드 switch.
    pub(super) fn sync_studium_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.page == Page::Settings(Pane::Studium)
            && self.reader.is_none()
            && self.snapshot.is_some();
        if !open {
            self.studium_settings = None;
            return;
        }
        let clock = self.clock();
        let proactive = self.enabled().contains(&extensions::PROACTIVE);
        if self.studium_settings.is_none() {
            let pane = cx.new(|cx| StudiumSettingsPane::new(clock, proactive, window, cx));
            let subscription = cx.subscribe(&pane, |this, _, event, cx| {
                this.studium_settings_event(event, cx)
            });
            self.studium_settings = Some((pane, subscription));
        }
        if let Some((pane, _)) = &self.studium_settings {
            pane.update(cx, |pane, cx| pane.set_context(clock, proactive, cx));
        }
    }

    pub(crate) fn studium_settings_pane(&self) -> Option<&Entity<StudiumSettingsPane>> {
        self.studium_settings.as_ref().map(|(pane, _)| pane)
    }

    fn studium_settings_event(&mut self, event: &StudiumSettingsEvent, cx: &mut Context<Self>) {
        match event {
            StudiumSettingsEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Studium)) {
                    self.set_notice(Some(SharedString::from(*notice)));
                }
            }
            StudiumSettingsEvent::Open(pane) => self.open_settings(*pane, cx),
            StudiumSettingsEvent::Activation(activation) => self.follow_activation(activation, cx),
        }
        cx.notify();
    }

    /// Builds the 게시판 or 사이버캠퍼스 pane and reads its boards on open,
    /// drops it on close, and hands it the extension switch
    /// and clock setting.
    pub(super) fn sync_boards(&mut self, cx: &mut Context<Self>) {
        let pane = match self.page {
            Page::Settings(pane @ (Pane::Boards | Pane::Cybercampus))
                if self.reader.is_none() && self.snapshot.is_some() =>
            {
                pane
            }
            _ => {
                self.boards = None;
                return;
            }
        };
        if self
            .boards
            .as_ref()
            .is_some_and(|boards| boards.pane != pane)
        {
            self.boards = None;
        }
        let extension = match pane {
            Pane::Boards => extensions::NOTICES,
            _ => extensions::CYBERCAMPUS,
        };
        let enabled = self.enabled().contains(&extension);
        let clock = self.clock();
        let boards = self.boards.get_or_insert_with(|| {
            let sources = cx.new(|cx| SourcesPane::new(extension, enabled, clock, cx));
            let mut subscriptions = vec![cx.subscribe(&sources, move |this, _, event, cx| {
                this.boards_event(pane, event, cx)
            })];
            let feed = (pane == Pane::Boards).then(|| {
                let feed = cx.new(|cx| FeedPane::new(enabled, clock, cx));
                subscriptions.push(cx.subscribe(&feed, |this, _, event, cx| match event {
                    FeedEvent::Synced => this.refresh_context(cx),
                }));
                feed
            });
            BoardPanes {
                pane,
                feed,
                sources,
                sync: None,
                _subscriptions: subscriptions,
            }
        });
        let (feed, sources) = (boards.feed.clone(), boards.sources.clone());
        sources.update(cx, |sources, cx| sources.set_context(enabled, clock, cx));
        if let Some(feed) = feed {
            feed.update(cx, |feed, cx| feed.set_context(enabled, clock, cx));
        }
        let proactive = self.enabled().contains(&extensions::PROACTIVE);
        let want_sync = pane == Pane::Cybercampus && proactive;
        let Some(boards) = self.boards.as_mut() else {
            return;
        };
        if want_sync && boards.sync.is_none() {
            let sync = cx.new(|cx| ProactivePane::new(Part::Sync, false, clock, cx));
            let subscription = cx.subscribe(&sync, |this, _, event: &PaneEvent, cx| {
                this.sync_event(event, cx)
            });
            boards.sync = Some((sync, subscription));
        } else if !want_sync {
            boards.sync = None;
        }
        if let Some((sync, _)) = &boards.sync {
            sync.update(cx, |sync, cx| sync.set_clock(clock, cx));
        }
    }

    pub(crate) fn board_panes(&self) -> Option<&BoardPanes> {
        self.boards.as_ref()
    }

    pub(crate) fn boards_event(&mut self, pane: Pane, event: &BoardsEvent, cx: &mut Context<Self>) {
        match event {
            BoardsEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(pane)) {
                    self.set_notice(notice.clone());
                }
            }
            // The sidebar lists the subscribed boards and their groups.
            BoardsEvent::Changed => self.refresh_context(cx),
        }
        cx.notify();
    }

    /// The Cybercampus pane's 자동 확인 part: its notice shows only on that
    /// pane, and its activations route as the notifications part's do.
    pub(crate) fn sync_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        match event {
            PaneEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Cybercampus)) {
                    self.set_notice(notice.clone());
                }
            }
            PaneEvent::Open(activation) => self.follow(Route::Notice(activation.clone()), cx),
            PaneEvent::Activation(activation) => self.follow_activation(activation, cx),
        }
        cx.notify();
    }

    fn ai_event(&mut self, event: &ai::PaneEvent, cx: &mut Context<Self>) {
        let ai::PaneEvent::Notice(notice) = event;
        if self.page == Page::Settings(Pane::Ai) && self.reader.is_none() {
            self.set_notice(notice.clone());
        }
        cx.notify();
    }

    pub(crate) fn proactive_event(&mut self, event: &PaneEvent, cx: &mut Context<Self>) {
        match event {
            // Only while the pane shows: a snapshot's click may have just
            // opened the reader in its place.
            PaneEvent::Notice(notice) => {
                if self.shows_notice_of(Page::Settings(Pane::Notifications)) {
                    self.set_notice(notice.clone());
                }
            }
            // As a one-notice notification click opens it.
            PaneEvent::Open(activation) => self.follow(Route::Notice(activation.clone()), cx),
            PaneEvent::Activation(activation) => self.follow_activation(activation, cx),
        }
        cx.notify();
    }
}
