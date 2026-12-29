//! Core events and notification clicks reaching the main window: a click
//! routes to its page once the window can show it (`nav::arrival`).

use super::{open::MainWindowRef, set_update_announcement, updater_configured, MainWindow};
use crate::{
    a11y,
    backend::Backend,
    nav::Pane,
    nav::{self, Arrival, Page, Replay, Route, RoutedClicks},
    studium::StudiumPage,
    theme,
};
use gpui_kit::*;
use rhythm_core::{proactive::NotificationActivation, shell::Event};

/// A notification click that arrived with no main window open. Core asks
/// for the window too, but the click event can come first, so the window
/// that opens next takes it.
pub(super) struct PendingRoute(pub(super) Route);

impl Global for PendingRoute {}

impl Global for RoutedClicks {}

/// Core's one-shot copies of the clicks are read once per launch, by the
/// first main window.
pub(super) struct ActivationsRead;

impl Global for ActivationsRead {}

/// A live seat click supersedes the first window's one-shot fallback.
struct StudiumClickSeen;

impl Global for StudiumClickSeen {}

/// Applies a core event to the app and the open main window.
pub(crate) fn apply_event(event: Event, cx: &mut App) {
    if let Event::UpdateAvailable(info) = event {
        if updater_configured(cx) {
            set_update_announcement(Some(info.clone()), cx);
        }
        crate::settings::update_available(info, cx);
        return;
    }
    if let Event::ThemeChanged(setting) = &event {
        theme::set(setting.clone(), cx);
    }
    crate::studium::mini::apply_event(&event, cx);
    let view = cx
        .try_global::<MainWindowRef>()
        .and_then(|main| main.view.upgrade());
    if !cx.default_global::<RoutedClicks>().fresh(&event) {
        return;
    }
    if let Some(route) = Route::of(&event) {
        if matches!(&route, Route::Room(_)) {
            cx.set_global(StudiumClickSeen);
        }
        match view {
            Some(view) => view.update(cx, |this, cx| this.follow(route, cx)),
            None => cx.set_global(PendingRoute(route)),
        }
        return;
    }
    let Some(view) = view else {
        return;
    };
    view.update(cx, |this, cx| {
        let Some(snapshot) = this.snapshot.as_mut() else {
            return;
        };
        match event {
            Event::ThemeChanged(theme) => snapshot.settings.theme = theme,
            Event::ClockFormatChanged(format) => {
                snapshot.settings.clock_format = format;
                this.sync_reader(cx);
            }
            // Routed above, or not a day or room at all.
            Event::NoticeClicked(_)
            | Event::ReminderClicked(_)
            | Event::StudiumClicked(_)
            | Event::MailClicked => return,
            Event::UpdateAvailable(_) => return,
        }
        cx.notify();
    });
}

pub(crate) fn refresh_studium(cx: &mut App) {
    if let Some(page) = visible_studium(cx) {
        page.update(cx, |page, cx| page.request_changed_state(cx));
    }
    let Some(main) = cx
        .try_global::<MainWindowRef>()
        .and_then(|main| main.view.upgrade())
    else {
        return;
    };
    let target = {
        let pane = main.read(cx);
        if pane.page == Page::Settings(Pane::Studium)
            && pane.setup.is_none()
            && pane.reader.is_none()
        {
            pane.studium_settings.as_ref().map(|(pane, _)| pane.clone())
        } else {
            None
        }
    };
    if let Some(pane) = target {
        pane.update(cx, |pane, cx| pane.request_changed_state(cx));
    }
}

pub(crate) fn studium_updates_closed(cx: &mut App) {
    if let Some(page) = visible_studium(cx) {
        page.update(cx, |page, cx| page.updates_closed(cx));
    }
}

fn visible_studium(cx: &App) -> Option<Entity<StudiumPage>> {
    let main = cx.try_global::<MainWindowRef>()?.view.upgrade()?;
    let main = main.read(cx);
    if main.page != Page::Studium || main.setup.is_some() || main.reader.is_some() {
        return None;
    }
    main.studium.clone()
}

