//! 설정 › 메일 (#586), shown while the `email` extension is on: the added
//! accounts first, with 삭제 and, on one that failed last time, 비밀번호 다시
//! 입력 and 연결 확인; the form that adds one (its service comes from the
//! address domain, the address and app password are checked by logging in
//! first, and its first sync starts right after it is saved); the automatic
//! sync switch with 새 메일 알림 nested under it; and what happens to mail on
//! this device.
//!
//! The password lives in a field only until 추가 or 저장 hands it to core,
//! which keeps it in the OS credential store; the fields are cleared after
//! every attempt and the pane keeps no copy.
//!
//! Focus: `+ 계정 추가` goes to the address field and 취소 back to that
//! button; after 추가 it goes to the address field (success, ready for
//! another account) or the password field (refused, to type it again);
//! 비밀번호 다시 입력 opens the account's password field, 취소 returns to
//! that button and a saved password moves to the 계정 heading;
//! after a removal to the next account's 삭제, else the previous one's,
//! else the 계정 heading; each only while the user has not moved it.

use super::{
    enter_guard::{EnterGuard, Step},
    password_paste,
    widgets::{group_heading, group_heading_keyed, group_title, Group, Hint, Row},
};
use crate::states::{error_line, footnote};
use crate::{
    a11y::{self, RevealExt as _},
    backend::Backend,
    clock::ClockFormat,
    dialog,
    mail::synced_line,
    motion,
    nav::Pane,
    reader::archive_error,
    theme,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputContentType, InputEvent, InputState},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    extensions,
    mail::presets::{Preset, PRESETS},
    storage::mail::MailAccount,
};
use std::collections::BTreeMap;

pub(crate) const ADDED: &str = "메일 계정을 추가했습니다.";
const REMOVED: &str = "메일 계정을 삭제했습니다.";
const CHECKED: &str = "메일 서버에 연결했습니다.";
const AUTO_SYNC_ON: &str = "자동으로 메일을 받습니다.";
const AUTO_SYNC_OFF: &str = "자동으로 메일을 받지 않습니다.";
/// The switch's title says how often it reaches the servers (user
/// decision, #586).
const AUTO_SYNC: &str = "15분마다 메일 받기";
const AUTO_SYNC_DETAIL: &str =
    "Rhythm이 켜져 있는 동안만 받습니다. 끄면 지금 받기를 누를 때만 받습니다.";
const NOTIFY_ON: &str = "새 메일 알림을 켰습니다.";
const NOTIFY_OFF: &str = "새 메일 알림을 껐습니다.";
/// Count-only new-mail notifications (#723, user decision).
const NOTIFY: &str = "새 메일 알림";
const NOTIFY_DETAIL: &str =
    "15분마다 받은 메일 중 읽지 않은 새 메일 개수만 알려 줍니다. 보낸 사람과 제목은 보여 주지 않습니다.";
const NOTIFY_NEEDS: &str = "알림·백그라운드에서 알림 활성화도 켜야 합니다.";
const PRIVACY: &str = "메일은 이 기기에만 저장되고 Rhythm의 추천이나 AI 분류에 쓰이지 않으며 백업에 들어가지 않습니다. 비밀번호는 운영체제 보안 저장소에만 저장합니다.";
const READ_ONLY: &str = "메일함은 읽기만 하고 읽음 표시나 삭제 같은 변경은 하지 않습니다. AI 에이전트 연결을 켜면 이 기기의 AI 에이전트도 메일을 읽을 수 있습니다.";
const PLACEHOLDER: &str = "아이디@naver.com";
const UNSUPPORTED: &str =
    "지원하지 않는 메일 서비스입니다. 네이버, 다음, Gmail, 서강대학교 메일만 추가할 수 있습니다.";

