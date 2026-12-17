//! Drawing the two parts: 시작과 종료 and 자동 동기화, the 알림 switch with
//! its permission, sensitivity and quiet hours, and 알림 기록.

use super::{
    model::{
        availability_detail, history_label, local_timestamp, login_detail, notifications_locked,
        row_activation, scheduler_error, scheduler_line_in, status_detail, status_label, tray_name,
        Sender, Status, HISTORY_HINT, HISTORY_PREVIEW, INTERVALS, INTERVAL_WIDTH, SENSITIVITIES,
        SENSITIVITY_WIDTH, SYNC_HINT,
    },
    ChoiceSelect, LifecycleChange, PaneEvent, Part, ProactivePane,
};
use crate::{
    a11y::{self, RevealExt as _},
    calendar::time_field::{TimeChanged, TimeField},
    icon::{icon, Name},
    preview::{Preview, Subject},
    settings::widgets::{
        group_heading, group_title, sync_select, trailing_select, Choice, Group, Hint, Row,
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
use jiff::tz::TimeZone;
use rhythm_core::storage::proactive::{NotificationSensitivity, QuietHours};
use std::{cell::Cell, rc::Rc};

impl ProactivePane {
    fn interval_select(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ChoiceSelect<u32> {
        let current = self
            .data
            .as_ref()
            .map_or(0, |data| data.settings.scheduler_interval_minutes);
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

    pub(super) fn background(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let windows = cfg!(windows);
        let tray = crate::lifecycle::tray_available(cx);
        let tray_name = tray_name(windows);
        let interval = self.interval_select(window, cx);
        let palette = *theme::palette(cx);
        let busy = self.busy;
        let (Some(data), Some(lifecycle)) = (&self.data, &self.lifecycle) else {
            return div();
        };
        let settings = &data.settings;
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
        let scheduler_enabled = settings.scheduler_enabled;
        let mut sync_group = Group::new("proactive-sync").row(
            Row::new("새 공지 자동 확인").control(
                Switch::new("scheduler-enabled")
                    .checked(scheduler_enabled)
                    .disabled(busy)
                    .accessibility_label("새 공지 자동 확인")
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
        );
        if !self.compact {
            sync_group = sync_group.row(
                Row::new("일시 중지").control(
                    Switch::new("scheduler-paused")
                        .checked(settings.scheduler_paused)
                        .disabled(busy || !scheduler_enabled)
                        .accessibility_label("일시 중지 (새 공지 자동 확인)")
                        .on_click(cx.listener(|this, checked: &bool, _, cx| {
                            let paused = *checked;
                            this.save(move |settings| settings.scheduler_paused = paused, cx)
                        })),
                ),
            );
        }
        sync_group = sync_group.row(Row::new("확인 간격").control(trailing_select(
            &interval,
            INTERVAL_WIDTH,
            "확인 간격",
            busy || !scheduler_enabled,
        )));
        if !self.compact {
            let mut status = Row::new("상태").detail(scheduler_line_in(
                &data.scheduler,
                self.clock,
                &TimeZone::system(),
            ));
            if let Some(error) = scheduler_error(&data.scheduler) {
                status = status.error_detail(error);
            }
            sync_group = sync_group.row(status.control(refresh_button(
                "scheduler-refresh",
                "백그라운드 상태 다시 확인",
                busy,
                palette.secondary,
                cx,
            )));
        }
        div()
            .v_flex()
            .section("lifecycle-title", group_title("시작과 종료", None))
            .section("lifecycle-controls", lifecycle_group)
            .section(
                "scheduler-title",
                group_title("자동 동기화", Some(Hint::new("자동 동기화", SYNC_HINT))),
            )
            .section("scheduler-controls", sync_group)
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
        let mut permission = Row::new("운영체제 알림 권한").detail(status_label(status, windows));
        if let Some(detail) = status_detail(status, windows) {
            permission = permission.detail(detail);
        }
        if status == Status::NotDetermined {
            if windows {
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
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.test_notification(cx)
                            })),
                    );
            } else if prompt {
                permission = permission.control(Hint::new(
                    "권한 요청",
                    "누를 때만 운영체제 권한 요청 창이 뜹니다.",
                ));
            }
        }
        if prompt {
            permission = permission.control(
                Button::new("notification-permission")
                    .outline()
                    .small()
                    .label("권한 요청")
                    .accessibility_label("운영체제 알림 권한 요청")
                    .disabled(busy || status == Status::Unavailable)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| this.request_permission(cx)),
                    ),
            );
        }
        permission = permission.control(refresh_button(
            "notification-refresh",
            "알림 권한 상태 다시 확인",
            busy,
            palette.secondary,
            cx,
        ));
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
                            let enabled = *checked;
                            this.save(move |settings| settings.notifications_enabled = enabled, cx)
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
            .row(
                Row::new("방해 금지 시간")
                    .hint(Hint::new(
                        "방해 금지 시간",
                        "이 시간의 알림은 끝난 뒤에 보냅니다. 자정을 넘겨도 됩니다.",
                    ))
                    .control(
                        // `.time-range`
                        div()
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_color(palette.secondary)
                            .child(start)
                            .child(div().child("–"))
                            .child(end),
                    )
                    .control(
                        Switch::new("quiet-hours")
                            .checked(quiet.enabled)
                            .disabled(busy)
                            .accessibility_label("방해 금지 시간")
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                let enabled = *checked;
                                this.save(
                                    move |settings| settings.quiet_hours.enabled = enabled,
                                    cx,
                                )
                            })),
                    ),
            );
        div()
            .v_flex()
            .mt(px(14.))
            .section("notification-controls", group)
            .when(!self.compact, |part| {
                part.section("notification-history", self.history(window, cx))
            })
    }

    /// 알림 기록 (`#notification-history-title` and its list).
    pub(super) fn history(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.open_focus.prune(window);
        let palette = *theme::palette(cx);
        let mut title = group_heading(
            "알림 기록",
            Some(Hint::new("알림 기록", HISTORY_HINT)),
            Some(&self.history_focus),
        );
        if std::mem::take(&mut self.reveal) {
            title = title.relative().child(self.reveal_target(window));
        }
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
        let shown = if self.show_all_history {
            self.history.len()
        } else {
            self.history.len().min(HISTORY_PREVIEW)
        };
        let history_busy = self.history_busy;
        let rows = self.history[..shown].iter().map(|item| {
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
        part = part.section(
            "history-list",
            Group::new("proactive-history").list("알림 기록").rows(rows),
        );
        let total = self.history.len();
        let all = self.show_all_history;
        // `.group-footer`
        part.section(
            "history-footer",
            div()
                .h_flex()
                .justify_end()
                .gap(px(14.))
                .mt(px(8.))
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

    /// Measures the 알림 기록 heading as it is painted, then on the next
    /// frame scrolls the page so it sits at the top (as far as the page
    /// scrolls) and focuses it.
    fn reveal_target(&self, window: &mut Window) -> impl IntoElement {
        let target = Rc::new(Cell::new(None::<Bounds<Pixels>>));
        let measured = target.clone();
        let scroll = self.scroll.clone();
        let focus = self.history_focus.clone();
        window.on_next_frame(move |window, cx| {
            if let Some(bounds) = target.get() {
                let offset = scroll.offset();
                let max = scroll.max_offset();
                // Offsets grow more negative as the page scrolls down.
                let mut top = offset.y - (bounds.top() - scroll.bounds().top());
                if top < -max.y {
                    top = -max.y;
                }
                if top > px(0.) {
                    top = px(0.);
                }
                scroll.set_offset(point(offset.x, top));
                window.refresh();
            }
            focus.focus(window, cx);
        });
        canvas(
            move |bounds, _, _| measured.set(Some(bounds)),
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// `.row-icon` with the refresh mark, which reads everything again.
fn refresh_button(
    id: &'static str,
    label: &'static str,
    busy: bool,
    color: Rgba,
    cx: &mut Context<ProactivePane>,
) -> impl IntoElement {
    Button::new(id)
        .ghost()
        .small()
        .text_color(color)
        .icon(icon(Name::Refresh).size(px(15.)))
        .accessibility_label(label)
        .disabled(busy)
        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
            this.load(cx);
            cx.notify();
        }))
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
