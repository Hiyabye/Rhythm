//! 설정 › 메일 (#586), shown while the `email` extension is on: the added
//! accounts with 연결 확인 and 삭제, the form that adds one (a preset, the
//! address and its app password, checked by logging in first), the
//! automatic sync switch and what happens to mail on this device.
//!
//! The password lives in the field only until 추가 hands it to core, which
//! keeps it in the OS credential store; the field is cleared after every
//! attempt and the pane keeps no copy.
//!
//! Focus: after 추가 it goes to the address field (success, ready for
//! another account) or the password field (refused, to type it again);
//! after a removal to the next account's 삭제, else the previous one's,
//! else the 계정 heading; each only while the user has not moved it.

use super::{
    enter_guard::{EnterGuard, Step},
    password_paste,
    widgets::{
        group_heading, group_heading_keyed, group_title, segmented, Group, Hint, Row, Segment,
    },
};
use crate::states::{error_line, footnote};
use crate::{
    a11y::{self, RevealExt as _},
    backend::Backend,
    clock::ClockFormat,
    dialog,
    mail::{service, synced_line},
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
    mail::presets::{Preset, PRESETS},
    storage::mail::MailAccount,
};

const ADDED: &str = "메일 계정을 추가했습니다. 메일 페이지에서 지금 받기를 누르면 메일을 받습니다.";
const REMOVED: &str = "메일 계정을 삭제했습니다.";
const CHECKED: &str = "메일 서버에 연결했습니다.";
const AUTO_SYNC_ON: &str = "자동으로 메일을 받습니다.";
const AUTO_SYNC_OFF: &str = "자동으로 메일을 받지 않습니다.";
/// The switch's title says how often it reaches the servers (user
/// decision, #586).
const AUTO_SYNC: &str = "15분마다 메일 받기";
const AUTO_SYNC_DETAIL: &str =
    "Rhythm이 켜져 있는 동안 15분마다 모든 계정의 새 메일을 확인합니다. 끄면 메일 페이지의 지금 받기를 누를 때만 받습니다.";
const NOTIFY_ON: &str = "새 메일 알림을 켰습니다.";
const NOTIFY_OFF: &str = "새 메일 알림을 껐습니다.";
/// Count-only new-mail notifications (#723, user decision).
const NOTIFY: &str = "새 메일 알림";
const NOTIFY_DETAIL: &str =
    "15분마다 받은 메일 중 읽지 않은 새 메일 개수만 알려 줍니다. 보낸 사람과 제목은 보여 주지 않습니다.";
const NOTIFY_NEEDS: &str = "알림·백그라운드에서 알림 활성화도 켜야 합니다.";
const PRIVACY: &str = "메일은 이 기기에만 저장되고 Rhythm의 추천이나 AI 분류에 쓰이지 않으며 백업에 들어가지 않습니다. AI 에이전트 연결을 켜면 이 기기의 AI 에이전트도 메일을 읽을 수 있습니다. 메일함은 읽기만 하고 읽음 표시나 삭제 같은 변경은 하지 않습니다. 비밀번호는 운영체제 보안 저장소에만 저장합니다.";

pub(crate) enum PaneEvent {
    /// The page's save notice.
    Notice(Option<SharedString>),
}

impl EventEmitter<PaneEvent> for MailPane {}

pub(crate) struct MailPane {
    clock: ClockFormat,
    /// `None` while they load.
    accounts: Option<Vec<MailAccount>>,
    auto_sync: Option<bool>,
    notify: Option<bool>,
    /// The preset the form adds an account for.
    preset: &'static str,
    address: Entity<InputState>,
    password: Entity<InputState>,
    adding: bool,
    /// The account a 연결 확인 or 삭제 runs for, or a switch save.
    busy: Option<Busy>,
    error: Option<SharedString>,
    read_error: Option<SharedString>,
    /// Counts account reads, so a removal knows which read shows it.
    generation: u64,
    remove_focus: a11y::Handles<i64>,
    /// The 계정 heading, where focus goes after the last account leaves.
    title_focus: FocusHandle,
    removal: Option<a11y::Removal<i64>>,
    /// Where focus goes on the next frame, if it is still where it was.
    focus_to: Option<(a11y::Opener, PaneFocus)>,
    enter: [EnterGuard; 2],
    _subscriptions: [Subscription; 3],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneFocus {
    Address,
    Password,
    Remove(i64),
    Title,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Check(i64),
    Remove(i64),
    AutoSync,
    Notify,
}

fn preset(id: &str) -> &'static Preset {
    PRESETS
        .iter()
        .find(|preset| preset.id == id)
        .unwrap_or(&PRESETS[0])
}

