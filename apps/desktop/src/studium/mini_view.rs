//! The mini window reads and acts only through `App::studium_mini()`, plus the
//! shell's own window controls (`mini.rs`): no backup, extension, credential
//! or settings write other than the display room. Its order puts the answer
//! first: the selected room's count and freshness, 지금 확인, the other rooms,
//! then one footer row (자동 확인, 항상 위에 표시, 기본 창 열기).

use super::{
    mini,
    model::{freshness, selected, seoul_clock, stale, studium_state_label},
    view::{actions, button, freshness_line, source_tooltip, status},
};
use crate::a11y::RevealExt as _;
use crate::states::{self, error_line, loading_status};
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    backend::Backend,
    clock::{self, ClockFormat},
    fonts,
    motion::{self, Enter, EnterExt as _},
    reader::archive_error,
    theme::{self, radius, text, Palette},
};
use gpui_kit::{
    base::{A11yDisabledExt as _, Disableable as _},
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::{
    extensions::STUDIUM,
    shell::Event,
    studium::{
        model::{RoomState, RoomStatus, Snapshot},
        rooms,
    },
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

/// The status beside the 자동 확인 switch while the session runs: the next
/// check's time in Korean time, or what it does now. The switch itself says
/// when it is off.
fn automatic_line(value: &Snapshot, format: ClockFormat) -> Option<String> {
    let automatic = &value.automatic;
    if !automatic.active {
        return None;
    }
    Some(if value.running {
        "자동 확인 중".into()
    } else if let Some(at) = automatic
        .next_check_at
        .as_deref()
        .and_then(|at| at.parse::<Timestamp>().ok())
    {
        let seoul = clock::KST.to_datetime(at);
        format!(
            "다음 자동 확인 {}",
            clock::time(seoul.time(), false, format)
        )
    } else {
        "자동 확인 대기 중".into()
    })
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
    /// The 자동 확인 switch: the page's automatic session.
    SetAutomatic(bool),
}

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
    start_focus: FocusHandle,
    /// The card, where focus goes when a pressed room row leaves the list
    /// because its room now fills the card. Not a tab stop.
    card_focus: FocusHandle,
    /// Each catalog room's row, keyed by room so that focus stays with its
    /// room as rows come and go.
    row_focus: Vec<(&'static str, FocusHandle)>,
    /// The window's scrolling column, scrolled to what keyboard focus reaches.
    scroll: ScrollHandle,
    cancel_focus: FocusHandle,
    keep_action_focus: bool,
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
            start_focus: cx.focus_handle(),
            card_focus: cx.focus_handle(),
            row_focus: rooms::all()
                .into_iter()
                .map(|room| (room.id, cx.focus_handle().tab_stop(true)))
                .collect(),
            scroll: ScrollHandle::new(),
            cancel_focus: cx.focus_handle(),
            keep_action_focus: false,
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
                Action::SetAutomatic(on) => mini.set_automatic(on).await,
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

    /// 기본 창 열기, after Studium's check.
    fn show_main(&mut self, cx: &mut Context<Self>) {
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
        let data = result.and_then(|state| state.result.as_ref());
        let label = room.map_or("열람실", |room| room.label);
        // The answer first: the room, its count and how fresh it is.
        let detail = div()
            .id("mini-detail")
            .test_support()
            .track_focus(&self.card_focus)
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
            .when_some(data, |detail, data| {
                detail
                    .child(
                        div()
                            .id("mini-remaining")
                            .test_support()
                            .role(Role::Label)
                            .aria_value(format!(
                                "빈 좌석 {}석 / 전체 {}석",
                                data.remaining, data.total
                            ))
                            .h_flex()
                            .items_baseline()
                            .gap(px(4.))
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
                    .child(freshness_line(
                        "mini-freshness",
                        &data.source_time,
                        result.and_then(|state| state.checked_at.as_deref()),
                        self.now,
                        self.clock,
                        palette,
                    ))
            })
            .when_some(state_note(result), |detail, note| {
                detail.child(status("mini-current-state", note, palette))
            })
            .when_some(
                result.and_then(|state| state.error.clone()),
                |detail, error| detail.child(danger("mini-detail-error", error, palette)),
            );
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
        // The other selected rooms, each a compact row that shows it above.
        let others: Vec<_> = selected(value)
            .filter(|room| room.id != self.view_room)
            .map(|room| {
                let state = value.results.iter().find(|state| state.room_id == room.id);
                self.room_row(room.id, room.label, state, palette, cx)
            })
            .collect();
        let automatic = &value.automatic;
        let footer = actions()
            .id("mini-footer")
            .test_support()
            .role(Role::Group)
            .aria_label("자동 확인과 창")
            .gap_x(px(14.))
            .text_size(px(12.))
            .child(
                Switch::new("mini-automatic-switch")
                    .small()
                    .label("자동 확인")
                    .accessibility_label("자동 확인")
                    .checked(automatic.active)
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.act(Action::SetAutomatic(*checked), cx)
                    })),
            )
            .when_some(automatic_line(value, self.clock), |footer, line| {
                footer.child(status("mini-automatic", line, palette))
            })
            // Linux has no window level to set: GNOME on Wayland offers
            // none, so the choice is left out there (#647).
            .when(cfg!(any(target_os = "macos", windows)), |footer| {
                footer.child(
                    Checkbox::new("mini-on-top")
                        .label("항상 위에 표시")
                        .checked(self.on_top)
                        .disabled(self.busy || self.loading)
                        .on_click(cx.listener(|this, checked, window, cx| {
                            this.set_on_top(*checked, window, cx)
                        })),
                )
            })
            .child(
                div().ml_auto().child(
                    button("mini-show-main", "기본 창 열기")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _, _, cx| this.show_main(cx))),
                ),
            );
        div()
            .v_flex()
            .gap(px(12.))
            .child(a11y::reveal("mini-detail-unit", detail))
            .child(a11y::reveal("mini-start-unit", action_row))
            .when(!others.is_empty(), |content| {
                content.child(a11y::reveal(
                    "mini-rooms-unit",
                    div()
                        .id("mini-rooms")
                        .role(Role::Group)
                        .aria_label("다른 열람실")
                        .v_flex()
                        .text_size(px(12.))
                        .children(others),
                ))
            })
            .child(a11y::reveal("mini-footer-unit", footer))
            .when_some(automatic.error.clone(), |content, error| {
                content.section(
                    "mini-automatic-error",
                    danger("mini-automatic-error", error, palette),
                )
            })
    }

    /// Another selected room: its name and count (or state) with the
    /// freshness; pressing it shows the room above. Switching rooms starts no
    /// check.
    fn room_row(
        &self,
        id: &'static str,
        label: &'static str,
        state: Option<&RoomState>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let data = state.and_then(|state| state.result.as_ref());
        let fresh = data.map(|data| freshness(&data.source_time, self.now));
        let old = data.is_some_and(|data| stale(&data.source_time, self.now));
        let mut name = format!("{label} · {}", studium_state_label(state));
        if let (Some(data), Some(fresh)) = (data, &fresh) {
            name.push_str(&format!(
                " · {fresh} · 기준 시각 {}",
                seoul_clock(Some(&data.source_time), self.clock)
            ));
        }
        let shown = match data {
            Some(data) => format!("빈 {}석", data.remaining),
            None => studium_state_label(state),
        };
        // `act` refuses while another action runs; the row says so.
        let disabled = self.busy || !self.enabled;
        let format = self.clock;
        let row = div()
            // Keyed by room, so a row's focus never passes to the room
            // that takes its place.
            .id(SharedString::from(format!("mini-room-row-{id}")))
            .test_support();
        let row = match self.row_focus.iter().find(|(room, _)| *room == id) {
            Some((_, focus)) => row.track_focus(focus),
            None => row.tab_index(0),
        };
        row.role(Role::Button)
            .aria_label(name)
            .relative()
            .h_flex()
            .justify_between()
            .gap(px(10.))
            .px(px(8.))
            .py(px(6.))
            .rounded(radius::ROW)
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .child(motion::hover_layer("hover", palette.hover, radius::ROW))
            })
            .focus_visible(|row| a11y::focus_ring(row, palette.accent))
            .child(div().truncate().child(label))
            .child(
                div()
                    .h_flex()
                    .flex_none()
                    .gap(px(6.))
                    .text_color(palette.secondary)
                    .tabular()
                    .child(shown)
                    .when_some(data.zip(fresh), |values, (data, fresh)| {
                        values.child(source_tooltip(
                            div()
                                .id(SharedString::from(format!("mini-room-fresh-{id}")))
                                .text_size(px(11.))
                                .when(old, |line| line.text_color(palette.danger))
                                .child(fresh),
                            &data.source_time,
                            format,
                        ))
                    }),
            )
            .on_press(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.busy || !this.enabled || this.snapshot.is_none() || this.view_room == id {
                    return;
                }
                this.view_room = id.into();
                this.act(Action::SetViewRoom(id), cx);
                // The pressed row leaves the list as its room fills the card.
                a11y::focus(&this.card_focus, window, cx);
            }))
            .a11y_disabled(disabled)
            .into_any_element()
    }
}

