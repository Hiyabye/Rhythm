//! The mini window reads and acts only through `App::studium_mini()`, plus the
//! shell's own window controls (`mini.rs`): no backup, extension, credential
//! or settings write other than the display room.

use super::{
    mini,
    model::{selected, stale, studium_state_label},
    view::{actions, button, help, status},
};
use crate::a11y::RevealExt as _;
use crate::states::{self, error_line, loading_status};
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    backend::Backend,
    clock::{self, ClockFormat},
    fonts,
    motion::{self, Enter, EnterExt as _},
    reader::archive_error,
    settings::widgets::{sync_select, Choice},
    theme::{self, radius, text, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        select::{Select, SelectEvent, SelectState},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::{
    extensions::STUDIUM,
    shell::Event,
    studium::model::{RoomState, Snapshot},
};
use std::time::Duration;

/// What the view shows below its window controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Loading,
    /// The first read failed: 다시 시도.
    Reload,
    Disabled,
    Ready,
}

fn phase(loading: bool, loaded: bool, enabled: bool) -> Phase {
    if loading {
        Phase::Loading
    } else if !loaded {
        Phase::Reload
    } else if !enabled {
        Phase::Disabled
    } else {
        Phase::Ready
    }
}

/// `11. 10. 오전 12:00:00` in Korean time (the mini view's `clock`), or
/// 확인 불가.
fn seoul_clock(value: Option<&str>, format: ClockFormat) -> String {
    let Some(at) = value.and_then(|at| at.parse::<Timestamp>().ok()) else {
        return "확인할 수 없음".into();
    };
    let seoul = clock::KST.to_datetime(at);
    format!(
        "{} {}",
        seoul.strftime("%-m. %-d."),
        clock::time(seoul.time(), true, format)
    )
}

/// The automatic check's status line.
fn automatic_line(value: &Snapshot, format: ClockFormat) -> String {
    let automatic = &value.automatic;
    if !automatic.active {
        "자동 확인 꺼짐".into()
    } else if value.running {
        "자동 확인 켜짐 · 현재 확인 중".into()
    } else if let Some(at) = &automatic.next_check_at {
        format!("다음 자동 확인: {}", seoul_clock(Some(at), format))
    } else {
        "자동 확인 켜짐 · 대기 중".into()
    }
}

/// The checkbox after setting the window level: the requested state, or
/// the previous one with the error when it failed.
fn on_top_after(
    previous: bool,
    requested: bool,
    result: Result<(), String>,
) -> (bool, Option<String>) {
    match result {
        Ok(()) => (requested, None),
        Err(error) => (previous, Some(archive_error(&error))),
    }
}

/// The view runs one read at a time. A
/// change or full read asked for meanwhile runs after it, and only full
/// reads before the first one has succeeded.
#[derive(Debug, Default)]
struct Reads {
    reading: bool,
    pending: bool,
    full_pending: bool,
    initialized: bool,
}

impl Reads {
    /// Whether to read now (`Some(full)`), given the request and whether an
    /// action runs.
    fn begin(&mut self, busy: bool, full: bool, status: bool) -> Option<bool> {
        if busy || self.reading {
            self.full_pending |= full;
            self.pending |= full || !status;
            return None;
        }
        let full = full || self.full_pending;
        if !full && !self.initialized {
            self.pending = true;
            return None;
        }
        self.full_pending = false;
        self.reading = true;
        self.pending = false;
        Some(full)
    }

    /// Ends a read, returning whether another was asked for meanwhile.
    fn finish(&mut self) -> bool {
        self.reading = false;
        self.pending
    }
}

