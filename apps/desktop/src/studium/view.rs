use super::{model::*, seat_map::MapInput, Action, Field, StudiumEvent, StudiumPage};
use crate::a11y::RevealExt as _;
use crate::states::{self, error_line, loading_status, section_heading};
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, LiveRegion as _},
    archive::count,
    clock::{self, ClockFormat},
    fonts,
    settings::widgets::{sync_select, trailing_select, Choice, Hint},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::studium::model::{Room, SeatData, Snapshot};

impl Render for StudiumPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        // Every part is scrolled into view as keyboard focus reaches it.
        let mut page = div()
            .w_full()
            .max_w(px(860.))
            .v_flex()
            .gap(px(28.))
            .text_size(px(13.));
        let error = self
            .error
            .as_ref()
            .or(self.poll_error.as_ref())
            .or(self.event_error.as_ref());
        // Nothing loaded: the error line carries the retry.
        let reload = !self.loading && self.snapshot.is_none();
        if let Some(error) = error {
            page = page.section(
                "studium-error",
                error_line(
                    "studium-error",
                    error.clone(),
                    reload.then(|| {
                        states::retry("studium-retry")
                            .on_click(cx.listener(|this, _, _, cx| this.load(false, cx)))
                    }),
                    &palette,
                ),
            );
        }
        let failed = error.is_some();
        page = page.section(
            "studium-mini-actions",
            actions()
                .gap(px(10.))
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(
                    button("studium-open-mini", "미니 창 열기")
                        .disabled(self.mini_busy)
                        .on_click(cx.listener(|this, _, _, cx| this.open_mini(cx))),
                ),
        );
        if let Some(error) = &self.mini_error {
            page = page.section(
                "studium-mini-error",
                error_line("studium-mini-error", error.clone(), None, &palette),
            );
        }
        if self.loading {
            return page.section(
                "studium-loading",
                loading_status(
                    "studium-loading",
                    "열람실 설정을 불러오는 중입니다…",
                    &palette,
                ),
            );
        }
        if self.snapshot.is_none() {
            if failed {
                return page;
            }
            return page.section(
                "studium-empty",
                button("studium-retry", states::RETRY)
                    .on_click(cx.listener(|this, _, _, cx| this.load(false, cx))),
            );
        }
        self.sync_controls(window, cx);
        self.keep_focus(window, cx);
        let value = self.snapshot.as_ref().unwrap();
        page.child(a11y::reveal(
            "studium-targets-unit",
            self.targets(value, &palette, cx),
        ))
        .child(a11y::reveal(
            "studium-automatic-unit",
            self.automatic(value, &palette, cx),
        ))
        .child(a11y::reveal(
            "studium-results-unit",
            self.results(value, &palette, window, cx),
        ))
    }
}