impl Render for MiniView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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
        // No heading: the window title already names it, and the answer
        // comes first. The OS close button closes the window.
        let main = text::BODY
            .apply(div())
            .font_features(text::features())
            .id("mini-main")
            .role(Role::Main)
            .aria_label("Studium 미니 창")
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

/// What the card says beside or instead of the count: nothing for a full
/// result, 번호 확인 불가 for a count-only one, otherwise the state
/// (확인 중, 확인 실패, …), so a missing count never reads as zero.
fn state_note(state: Option<&RoomState>) -> Option<String> {
    match state {
        Some(state) if state.result.is_some() && state.status == RoomStatus::Ready => None,
        Some(state) if state.result.is_some() && state.status == RoomStatus::CountOnly => {
            Some("번호 확인 불가".into())
        }
        state => Some(studium_state_label(state)),
    }
}

#[cfg(test)]
mod tests {
    use super::{automatic_line, on_top_after, phase, state_note, ClockFormat, Phase, Reads};
    use rhythm_core::studium::model::{
        AutomaticStatus, Preferences, RoomState, RoomStatus, SeatData, Snapshot,
    };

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
    fn the_automatic_line_shows_only_while_the_session_runs_in_the_clock_setting() {
        let format = ClockFormat::TwentyFour;
        assert_eq!(automatic_line(&snapshot(false, true, None), format), None);
        assert_eq!(
            automatic_line(&snapshot(true, true, Some("2026-11-09T15:00:00Z")), format).as_deref(),
            Some("자동 확인 중")
        );
        assert_eq!(
            automatic_line(&snapshot(true, false, Some("2026-11-09T15:05:00Z")), format).as_deref(),
            Some("다음 자동 확인 00:05")
        );
        assert_eq!(
            automatic_line(
                &snapshot(true, false, Some("2026-11-09T15:05:00Z")),
                ClockFormat::Twelve
            )
            .as_deref(),
            Some("다음 자동 확인 오전 12:05")
        );
        assert_eq!(
            automatic_line(&snapshot(true, false, None), format).as_deref(),
            Some("자동 확인 대기 중")
        );
    }

    #[test]
    fn the_card_notes_count_only_and_every_state_without_a_count() {
        let state = |status, result: bool| RoomState {
            room_id: "5".into(),
            status,
            error: None,
            checked_at: None,
            result: result.then(|| SeatData {
                total: 102,
                used: 100,
                remaining: 2,
                source_time: "2026-11-09T15:00:00Z".into(),
                seat_numbers: (status == RoomStatus::Ready).then(Vec::new),
                source_url: String::new(),
                layout: None,
                layout_error: None,
            }),
        };
        assert_eq!(state_note(Some(&state(RoomStatus::Ready, true))), None);
        assert_eq!(
            state_note(Some(&state(RoomStatus::CountOnly, true))).as_deref(),
            Some("번호 확인 불가")
        );
        for (status, note) in [
            (RoomStatus::Failed, "확인 실패"),
            (RoomStatus::Loading, "확인 중"),
            (RoomStatus::Cancelled, "확인 취소됨"),
            (RoomStatus::NotChecked, "아직 확인하지 않았습니다"),
        ] {
            assert_eq!(
                state_note(Some(&state(status, false))).as_deref(),
                Some(note)
            );
        }
        assert_eq!(
            state_note(None).as_deref(),
            Some("아직 확인하지 않았습니다")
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