/// Mini-view actions through `App::studium_mini()`.
enum Action {
    SetViewRoom(&'static str),
    Start,
    Cancel(u64),
}

type RoomSelect = Entity<SelectState<Vec<Choice<&'static str>>>>;

pub(crate) struct MiniView {
    snapshot: Option<Snapshot>,
    enabled: bool,
    on_top: bool,
    loading: bool,
    busy: bool,
    error: Option<String>,
    event_error: Option<String>,
    now: Timestamp,
    view_room: String,
    clock: ClockFormat,
    reads: Reads,
    /// Drops responses that an action or a newer read replaced.
    generation: u64,
    /// Keeps an older settings read from undoing a newer clock event.
    clock_generation: u64,
    room_choices: Vec<&'static str>,
    room_select: RoomSelect,
    start_focus: FocusHandle,
    /// The window's scrolling column, scrolled to what keyboard focus reaches.
    scroll: ScrollHandle,
    cancel_focus: FocusHandle,
    keep_action_focus: bool,
    _select: Subscription,
    _activation: Subscription,
    /// Clears focus left on an element that stopped rendering
    /// (`a11y::keep_focus_drawn`).
    _focus_lost: Subscription,
    _appearance: Subscription,
    _clock: Task<()>,
    _poll: Task<()>,
}

/// Test seam: the next read a mini view starts reports `captured` once its
/// result is in, then waits for `release` before applying it, so a test can
/// signal the view while that read is still in flight.
#[cfg(test)]
pub(crate) struct MiniReadPause {
    pub(crate) captured: tokio::sync::oneshot::Sender<()>,
    pub(crate) release: tokio::sync::oneshot::Receiver<()>,
}

#[cfg(test)]
impl Global for MiniReadPause {}

impl MiniView {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let room_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let select = cx.subscribe(
            &room_select,
            |this, _, event: &SelectEvent<Vec<Choice<&'static str>>>, cx| {
                if let SelectEvent::Confirm(Some(room)) = event {
                    if this.view_room != *room {
                        this.view_room = (*room).into();
                        this.act(Action::SetViewRoom(room), cx);
                    }
                }
            },
        );
        // The window reads everything again when it gains focus.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                motion::follow_os(cx);
                this.now = Timestamp::now();
                this.refresh(true, false, cx);
            }
        });
        // Follows the OS appearance even with the main window closed.
        let appearance = cx.observe_window_appearance(window, |_, _, cx| theme::refresh(cx));
        let clock = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update(cx, |this, cx| {
                    this.now = Timestamp::now();
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        });
        // Poll only while a check runs.
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let alive = this.update(cx, |this, cx| {
                if this.enabled && this.snapshot.as_ref().is_some_and(|value| value.running) {
                    this.refresh(false, true, cx);
                }
            });
            if alive.is_err() {
                break;
            }
        });
        let mut this = Self {
            snapshot: None,
            enabled: false,
            on_top: false,
            loading: true,
            busy: false,
            error: None,
            event_error: None,
            now: Timestamp::now(),
            view_room: String::new(),
            clock: ClockFormat::Twelve,
            reads: Reads::default(),
            generation: 0,
            clock_generation: 0,
            room_choices: Vec::new(),
            room_select,
            start_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            cancel_focus: cx.focus_handle(),
            keep_action_focus: false,
            _select: select,
            _activation: activation,
            _focus_lost: a11y::keep_focus_drawn(window, cx, |_: &Self, _| Vec::new()),
            _appearance: appearance,
            _clock: clock,
            _poll: poll,
        };
        this.refresh(true, false, cx);
        this
    }

    /// The display worker's signal that the seat state changed.
    pub(crate) fn request_refresh(&mut self, cx: &mut Context<Self>) {
        self.reads.pending = true;
        self.refresh(false, false, cx);
    }

    pub(crate) fn updates_closed(&mut self, cx: &mut Context<Self>) {
        self.event_error = Some("다른 창의 상태 변경을 받지 못했습니다. 다시 열어 주세요.".into());
        cx.notify();
    }

    pub(crate) fn apply_event(&mut self, event: &Event, cx: &mut Context<Self>) {
        match event {
            Event::ClockFormatChanged(format) if ["12h", "24h"].contains(&format.as_str()) => {
                self.clock_generation = self.clock_generation.wrapping_add(1);
                self.clock = ClockFormat::from_setting(format);
            }
            // The palette is global; this only redraws.
            Event::ThemeChanged(_) => {}
            _ => return,
        }
        cx.notify();
    }

    fn apply(&mut self, value: Snapshot) {
        self.view_room.clone_from(&value.preferences.view_room);
        self.snapshot = Some(value);
    }

    /// `full` also rereads the app snapshot (whether Studium is on, the
    /// clock format); `status` is the running check's poll.
    fn refresh(&mut self, full: bool, status: bool, cx: &mut Context<Self>) {
        let Some(full) = self.reads.begin(self.busy, full, status) else {
            return;
        };
        let token = self.generation;
        let clock_token = self.clock_generation;
        let read = cx.global::<Backend>().run(move |app| async move {
            let mini = app.studium_mini();
            if full {
                let (foundation, value) = tokio::join!(mini.app_snapshot(), mini.snapshot());
                Ok((Some(foundation?), value?))
            } else {
                Ok((None, mini.snapshot().await?))
            }
        });
        #[cfg(test)]
        let pause = cx
            .has_global::<MiniReadPause>()
            .then(|| cx.remove_global::<MiniReadPause>());
        cx.spawn(async move |this, cx| {
            let result = read.await;
            #[cfg(test)]
            if let Some(pause) = pause {
                let _ = pause.captured.send(());
                let _ = pause.release.await;
            }
            let _ = this.update(cx, |this, cx| {
                if token == this.generation {
                    match result {
                        Ok((foundation, value)) => {
                            if let Some(foundation) = foundation {
                                this.enabled = foundation
                                    .extensions
                                    .iter()
                                    .any(|extension| extension.id == STUDIUM && extension.enabled);
                                this.reads.initialized = true;
                                if clock_token == this.clock_generation {
                                    this.clock = ClockFormat::from_setting(
                                        &foundation.settings.clock_format,
                                    );
                                }
                            }
                            this.apply(value);
                            this.error = None;
                        }
                        Err(error) => this.error = Some(archive_error(&error)),
                    }
                    this.loading = false;
                }
                if this.reads.finish() {
                    this.refresh(false, false, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.snapshot.is_none() || self.busy || !self.enabled {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        let token = self.generation;
        self.busy = true;
        self.error = None;
        let task = cx.global::<Backend>().run(move |app| async move {
            let mini = app.studium_mini();
            match action {
                Action::SetViewRoom(room) => mini.set_view_room(room).await,
                Action::Start => mini.start().await,
                Action::Cancel(job) => mini.cancel(job).await,
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if token != this.generation {
                    return;
                }
                match result {
                    Ok(value) => this.apply(value),
                    Err(error) => {
                        if let Some(value) = &this.snapshot {
                            this.view_room.clone_from(&value.preferences.view_room);
                        }
                        this.error = Some(archive_error(&error));
                    }
                }
                this.busy = false;
                if this.reads.pending {
                    this.refresh(false, false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn run_action(&mut self, action: Action, window: &Window, cx: &mut Context<Self>) {
        self.keep_action_focus =
            self.start_focus.is_focused(window) || self.cancel_focus.is_focused(window);
        self.act(action, cx);
    }

    /// 항상 위에 표시: sets the native level, or reverts with the error.
    fn set_on_top(&mut self, requested: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        // No new generation: this changes no seat state, so a read in
        // flight still answers.
        self.busy = true;
        self.error = None;
        let check = mini::check_enabled(cx);
        cx.spawn_in(window, async move |this, cx| {
            let checked = check.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let result = checked.and_then(|()| mini::set_on_top(window, requested, cx));
                (this.on_top, this.error) = on_top_after(this.on_top, requested, result);
                this.busy = false;
                if this.reads.pending {
                    this.refresh(false, false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Rhythm 열기 and 미니 창 닫기, each after Studium's check.
    fn window_action(&mut self, close: bool, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let check = mini::check_enabled(cx);
        cx.spawn(async move |this, cx| {
            let checked = check.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match checked {
                    Ok(()) if close => cx.defer(mini::close_current),
                    Ok(()) => cx.defer(crate::window::show_main),
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                if this.reads.pending {
                    this.refresh(false, false, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(room) = self.room_choices.iter().find(|&&id| id == self.view_room) {
            sync_select(&self.room_select, room, self.busy, window, cx);
        }
    }

    /// Keeps keyboard focus on 지금 확인 / 확인 취소 as the check starts and
    /// ends.
    fn keep_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keep_action_focus || !window.is_window_active() {
            return;
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        let target = if value.running {
            if self.busy || value.job_id.is_none() {
                return;
            }
            &self.cancel_focus
        } else if self.busy {
            return;
        } else {
            &self.start_focus
        };
        let focused = window.focused(cx);
        if focused
            .as_ref()
            .is_none_or(|focus| focus == &self.start_focus || focus == &self.cancel_focus)
        {
            a11y::focus(target, window, cx);
        }
        if !value.running {
            self.keep_action_focus = false;
        }
    }

    fn content(&self, value: &Snapshot, palette: &Palette, cx: &mut Context<Self>) -> Div {
        let room = value.rooms.iter().find(|room| room.id == self.view_room);
        let result = value
            .results
            .iter()
            .find(|state| state.room_id == self.view_room);
        let label = room.map_or("열람실", |room| room.label);
        let detail = div()
            .id("mini-detail")
            .role(Role::Group)
            .aria_label(format!("{label} 좌석 정보"))
            .v_flex()
            .gap(px(4.))
            .p(px(12.))
            .border_1()
            .border_color(palette.line)
            .rounded(radius::PANEL)
            .bg(palette.pane)
            .child(
                a11y::label("mini-room", room.map_or("", |room| room.label))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(650)),
            )
            .child(status(
                "mini-current-state",
                studium_state_label(result),
                palette,
            ))
            .when_some(
                result.and_then(|state| state.result.as_ref()),
                |detail, data| {
                    detail
                        .child(
                            div()
                                .id("mini-remaining")
                                .role(Role::Label)
                                .aria_value(format!(
                                    "빈 좌석 {}석 / 전체 {}석",
                                    data.remaining, data.total
                                ))
                                .h_flex()
                                .items_baseline()
                                .gap(px(4.))
                                .my(px(6.))
                                .child("빈 좌석")
                                .child(
                                    div()
                                        .text_size(px(23.))
                                        .font_weight(fonts::weight(700))
                                        .tabular()
                                        .child(format!("{}석", data.remaining)),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette.secondary)
                                        .tabular()
                                        .child(format!(" / 전체 {}석", data.total)),
                                ),
                        )
                        .when(stale(&data.source_time, self.now), |detail| {
                            detail.child(danger(
                                "mini-stale",
                                "이전 확인 기준입니다. 현재 빈자리 여부는 다시 확인해 주세요.",
                                palette,
                            ))
                        })
                        .child(
                            div()
                                .v_flex()
                                .gap(px(6.))
                                .mt(px(8.))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(time_row(
                                    "원본 기준 시각 · 한국시간",
                                    seoul_clock(Some(&data.source_time), self.clock),
                                ))
                                .child(time_row(
                                    "확인 시각 · 한국시간",
                                    seoul_clock(
                                        result.and_then(|state| state.checked_at.as_deref()),
                                        self.clock,
                                    ),
                                )),
                        )
                },
            )
            .when_some(
                result.and_then(|state| state.error.clone()),
                |detail, error| detail.child(danger("mini-detail-error", error, palette)),
            );
        let summary = div()
            .id("mini-room-summary")
            .role(Role::List)
            .aria_label("열람실별 확인 상태")
            .v_flex()
            .text_size(px(12.))
            .children(selected(value).enumerate().map(|(index, room)| {
                let state = value.results.iter().find(|state| state.room_id == room.id);
                summary_row(index, room.label, state, self.now, self.clock, palette)
            }));
        let action_row = actions()
            .child(
                Button::new("mini-start")
                    .primary()
                    .small()
                    .label("지금 확인")
                    .track_focus(&self.start_focus)
                    .disabled(self.busy || value.running)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.run_action(Action::Start, window, cx)
                    })),
            )
            .when(value.running, |row| {
                row.child(
                    button("mini-cancel", "확인 취소")
                        .track_focus(&self.cancel_focus)
                        .disabled(self.busy || value.job_id.is_none())
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(job) = this.snapshot.as_ref().and_then(|value| value.job_id)
                            {
                                this.run_action(Action::Cancel(job), window, cx);
                            }
                        })),
                )
            });
        div()
            .v_flex()
            .gap(px(12.))
            .child(a11y::reveal(
                "mini-room-unit",
                div()
                    .v_flex()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .child("표시할 열람실")
                    .child(
                        Select::new(&self.room_select)
                            .small()
                            .w_full()
                            .accessibility_label("표시할 열람실")
                            .disabled(self.busy),
                    ),
            ))
            .child(a11y::reveal("mini-detail-unit", detail))
            .section("mini-summary", summary)
            .child(a11y::reveal("mini-start-unit", action_row))
            .section("mini-automatic", status(
                "mini-automatic",
                automatic_line(value, self.clock),
                palette,
            ))
            .when_some(value.automatic.error.clone(), |content, error| {
                content.section("mini-automatic-error", danger("mini-automatic-error", error, palette))
            })
            .section("mini-help", help(
                "창을 열거나 표시를 바꿔도 새로 확인하지 않습니다. 자동 확인 설정은 기본 창에서 바꿀 수 있습니다.",
                palette,
            ))
    }
}

impl Render for MiniView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_controls(window, cx);
        self.keep_focus(window, cx);
        let palette = theme::palette(cx);
        let phase = phase(self.loading, self.snapshot.is_some(), self.enabled);
        let error = self.error.clone().or_else(|| self.event_error.clone());
        let body = match phase {
            Phase::Loading => {
                loading_status("mini-loading", "좌석 현황을 불러오는 중입니다…", palette)
                    .into_any_element()
            }
            // A failed first read: its error line above carries 다시 시도.
            Phase::Reload if error.is_some() => div().into_any_element(),
            Phase::Reload => button("mini-reload", states::RETRY)
                .on_click(cx.listener(|this, _, _, cx| this.refresh(true, false, cx)))
                .into_any_element(),
            Phase::Disabled => status(
                "mini-disabled",
                "열람실 확장 기능이 꺼져 있습니다. 기본 창에서 켜 주세요.",
                palette,
            )
            .into_any_element(),
            Phase::Ready => {
                let value = self.snapshot.as_ref().unwrap();
                self.content(value, palette, cx).into_any_element()
            }
        };
        let main = text::BODY
            .apply(div())
            .font_features(text::features())
            .id("mini-main")
            .role(Role::Main)
            .aria_label("열람실 미니 창")
            .track_scroll(&self.scroll)
            .size_full()
            .overflow_y_scroll()
            .bg(palette.bg)
            .text_color(palette.text)
            .child(
                div()
                    .v_flex()
                    .gap(px(12.))
                    .p(px(16.))
                    .section(
                        "mini-title",
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .child(
                                div()
                                    .id("mini-title")
                                    .role(Role::Heading)
                                    .aria_label("열람실 미니 창")
                                    .text_size(px(18.))
                                    .font_weight(fonts::weight(650))
                                    .child("열람실 미니 창"),
                            )
                            .child(help("확인한 좌석 현황", palette)),
                    )
                    .when_some(error, |main, error| {
                        let retry = (phase == Phase::Reload).then(|| {
                            states::retry("mini-reload").on_click(
                                cx.listener(|this, _, _, cx| this.refresh(true, false, cx)),
                            )
                        });
                        main.section(
                            "mini-error",
                            error_line("mini-error", error, retry, palette),
                        )
                    })
                    .child(a11y::reveal(
                        "mini-actions-unit",
                        actions()
                            .child(
                                button("mini-show-main", "Rhythm 열기")
                                    .disabled(self.busy)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.window_action(false, cx)),
                                    ),
                            )
                            .child(
                                button("mini-close", "미니 창 닫기")
                                    .disabled(self.busy)
                                    .on_click(
                                        cx.listener(|this, _, _, cx| this.window_action(true, cx)),
                                    ),
                            ),
                    ))
                    // Linux has no window level to set: GNOME on Wayland
                    // offers none, so the choice is left out there (#647).
                    .when(cfg!(any(target_os = "macos", windows)), |this| {
                        this.child(a11y::reveal(
                            "mini-on-top-unit",
                            Checkbox::new("mini-on-top")
                                .label("항상 위에 표시")
                                .checked(self.on_top)
                                .disabled(self.busy || self.loading)
                                .on_click(cx.listener(|this, checked, window, cx| {
                                    this.set_on_top(*checked, window, cx)
                                })),
                        ))
                    })
                    .section("mini-body", body)
                    .enter("mini-entry", Enter::fade(motion::ENTRY_FADE)),
            );
        crate::decorations::frame(
            a11y::reveal_scope("mini-scope", &self.scroll, main),
            format!("{} · 열람실", crate::PRODUCT_NAME),
            crate::window::close,
            window,
            cx,
        )
    }
}

fn danger(id: &'static str, line: impl Into<SharedString>, palette: &Palette) -> a11y::Node {
    status(id, line, palette).text_color(palette.danger)
}

fn time_row(term: &'static str, value: String) -> Div {
    div()
        .h_flex()
        .flex_wrap()
        .gap_x(px(10.))
        .gap_y(px(2.))
        .child(div().min_w(px(80.)).child(term))
        .child(div().tabular().child(value))
}

fn summary_row(
    index: usize,
    label: &'static str,
    state: Option<&RoomState>,
    now: Timestamp,
    format: ClockFormat,
    palette: &Palette,
) -> a11y::Node {
    let data = state.and_then(|state| state.result.as_ref());
    let old = data.is_some_and(|data| stale(&data.source_time, now));
    let mut name = format!("{label} · {}", studium_state_label(state));
    if let Some(data) = data {
        name.push_str(&format!(
            " · 기준 {} · 한국시간",
            seoul_clock(Some(&data.source_time), format)
        ));
    }
    if old {
        name.push_str(" · 오래됨 · 이전 확인 기준");
    }
    div()
        .id(("mini-summary", index))
        .test_support()
        .role(Role::ListItem)
        .aria_label(name)
        .h_flex()
        .flex_wrap()
        .justify_between()
        .gap_x(px(10.))
        .gap_y(px(4.))
        .py(px(8.))
        .border_b_1()
        .border_color(palette.line)
        .child(label)
        .child(
            div()
                .v_flex()
                .items_end()
                .gap(px(3.))
                .ml_auto()
                .text_color(palette.secondary)
                .child(studium_state_label(state))
                .when_some(data, |values, data| {
                    values
                        .child(div().text_size(px(11.)).tabular().child(format!(
                            "기준 {} · 한국시간",
                            seoul_clock(Some(&data.source_time), format)
                        )))
                        .when(old, |values| {
                            values.child(
                                div()
                                    .text_color(palette.danger)
                                    .child("오래됨 · 이전 확인 기준"),
                            )
                        })
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{automatic_line, on_top_after, phase, seoul_clock, ClockFormat, Phase, Reads};
    use rhythm_core::studium::model::{AutomaticStatus, Preferences, Snapshot};

    fn snapshot(active: bool, running: bool, next: Option<&str>) -> Snapshot {
        Snapshot {
            rooms: Vec::new(),
            preferences: Preferences {
                room_ids: Vec::new(),
                view_room: "5".into(),
            },
            job_id: running.then_some(1),
            running,
            results: Vec::new(),
            automatic: AutomaticStatus {
                active,
                interval_minutes: 5,
                next_check_at: next.map(Into::into),
                error: None,
            },
            favorites: Default::default(),
            alert_rules: Default::default(),
            alert_error: None,
        }
    }

    #[test]
    fn the_view_shows_loading_reload_disabled_or_the_seats() {
        assert_eq!(phase(true, false, false), Phase::Loading);
        assert_eq!(phase(true, true, true), Phase::Loading);
        assert_eq!(phase(false, false, true), Phase::Reload);
        assert_eq!(phase(false, true, false), Phase::Disabled);
        assert_eq!(phase(false, true, true), Phase::Ready);
    }

    #[test]
    fn times_read_in_korean_time_in_both_clock_formats() {
        let cases = [
            (
                "2026-11-09T15:00:00Z",
                "11. 10. 오전 12:00:00",
                "11. 10. 00:00:00",
            ),
            (
                "2026-11-09T03:05:09Z",
                "11. 9. 오후 12:05:09",
                "11. 9. 12:05:09",
            ),
            (
                "2026-01-02T12:05:03Z",
                "1. 2. 오후 9:05:03",
                "1. 2. 21:05:03",
            ),
        ];
        for (at, twelve, twenty_four) in cases {
            assert_eq!(seoul_clock(Some(at), ClockFormat::Twelve), twelve);
            assert_eq!(seoul_clock(Some(at), ClockFormat::TwentyFour), twenty_four);
        }
        assert_eq!(seoul_clock(None, ClockFormat::Twelve), "확인할 수 없음");
        assert_eq!(
            seoul_clock(Some("어제"), ClockFormat::Twelve),
            "확인할 수 없음"
        );
    }

    #[test]
    fn the_automatic_line_follows_the_session_and_the_clock_setting() {
        let format = ClockFormat::TwentyFour;
        assert_eq!(
            automatic_line(&snapshot(false, true, None), format),
            "자동 확인 꺼짐"
        );
        assert_eq!(
            automatic_line(&snapshot(true, true, Some("2026-11-09T15:00:00Z")), format),
            "자동 확인 켜짐 · 현재 확인 중"
        );
        assert_eq!(
            automatic_line(&snapshot(true, false, Some("2026-11-09T15:00:00Z")), format),
            "다음 자동 확인: 11. 10. 00:00:00"
        );
        assert_eq!(
            automatic_line(
                &snapshot(true, false, Some("2026-11-09T15:00:00Z")),
                ClockFormat::Twelve
            ),
            "다음 자동 확인: 11. 10. 오전 12:00:00"
        );
        assert_eq!(
            automatic_line(&snapshot(true, false, None), format),
            "자동 확인 켜짐 · 대기 중"
        );
    }

    #[test]
    fn the_on_top_checkbox_reverts_and_says_why_when_the_level_fails() {
        assert_eq!(on_top_after(false, true, Ok(())), (true, None));
        assert_eq!(on_top_after(true, false, Ok(())), (false, None));
        // A fake platform failure, mapped as the window owner maps it.
        let failed = Err("항상 위 표시를 바꾸지 못했습니다.".to_string());
        assert_eq!(
            on_top_after(false, true, failed),
            (false, Some("항상 위 표시를 바꾸지 못했습니다.".into()))
        );
        assert_eq!(
            on_top_after(false, true, Err("열람실 확장 기능이 꺼져 있습니다.".into())),
            (false, Some("열람실 확장 기능이 꺼져 있습니다.".into()))
        );
    }

    #[test]
    fn reads_run_one_at_a_time_and_queue_what_arrives_meanwhile() {
        let mut reads = Reads::default();
        // A change signal before the first full read waits for it.
        assert_eq!(reads.begin(false, false, false), None);
        assert!(reads.pending);
        assert_eq!(reads.begin(false, true, false), Some(true));
        // A poll while reading queues nothing; a change or full read queues.
        assert_eq!(reads.begin(false, false, true), None);
        assert!(!reads.pending);
        assert_eq!(reads.begin(false, true, false), None);
        reads.initialized = true;
        assert!(reads.finish());
        assert_eq!(reads.begin(false, false, false), Some(true));
        assert!(!reads.finish());
        // An action defers a change read until it ends.
        assert_eq!(reads.begin(true, false, false), None);
        assert!(reads.pending);
        assert_eq!(reads.begin(false, false, false), Some(false));
        assert!(!reads.finish());
        assert_eq!(reads.begin(false, false, true), Some(false));
    }
}