impl StudiumPage {
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for field in Field::ALL {
            let index = field as usize;
            let draft = field.draft(&self.drafts);
            if self.input_values[index] != draft {
                self.input_values[index] = draft.to_owned();
                self.inputs[index].update(cx, |input, cx| {
                    input.set_value(draft.to_owned(), window, cx)
                });
            }
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        if self.room_choices != value.preferences.room_ids {
            let choices: Vec<_> = selected(value).map(|room| (room.id, room.label)).collect();
            self.room_select.update(cx, |state, cx| {
                state.set_items(Choice::list(&choices), window, cx)
            });
            self.room_choices = choices.iter().map(|&(id, _)| id).collect();
        }
        if let Some(room) = self
            .room_choices
            .iter()
            .find(|&&id| id == value.preferences.view_room)
        {
            sync_select(&self.room_select, room, self.busy, window, cx);
        }
        sync_select(
            &self.alert_select,
            &self.drafts.alert.kind,
            self.busy,
            window,
            cx,
        );
    }

    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !window.is_window_active() {
            return;
        }
        if self.keep_automatic_focus {
            if window.focused(cx).is_none() {
                a11y::focus(&self.automatic_focus, window, cx);
            }
            self.keep_automatic_focus = false;
        }
        if self.keep_action_focus {
            let running = self.snapshot.as_ref().is_some_and(|value| value.running);
            let focus = window.focused(cx);
            if focus
                .as_ref()
                .is_none_or(|focus| focus == &self.start_focus || focus == &self.cancel_focus)
            {
                if running {
                    if self
                        .snapshot
                        .as_ref()
                        .is_some_and(|value| value.job_id.is_some())
                    {
                        a11y::focus(&self.cancel_focus, window, cx);
                    }
                } else {
                    a11y::focus(&self.start_focus, window, cx);
                }
                self.keep_action_focus = running;
            } else {
                self.keep_action_focus = false;
            }
        }
    }

    fn targets(&self, value: &Snapshot, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let disabled = self.busy || value.running;
        let dirty = self.drafts.targets_dirty(value);
        let empty = self.drafts.targets.is_empty();
        let rooms = div()
            .id("studium-targets")
            .test_support()
            .role(Role::Group)
            .aria_label("확인할 열람실 선택")
            .v_flex()
            .border_1()
            .border_color(palette.line)
            .rounded(radius::CARD)
            .bg(palette.pane)
            .children(value.rooms.iter().enumerate().map(|(index, room)| {
                let id = room.id;
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .min_h(px(42.))
                    .px(px(14.))
                    .py(px(8.))
                    .when(index > 0, |row| row.border_t_1().border_color(palette.line))
                    .child(
                        Checkbox::new(("studium-target", index))
                            .label(room.label)
                            .accessibility_label(format!(
                                "{}, 전체 {}석",
                                room.label, room.capacity
                            ))
                            .checked(self.drafts.targets.iter().any(|target| target == id))
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, checked, _, cx| {
                                this.drafts.targets.retain(|target| target != id);
                                if *checked {
                                    this.drafts.targets.push(id.into());
                                }
                                cx.notify();
                            })),
                    )
                    // The capacity, muted so it does not read as free seats.
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.muted)
                            .tabular()
                            .child(format!("전체 {}석", room.capacity)),
                    )
            }));
        section()
            .section("studium-target-title", header("studium-target-title", "확인할 열람실", Some("저장한 열람실을 지금 확인 버튼으로 한 번에 확인합니다. 선택을 바꾸기만 해서는 학교에 요청하지 않습니다. 조회 결과는 앱을 종료하면 지워집니다.")))
            .section("studium-target-rooms", rooms)
            .section("studium-target-actions", actions()
                .child(button("studium-target-save", "선택 저장").disabled(disabled || !dirty || empty)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some(value) = &this.snapshot else { return; };
                        let targets = &this.drafts.targets;
                        let view = &value.preferences.view_room;
                        let next = if targets.contains(view) {
                            view.clone()
                        } else if let Some(room) = value.rooms.iter().find(|room| targets.iter().any(|target| target == room.id)) {
                            room.id.into()
                        } else {
                            return;
                        };
                        this.act(Action::SaveTargets(targets.clone(), next), cx);
                    })))
                .when(empty, |row| row.child(validation("studium-target-required", "열람실을 하나 이상 선택해 주세요.", palette)))
                .when(dirty && !empty, |row| row.child(help("아직 저장하지 않은 선택입니다.", palette))))
    }

    fn automatic(&self, value: &Snapshot, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let active = value.automatic.active;
        let invalid = self.drafts.interval_value().is_none();
        section()
            .section("studium-auto-title", header("studium-auto-title", "자동 확인", Some("시작하면 저장한 열람실을 바로 확인합니다. 이미 확인 중이면 그 확인이 끝난 뒤 저장한 간격만큼 기다립니다. 일시정지하면 진행 중인 자동 확인은 취소되고, 직접 시작한 확인은 계속됩니다.")))
            .section("studium-auto-interval", actions()
                .child("자동 확인 간격 (2–60분)")
                .child(div().w(px(64.)).child(self.input(Field::Interval, "자동 확인 간격 (2–60분)")))
                .child(self.save_button(Field::Interval, "studium-interval-save", "간격 저장", invalid || !self.drafts.interval_dirty(value), cx))
                .child(self.cancel_button(Field::Interval, "studium-interval-cancel", "간격 변경 취소", !self.drafts.interval_editing, cx)))
            .section("studium-auto-interval-note", help(format!("저장한 간격 {}분. 간격 저장만으로 확인을 시작하지 않습니다. 변경한 간격은 다음 확인이 끝난 뒤 적용됩니다.", value.automatic.interval_minutes), palette))
            .when(invalid, |section| section.section("studium-auto-interval-invalid", validation("studium-interval-invalid", "2부터 60 사이의 정수를 입력해 주세요.", palette)))
            .section("studium-auto-toggle", actions().child(button("studium-automatic-toggle", if active { "자동 확인 일시정지" } else { "자동 확인 시작" })
                .track_focus(&self.automatic_focus)
                .disabled(self.busy)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.keep_automatic_focus = this.automatic_focus.is_focused(window);
                    this.act(if active { Action::AutomaticPause } else { Action::AutomaticStart }, cx);
                }))))
            .section("studium-auto-status", status("studium-automatic-status", automatic_status(value, self.clock), palette))
            .when_some(value.automatic.error.as_ref(), |section, error| {
                section.section("studium-automatic-error", error_line("studium-automatic-error", error.clone(), None, palette))
            })
            .section("studium-auto-note", help("앱 실행 중에만 동작하며, 앱을 다시 실행하면 자동 확인은 꺼집니다. 간격만 저장됩니다.", palette))
    }

    fn results(
        &self,
        value: &Snapshot,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let room = value
            .rooms
            .iter()
            .find(|room| room.id == value.preferences.view_room);
        let action_row = actions()
            .child(
                Button::new("studium-start")
                    .primary()
                    .small()
                    .label("지금 확인")
                    .track_focus(&self.start_focus)
                    .disabled(self.busy || value.running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.keep_action_focus = this.start_focus.is_focused(window);
                        this.act(Action::Start, cx);
                    })),
            )
            .when(value.running, |row| {
                row.child(
                    button("studium-cancel", "확인 취소")
                        .track_focus(&self.cancel_focus)
                        .disabled(self.busy || value.job_id.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(job) = this.snapshot.as_ref().and_then(|value| value.job_id)
                            {
                                this.keep_action_focus =
                                    this.cancel_focus.is_focused(window) || this.keep_action_focus;
                                this.act(Action::Cancel(job), cx);
                            }
                        })),
                )
            });
        let summaries = div()
            .id("studium-room-summary")
            .role(Role::List)
            .aria_label("열람실별 확인 상태")
            .v_flex()
            .border_t_1()
            .border_color(palette.line)
            .children(selected(value).enumerate().map(|(index, room)| {
                let state = value
                    .results
                    .iter()
                    .find(|result| result.room_id == room.id);
                div()
                    .id(("studium-summary", index))
                    .role(Role::ListItem)
                    .aria_label(format!("{} · {}", room.label, studium_state_label(state)))
                    .h_flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(palette.line)
                    .child(room.label)
                    .child(
                        div()
                            .text_color(palette.secondary)
                            .child(studium_state_label(state)),
                    )
            }));
        section()
            .child(a11y::reveal(
                "studium-actions-unit",
                actions()
                    .justify_between()
                    .child(header("studium-results-title", "좌석 현황", None))
                    .child(action_row),
            ))
            .section(
                "studium-results-status",
                status(
                    "studium-cycle-status",
                    cycle_status(value, self.notice),
                    palette,
                ),
            )
            .section("studium-results-rooms", summaries)
            .child(a11y::reveal(
                "studium-room-unit",
                actions().child("표시할 열람실").child(trailing_select(
                    &self.room_select,
                    px(230.),
                    "표시할 열람실",
                    self.busy,
                )),
            ))
            .section(
                "studium-room-detail",
                self.room_detail(value, room, palette, window, cx),
            )
    }

    fn room_detail(
        &self,
        value: &Snapshot,
        room: Option<&Room>,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = room.map_or("열람실", |room| room.label);
        let capacity = room.map_or(0, |room| room.capacity);
        let result = value
            .results
            .iter()
            .find(|state| state.room_id == value.preferences.view_room);
        let data = result.and_then(|state| state.result.as_ref());
        // An edited draft shows its ★ as it is clicked or typed.
        let draft = parse_favorites(&self.drafts.favorites, capacity)
            .ok()
            .filter(|_| self.drafts.favorites_editing);
        let favorites = saved_favorites(value);
        let shown_favorites = draft.as_deref().unwrap_or(favorites);
        let search = Search::parse(&self.drafts.search, capacity);
        self.map.update(cx, |map, cx| {
            map.sync(
                MapInput {
                    room_id: &value.preferences.view_room,
                    room_label: label,
                    job_id: value.job_id,
                    result,
                    favorites: shown_favorites,
                    search: match search {
                        Search::Number(number) => Some(number),
                        _ => None,
                    },
                    now: self.now,
                },
                window,
                cx,
            );
        });
        // Every line (the search field and 검색 해제 among them) is scrolled
        // into view as keyboard focus reaches it.
        let detail = div()
            .id("studium-room-detail")
            .role(Role::Group)
            .aria_label(format!("{label} 좌석 정보"))
            .v_flex()
            .gap(px(14.))
            .p(px(16.))
            .border_1()
            .border_color(palette.line)
            .rounded(radius::CARD)
            .bg(palette.pane)
            .section(
                "studium-room-title",
                heading("studium-room-title", label, 14.)
                    .track_focus(&self.map.read(cx).room_heading),
            )
            .child(a11y::reveal(
                "studium-favorites-unit",
                self.favorites_editor(room, favorites, data, palette, cx),
            ))
            .child(a11y::reveal(
                "studium-alert-unit",
                self.alert_editor(value, capacity, favorites, palette, cx),
            ))
            .section(
                "studium-seat-search",
                actions()
                    .child("빈 좌석 번호 검색")
                    .child(
                        div()
                            .w(px(110.))
                            .child(self.input(Field::Search, "빈 좌석 번호 검색")),
                    )
                    .child(self.cancel_button(
                        Field::Search,
                        "studium-clear-search",
                        "검색 해제",
                        search == Search::Empty,
                        cx,
                    )),
            )
            .when(search == Search::Invalid, |detail| {
                detail.section(
                    "studium-seat-search-invalid",
                    validation(
                        "studium-search-invalid",
                        format!("1부터 {capacity} 사이의 번호 하나를 입력해 주세요."),
                        palette,
                    ),
                )
            });
        if let Some(data) = data {
            let old = stale(&data.source_time, self.now);
            let (line, search_count) = seat_number_line(data, favorites, search);
            let checked = result.and_then(|state| state.checked_at.as_deref());
            let error = result.and_then(|state| state.error.as_ref());
            detail
                .section("studium-remaining", actions().id("studium-remaining").role(Role::Label)
                    .aria_value(format!("빈 좌석 {}석 / 전체 {}석", count(u64::from(data.remaining)), count(u64::from(data.total))))
                    .child("빈 좌석")
                    .child(div().text_size(px(20.)).font_weight(fonts::weight(650)).tabular().child(format!("{}석", count(u64::from(data.remaining)))))
                    .child(help_style(palette).tabular().child(format!("/ 전체 {}석", count(u64::from(data.total))))))
                .when(old, |detail| detail.section("studium-stale", warning("studium-stale", "오래되었거나 PC 시계와 맞지 않는 정보입니다. 지금 확인을 눌러 다시 확인해 주세요.", palette)))
                .when_some(search_count, |detail, matches| detail.section("studium-search-count", status("studium-search-count",
                    format!("전체 빈 좌석 {}석 · 검색 결과 {matches}개{}", data.remaining, if old { " · 이전 조회 기준" } else { "" }), palette)))
                .section("studium-numbers", div().id("studium-numbers").test_support().role(Role::Label).aria_value(format!("빈 좌석 번호: {line}"))
                    .v_flex().gap(px(6.)).child(help_style(palette).child("빈 좌석 번호"))
                    .child(div().line_height(relative(1.8)).font_weight(fonts::weight(500)).tabular().child(preferred_numbers(line, palette))))
                .when(search != Search::Empty && data.seat_numbers.is_none(), |detail| detail.section("studium-search-unavailable", help("좌석 번호를 확인하지 못해 검색할 수 없습니다.", palette)))
                .child(a11y::reveal("studium-map-unit", self.map.clone()))
                .when_some(error, |detail, error| {
                    detail.section("studium-result-error", error_line("studium-result-error", error.clone(), None, palette))
                })
                .section("studium-freshness", freshness_line("studium-freshness", &data.source_time, checked, self.now, self.clock, palette))
        } else {
            detail
                .section(
                    "studium-empty-result",
                    status("studium-empty-result", studium_state_label(result), palette),
                )
                .when(search != Search::Empty, |detail| {
                    detail.section(
                        "studium-search-needs-result",
                        help("좌석 번호를 확인한 뒤 검색할 수 있습니다.", palette),
                    )
                })
                .when_some(
                    result.and_then(|state| state.error.as_ref()),
                    |detail, error| {
                        detail.section(
                            "studium-result-error",
                            error_line("studium-result-error", error.clone(), None, palette),
                        )
                    },
                )
        }
    }

    fn favorites_editor(
        &self,
        room: Option<&Room>,
        favorites: &[u32],
        data: Option<&SeatData>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let capacity = room.map_or(0, |room| room.capacity);
        let parsed = parse_favorites(&self.drafts.favorites, capacity);
        let dirty = favorites_dirty(&parsed, favorites);
        editor(palette)
            .child(heading("studium-favorites-title", "선호 좌석", 13.))
            .child("선호 좌석 번호")
            .child(self.input(Field::Favorites, "선호 좌석 번호"))
            .child(actions()
                .child(self.save_button(Field::Favorites, "studium-favorites-save", "선호 좌석 저장", !dirty || parsed.is_err(), cx))
                .child(self.cancel_button(Field::Favorites, "studium-favorites-cancel", "선호 좌석 변경 취소", !self.drafts.favorites_editing, cx)))
            .child(help(format!("{}의 1–{capacity}번을 쉼표나 공백으로 구분합니다. 빈칸으로 저장하면 선호 설정을 지웁니다.", room.map_or("열람실", |room| room.label)), palette))
            .children(parsed.err().map(|error| validation("studium-favorites-invalid", error, palette)))
            .child(help(format!("저장한 선호 좌석: {}", if favorites.is_empty() { "없음".into() } else { format!("{}번", join_numbers(favorites)) }), palette))
            .child(status("studium-favorites-availability", favorite_availability(favorites, data, self.now), palette))
            .child(help("표시할 열람실을 바꾸면 저장하지 않은 선호 번호와 검색을 초기화합니다. 확인 대상에서 뺀 열람실의 선호 설정은 그대로 남습니다.", palette))
    }

    fn alert_editor(
        &self,
        value: &Snapshot,
        capacity: u32,
        favorites: &[u32],
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let alert = &self.drafts.alert;
        let saved = saved_alert(value);
        let invalid = alert.input(capacity, favorites).is_none();
        let context = &self.notification;
        let policy = if context.loading {
            "전체 알림 설정과 권한을 확인하고 있습니다."
        } else {
            notification_policy_status(
                context.enabled,
                context
                    .settings
                    .as_ref()
                    .map(|settings| settings.notifications_enabled),
                context.authorization,
            )
        };
        editor(palette)
            .child(heading("studium-alert-title", "좌석 알림 조건", 13.))
            .child(Checkbox::new("studium-alert-toggle").label("이 열람실 좌석 알림").checked(alert.enabled)
                .disabled(self.busy)
                .on_click(cx.listener(|this, enabled, _, cx| {
                    this.drafts.alert.enabled = *enabled;
                    this.drafts.alert.editing = true;
                    cx.notify();
                })))
            .child("알림 조건")
            .child(trailing_select(&self.alert_select, px(200.), "알림 조건", self.busy))
            .when(alert.kind == AlertKind::Remaining, |editor| editor
                .child("알림을 보낼 최소 빈 좌석 수")
                .child(div().w(px(120.)).child(self.input(Field::AlertMinimum, "알림을 보낼 최소 빈 좌석 수"))))
            .child(actions()
                .child(self.save_button(Field::AlertMinimum, "studium-alert-save", "알림 조건 저장", invalid || !alert.dirty(saved), cx))
                .child(self.cancel_button(Field::AlertMinimum, "studium-alert-cancel", "알림 조건 변경 취소", !alert.editing, cx)))
            .when(alert.kind == AlertKind::Preferred && favorites.is_empty(), |editor| editor.child(validation("studium-alert-favorites-required", "선호 좌석 알림을 켜려면 이 열람실의 선호 번호를 먼저 저장해 주세요.", palette)))
            .when(invalid && !(alert.kind == AlertKind::Preferred && favorites.is_empty()), |editor| editor.child(validation("studium-alert-invalid", format!("1부터 {capacity} 사이의 정수를 입력해 주세요."), palette)))
            .child(help(format!("저장한 조건: {}", saved_alert_label(saved)), palette))
            .child(help("최신 조회가 조건을 처음 만족하면 한 번 알립니다. 이후 조건을 벗어났다가 다시 만족하면 다시 알립니다. 조회에 실패했을 때는 반복해서 알리지 않습니다. 조건을 저장하기만 해서는 조회하거나 알리지 않습니다.", palette))
            .child(status("studium-notification-policy", policy, palette))
            .children(context.settings.as_ref().filter(|settings| settings.quiet_hours.enabled).map(|settings| {
                let quiet = &settings.quiet_hours;
                help(format!("조용한 시간 {}–{}(PC 현지 시각)에는 알리지 않습니다.", clock::wall_time(&quiet.start, self.clock), clock::wall_time(&quiet.end, self.clock)), palette)
            }))
            .child(help("전체 알림의 10분당 최대 3회 제한도 적용됩니다. 조용한 시간이나 횟수 제한 때문에 보내지 못하면 다음 조회에서 다시 판단합니다. 알림을 눌렀을 때 빈자리가 남아 있다고 보장하지 않습니다.", palette))
            .child(actions()
                .child(button("studium-notification-settings", if context.enabled { "알림 설정 열기" } else { "확장 기능 설정 열기" })
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(StudiumEvent::Settings))))
                .child(button("studium-notification-refresh", "알림 상태 새로 확인")
                    .disabled(context.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.load_notification_context(cx)))))
            .children(context.error.as_ref().map(|error| error_line("studium-notification-error", error.clone(), None, palette)))
            .children(value.alert_error.as_ref().map(|error| error_line("studium-alert-error", format!("좌석 알림 전달 상태: {error}"), None, palette)))
    }

    fn input(&self, field: Field, label: &'static str) -> Input {
        Input::new(&self.inputs[field as usize])
            .small()
            .w_full()
            .aria_label(label)
            .disabled(self.busy)
    }

    fn save_button(
        &self,
        field: Field,
        id: &'static str,
        label: &'static str,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        button(id, label)
            .disabled(disabled || self.busy)
            .on_click(cx.listener(move |this, _, _, cx| this.save_field(field, cx)))
    }

    fn cancel_button(
        &self,
        field: Field,
        id: &'static str,
        label: &'static str,
        disabled: bool,
        cx: &Context<Self>,
    ) -> Button {
        button(id, label)
            .disabled(disabled || self.busy)
            .on_click(cx.listener(move |this, _, window, cx| this.cancel_edit(field, window, cx)))
    }
}