fn preset_segments() -> Vec<Segment<&'static str>> {
    PRESETS
        .iter()
        .map(|preset| Segment {
            value: preset.id,
            label: preset.name,
            icon: None,
        })
        .collect()
}

/// The address field's placeholder: an example address of the preset.
fn example_address(preset: &Preset) -> String {
    format!(
        "아이디@{}",
        preset.domains.first().copied().unwrap_or("example.com")
    )
}

/// The account row's accessible delete label.
fn remove_label(address: &str) -> String {
    format!("{address} 계정 삭제")
}

fn check_label(address: &str) -> String {
    format!("{address} 연결 확인")
}

impl MailPane {
    pub(crate) fn new(clock: ClockFormat, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder(example_address(&PRESETS[0])));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        // Enter in either field adds, unless it commits an IME syllable.
        let inputs = [&address, &password];
        let [address_events, password_events] = [0, 1].map(|index| {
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
                    Step::Submit => this.add(window, cx),
                    Step::Redraw | Step::Nothing => {}
                },
            )
        });
        // Marked text notifies the input without emitting Change.
        let password_changed = cx.observe(&password, |_, _, cx| cx.notify());
        let mut this = Self {
            clock,
            accounts: None,
            auto_sync: None,
            notify: None,
            preset: PRESETS[0].id,
            address,
            password,
            adding: false,
            busy: None,
            error: None,
            read_error: None,
            generation: 0,
            remove_focus: a11y::Handles::default(),
            title_focus: cx.focus_handle(),
            removal: None,
            focus_to: None,
            enter: Default::default(),
            _subscriptions: [address_events, password_events, password_changed],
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
            Ok((
                mail.accounts().await?,
                mail.auto_sync().await?,
                mail.notify().await?,
            ))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((accounts, auto_sync, notify)) => {
                        let ids: Vec<i64> = accounts.iter().map(|account| account.id).collect();
                        if let Some((from, after)) =
                            a11y::Removal::settle(&mut this.removal, generation, &ids)
                        {
                            let target = match after {
                                a11y::AfterRemoval::Stay => None,
                                a11y::AfterRemoval::Row(id) => Some(PaneFocus::Remove(id)),
                                a11y::AfterRemoval::Heading => Some(PaneFocus::Title),
                            };
                            this.focus_to = target.map(|target| (from, target));
                        }
                        this.accounts = Some(accounts);
                        this.auto_sync = Some(auto_sync);
                        this.notify = Some(notify);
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
        self.adding = true;
        self.error = None;
        self.notice(None, cx);
        let preset = self.preset;
        let task = cx.global::<Backend>().run(move |app| async move {
            app.mail().add_account(preset, &address, &password).await
        });
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = window.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.adding = false;
                    let target = match result {
                        Ok(_) => {
                            this.address
                                .update(cx, |field, cx| field.set_value("", window, cx));
                            this.notice(Some(ADDED), cx);
                            this.load(cx);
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

    fn check(&mut self, id: i64, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Check(id));
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().check_account(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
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
        if self.busy.is_some() {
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
                this.busy = Some(Busy::Remove(id));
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
                this.busy = None;
                let ok = result.is_ok();
                match result {
                    Ok(()) => this.notice(Some(REMOVED), cx),
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                let generation = this.load(cx);
                if ok {
                    let mut removal = removal;
                    removal.read_by(generation);
                    this.removal = Some(removal);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_auto_sync(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::AutoSync);
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().set_auto_sync(enabled).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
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
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(Busy::Notify);
        self.error = None;
        self.notice(None, cx);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.mail().set_notify(enabled).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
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
        let busy = self.busy.is_some();
        let checking = self.busy == Some(Busy::Check(id));
        let address = account.address.clone();
        let row = Row::new(account.address.clone()).detail(synced_line(account, self.clock));
        let row = match &account.last_error {
            Some(error) => row.error_detail(error.clone()),
            None => row,
        };
        row.control(
            Button::new(("mail-check", id as u64))
                .small()
                .label(if checking {
                    "확인하는 중…"
                } else {
                    "연결 확인"
                })
                .accessibility_label(check_label(&account.address))
                .loading(checking)
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.check(id, cx))),
        )
        .control(
            Button::new(("mail-remove", id as u64))
                .track_focus(&self.remove_focus.get(id, cx))
                .small()
                .danger()
                .label("삭제")
                .accessibility_label(remove_label(&account.address))
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.remove(id, address.clone(), window, cx)
                })),
        )
    }

    fn add_form(&self, cx: &mut Context<Self>) -> Row {
        let palette = *theme::palette(cx);
        let preset = preset(self.preset);
        let ready = !self.adding
            && !self.address.read(cx).value().trim().is_empty()
            && self.password.read(cx).text().len() > 0;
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
        let fields = div()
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
                preset.password_label,
                Input::new(&self.password)
                    .small()
                    .w_full()
                    .content_type(InputContentType::Password)
                    .aria_label(preset.password_label)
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
        let title = format!("{} 계정 추가", preset.name);
        Row::new(title.clone())
            .hint(Hint::new(title, preset.guide))
            .stacked()
            .control(div().h_flex().child(segmented(
                "mail-preset",
                "메일 서비스",
                &preset_segments(),
                Some(self.preset),
                self.adding,
                cx.listener(|this, id: &&'static str, window, cx| {
                    this.preset = id;
                    this.error = None;
                    let example = example_address(self::preset(id));
                    this.address
                        .update(cx, |field, cx| field.set_placeholder(example, window, cx));
                    cx.notify();
                }),
                cx,
            )))
            .control(fields)
            .when(self.adding, |row| {
                row.control(
                    a11y::live_status(
                        "mail-adding",
                        format!(
                            "{} 서버에 로그인해 확인하는 중입니다…",
                            service(self.preset)
                        ),
                    )
                    .text_size(px(12.))
                    .text_color(palette.secondary),
                )
            })
    }
}

