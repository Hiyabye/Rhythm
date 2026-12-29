use super::{model::*, seat_map::MapInput, Action, Field, StudiumPage};
use crate::a11y::RevealExt as _;
use crate::states::{self, error_line, loading_status};
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, LiveRegion as _, Press as _},
    archive::count,
    clock::ClockFormat,
    fonts,
    motion::{self, GlideTargetExt as _},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::Input,
        switch::Switch,
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::studium::model::{Room, RoomStatus, Snapshot};

impl Render for StudiumPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        // Every part is scrolled into view as keyboard focus reaches it.
        let mut page = div().w_full().v_flex().gap(px(24.)).text_size(px(13.));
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
                            .on_click(cx.listener(|this, _, _, cx| this.load(cx)))
                    }),
                    &palette,
                ),
            );
        }
        let failed = error.is_some();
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
                    .on_click(cx.listener(|this, _, _, cx| this.load(cx))),
            );
        }
        self.sync_controls(window, cx);
        self.keep_focus(window, cx);
        let value = self.snapshot.as_ref().unwrap();
        page.child(a11y::reveal(
            "studium-toolbar-unit",
            self.toolbar(value, &palette, cx),
        ))
        .when_some(self.mini_error.clone(), |page, error| {
            page.section(
                "studium-mini-error",
                error_line("studium-mini-error", error, None, &palette),
            )
        })
        .when_some(value.automatic.error.clone(), |page, error| {
            page.section(
                "studium-automatic-error",
                error_line("studium-automatic-error", error, None, &palette),
            )
        })
        .child(a11y::reveal(
            "studium-results-unit",
            self.results(value, &palette, window, cx),
        ))
    }
}

