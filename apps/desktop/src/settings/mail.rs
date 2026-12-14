//! 설정 › 메일 (#586), shown while the `email` extension is on: the added
//! accounts with 연결 확인 and 삭제, the form that adds one (a preset, the
//! address and its app password, checked by logging in first), the
//! automatic sync switch and what happens to mail on this device.
//!
//! The password lives in the field only until 추가 hands it to core, which
//! keeps it in the OS credential store; the field is cleared after every
//! attempt and the pane keeps no copy.

use super::widgets::{error_line, footnote, group_title, segmented, Group, Hint, Row, Segment};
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
        input::{Input, InputContentType, InputState},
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

const ADDED: &str = "메일 계정을 추가했습니다. 메일 페이지에서 새로고침하면 메일을 받아 옵니다.";
const REMOVED: &str = "메일 계정을 삭제했습니다.";
const CHECKED: &str = "메일 서버에 연결했습니다.";
const AUTO_SYNC_ON: &str = "자동으로 메일을 받습니다.";
const AUTO_SYNC_OFF: &str = "자동으로 메일을 받지 않습니다.";
/// The switch's title says how often it reaches the servers (user
/// decision, #586).
const AUTO_SYNC: &str = "15분마다 메일 받기";
const AUTO_SYNC_DETAIL: &str =
    "Rhythm이 켜져 있는 동안 15분마다 모든 계정의 새 메일을 확인합니다. 끄면 메일 페이지의 새로고침을 누를 때만 받습니다.";
const PRIVACY: &str = "메일은 이 기기에만 저장되고 추천이나 AI에 쓰이지 않으며 백업에 들어가지 않습니다. 메일함은 읽기만 하고 읽음 표시나 삭제 같은 변경은 하지 않습니다. 비밀번호는 운영체제 보안 저장소에만 저장합니다.";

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
    /// The preset the form adds an account for.
    preset: &'static str,
    address: Entity<InputState>,
    password: Entity<InputState>,
    adding: bool,
    /// The account a 연결 확인 or 삭제 runs for, or a switch save.
    busy: Option<Busy>,
    error: Option<SharedString>,
    read_error: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Busy {
    Check(i64),
    Remove(i64),
    AutoSync,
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

/// The account row's accessible delete label.
fn remove_label(address: &str) -> String {
    format!("{address} 계정 삭제")
}

fn check_label(address: &str) -> String {
    format!("{address} 연결 확인")
}

impl MailPane {
    pub(crate) fn new(clock: ClockFormat, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("주소"));
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let mut this = Self {
            clock,
            accounts: None,
            auto_sync: None,
            preset: PRESETS[0].id,
            address,
            password,
            adding: false,
            busy: None,
            error: None,
            read_error: None,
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

    fn load(&mut self, cx: &mut Context<Self>) {
        let task = cx.global::<Backend>().run(|app| async move {
            let mail = app.mail();
            Ok((mail.accounts().await?, mail.auto_sync().await?))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok((accounts, auto_sync)) => {
                        this.accounts = Some(accounts);
                        this.auto_sync = Some(auto_sync);
                        this.read_error = None;
                    }
                    Err(error) => this.read_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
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
                    match result {
                        Ok(_) => {
                            this.address
                                .update(cx, |field, cx| field.set_value("", window, cx));
                            this.notice(Some(ADDED), cx);
                            this.load(cx);
                        }
                        Err(error) => this.error = Some(archive_error(&error).into()),
                    }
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
        let answer = dialog::confirm(
            &format!(
                "{address} 계정을 삭제할까요? 이 기기에 받아 둔 이 계정의 메일과 저장한 비밀번호를 지웁니다. 메일 서비스의 메일은 그대로 남습니다."
            ),
            "삭제",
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
                match result {
                    Ok(()) => this.notice(Some(REMOVED), cx),
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                this.load(cx);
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
                    .into_any_element(),
            ))
            .child(
                Button::new("mail-add")
                    .outline()
                    .small()
                    .label(if self.adding {
                        "확인하는 중…"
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
                cx.listener(|this, id: &&'static str, _, cx| {
                    this.preset = id;
                    this.error = None;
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
        div()
            .v_flex()
            .child(group_title("계정", None).mt(px(0.)))
            .section("mail-accounts", list)
            .children(error)
            .child(group_title("계정 추가", None))
            .section("mail-add", Group::new("mail-add").row(self.add_form(cx)))
            .child(group_title("동기화", None))
            .section(
                "mail-sync",
                Group::new("mail-sync").row(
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
                ),
            )
            .child(footnote(PRIVACY, cx))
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
            div()
                .pt(px(8.))
                .child(error_line("mail-pane-error", shown.value.clone(), &palette)),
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