impl Render for MailPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        self.remove_focus.prune(window);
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
        div()
            .v_flex()
            .child(group_heading("계정", None, Some(&self.title_focus)).mt(px(0.)))
            .section("mail-accounts", list)
            .children(error)
            .child(group_title("계정 추가", None))
            .section("mail-add", Group::new("mail-add").row(self.add_form(cx)))
            .child(group_heading_keyed("동기화", "메일 받기", None, None))
            .section(
                "mail-sync",
                Group::new("mail-sync")
                    .row(
                        Row::new(AUTO_SYNC)
                            .hint(Hint::new(AUTO_SYNC, AUTO_SYNC_DETAIL))
                            .control(
                                Switch::new("mail-auto-sync")
                                    .checked(auto_sync)
                                    .disabled(self.busy.is_some() || self.auto_sync.is_none())
                                    .accessibility_label(AUTO_SYNC)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.set_auto_sync(*checked, cx)
                                    })),
                            ),
                    )
                    .row(
                        // Not tied to the automatic sync: only its mail is
                        // announced, so with that off nothing comes.
                        Row::new(NOTIFY)
                            .detail(NOTIFY_NEEDS)
                            .hint(Hint::new(NOTIFY, NOTIFY_DETAIL))
                            .control(
                                Switch::new("mail-notify")
                                    .checked(notify)
                                    .disabled(self.busy.is_some() || self.notify.is_none())
                                    .accessibility_label(NOTIFY)
                                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                        this.set_notify(*checked, cx)
                                    })),
                            ),
                    ),
            )
            .child(footnote(PRIVACY, crate::theme::palette(cx)))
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
            PaneFocus::Remove(id) => self.remove_focus.find(&id),
            PaneFocus::Title => Some(self.title_focus.clone()),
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
    use super::{preset, preset_segments, remove_label};

    #[test]
    fn the_form_offers_the_four_presets_and_their_password_labels() {
        let labels: Vec<_> = preset_segments().iter().map(|s| s.label).collect();
        assert_eq!(
            labels,
            ["네이버 메일", "다음 메일", "Gmail", "서강대학교 메일"]
        );
        assert_eq!(preset("gmail").password_label, "앱 비밀번호");
        assert_eq!(preset("sogang").password_label, "비밀번호");
        assert_eq!(preset("unknown").id, "naver");
        assert_eq!(remove_label("me@naver.com"), "me@naver.com 계정 삭제");
    }
}