/// Whether a new-mail notification can actually be delivered right now:
/// 알림·백그라운드 must be on and its global 알림 활성화 switch too.
#[derive(Clone, Copy, PartialEq, Eq)]
struct NotifyDelivery {
    proactive: bool,
    enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NotificationFix {
    Extensions,
    Notifications,
}

impl NotifyDelivery {
    /// Where to turn on what blocks delivery, if anything.
    fn fix(self) -> Option<NotificationFix> {
        if !self.proactive {
            Some(NotificationFix::Extensions)
        } else if !self.enabled {
            Some(NotificationFix::Notifications)
        } else {
            None
        }
    }
}

pub(crate) enum PaneEvent {
    /// The page's save notice.
    Notice(Option<SharedString>),
    /// An account was added: the save notice offers 메일 보기.
    Added,
    /// Opens another settings pane (알림 설정 열기 and 확장 기능 설정 열기).
    Open(Pane),
}

impl EventEmitter<PaneEvent> for MailPane {}

pub(crate) struct MailPane {
    clock: ClockFormat,
    /// `None` while they load.
    accounts: Option<Vec<MailAccount>>,
    auto_sync: Option<bool>,
    notify: Option<bool>,
    /// What carries new-mail notifications now; `None` while they load.
    notifications: Option<NotifyDelivery>,
    address: Entity<InputState>,
    password: Entity<InputState>,
    /// The 비밀번호 다시 입력 field of `reset_for`.
    reset_password: Entity<InputState>,
    /// The add form is open; it always shows while there are no accounts.
    form_open: bool,
    adding: bool,
    /// The account whose 비밀번호 다시 입력 form is open.
    reset_for: Option<i64>,
    resetting_password: bool,
    /// Each account with a check or removal in flight.
    account_busy: BTreeMap<i64, AccountBusy>,
    saving_auto_sync: bool,
    saving_notify: bool,
    error: Option<SharedString>,
    read_error: Option<SharedString>,
    /// Counts account reads, so a removal knows which read shows it.
    generation: u64,
    remove_focus: a11y::Handles<i64>,
    /// Each failed account's 비밀번호 다시 입력 button, which its own form
    /// hides while it shows.
    reset_focus: a11y::Handles<i64>,
    /// The 계정 heading, where focus goes after the last account leaves.
    title_focus: FocusHandle,
    /// `+ 계정 추가`, where focus returns when the form closes.
    add_open_focus: FocusHandle,
    removals: Vec<a11y::Removal<i64>>,
    /// Where focus goes on the next frame, if it is still where it was.
    focus_to: Option<(a11y::Opener, PaneFocus)>,
    enter: [EnterGuard; 3],
    _subscriptions: [Subscription; 5],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneFocus {
    Address,
    Password,
    ResetPassword,
    ResetButton(i64),
    Remove(i64),
    Title,
    AddOpen,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AccountBusy {
    Checking,
    Removing,
    /// The first sync that runs right after the account was added.
    Syncing,
}

/// The service the address's domain names; mirrors core's address validation
/// (trimmed, lower-case, one `@`).
fn preset_for_address(address: &str) -> Option<&'static Preset> {
    let address = address.trim().to_ascii_lowercase();
    let (_, domain) = address.split_once('@')?;
    PRESETS
        .iter()
        .find(|preset| preset.domains.contains(&domain))
}

/// The account row's accessible delete label.
fn remove_label(address: &str) -> String {
    format!("{address} 계정 삭제")
}

fn check_label(address: &str) -> String {
    format!("{address} 연결 확인")
}

fn reenter_label(address: &str) -> String {
    format!("{address} 비밀번호 다시 입력")
}

fn save_password_label(address: &str) -> String {
    format!("{address} 비밀번호 저장")
}

fn cancel_password_label(address: &str) -> String {
    format!("{address} 비밀번호 다시 입력 취소")
}

/// The account row's detail line while its first sync runs.
fn syncing_line(account: &MailAccount) -> String {
    let service = PRESETS
        .iter()
        .find(|preset| preset.id == account.preset)
        .map_or(account.preset.as_str(), |preset| preset.name);
    format!("{service} · 메일 받는 중…")
}

impl MailPane {
    pub(crate) fn new(clock: ClockFormat, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder(PLACEHOLDER));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let reset_password = cx.new(|cx| InputState::new(window, cx).masked(true));
        // Enter in either add field adds and Enter in the re-entry field
        // saves, unless it commits an IME syllable.
        let inputs = [&address, &password, &reset_password];
        let [address_events, password_events, reset_events] = [0, 1, 2].map(|index| {
            cx.subscribe_in(
                inputs[index],
                window,
                move |this: &mut Self, _, event: &InputEvent, window, cx| match this.enter[index]
                    .event(event)
                {
                    Step::AwaitFrame => {
                        let pane = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = pane.update(cx, |this, _| this.enter[index].frame());
                        });
                        cx.notify();
                    }
                    Step::Submit => {
                        if index == 2 {
                            if let Some(id) = this.reset_for {
                                this.save_password(id, window, cx);
                            }
                        } else {
                            this.add(window, cx);
                        }
                    }
                    Step::Redraw | Step::Nothing => {}
                },
            )
        });
        // Marked text notifies the input without emitting Change.
        let password_changed = cx.observe(&password, |_, _, cx| cx.notify());
        let reset_changed = cx.observe(&reset_password, |_, _, cx| cx.notify());
        let mut this = Self {
            clock,
            accounts: None,
            auto_sync: None,
            notify: None,
            notifications: None,
            address,
            password,
            reset_password,
            form_open: false,
            adding: false,
            reset_for: None,
            resetting_password: false,
            account_busy: BTreeMap::new(),
            saving_auto_sync: false,
            saving_notify: false,
            error: None,
            read_error: None,
            generation: 0,
            remove_focus: a11y::Handles::default(),
            reset_focus: a11y::Handles::default(),
            title_focus: cx.focus_handle(),
            add_open_focus: cx.focus_handle().tab_stop(true),
            removals: Vec::new(),
            focus_to: None,
            enter: Default::default(),
            _subscriptions: [
                address_events,
                password_events,
                reset_events,
                password_changed,
                reset_changed,
            ],
        };
        this.load(cx);
        this
    }

    /// What the password field holds: a masked field exposes no value to
    /// the accessibility tree, so the view tests read it here.
    #[cfg(test)]
    pub(crate) fn password_for_test(&self, cx: &App) -> String {
        self.password.read(cx).text().to_string()
    }

    /// What the 비밀번호 다시 입력 field holds, for the same reason.
    #[cfg(test)]
    pub(crate) fn reset_password_for_test(&self, cx: &App) -> String {
        self.reset_password.read(cx).text().to_string()
    }

    pub(crate) fn set_clock(&mut self, clock: ClockFormat, cx: &mut Context<Self>) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
    }

    /// Reads the accounts and the switch; returns the read's generation.
    fn load(&mut self, cx: &mut Context<Self>) -> u64 {
        self.generation += 1;
        let generation = self.generation;
        let task = cx.global::<Backend>().run(|app| async move {
            let mail = app.mail();
            let accounts = mail.accounts().await?;
            let auto_sync = mail.auto_sync().await?;
            let notify = mail.notify().await?;
            let snapshot = app.settings().snapshot().await?;
            let proactive = snapshot
                .extensions
                .iter()
                .any(|extension| extension.id == extensions::PROACTIVE && extension.enabled);
            Ok((
                accounts,
                auto_sync,
                notify,
                NotifyDelivery {
                    proactive,
                    enabled: snapshot.proactive.notifications_enabled,
                },
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((accounts, auto_sync, notify, notifications)) => {
                        let ids: Vec<i64> = accounts.iter().map(|account| account.id).collect();
                        let mut settled = Vec::new();
                        let pending = std::mem::take(&mut this.removals);
                        for removal in pending {
                            let mut slot = Some(removal);
                            if let Some((from, after)) =
                                a11y::Removal::settle(&mut slot, generation, &ids)
                            {
                                let target = match after {
                                    a11y::AfterRemoval::Stay => None,
                                    a11y::AfterRemoval::Row(id) => Some(PaneFocus::Remove(id)),
                                    a11y::AfterRemoval::Heading => Some(PaneFocus::Title),
                                };
                                settled.push((from, target));
                            } else if let Some(removal) = slot {
                                this.removals.push(removal);
                            }
                        }
                        if let Some((from, target)) = settled.pop() {
                            this.focus_to = target.map(|target| (from, target));
                        }
                        if this.reset_for.is_some_and(|id| !ids.contains(&id)) {
                            this.reset_for = None;
                        }
                        this.accounts = Some(accounts);
                        this.auto_sync = Some(auto_sync);
                        this.notify = Some(notify);
                        this.notifications = Some(notifications);
                        this.read_error = None;
                    }
                    Err(error) => this.read_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        generation
    }

    fn notice(&self, notice: Option<&'static str>, cx: &mut Context<Self>) {
        cx.emit(PaneEvent::Notice(notice.map(Into::into)));
    }

    /// 추가: core logs in and lists the folders before it saves anything.
    /// The password field is emptied now, whatever the answer.
    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.address.read(cx).value().trim().to_owned();
        let password = self.password.read(cx).text().to_string();
        if self.adding || address.is_empty() || password.is_empty() {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        let Some(preset) = preset_for_address(&address) else {
            self.error = Some(UNSUPPORTED.into());
            self.notice(None, cx);
            self.focus_to = Some((from, PaneFocus::Password));
            cx.notify();
            return;
        };
        self.adding = true;
        self.error = None;
        self.notice(None, cx);
        let task = cx.global::<Backend>().run(move |app| async move {
            app.mail().add_account(preset.id, &address, &password).await
        });
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.adding = false;
                    let target = match result {
                        Ok(account) => {
                            this.address
                                .update(cx, |field, cx| field.set_value("", window, cx));
                            this.form_open = true;
                            cx.emit(PaneEvent::Added);
                            this.load(cx);
                            this.first_sync(account.id, cx);
                            PaneFocus::Address
                        }
                        Err(error) => {
                            this.error = Some(archive_error(&error).into());
                            PaneFocus::Password
                        }
                    };
                    this.focus_to = Some((from, target));
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }

    /// Fetches the newly added account's mail right away. The sync records
    /// its own outcome on the account; the row is reread when it ends.
    fn first_sync(&mut self, id: i64, cx: &mut Context<Self>) {
        self.account_busy.insert(id, AccountBusy::Syncing);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().sync_new_account(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.account_busy.remove(&id);
                if let Err(error) = result {
                    this.error = Some(archive_error(&error).into());
                }
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn open_reset_password(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.reset_for == Some(id) || self.account_busy.contains_key(&id) {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.reset_for = Some(id);
        self.reset_password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.error = None;
        self.notice(None, cx);
        self.focus_to = Some((from, PaneFocus::ResetPassword));
        cx.notify();
    }

    fn close_reset_password(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.resetting_password || self.reset_for != Some(id) {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.reset_for = None;
        self.reset_password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.error = None;
        self.focus_to = Some((from, PaneFocus::ResetButton(id)));
        cx.notify();
    }

    /// 저장 in the 비밀번호 다시 입력 form: core logs in with the password
    /// before it replaces the stored one. The field is emptied now, whatever
    /// the answer.
    fn save_password(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.resetting_password
            || self.reset_for != Some(id)
            || self.account_busy.contains_key(&id)
        {
            return;
        }
        let password = self.reset_password.read(cx).text().to_string();
        if password.is_empty() {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.reset_password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.resetting_password = true;
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().set_password(id, &password).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.resetting_password = false;
                match result {
                    Ok(_) => {
                        this.reset_for = None;
                        this.notice(Some(CHECKED), cx);
                        this.focus_to = Some((from, PaneFocus::Title));
                    }
                    Err(error) => {
                        this.error = Some(archive_error(&error).into());
                        this.focus_to = Some((from, PaneFocus::ResetPassword));
                    }
                }
                // The failure is the account's last error too.
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn check(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.account_busy.contains_key(&id)
            || self
                .account_busy
                .values()
                .any(|busy| *busy == AccountBusy::Checking)
        {
            return;
        }
        self.account_busy.insert(id, AccountBusy::Checking);
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().check_account(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.account_busy.remove(&id);
                match result {
                    Ok(_) => this.notice(Some(CHECKED), cx),
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                // A failure is the account's last error too.
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, id: i64, address: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.account_busy.contains_key(&id) {
            return;
        }
        // Recorded at the press: the dialog hands focus back to this button.
        let order = self
            .accounts
            .iter()
            .flatten()
            .map(|account| account.id)
            .collect();
        let removal = a11y::Removal::new(order, vec![id], window, cx);
        let answer = dialog::confirm(
            &format!("{address} 계정을 삭제할까요?"),
            "이 기기에 받아 둔 이 계정의 메일과 저장한 비밀번호를 지웁니다. 메일 서비스의 메일은 그대로 남습니다.",
            "삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            if !answer.await {
                return;
            }
            let Ok(task) = this.update(cx, |this, cx| {
                this.account_busy.insert(id, AccountBusy::Removing);
                this.error = None;
                this.notice(None, cx);
                cx.notify();
                cx.global::<Backend>()
                    .run(move |app| async move { app.mail().remove_account(id).await })
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.account_busy.remove(&id);
                let ok = result.is_ok();
                match result {
                    Ok(()) => this.notice(Some(REMOVED), cx),
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                let generation = this.load(cx);
                if ok {
                    let mut removal = removal;
                    removal.read_by(generation);
                    this.removals.push(removal);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_auto_sync(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving_auto_sync {
            return;
        }
        self.saving_auto_sync = true;
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().set_auto_sync(enabled).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving_auto_sync = false;
                match result {
                    Ok(()) => {
                        this.auto_sync = Some(enabled);
                        this.notice(Some(if enabled { AUTO_SYNC_ON } else { AUTO_SYNC_OFF }), cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_notify(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.saving_notify || !self.auto_sync.unwrap_or(false) {
            return;
        }
        self.saving_notify = true;
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().set_notify(enabled).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saving_notify = false;
                match result {
                    Ok(()) => {
                        this.notify = Some(enabled);
                        this.notice(Some(if enabled { NOTIFY_ON } else { NOTIFY_OFF }), cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn account_row(&self, account: &MailAccount, cx: &mut Context<Self>) -> Row {
        let id = account.id;
        let busy = self.account_busy.get(&id).copied();
        let checking = busy == Some(AccountBusy::Checking);
        let another_checking = self
            .account_busy
            .values()
            .any(|busy| *busy == AccountBusy::Checking)
            && !checking;
        let address = account.address.clone();
        let mut row =
            Row::new(account.address.clone()).detail(if busy == Some(AccountBusy::Syncing) {
                syncing_line(account)
            } else {
                synced_line(account, self.clock)
            });
        if let Some(error) = &account.last_error {
            row = row.error_detail(error.clone());
        }
        if self.reset_for == Some(id) {
            return row.stacked().control(self.reset_form(account, cx));
        }
        if account.last_error.is_some() {
            row = row
                .control(
                    Button::new(("mail-reenter", id as u64))
                        .track_focus(&self.reset_focus.get(id, cx))
                        .small()
                        .label("비밀번호 다시 입력")
                        .accessibility_label(reenter_label(&account.address))
                        .disabled(busy.is_some())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.open_reset_password(id, window, cx)
                        })),
                )
                .control(
                    Button::new(("mail-check", id as u64))
                        .small()
                        .outline()
                        .label(if checking {
                            "확인하는 중…"
                        } else {
                            "연결 확인"
                        })
                        .accessibility_label(check_label(&account.address))
                        .loading(checking)
                        .disabled(busy.is_some() || another_checking)
                        .on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| this.check(id, cx)),
                        ),
                );
        }
        row.control(
            Button::new(("mail-remove", id as u64))
                .track_focus(&self.remove_focus.get(id, cx))
                .small()
                .danger()
                .label("삭제")
                .accessibility_label(remove_label(&account.address))
                .disabled(busy.is_some())
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.remove(id, address.clone(), window, cx)
                })),
        )
    }

    /// The account's 비밀번호 다시 입력 form, shown under its row.
    fn reset_form(&self, account: &MailAccount, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let id = account.id;
        let label = PRESETS
            .iter()
            .find(|preset| preset.id == account.preset)
            .map_or("비밀번호", |preset| preset.password_label);
        let ready = !self.resetting_password && self.reset_password.read(cx).text().len() > 0;
        let aria_label = format!("{} {label}", account.address);
        div()
            .id("mail-reset-form")
            .test_support()
            .h_flex()
            .flex_wrap()
            .items_end()
            .gap(px(8.))
            .child(
                div()
                    .v_flex()
                    .gap(px(5.))
                    .flex_1()
                    .min_w(px(180.))
                    .text_size(px(11.))
                    .text_color(palette.secondary)
                    .child(label)
                    .child(
                        Input::new(&self.reset_password)
                            .small()
                            .w_full()
                            .content_type(InputContentType::Password)
                            .aria_label(aria_label)
                            .disabled(self.resetting_password)
                            .on_paste(password_paste::without_line_breaks(&self.reset_password)),
                    ),
            )
            .child(
                Button::new(("mail-password-save", id as u64))
                    .outline()
                    .small()
                    .label(if self.resetting_password {
                        "확인하는 중…"
                    } else {
                        "저장"
                    })
                    .accessibility_label(save_password_label(&account.address))
                    .loading(self.resetting_password)
                    .disabled(!ready)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.save_password(id, window, cx)
                    })),
            )
            .child(
                Button::new(("mail-password-cancel", id as u64))
                    .ghost()
                    .small()
                    .label("취소")
                    .accessibility_label(cancel_password_label(&account.address))
                    .disabled(self.resetting_password)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.close_reset_password(id, window, cx)
                    })),
            )
    }

    fn open_add_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.form_open {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.form_open = true;
        self.error = None;
        self.focus_to = Some((from, PaneFocus::Address));
        cx.notify();
    }

    fn close_add_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.adding {
            return;
        }
        let from = a11y::Opener::record(window, cx);
        self.form_open = false;
        self.error = None;
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.focus_to = Some((from, PaneFocus::AddOpen));
        cx.notify();
    }

    fn notify_row(
        &self,
        auto_sync: bool,
        notify: bool,
        delivery: Option<NotifyDelivery>,
        cx: &mut Context<Self>,
    ) -> Row {
        let fix = delivery.and_then(NotifyDelivery::fix);
        let mut row = Row::new(NOTIFY)
            .hint(Hint::new(NOTIFY, NOTIFY_DETAIL))
            // Nested under 15분마다 메일 받기.
            .lead(div().w(px(10.)));
        if fix.is_some() {
            row = row.detail(NOTIFY_NEEDS);
        }
        if !auto_sync {
            row = row.dimmed();
        }
        if let Some(fix) = fix {
            let (label, pane) = match fix {
                NotificationFix::Extensions => ("확장 기능 설정 열기", Pane::Extensions),
                NotificationFix::Notifications => ("알림 설정 열기", Pane::Notifications),
            };
            row = row.control(
                Button::new("mail-notify-settings")
                    .link()
                    .small()
                    .label(label)
                    .on_click(
                        cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(PaneEvent::Open(pane))),
                    ),
            );
        }
        row.control(
            Switch::new("mail-notify")
                .checked(notify)
                .disabled(self.saving_notify || self.notify.is_none() || !auto_sync)
                .accessibility_label(NOTIFY)
                .on_click(cx.listener(|this, checked: &bool, _, cx| this.set_notify(*checked, cx))),
        )
    }

    fn add_form(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let address = self.address.read(cx).value().trim().to_owned();
        let preset = preset_for_address(&address);
        let password_label = preset.map_or("비밀번호", |preset| preset.password_label);
        let ready = !self.adding && !address.is_empty() && self.password.read(cx).text().len() > 0;
        let can_close = self
            .accounts
            .as_ref()
            .is_some_and(|accounts| !accounts.is_empty());
        let field = |label: &'static str, input: AnyElement| {
            div()
                .v_flex()
                .gap(px(5.))
                .flex_1()
                .min_w(px(180.))
                .text_size(px(11.))
                .text_color(palette.secondary)
                .child(label)
                .child(input)
        };
        let mut fields = div()
            .h_flex()
            .flex_wrap()
            .items_end()
            .gap(px(8.))
            .child(field(
                "주소",
                Input::new(&self.address)
                    .small()
                    .w_full()
                    .content_type(InputContentType::Username)
                    .aria_label("메일 주소")
                    .disabled(self.adding)
                    .into_any_element(),
            ))
            .child(field(
                password_label,
                Input::new(&self.password)
                    .small()
                    .w_full()
                    .content_type(InputContentType::Password)
                    .aria_label(password_label)
                    .disabled(self.adding)
                    .on_paste(password_paste::without_line_breaks(&self.password))
                    .into_any_element(),
            ))
            .child(
                Button::new("mail-add")
                    .outline()
                    .small()
                    .label(if self.adding {
                        "로그인하는 중…"
                    } else {
                        "추가"
                    })
                    .accessibility_label("메일 계정 추가")
                    .loading(self.adding)
                    .disabled(!ready)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(window, cx))),
            );
        if can_close {
            fields = fields.child(
                Button::new("mail-add-cancel")
                    .ghost()
                    .small()
                    .label("취소")
                    .disabled(self.adding)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_add_form(window, cx)
                    })),
            );
        }
        div()
            .v_flex()
            .gap(px(8.))
            .px(px(14.))
            .py(px(12.))
            .child(fields)
            .when_some(preset, |form, preset| {
                form.child(
                    div()
                        .id("mail-preset-guide")
                        .test_support()
                        .role(Role::Note)
                        .aria_label(preset.guide)
                        .text_size(px(12.))
                        .line_height(relative(1.5))
                        .text_color(palette.secondary)
                        .child(preset.guide),
                )
            })
            .when(self.adding, |form| {
                let name = preset.map_or("메일", |preset| preset.name);
                form.child(
                    a11y::live_status(
                        "mail-adding",
                        format!("{name} 서버에 로그인해 확인하는 중입니다…"),
                    )
                    .text_size(px(12.))
                    .text_color(palette.secondary),
                )
            })
    }
}

impl MailPane {
    fn add_section(&self, cx: &mut Context<Self>) -> Div {
        div()
            .child(group_title("계정 추가", None))
            .section("mail-add", Group::new("mail-add").row(self.add_form(cx)))
    }
}

impl Render for MailPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        self.remove_focus.prune(window);
        let returning = match self.focus_to.as_ref() {
            Some((_, PaneFocus::ResetButton(id))) => Some(*id),
            _ => None,
        };
        self.reset_focus.prune_keeping(window, |id| {
            self.reset_for == Some(*id) || returning == Some(*id)
        });
        self.apply_focus(window, cx);
        let error = self.error.clone().or_else(|| self.read_error.clone());
        let error = motion_error(error, window, cx);
        let Some(accounts) = self.accounts.clone() else {
            return div()
                .v_flex()
                .children(error)
                .when(self.read_error.is_none(), |pane| {
                    pane.child(
                        a11y::live_status("mail-pane-loading", "메일 계정을 불러오는 중입니다…")
                            .text_size(px(12.))
                            .text_color(palette.secondary),
                    )
                });
        };
        let list = if accounts.is_empty() {
            Group::new("mail-accounts").row(Row::new("추가한 계정이 없습니다"))
        } else {
            Group::new("mail-accounts")
                .list("메일 계정")
                .rows(accounts.iter().map(|account| self.account_row(account, cx)))
        };
        let auto_sync = self.auto_sync.unwrap_or(false);
        let notify = self.notify.unwrap_or(false);
        let empty = accounts.is_empty();
        let form_shown = self.form_open || empty;
        let form = motion::presence(
            "mail-add-form-presence",
            form_shown.then_some(()),
            window,
            cx,
        );
        let mut pane = div()
            .v_flex()
            .child(group_heading("계정", None, Some(&self.title_focus)).mt(px(0.)))
            .section("mail-accounts", list)
            .children(error);
        if let Some(shown) = form {
            pane = pane.child(shown.reveal(self.add_section(cx), px(0.)));
        }
        if !empty && !self.form_open {
            pane = pane.child(
                div().mt(px(8.)).ml(px(4.)).child(
                    Button::new("mail-add-open")
                        .track_focus(&self.add_open_focus)
                        .link()
                        .small()
                        .label("+ 계정 추가")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_add_form(window, cx)
                        })),
                ),
            );
        }
        pane.child(group_heading_keyed("동기화", "메일 받기", None, None))
            .section(
                "mail-sync",
                Group::new("mail-sync")
                    .row(
                        Row::new(AUTO_SYNC)
                            .hint(Hint::new(AUTO_SYNC, AUTO_SYNC_DETAIL))
                            .control(
                                Switch::new("mail-auto-sync")
                                    .checked(auto_sync)
                                    .disabled(self.saving_auto_sync || self.auto_sync.is_none())
                                    .accessibility_label(AUTO_SYNC)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.set_auto_sync(*checked, cx)
                                    })),
                            ),
                    )
                    .row(self.notify_row(auto_sync, notify, self.notifications, cx)),
            )
            .child(footnote(PRIVACY, &palette))
            .child(footnote(READ_ONLY, &palette))
    }
}