impl MainWindow {
    /// Opens the page of a clicked notification, as long as its extension
    /// is on; before the snapshot has loaded, and while the setup flow
    /// shows, it waits (`nav::arrival`).
    pub(crate) fn follow(&mut self, route: Route, cx: &mut Context<Self>) {
        match nav::arrival(&route, self.snapshot.is_some(), self.setup.is_some()) {
            Arrival::Keep => {
                self.pending.keep(route);
                return;
            }
            Arrival::Drop => return,
            Arrival::Now => {}
        }
        if let Route::Notice(_) = &route {
            // The notice opens even when 받은 소식 cannot (a Cybercampus
            // notice with the feed's extension off): the page under the
            // reader falls back to 오늘.
            let page = if self.reachable(Page::Inbox) {
                Page::Inbox
            } else {
                Page::Today
            };
            self.open_notice(route, page, cx);
            return;
        }
        if let Some(page) = route.arrive(&self.enabled(), self.trashed()) {
            self.set_notice(None);
            if matches!(&route, Route::Digest) {
                // A fresh 받은 소식 with only 읽지 않은 공지만 on; `make_list`
                // reads this route to start the list that way.
                self.navigate(Page::Inbox, String::new(), String::new(), cx);
            } else if let Route::Day(day) = &route {
                self.navigate(page, String::new(), String::new(), cx);
                self.calendar
                    .update(cx, |calendar, cx| calendar.show_day(day, cx));
                self.scroll.set_offset(Point::default());
            } else if matches!(&route, Route::Mail) {
                self.navigate(page, String::new(), String::new(), cx);
                // A kept page shows the inbox with the new mail; a new one
                // opens on it anyway.
                if let Some((mail, _)) = &self.mail {
                    mail.update(cx, |mail, cx| mail.show_inbox(cx));
                }
            } else if matches!(&route, Route::Room(_)) {
                if self.page == Page::Studium && self.reader.is_none() {
                    if let Some(studium) = &self.studium {
                        // The click already persisted the room, even for a repeated click.
                        studium.update(cx, |studium, cx| studium.reload_for_alert(cx));
                    }
                } else {
                    self.navigate(page, String::new(), String::new(), cx);
                }
                self.scroll.set_offset(Point::default());
            }
            self.route = Some(route);
            cx.notify();
        }
    }

    /// Opens a clicked notice in the reader over `page`.
    fn open_notice(&mut self, route: Route, page: Page, cx: &mut Context<Self>) {
        let Route::Notice(activation) = &route else {
            return;
        };
        // A page change clears the save notice.
        self.set_notice(None);
        if page != Page::Calendar {
            self.calendar_origin = None;
        }
        self.page = page;
        // Nothing on the page opened it: focus returns to its row, if listed.
        self.open_reader(
            activation.document_id,
            Some(activation.revision_id),
            a11y::Opener::default(),
            cx,
        );
        self.route = Some(route);
        cx.notify();
    }

    /// The clicks kept while the setup flow showed, once it has ended on
    /// 오늘 (`Deferred::after_setup`).
    pub(crate) fn replay_after_setup(&mut self, cx: &mut Context<Self>) {
        for replay in self.pending.after_setup() {
            match replay {
                Replay::Reader(route) => self.open_notice(route, Page::Today, cx),
                Replay::Page(route) => self.follow(route, cx),
            }
        }
    }

    /// A notice click a page's snapshot handed over (core's one-shot copy),
    /// routed unless this click was routed before.
    pub(super) fn follow_activation(
        &mut self,
        activation: &NotificationActivation,
        cx: &mut Context<Self>,
    ) {
        if cx.default_global::<RoutedClicks>().first(activation) {
            if let Some(route) = Route::of(&Event::NoticeClicked(activation.clone())) {
                self.follow(route, cx);
            }
        }
    }

    /// Core's copies of a click that came before this app subscribed to its
    /// events, read when the window opens. A copy of a notice click already
    /// routed is dropped.
    pub(super) fn read_activations(&mut self, cx: &mut Context<Self>) {
        let task = cx.global::<Backend>().run(|app| async move {
            // Each is refused while its extension is off, which means no click.
            let notice = app
                .proactive()
                .snapshot()
                .await
                .ok()
                .and_then(|snapshot| snapshot.pending_activation)
                .map(Event::NoticeClicked);
            let day = app
                .calendar()
                .reminder_activation()
                .await
                .ok()
                .flatten()
                .map(Event::ReminderClicked);
            let room = app
                .studium()
                .notification_activation()
                .await
                .ok()
                .flatten()
                .map(Event::StudiumClicked);
            let mail = app
                .mail()
                .notification_activation()
                .await
                .unwrap_or(false)
                .then_some(Event::MailClicked);
            Ok([notice, mail, day, room])
        });
        cx.spawn(async move |this, cx| {
            let Ok(clicks) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for event in clicks.iter().flatten() {
                    if matches!(event, Event::StudiumClicked(_))
                        && cx.has_global::<StudiumClickSeen>()
                    {
                        continue;
                    }
                    if !cx.default_global::<RoutedClicks>().fresh(event) {
                        continue;
                    }
                    if let Some(route) = Route::of(event) {
                        this.follow(route, cx);
                    }
                }
            });
        })
        .detach();
    }
}