fn preferred_numbers(line: String, palette: &Palette) -> StyledText {
    let style = HighlightStyle {
        background_color: Some(palette.field.into()),
        font_weight: Some(fonts::weight(650)),
        ..Default::default()
    };
    let ranges: Vec<_> = line
        .match_indices("★ ")
        .map(|(start, _)| {
            let end = line[start..]
                .find([',', '번'])
                .map_or(line.len(), |len| start + len);
            (start..end, style)
        })
        .collect();
    StyledText::new(line).with_highlights(ranges)
}

/// The shared layout for the target, automatic check and result sections.
fn section() -> Div {
    div().v_flex().gap(px(10.))
}

fn editor(palette: &Palette) -> Div {
    div()
        .v_flex()
        .gap(px(8.))
        .pb(px(14.))
        .border_b_1()
        .border_color(palette.line)
}

pub(super) fn actions() -> Div {
    div().h_flex().items_center().flex_wrap().gap(px(8.))
}

pub(super) fn button(id: &'static str, label: &'static str) -> Button {
    Button::new(id).outline().small().label(label)
}

fn header(id: &'static str, label: &'static str, hint: Option<&'static str>) -> Div {
    actions()
        .child(section_heading(id, label))
        .children(hint.map(|hint| Hint::new(label, hint)))
}