impl MailPane {
    fn apply_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((from, target)) = self.focus_to.take() else {
            return;
        };
        if !from.unmoved(window, cx) {
            return;
        }
        let handle = match target {
            PaneFocus::Address => Some(self.address.read(cx).focus_handle(cx)),
            PaneFocus::Password => Some(self.password.read(cx).focus_handle(cx)),
            PaneFocus::ResetPassword => Some(self.reset_password.read(cx).focus_handle(cx)),
            PaneFocus::ResetButton(id) => self.reset_focus.find(&id),
            PaneFocus::Remove(id) => self.remove_focus.find(&id),
            PaneFocus::Title => Some(self.title_focus.clone()),
            PaneFocus::AddOpen => Some(self.add_open_focus.clone()),
        };
        if let Some(handle) = handle {
            a11y::focus(&handle, window, cx);
        }
    }
}

/// The pane's error line, growing in and folding away.
fn motion_error(
    error: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Option<impl IntoElement> {
    let palette = *theme::palette(cx);
    crate::motion::presence("mail-pane-error-presence", error, window, cx).map(|shown| {
        shown.reveal(
            div().pt(px(8.)).child(error_line(
                "mail-pane-error",
                shown.value.clone(),
                None,
                &palette,
            )),
            px(0.),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::{preset_for_address, remove_label, NotificationFix, NotifyDelivery};

    #[test]
    fn the_service_comes_from_the_address_domain() {
        let service = |address: &str| preset_for_address(address).map(|preset| preset.id);
        assert_eq!(service("me@naver.com"), Some("naver"));
        assert_eq!(service("  Me@NAVER.com  "), Some("naver"));
        assert_eq!(service("me@hanmail.net"), Some("daum"));
        assert_eq!(service("me@daum.net"), Some("daum"));
        assert_eq!(service("me@googlemail.com"), Some("gmail"));
        assert_eq!(service("me@sogang.ac.kr"), Some("sogang"));
        assert_eq!(service("me@example.com"), None);
        assert_eq!(service("me@naver.com@evil.test"), None);
        assert_eq!(service("naver.com"), None);
        assert_eq!(service(""), None);
        assert_eq!(
            preset_for_address("me@sogang.ac.kr").map(|preset| preset.password_label),
            Some("비밀번호")
        );
        assert_eq!(
            preset_for_address("me@gmail.com").map(|preset| preset.password_label),
            Some("앱 비밀번호")
        );
        assert_eq!(remove_label("me@naver.com"), "me@naver.com 계정 삭제");
    }

    #[test]
    fn the_notification_fix_names_the_first_missing_switch() {
        let delivery = |proactive, enabled| NotifyDelivery { proactive, enabled };
        assert_eq!(
            delivery(false, false).fix(),
            Some(NotificationFix::Extensions)
        );
        assert_eq!(
            delivery(false, true).fix(),
            Some(NotificationFix::Extensions)
        );
        assert_eq!(
            delivery(true, false).fix(),
            Some(NotificationFix::Notifications)
        );
        assert_eq!(delivery(true, true).fix(), None);
    }
}