impl StudiumPage {
    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = Field::Search as usize;
        if self.input_values[index] != self.search {
            let value = self.search.clone();
            self.input_values[index].clone_from(&value);
            self.inputs[index].update(cx, |input, cx| input.set_value(value, window, cx));
        }
    }

    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !window.is_window_active() {
            return;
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

    /// 지금 확인, 자동 확인 and the mini window, then the answer. Only the
    /// manual check and the automatic switch start school requests.
    fn toolbar(
        &self,
        value: &Snapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let running = value.running;
        let action_row = actions()
            .child(
                Button::new("studium-start")
                    .primary()
                    .small()
                    .label("지금 확인")
                    .track_focus(&self.start_focus)
                    .disabled(self.busy || running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.keep_action_focus = this.start_focus.is_focused(window);
                        this.act(Action::Start, cx);
                    })),
            )
            .when(running, |row| {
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
        let automatic = actions()
            .gap(px(10.))
            .child(
                Switch::new("studium-automatic-switch")
                    .small()
                    .label("자동 확인")
                    .accessibility_label("자동 확인")
                    .checked(value.automatic.active)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.act(
                            if *checked {
                                Action::AutomaticStart
                            } else {
                                Action::AutomaticPause
                            },
                            cx,
                        );
                    })),
            )
            .child(status(
                "studium-automatic-status",
                automatic_status(value, self.clock),
                palette,
            ));
        div()
            .id("studium-toolbar")
            .test_support()
            .h_flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(actions().gap(px(12.)).child(action_row).child(automatic))
            .child(
                button("studium-open-mini", "미니 창 열기")
                    .disabled(self.mini_busy)
                    .on_click(cx.listener(|this, _, _, cx| this.open_mini(cx))),
            )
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
        section()
            .section(
                "studium-results-status",
                status("studium-cycle-status", cycle_status(value), palette),
            )
            .section("studium-results-rooms", self.room_rows(value, palette, cx))
            .section(
                "studium-room-detail",
                self.room_detail(value, room, palette, window, cx),
            )
    }

    /// One selectable row per checked room: name, the large count and the
    /// one freshness line, or the room's state. Choosing a row makes it the
    /// shown room and starts no school request; the selection background
    /// glides like the sidebar's and the meal tabs'.
    fn room_rows(
        &self,
        value: &Snapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut list = div()
            .id("studium-rooms")
            .test_support()
            .role(Role::List)
            .aria_label("열람실별 좌석 현황")
            .relative()
            .v_flex()
            .border_1()
            .border_color(palette.line)
            .rounded(radius::CARD)
            .bg(palette.pane)
            .overflow_hidden()
            .child(
                motion::glide("studium-room-glide")
                    .bg(palette.soft)
                    .rounded(radius::ROW),
            );
        for (index, room) in selected(value).enumerate() {
            let id = room.id;
            let active = id == value.preferences.view_room;
            let state = value.results.iter().find(|result| result.room_id == id);
            let data = state.and_then(|state| state.result.as_ref());
            let fresh = data.map(|data| freshness(&data.source_time, self.now));
            let old = data.is_some_and(|data| stale(&data.source_time, self.now));
            let mut name = format!("{} · {}", room.label, studium_state_label(state));
            if let (Some(data), Some(fresh)) = (data, &fresh) {
                name.push_str(&format!(
                    " · {fresh} · 기준 시각 {}",
                    seoul_clock(Some(&data.source_time), self.clock)
                ));
            }
            let numbered = state.is_some_and(|state| {
                matches!(state.status, RoomStatus::Ready | RoomStatus::CountOnly)
            });
            let (count_label, shown) = match data {
                Some(data) if numbered => (
                    Some(
                        actions()
                            .items_baseline()
                            .gap_x(px(4.))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(fonts::weight(650))
                                    .tabular()
                                    .child(format!("{}석", count(u64::from(data.remaining)))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(palette.muted)
                                    .tabular()
                                    .child(format!("/ 전체 {}석", count(u64::from(data.total)))),
                            )
                            .into_any_element(),
                    ),
                    div()
                        .h_flex()
                        .items_center()
                        .gap_x(px(6.))
                        .when_some(fresh.clone(), |values, fresh| {
                            values.child(source_tooltip(
                                div()
                                    .id(SharedString::from(format!("studium-room-fresh-{id}")))
                                    .text_size(px(12.))
                                    .text_color(if old {
                                        palette.danger
                                    } else {
                                        palette.secondary
                                    })
                                    .tabular()
                                    .child(fresh),
                                &data.source_time,
                                self.clock,
                            ))
                        })
                        .when(
                            state.is_some_and(|state| state.status == RoomStatus::CountOnly),
                            |values| {
                                values.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(palette.secondary)
                                        .child("번호 확인 안 됨"),
                                )
                            },
                        )
                        .into_any_element(),
                ),
                _ => (
                    None,
                    div()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .child(studium_state_label(state))
                        .into_any_element(),
                ),
            };
            list = list.child(
                div()
                    .id(SharedString::from(format!("studium-room-{id}")))
                    .test_support()
                    .tab_index(0)
                    .role(Role::ListItem)
                    .aria_label(name)
                    .aria_selected(active)
                    .relative()
                    .h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .min_h(px(54.))
                    .px(px(14.))
                    .py(px(9.))
                    .when(index > 0, |row| row.border_t_1().border_color(palette.line))
                    .cursor_pointer()
                    .when(!active, |row| {
                        row.child(motion::hover_layer("hover", palette.hover, radius::ROW))
                    })
                    .focus_visible(|row| a11y::focus_ring(row, palette.accent))
                    .when(active, |row| row.font_weight(fonts::weight(600)))
                    .child(div().min_w_0().truncate().child(room.label))
                    .child(
                        div()
                            .h_flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.))
                            .when_some(count_label, |values, count_label| values.child(count_label))
                            .child(shown),
                    )
                    .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.busy
                            || this.loading
                            || this
                                .snapshot
                                .as_ref()
                                .is_some_and(|value| value.preferences.view_room == id)
                        {
                            return;
                        }
                        this.act(Action::SetViewRoom(id), cx);
                    }))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if !matches!(event.keystroke.key.as_str(), "enter" | "return" | "space") {
                            return;
                        }
                        cx.stop_propagation();
                        if this.busy
                            || this.loading
                            || this
                                .snapshot
                                .as_ref()
                                .is_some_and(|value| value.preferences.view_room == id)
                        {
                            return;
                        }
                        this.act(Action::SetViewRoom(id), cx);
                    }))
                    .glide_target("studium-room-glide", id, active),
            );
        }
        list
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
        let favorites = saved_favorites(value);
        let search = Search::parse(&self.search, capacity);
        self.map.update(cx, |map, cx| {
            map.sync(
                MapInput {
                    room_id: &value.preferences.view_room,
                    room_label: label,
                    job_id: value.job_id,
                    result,
                    favorites,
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
            );
        let detail = if let Some(data) = data {
            let old = stale(&data.source_time, self.now);
            let (line, search_count) = seat_number_line(data, favorites, search);
            let checked = result.and_then(|state| state.checked_at.as_deref());
            let error = result.and_then(|state| state.error.as_ref());
            detail
                .section(
                    "studium-remaining",
                    actions()
                        .id("studium-remaining")
                        .role(Role::Label)
                        .aria_value(format!(
                            "빈 좌석 {}석 / 전체 {}석",
                            count(u64::from(data.remaining)),
                            count(u64::from(data.total))
                        ))
                        .child("빈 좌석")
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(fonts::weight(650))
                                .tabular()
                                .child(format!("{}석", count(u64::from(data.remaining)))),
                        )
                        .child(
                            help_style(palette)
                                .tabular()
                                .child(format!("/ 전체 {}석", count(u64::from(data.total)))),
                        )
                        .child(div().ml_auto().child(freshness_line(
                            "studium-freshness",
                            &data.source_time,
                            checked,
                            self.now,
                            self.clock,
                            palette,
                        ))),
                )
                .when_some(search_count, |detail, matches| {
                    detail.section(
                        "studium-search-count",
                        status(
                            "studium-search-count",
                            format!(
                                "전체 빈 자리 {}석 · 검색 결과 {matches}개{}",
                                data.remaining,
                                if old { " · 이전 확인 기준" } else { "" }
                            ),
                            palette,
                        ),
                    )
                })
                .section(
                    "studium-numbers",
                    div()
                        .id("studium-numbers")
                        .test_support()
                        .role(Role::Label)
                        .aria_value(format!("빈 좌석 번호: {line}"))
                        .v_flex()
                        .gap(px(6.))
                        .child(help_style(palette).child("빈 좌석 번호"))
                        .child(
                            div()
                                .line_height(relative(1.8))
                                .font_weight(fonts::weight(500))
                                .tabular()
                                .child(preferred_numbers(line, palette)),
                        ),
                )
                .child(self.search_row(capacity, search, cx))
                .when(
                    search != Search::Empty && data.seat_numbers.is_none(),
                    |detail| {
                        detail.section(
                            "studium-search-unavailable",
                            help("좌석 번호를 확인하지 못해 검색할 수 없습니다.", palette),
                        )
                    },
                )
                .when_some(self.favorite_notice.clone(), |detail, notice| {
                    detail.section(
                        "studium-favorite-notice",
                        status("studium-favorite-notice", notice, palette)
                            .live(accesskit::Live::Polite),
                    )
                })
                .child(a11y::reveal("studium-map-unit", self.map.clone()))
                .when_some(error, |detail, error| {
                    detail.section(
                        "studium-result-error",
                        error_line("studium-result-error", error.clone(), None, palette),
                    )
                })
        } else {
            detail
                .section(
                    "studium-empty-result",
                    status("studium-empty-result", studium_state_label(result), palette),
                )
                .child(self.search_row(capacity, search, cx))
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
        };
        detail
    }

    fn search_row(&self, capacity: u32, search: Search, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        actions()
            .section(
                "studium-seat-search",
                actions()
                    .child("빈 좌석 번호 검색")
                    .child(
                        div()
                            .w(px(110.))
                            .child(self.input(Field::Search, "빈 좌석 번호 검색")),
                    )
                    .when(search != Search::Empty, |row| {
                        row.child(
                            button("studium-clear-search", "검색 해제")
                                .disabled(self.busy)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.search.clear();
                                    let input = this.inputs[Field::Search as usize]
                                        .read(cx)
                                        .focus_handle(cx);
                                    a11y::focus(&input, window, cx);
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .when(search == Search::Invalid, |detail| {
                detail.section(
                    "studium-seat-search-invalid",
                    validation(
                        "studium-search-invalid",
                        format!("1부터 {capacity} 사이의 정수를 입력해 주세요."),
                        &palette,
                    ),
                )
            })
    }

    fn input(&self, field: Field, label: &'static str) -> Input {
        Input::new(&self.inputs[field as usize])
            .small()
            .w_full()
            .aria_label(label)
            .disabled(self.busy)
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

/// The shared layout for the toolbar and the result sections.
fn section() -> Div {
    div().v_flex().gap(px(14.))
}

pub(super) fn actions() -> Div {
    div().h_flex().items_center().flex_wrap().gap(px(8.))
}

pub(super) fn button(id: &'static str, label: &'static str) -> Button {
    Button::new(id).outline().small().label(label)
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