pub(super) fn heading(id: &'static str, label: &'static str, size: f32) -> a11y::Node {
    div()
        .id(id)
        .test_support()
        .role(Role::Heading)
        .aria_label(label)
        .text_size(px(size))
        .font_weight(fonts::weight(650))
        .child(label)
}

/// An explanation line, read as a label.
pub(super) fn help(line: impl Into<SharedString>, palette: &Palette) -> a11y::Node {
    states::footnote(line, palette).mt_0()
}

pub(super) fn help_style(palette: &Palette) -> Div {
    div()
        .text_size(px(12.))
        .line_height(relative(1.6))
        .text_color(palette.secondary)
}

/// A named status line, silent: most of the page's lines change with the
/// automatic checks or the clock (`a11y` live rule).
pub(super) fn status(
    id: &'static str,
    line: impl Into<SharedString>,
    palette: &Palette,
) -> a11y::Node {
    let line = line.into();
    help_style(palette)
        .id(id)
        .test_support()
        .role(Role::Status)
        .aria_label(line.clone())
        .child(line)
}

/// The one freshness line of a seat result (`2분 전 기준`, in the danger
/// color once stale), with the source time in Korean time in its tooltip and
/// name and the time Rhythm received it in its description. Silent, as the
/// clock changes it.
pub(super) fn freshness_line(
    id: &'static str,
    source: &str,
    checked: Option<&str>,
    now: Timestamp,
    format: ClockFormat,
    palette: &Palette,
) -> a11y::Node {
    let line = freshness(source, now);
    let node = status(id, line.clone(), palette)
        .aria_label(format!("{line} · {}", source_time(source, format)))
        .aria_description(format!("확인 시각 {}", seoul_clock(checked, format)))
        .when(stale(source, now), |line| line.text_color(palette.danger))
        .tabular();
    source_tooltip(node, source, format)
}

/// The source time a freshness text stands for: `기준 시각 12. 15. 오후
/// 3:55:37 한국시간`.
fn source_time(source: &str, format: ClockFormat) -> SharedString {
    format!("기준 시각 {}", seoul_clock(Some(source), format)).into()
}

/// Shows the source time behind a relative freshness text as its tooltip.
pub(super) fn source_tooltip<E: StatefulInteractiveElement>(
    element: E,
    source: &str,
    format: ClockFormat,
) -> E {
    let text = source_time(source, format);
    element.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

/// A warning in the danger color that the clock brings (old seat data),
/// so it stays silent (`a11y` live rule).
pub(super) fn warning(
    id: &'static str,
    line: impl Into<SharedString>,
    palette: &Palette,
) -> a11y::Node {
    status(id, line, palette).text_color(palette.danger)
}

/// A message about what the user entered, announced when it appears.
pub(super) fn validation(
    id: &'static str,
    line: impl Into<SharedString>,
    palette: &Palette,
) -> a11y::Live {
    status(id, line, palette)
        .text_color(palette.danger)
        .live(accesskit::Live::Polite)
}
