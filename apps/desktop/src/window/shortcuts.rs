//! The menu bar's and the keyboard's moves in the main window (`menu.rs`):
//! a page by its place in the sidebar (⌘1…⌘9), 설정 (⌘,), the sidebar's
//! 검색 field (⌘F), 뒤로 (⌘[) and 정보 with its update check. Each goes
//! through the same method as the sidebar entry or button that does the
//! same.

use super::{
    activate,
    banners::updater_configured,
    open::{closed_page, hold_activation, show_main_on, MainWindowRef},
    MainWindow, PageFocus,
};
use crate::{
    menu,
    nav::{self, Page, Pane},
    settings,
};
use gpui_kit::{component::WindowExt as _, *};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Go {
    /// The `n`th page the sidebar shows, counted from 0.
    Page(usize),
    /// A page named by the tray, which only lists the pages it shows.
    Open(Page),
    Settings,
    Search,
    /// Out of the open notice or message, back to its list.
    Back,
    /// 데이터 및 정보, at its 정보 section.
    About,
    /// 정보, and the same check as its 업데이트 확인 button.
    CheckForUpdates,
}

/// The settings pane shown last in this run, kept in memory only.
struct LastPane(Pane);

impl Global for LastPane {}

/// Notes `page` as the one the 설정 entry reopens, if it is a settings pane.
pub(super) fn remember_pane(page: Page, cx: &mut App) {
    if let Page::Settings(pane) = page {
        if cx.try_global::<LastPane>().map(|last| last.0) != Some(pane) {
            cx.set_global(LastPane(pane));
        }
    }
}

/// Where the sidebar's 설정 entry, ⌘, and 설정… lead: the pane shown last
/// in this run while `enabled` still shows it, else 일반 (#742 D7).
pub(super) fn settings_entry(enabled: &[&str], cx: &App) -> Page {
    let last = cx
        .try_global::<LastPane>()
        .map(|last| last.0)
        .filter(|pane| nav::panes(enabled).iter().any(|item| item.id == *pane));
    Page::Settings(last.unwrap_or(Pane::General))
}

/// Makes `target`'s move in the main window. It does nothing while a dialog
/// is open there, while the setup flow shows, or when the move has no target
/// now (a page past the last, 검색 with its extension off). With the window
/// closed to the tray, a move to a page opens it there and then makes the
/// move, focus included.
pub(crate) fn go(target: Go, cx: &mut App) {
    go_with_token(target, None, cx);
}

/// [`go`] with the activation token of the tray click that asked for it
/// (Linux Wayland, where a click outside Rhythm needs it to come forward).
pub(crate) fn go_with_token(target: Go, token: Option<String>, cx: &mut App) {
    if target == Go::CheckForUpdates && !updater_configured(cx) {
        return;
    }
    let open = cx
        .try_global::<MainWindowRef>()
        .and_then(|main| Some((main.window, main.view.upgrade()?)));
    let Some((handle, view)) = open else {
        if let Some(page) = closed_target(target, cx) {
            // The window opens on the page, and makes the move itself once
            // its settings have loaded: the focus it moves and the update
            // check need the page's controls.
            if let Some(token) = token {
                hold_activation(token, cx);
            }
            cx.set_global(PendingGo(target));
            show_main_on(page, cx);
        }
        return;
    };
    // The action is dispatched through a window, maybe this one, which
    // cannot be updated until the dispatch ends.
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, cx| {
            if window.has_active_dialog(cx) {
                return;
            }
            let moved = view.update(cx, |this, cx| this.go(target, cx));
            // From the menu while another window (the mini window) is in
            // front.
            if moved && !window.is_window_active() {
                match token {
                    Some(token) => crate::window::activate_with(window, Some(token)),
                    None => activate(window, cx),
                }
                cx.activate(true);
            }
        });
    });
}

/// A move asked for while the main window was closed, for the window that
/// opens next.
struct PendingGo(Go);

impl Global for PendingGo {}

/// The move a new main window makes once its settings have loaded.
pub(super) fn take_pending(cx: &mut App) -> Option<Go> {
    cx.has_global::<PendingGo>()
        .then(|| cx.remove_global::<PendingGo>().0)
}

/// The page a move opens the main window on when it is closed; the menu
/// lists the pages the window showed last.
fn closed_target(target: Go, cx: &App) -> Option<Page> {
    match target {
        Go::Page(index) => menu::page_at(index, cx),
        Go::Open(page) => Some(page),
        // Before the settings load, only the core panes are known; the
        // window makes the move again once they have loaded.
        Go::Settings => Some(settings_entry(&[], cx)),
        // The window opens where it was, with focus in its 검색 field.
        Go::Search => menu::search_shown(cx).then(|| closed_page(cx)),
        Go::Back => None,
        Go::About | Go::CheckForUpdates => Some(Page::Settings(Pane::Data)),
    }
}

impl MainWindow {
    /// Makes `target`'s move; `false` when it had nothing to do. Before the
    /// settings have loaded it waits for them (`load`).
    pub(super) fn go(&mut self, target: Go, cx: &mut Context<Self>) -> bool {
        if self.snapshot.is_none() {
            self.pending_go = Some(target);
            return true;
        }
        if self.setup.is_some() {
            return false;
        }
        match target {
            Go::Page(index) => {
                let Some(page) = nav::primary(&self.enabled(), self.trashed())
                    .get(index)
                    .map(|item| item.id)
                else {
                    return false;
                };
                self.navigate(page, String::new(), String::new(), cx);
            }
            Go::Open(page) => {
                if !self.reachable(page) {
                    return false;
                }
                self.navigate(page, String::new(), String::new(), cx);
            }
            Go::Settings => {
                let page = settings_entry(&self.enabled(), cx);
                self.navigate(page, String::new(), String::new(), cx);
            }
            Go::Search => return self.open_search(cx),
            Go::Back => return self.back(cx),
            Go::About => self.open_about(cx),
            Go::CheckForUpdates => {
                self.open_about(cx);
                settings::request_update_check(cx);
            }
        }
        true
    }

    /// Keyboard focus in the sidebar's 검색 field. The icon column has no
    /// field, so there it opens 검색 with focus in the page's own field; on
    /// 검색 already, the query and results stay and an open notice closes.
    fn open_search(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.reachable(Page::Search) {
            return false;
        }
        if !self.icon_column {
            self.focus_to = Some(PageFocus::SidebarSearch);
            cx.notify();
            return true;
        }
        self.open_search_page(cx);
        true
    }

    /// 검색 with focus in its own field, as the icon column's magnifier
    /// opens it; on 검색 already, the query and results stay and an open
    /// notice closes.
    pub(super) fn open_search_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Search {
            if self.reader.is_some() {
                self.close_reader(cx);
            }
        } else {
            self.navigate(Page::Search, String::new(), String::new(), cx);
        }
        self.focus_to = Some(PageFocus::SearchField);
        cx.notify();
    }

    /// Closes the open notice, as its 목록으로 돌아가기 and Escape do, or
    /// else the open message on 메일.
    fn back(&mut self, cx: &mut Context<Self>) -> bool {
        if self.reader.is_some() {
            self.close_reader(cx);
            return true;
        }
        match &self.mail {
            Some((mail, _)) if self.page == Page::Mail => {
                mail.update(cx, |mail, cx| mail.close_message(cx))
            }
            _ => false,
        }
    }

    /// 데이터 및 정보 with focus on its 정보 heading, as 업데이트 보기 opens it.
    pub(super) fn open_about(&mut self, cx: &mut Context<Self>) {
        self.open_settings(Pane::Data, cx);
        self.focus_to = Some(PageFocus::About);
    }
}
