//! Drawing the parts: 시작과 종료, the Cybercampus pane's 자동 확인, the 알림
//! switch with its permission, sensitivity and quiet hours, and 알림 기록.

use super::{
    model::{
        availability_detail, history_label, is_suppressed, local_timestamp, login_detail,
        notifications_locked, row_activation, status_detail, status_label, tray_name, Sender,
        Status, HISTORY_HINT, HISTORY_PREVIEW, INTERVALS, INTERVAL_WIDTH, SENSITIVITIES,
        SENSITIVITY_WIDTH, SYNC_HINT,
    },
    ChoiceSelect, LifecycleChange, PaneEvent, Part, ProactivePane,
};
use crate::{
    a11y::{self, RevealExt as _},
    calendar::time_field::{TimeChanged, TimeField},
    preview::{Preview, Subject},
    settings::widgets::{
        disclosure, group_heading, group_title, sync_select, trailing_select, Choice, Group, Hint,
        Row,
    },
    theme,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        select::{SelectEvent, SelectState},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::proactive::{NotificationSensitivity, QuietHours};

impl ProactivePane {
    fn interval_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceSelect<u32> {
        let current = self
            .data
            .as_ref()
            .map_or(30, |data| data.settings.scheduler_interval_minutes);
        let (state, _) = self.interval.get_or_insert_with(|| {
            let state = cx.new(|cx| SelectState::new(Choice::list(&INTERVALS), None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<Choice<u32>>>, cx| {
                    let SelectEvent::Confirm(Some(minutes)) = event else {
                        return;
                    };
                    let minutes = *minutes;
                    // Only a change saves.
                    let stored = this
                        .data
                        .as_ref()
                        .map(|data| data.settings.scheduler_interval_minutes);
                    if stored.is_some_and(|stored| stored != minutes) {
                        this.save(
                            move |settings| settings.scheduler_interval_minutes = minutes,
                            cx,
                        );
                    }
                },
            );
            (state, subscription)
        });
        let state = state.clone();
        sync_select(&state, &current, self.busy, window, cx);
        state
    }

    fn sensitivity_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceSelect<NotificationSensitivity> {
        let current = self
            .data
            .as_ref()
            .map_or(NotificationSensitivity::Important, |data| {
                data.settings.notification_sensitivity
            });
        let (state, _) = self.sensitivity.get_or_insert_with(|| {
            let state =
                cx.new(|cx| SelectState::new(Choice::list(&SENSITIVITIES), None, window, cx));
            let subscription = cx.subscribe(
                &state,
                |this, _, event: &SelectEvent<Vec<Choice<NotificationSensitivity>>>, cx| {
                    let SelectEvent::Confirm(Some(sensitivity)) = event else {
                        return;
                    };
                    let sensitivity = *sensitivity;
                    let stored = this
                        .data
                        .as_ref()
                        .map(|data| data.settings.notification_sensitivity);
                    if stored.is_some_and(|stored| stored != sensitivity) {
                        this.save(
                            move |settings| settings.notification_sensitivity = sensitivity,
                            cx,
                        );
                    }
                },
            );
            (state, subscription)
        });
        let state = state.clone();
        sync_select(&state, &current, self.busy, window, cx);
        state
    }

    /// The 방해 금지 시간 fields, start and end, following the stored times
    /// and the clock setting.
    fn quiet_fields(
        &mut self,
        quiet: &QuietHours,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Entity<TimeField>; 2] {
        let fields = self.quiet.get_or_insert_with(|| {
            [
                (true, &quiet.start, "시작 시간"),
                (false, &quiet.end, "종료 시간"),
            ]
            .map(|(start, time, label)| {
                let field =
                    cx.new(|cx| TimeField::new(Some(time), false, window, cx).labelled(label));
                let subscription = cx.subscribe(&field, move |this, _, event: &TimeChanged, cx| {
                    let TimeChanged(Some(time)) = event else {
                        return;
                    };
                    let time = time.clone();
                    let stored = this.data.as_ref().map(|data| {
                        let quiet = &data.settings.quiet_hours;
                        if start {
                            quiet.start.clone()
                        } else {
                            quiet.end.clone()
                        }
                    });
                    if stored.is_some_and(|stored| stored != time) {
                        this.save(
                            move |settings| {
                                let quiet = &mut settings.quiet_hours;
                                if start {
                                    quiet.start = time;
                                } else {
                                    quiet.end = time;
                                }
                            },
                            cx,
                        );
                    }
                });
                (field, subscription)
            })
        });
        let (busy, clock) = (self.busy, self.clock);
        let [(start, _), (end, _)] = fields;
        let (start, end) = (start.clone(), end.clone());
        for (field, time) in [(&start, &quiet.start), (&end, &quiet.end)] {
            field.update(cx, |field, cx| {
                field.configure(clock, busy, cx);
                // Back to the stored time after a refused save; not while a
                // save runs.
                if !busy {
                    field.set_value(Some(time), cx);
                }
            });
        }
        [start, end]
    }

    pub(super) fn background(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let windows = cfg!(windows);
        let tray = crate::lifecycle::tray_available(cx);
        let tray_name = tray_name(windows);
        let busy = self.busy;
        let Some(lifecycle) = &self.lifecycle else {
            return div();
        };
        let stored = &lifecycle.stored;
        let autostart = lifecycle.autostart;
        let mut close = Row::new("창을 닫아도 계속 실행").hint(Hint::new(
            "창을 닫아도 계속 실행",
            format!("창만 숨깁니다. {tray_name}에서 다시 열 수 있습니다."),
        ));
        if !tray {
            close = close.detail(format!("{tray_name}을 사용할 수 없어 켤 수 없습니다."));
        }
        let mut login = Row::new("로그인 시 자동 시작");
        if let Some(detail) = login_detail(autostart, stored.launch_at_login) {
            login = login.detail(detail);
        }
        let start_hidden = Row::new("로그인 후 창 숨기기").hint(Hint::new(
            "로그인 후 창 숨기기",
            "로그인으로 실행될 때만 창을 숨깁니다.",
        ));
        let lifecycle_group = Group::new("proactive-lifecycle")
            .row(
                close.control(
                    Switch::new("close-to-background")
                        .checked(stored.close_to_background)
                        .disabled(busy || !tray)
                        .accessibility_label("창을 닫아도 계속 실행")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::CloseToBackground(*checked), cx)
                        })),
                ),
            )
            // The OS state, not the stored preference, is what the switch shows.
            .row(
                login.control(
                    Switch::new("launch-at-login")
                        .checked(autostart == Some(true))
                        .disabled(busy || autostart.is_none())
                        .accessibility_label("로그인 시 자동 시작")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::LaunchAtLogin(*checked), cx)
                        })),
                ),
            )
            .row(
                start_hidden.control(
                    Switch::new("start-hidden")
                        .checked(stored.start_hidden)
                        .disabled(busy || autostart != Some(true))
                        .accessibility_label("로그인 후 창 숨기기")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_lifecycle(LifecycleChange::StartHidden(*checked), cx)
                        })),
                ),
            );
        div()
            .v_flex()
            .section("lifecycle-title", group_title("시작과 종료", None))
            .section("lifecycle-controls", lifecycle_group)
    }

    /// 자동 확인: the Cybercampus automatic check switch and interval (#742
    /// C5), shown only inside the Cybercampus pane while both extensions are
    /// on.
    pub(super) fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let interval = self.interval_select(window, cx);
        let busy = self.busy;
        let Some(data) = &self.data else {
            return div();
        };
        let scheduler_enabled = data.settings.scheduler_enabled;
        let group = Group::new("proactive-sync")
            .row(
                Row::new("자동으로 확인").control(
                    Switch::new("scheduler-enabled")
                        .checked(scheduler_enabled)
                        .disabled(busy)
                        .accessibility_label("자동으로 확인")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let enabled = *checked;
                            this.save(
                                move |settings| {
                                    settings.scheduler_enabled = enabled;
                                    settings.scheduler_paused = false;
                                },
                                cx,
                            )
                        })),
                ),
            )
            .row(Row::new("확인 간격").control(trailing_select(
                &interval,
                INTERVAL_WIDTH,
                "확인 간격",
                busy || !scheduler_enabled,
            )));
        div()
            .v_flex()
            .section(
                "sync-title",
                group_title("자동 확인", Some(Hint::new("자동 확인", SYNC_HINT))),
            )
            .section("sync-controls", group)
    }

    pub(super) fn notifications(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let windows = cfg!(windows);
        // Only macOS has a permission prompt to ask for.
        let prompt = Sender::CURRENT == Sender::MacOs;
        let Some(quiet) = self
            .data
            .as_ref()
            .map(|data| data.settings.quiet_hours.clone())
        else {
            return div();
        };
        let sensitivity = self.sensitivity_select(window, cx);
        let [start, end] = self.quiet_fields(&quiet, window, cx);
        let palette = *theme::palette(cx);
        let busy = self.busy;
        let status = self.permission_status();
        let Some(data) = &self.data else {
            return div();
        };
        let settings = &data.settings;
        let mut notifications = Row::new("알림").hint(Hint::new(
            "알림",
            format!(
                "알림은 {}과 집중 모드의 영향을 받습니다. 권한을 허용해도 알림이 반드시 전달되지는 않습니다.",
                if windows { "Windows 설정" } else { "시스템 권한" }
            ),
        ));
        if let Some(detail) = availability_detail(self.delivers, Sender::CURRENT) {
            notifications = notifications.detail(detail);
        }
        let quiet_switch = Switch::new("quiet-hours")
            .checked(quiet.enabled)
            .disabled(busy)
            .accessibility_label("방해 금지 시간")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                let enabled = *checked;
                this.save(move |settings| settings.quiet_hours.enabled = enabled, cx)
            }));
        let mut permission = Row::new("운영체제 알림 권한").detail(status_label(status, windows));
        if let Some(detail) = status_detail(status, windows) {
            permission = permission.detail(detail);
        }
        if status == Status::NotDetermined && windows {
            permission = permission
                .control(Hint::new(
                    "시험 알림",
                    "시험 알림을 한 번 보내 연결을 확인합니다.",
                ))
                .control(
                    Button::new("notification-test")
                        .outline()
                        .small()
                        .label("시험 알림")
                        .accessibility_label("시험 알림으로 연결 확인")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.test_notification(cx)),
                        ),
                );
        }
        if prompt && status == Status::Waiting {
            // macOS asks only from an explicit press: the 알림 switch asks
            // while the permission is undecided, and this reopens a request
            // the system left unanswered.
            permission = permission
                .control(Hint::new(
                    "권한 요청",
                    "운영체제 권한 요청 창을 다시 엽니다.",
                ))
                .control(
                    Button::new("notification-permission")
                        .outline()
                        .small()
                        .label("권한 요청")
                        .accessibility_label("운영체제 알림 권한 요청")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.request_permission(cx)),
                        ),
                );
        }
        let group = Group::new("proactive-notifications")
            .row(
                notifications.control(
                    Switch::new("notifications-enabled")
                        .checked(settings.notifications_enabled)
                        .disabled(
                            busy || notifications_locked(
                                Sender::CURRENT,
                                settings.notifications_enabled,
                                self.delivers,
                                status,
                            ),
                        )
                        .accessibility_label("알림 활성화")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            this.set_notifications(*checked, cx)
                        })),
                ),
            )
            .row(permission)
            .row(Row::new("알림 민감도").control(trailing_select(
                &sensitivity,
                SENSITIVITY_WIDTH,
                "알림 민감도",
                busy || !settings.notifications_enabled,
            )))
            .row({
                let mut row = Row::new("방해 금지 시간")
                    .hint(Hint::new(
                        "방해 금지 시간",
                        "이 시간의 알림은 끝난 뒤에 보냅니다. 자정을 넘겨도 됩니다.",
                    ))
                    .title_control(quiet_switch);
                if quiet.enabled {
                    // `.time-range`: only while quiet hours are on.
                    row = row.control(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_color(palette.secondary)
                            .child(start)
                            .child(div().child("–"))
                            .child(end),
                    );
                }
                row
            });
        div()
            .v_flex()
            .section("notification-title", group_title("알림", None))
            .section("notification-controls", group)
            .when(!self.compact, |part| {
                part.section("notification-history", self.history(window, cx))
            })
    }

    /// 알림 기록 (`#notification-history-title` and its list).
    pub(super) fn history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.open_focus.prune(window);
        let palette = *theme::palette(cx);
        let title = group_heading(
            "알림 기록",
            Some(Hint::new("알림 기록", HISTORY_HINT)),
            Some(&self.history_focus),
        );
        let mut part = div().v_flex().section("history-title", title);
        if self.history.is_empty() {
            // `.group-empty`
            return part.section(
                "history-empty",
                a11y::text_node(
                    div().px(px(4.)).py(px(2.)).text_color(palette.muted),
                    "알림 기록이 없습니다.",
                ),
            );
        }
        let suppressed = self
            .history
            .iter()
            .filter(|item| is_suppressed(item))
            .count();
        let visible: Vec<_> = self
            .history
            .iter()
            .filter(|item| self.show_suppressed || !is_suppressed(item))
            .collect();
        let shown = if self.show_all_history {
            visible.len()
        } else {
            visible.len().min(HISTORY_PREVIEW)
        };
        let history_busy = self.history_busy;
        let rows = visible[..shown].iter().map(|item| {
            let activation = row_activation(item);
            let mut row = Row::new(item.title.clone()).detail(format!(
                "{} · {}",
                history_label(item),
                local_timestamp(Some(&item.event.created_at), "기록 없음", self.clock)
            ));
            if let Some(error) = &item.event.error {
                row = row.detail(error.clone());
            }
            if let Some(reason) = &item.event.reason {
                row = row.detail(reason.clone());
            }
            let focus = self.open_focus.get(item.event.id, cx);
            row.control(Preview::new(
                ("history-open-preview", item.event.id as u64),
                Subject::Notice(item.event.document_id),
                self.clock,
                &focus,
                Button::new(("history-open", item.event.id as usize))
                    .track_focus(&focus)
                    .link()
                    .role(Role::Button)
                    .label("열기")
                    .accessibility_label(format!("{} 공지 열기", item.title))
                    .disabled(history_busy)
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(PaneEvent::Open(activation.clone()))
                    })),
            ))
        });
        if shown > 0 {
            part = part.section(
                "history-list",
                Group::new("proactive-history").list("알림 기록").rows(rows),
            );
        }
        let total = visible.len();
        let all = self.show_all_history;
        // `.group-footer`
        part.section(
            "history-footer",
            div()
                .h_flex()
                .items_center()
                .gap(px(14.))
                .mt(px(8.))
                .when(suppressed > 0, |footer| {
                    let toggle = disclosure(
                        "history-suppressed",
                        "알리지 않은 공지도 보기",
                        self.show_suppressed,
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.show_suppressed = !this.show_suppressed;
                            cx.notify();
                        }),
                        cx,
                    );
                    #[cfg(test)]
                    let toggle = gpui_kit::test::TestSupportExt::test_support(toggle);
                    footer.child(toggle)
                })
                .child(div().flex_1())
                .when(total > HISTORY_PREVIEW, |footer| {
                    footer.child(
                        Button::new("history-all")
                            .link()
                            .role(Role::Button)
                            .label(if all {
                                "최근 기록만 보기".to_owned()
                            } else {
                                format!("모두 보기 ({total}개)")
                            })
                            .aria_expanded(all)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.show_all_history = !this.show_all_history;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("history-clear")
                        .link()
                        .role(Role::Button)
                        .loading(history_busy)
                        .label(if history_busy {
                            "기록을 비우는 중…"
                        } else {
                            "알림 기록 비우기"
                        })
                        .disabled(history_busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.clear_history(window, cx)
                        })),
                ),
        )
    }
}

impl Render for ProactivePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(from) = self.cleared_from.take() {
            if from.unmoved(window, cx) && !self.compact {
                a11y::focus(&self.history_focus, window, cx);
            }
        }
        let palette = *theme::palette(cx);
        let loaded = self.data.is_some() && self.lifecycle.is_some();
        let body = if self.loading {
            // `.loading`
            div()
                .child(
                    a11y::live_status(
                        ("proactive-loading", self.part as usize),
                        "설정을 불러오는 중입니다…",
                    )
                    .pb(px(25.))
                    .text_size(px(12.))
                    .text_color(palette.secondary),
                )
                .into_any_element()
        } else if loaded {
            match self.part {
                Part::Background => self.background(window, cx).into_any_element(),
                Part::Notifications => self.notifications(window, cx).into_any_element(),
                Part::Sync => self.sync(window, cx).into_any_element(),
            }
        } else {
            div()
                .child(
                    Button::new(("proactive-retry", self.part as usize))
                        .link()
                        .role(Role::Button)
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.load(cx);
                            cx.notify();
                        })),
                )
                .into_any_element()
        };
        div()
            .v_flex()
            // `.archive-error` (`role="alert"`)
            .when_some(self.error.clone(), |part, error| {
                part.section(
                    "proactive-error",
                    a11y::alert(("proactive-error", self.part as usize), error)
                        .py(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger),
                )
            })
            .section("proactive-body", body)
    }
}
