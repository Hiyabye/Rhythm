//! The 열람실 page. All observation reads are local and page-owned.

pub(crate) mod mini;
mod mini_view;
#[cfg(test)]
pub(crate) use mini_view::{MiniReadPause, MiniView};
mod model;
mod seat_map;
pub(crate) mod summary;
mod view;
pub(crate) mod worker;

use crate::{
    a11y,
    backend::Backend,
    clock::ClockFormat,
    reader::archive_error,
    settings::{
        enter_guard::{EnterGuard, Step},
        widgets::Choice,
    },
};
use chrono::{DateTime, Utc};
use gpui_kit::{
    component::{
        input::{InputEvent, InputState},
        select::{SelectEvent, SelectState},
    },
    *,
};
use model::*;
use rhythm_core::{
    app::App as Rhythm,
    notification::permission::Authorization,
    proactive::NotificationActivation,
    storage::proactive::ProactiveSettings,
    studium::model::{AlertRuleInput, Snapshot},
};
use std::time::Duration;

pub(crate) enum StudiumEvent {
    Settings,
    Activation(NotificationActivation),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Load { reset_editors: bool },
    Poll,
    Changed,
}

#[derive(Default)]
struct PendingReads {
    alert_reloads: usize,
    changed: bool,
}

impl PendingReads {
    fn next(&mut self, busy: bool, loading: bool, polling: bool) -> Option<Read> {
        if busy || loading {
            return None;
        }
        if self.alert_reloads > 0 {
            self.alert_reloads -= 1;
            return Some(Read::Load {
                reset_editors: true,
            });
        }
        if !polling && std::mem::take(&mut self.changed) {
            return Some(Read::Changed);
        }
        None
    }
}

enum Action {
    SaveTargets(Vec<String>, String),
    SetViewRoom(&'static str),
    Start,
    Cancel(u64),
    SaveInterval(u32),
    AutomaticStart,
    AutomaticPause,
    SaveFavorites(String, Vec<u32>),
    SaveAlert(String, AlertRuleInput),
}

impl Action {
    fn saved(&self) -> (Reset, &'static str) {
        match self {
            Self::SaveTargets(..) => (
                Reset {
                    targets: true,
                    ..Reset::default()
                },
                "확인할 열람실을 저장했습니다.",
            ),
            Self::SaveInterval(_) => (
                Reset {
                    interval: true,
                    ..Reset::default()
                },
                "자동 확인 간격을 저장했습니다.",
            ),
            Self::SaveFavorites(..) => (
                Reset {
                    favorites: true,
                    ..Reset::default()
                },
                "선호 좌석을 저장했습니다.",
            ),
            Self::SaveAlert(..) => (
                Reset {
                    alert: true,
                    ..Reset::default()
                },
                "좌석 알림 조건을 저장했습니다.",
            ),
            _ => (Reset::default(), ""),
        }
    }

    async fn run(self, app: &Rhythm) -> Result<Snapshot, String> {
        let studium = app.studium();
        match self {
            Self::SaveTargets(rooms, view) => studium.save_preferences(&rooms, &view).await,
            Self::SetViewRoom(room) => studium.set_view_room(room).await,
            Self::Start => studium.start().await,
            Self::Cancel(job) => studium.cancel(job).await,
            Self::SaveInterval(minutes) => studium.save_interval(minutes).await,
            Self::AutomaticStart => studium.automatic_start().await,
            Self::AutomaticPause => studium.automatic_pause().await,
            Self::SaveFavorites(room, numbers) => studium.save_favorites(&room, &numbers).await,
            Self::SaveAlert(room, rule) => studium.save_alert(&room, &rule).await,
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Interval,
    Favorites,
    AlertMinimum,
    Search,
}

impl Field {
    const ALL: [Self; 4] = [
        Self::Interval,
        Self::Favorites,
        Self::AlertMinimum,
        Self::Search,
    ];

    fn draft(self, drafts: &Drafts) -> &str {
        match self {
            Self::Interval => &drafts.interval,
            Self::Favorites => &drafts.favorites,
            Self::AlertMinimum => &drafts.alert.minimum,
            Self::Search => &drafts.search,
        }
    }

    fn edit(self, drafts: &mut Drafts, value: String) {
        match self {
            Self::Interval => {
                drafts.interval = value;
                drafts.interval_editing = true;
            }
            Self::Favorites => {
                drafts.favorites = value;
                drafts.favorites_editing = true;
            }
            Self::AlertMinimum => {
                drafts.alert.minimum = value;
                drafts.alert.editing = true;
            }
            Self::Search => drafts.search = value,
        }
    }
}

struct NotificationContext {
    enabled: bool,
    settings: Option<ProactiveSettings>,
    authorization: Authorization,
    loading: bool,
    error: Option<String>,
    generation: u64,
}

impl Default for NotificationContext {
    fn default() -> Self {
        Self {
            enabled: false,
            settings: None,
            authorization: Authorization::Unknown,
            loading: false,
            error: None,
            generation: 0,
        }
    }
}

type Select<T> = Entity<SelectState<Vec<Choice<T>>>>;

pub(crate) struct StudiumPage {
    snapshot: Option<Snapshot>,
    drafts: Drafts,
    loading: bool,
    busy: bool,
    polling: bool,
    pending_reads: PendingReads,
    generation: u64,
    error: Option<String>,
    poll_error: Option<String>,
    event_error: Option<String>,
    notice: &'static str,
    /// 미니 창 열기: running, its notice and its error.
    mini_busy: bool,
    mini_notice: &'static str,
    mini_error: Option<String>,
    notification: NotificationContext,
    clock: ClockFormat,
    now: DateTime<Utc>,
    inputs: [Entity<InputState>; 4],
    /// Last committed or programmatically assigned values. The live buffers
    /// can contain IME marked text that has yet to emit a Change.
    input_values: [String; 4],
    enter: [EnterGuard; 4],
    room_choices: Vec<&'static str>,
    room_select: Select<&'static str>,
    alert_select: Select<AlertKind>,
    map: Entity<seat_map::SeatMap>,
    start_focus: FocusHandle,
    cancel_focus: FocusHandle,
    automatic_focus: FocusHandle,
    keep_action_focus: bool,
    keep_automatic_focus: bool,
    _inputs: [Subscription; 4],
    _selects: [Subscription; 2],
    _map: Subscription,
    _clock: Task<()>,
    _poll: Option<Task<()>>,
}

impl EventEmitter<StudiumEvent> for StudiumPage {}

impl StudiumPage {
    pub(crate) fn new(
        proactive: bool,
        clock: ClockFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inputs = Field::ALL.map(|field| {
            cx.new(|cx| {
                let input = InputState::new(window, cx);
                match field {
                    Field::Favorites => input.placeholder("예: 1, 42 84"),
                    _ => input,
                }
            })
        });
        let input_events = Field::ALL.map(|field| {
            cx.subscribe_in(
                &inputs[field as usize],
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    this.input_event(field, input, event, window, cx);
                },
            )
        });
        let room_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let room_event = cx.subscribe(
            &room_select,
            |this, _, event: &SelectEvent<Vec<Choice<&'static str>>>, cx| {
                if let SelectEvent::Confirm(Some(room)) = event {
                    if this
                        .snapshot
                        .as_ref()
                        .is_some_and(|value| value.preferences.view_room != *room)
                    {
                        this.act(Action::SetViewRoom(room), cx);
                    }
                }
            },
        );
        let alert_select =
            cx.new(|cx| SelectState::new(Choice::list(&ALERT_KINDS), None, window, cx));
        let alert_event = cx.subscribe(
            &alert_select,
            |this, _, event: &SelectEvent<Vec<Choice<AlertKind>>>, cx| {
                if let SelectEvent::Confirm(Some(kind)) = event {
                    if !this.busy && this.drafts.alert.kind != *kind {
                        this.drafts.alert.kind = *kind;
                        this.drafts.alert.editing = true;
                        cx.notify();
                    }
                }
            },
        );
        let map = cx.new(seat_map::SeatMap::new);
        let map_event = cx.subscribe(&map, |this, _, event: &seat_map::ToggleSeat, cx| {
            this.toggle_favorite(event.0, cx);
        });
        let clock_task = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        });
        let mut this = Self {
            snapshot: None,
            drafts: Drafts::default(),
            loading: false,
            busy: false,
            polling: false,
            pending_reads: PendingReads::default(),
            generation: 0,
            error: None,
            poll_error: None,
            event_error: None,
            notice: "",
            mini_busy: false,
            mini_notice: "",
            mini_error: None,
            notification: NotificationContext::default(),
            clock,
            now: Utc::now(),
            inputs,
            input_values: Default::default(),
            enter: Default::default(),
            room_choices: Vec::new(),
            room_select,
            alert_select,
            map,
            start_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            automatic_focus: cx.focus_handle(),
            keep_action_focus: false,
            keep_automatic_focus: false,
            _inputs: input_events,
            _selects: [room_event, alert_event],
            _map: map_event,
            _clock: clock_task,
            _poll: None,
        };
        this.load(false, cx);
        this.set_context(proactive, clock, cx);
        this
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        self.now = Utc::now();
        cx.notify();
    }

    pub(crate) fn set_context(
        &mut self,
        proactive: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
        if self.notification.enabled != proactive {
            self.notification = NotificationContext {
                enabled: proactive,
                generation: self.notification.generation.wrapping_add(1),
                ..NotificationContext::default()
            };
            self.load_notification_context(cx);
            cx.notify();
        }
    }

    fn load_notification_context(&mut self, cx: &mut Context<Self>) {
        if !self.notification.enabled || self.notification.loading {
            return;
        }
        self.notification.loading = true;
        self.notification.error = None;
        let generation = self.notification.generation;
        let read = cx.global::<Backend>().run(|app| async move {
            let proactive = app.proactive();
            Ok(tokio::join!(
                proactive.snapshot(),
                proactive.authorization()
            ))
        });
        cx.spawn(async move |this, cx| {
            let response = read.await;
            let _ = this.update(cx, |this, cx| {
                let context = &mut this.notification;
                if context.generation != generation {
                    return;
                }
                context.loading = false;
                let (settings, authorization) =
                    response.unwrap_or_else(|error| (Err(error.clone()), Err(error)));
                context.authorization = authorization.unwrap_or(Authorization::Unavailable);
                match settings {
                    Ok(value) => {
                        context.settings = Some(value.settings);
                        if let Some(activation) = value.pending_activation {
                            cx.emit(StudiumEvent::Activation(activation));
                        }
                    }
                    Err(error) => {
                        context.settings = None;
                        context.error = Some(archive_error(&error));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 미니 창 열기: opens the mini window or focuses the open one.
    fn open_mini(&mut self, cx: &mut Context<Self>) {
        if self.mini_busy {
            return;
        }
        self.mini_busy = true;
        self.mini_error = None;
        self.mini_notice = "";
        let open = mini::open(cx);
        cx.spawn(async move |this, cx| {
            let result = open.await;
            let _ = this.update(cx, |this, cx| {
                this.mini_busy = false;
                match result {
                    Ok(()) => this.mini_notice = "미니 창을 열었습니다.",
                    Err(error) => this.mini_error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn load(&mut self, reset_editors: bool, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.error = None;
        self.poll_error = None;
        self.read(Read::Load { reset_editors }, cx);
    }

    pub(crate) fn reload_for_alert(&mut self, cx: &mut Context<Self>) {
        self.pending_reads.alert_reloads += 1;
        self.read_pending(cx);
    }

    pub(crate) fn request_changed_state(&mut self, cx: &mut Context<Self>) {
        self.pending_reads.changed = true;
        self.read_pending(cx);
    }

    pub(crate) fn updates_closed(&mut self, cx: &mut Context<Self>) {
        self.event_error =
            Some("다른 창의 좌석 상태를 받지 못했습니다: 열람실 상태 연결이 끊어졌습니다.".into());
        cx.notify();
    }

    fn read_pending(&mut self, cx: &mut Context<Self>) {
        match self
            .pending_reads
            .next(self.busy, self.loading, self.polling)
        {
            Some(Read::Load { reset_editors }) => self.load(reset_editors, cx),
            Some(read) => self.read(read, cx),
            None => {}
        }
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if self.snapshot.as_ref().is_some_and(|value| value.running)
            && !self.loading
            && !self.busy
            && !self.polling
        {
            self.read(Read::Poll, cx);
        }
    }

    fn read(&mut self, kind: Read, cx: &mut Context<Self>) {
        let generation = self.generation;
        if !matches!(kind, Read::Load { .. }) {
            self.polling = true;
        }
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.studium().snapshot().await });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if generation == this.generation {
                    match kind {
                        Read::Load { reset_editors } => {
                            this.loading = false;
                            match result {
                                Ok(value) => this.apply(
                                    value,
                                    Reset {
                                        targets: true,
                                        interval: true,
                                        favorites: reset_editors,
                                        alert: reset_editors,
                                        search: reset_editors,
                                    },
                                    cx,
                                ),
                                Err(error) => this.error = Some(archive_error(&error)),
                            }
                        }
                        Read::Poll | Read::Changed => match result {
                            Ok(value) => {
                                this.poll_error = None;
                                this.apply(value, Reset::default(), cx);
                            }
                            Err(error) => this.poll_error = Some(archive_error(&error)),
                        },
                    }
                    cx.notify();
                }
                if !matches!(kind, Read::Load { .. }) {
                    this.polling = false;
                }
                this.read_pending(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, value: Snapshot, reset: Reset, cx: &mut Context<Self>) {
        let previous = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.preferences.view_room.as_str());
        self.drafts.apply(previous, &value, reset);
        if value.running && self._poll.is_none() {
            self._poll = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                    break;
                }
            }));
        } else if !value.running {
            self._poll = None;
        }
        self.snapshot = Some(value);
    }

    fn act(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.snapshot.is_none() || self.loading || self.busy {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.busy = true;
        self.error = None;
        self.poll_error = None;
        self.notice = "";
        let (reset, notice) = action.saved();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { action.run(&app).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.apply(value, reset, cx);
                        this.notice = notice;
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                // Apply the save before a seat alert can reset its drafts.
                this.busy = false;
                this.read_pending(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn input_event(
        &mut self,
        field: Field,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = field as usize;
        match self.enter[index].event(event) {
            Step::AwaitFrame => {
                let value = input.read(cx).text().to_string();
                self.input_values[index].clone_from(&value);
                if !self.busy && !self.loading {
                    self.drafts_edit(field, value);
                }
                let view = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |this, _| this.enter[index].frame());
                });
                cx.notify();
            }
            Step::Submit => self.save_field(field, cx),
            Step::Redraw | Step::Nothing => {}
        }
    }

    fn drafts_edit(&mut self, field: Field, value: String) {
        if let Field::Favorites = field {
            let capacity = self.room_capacity();
            let limit = (if capacity == 0 { 311 } else { capacity } * 5) as usize;
            field.edit(&mut self.drafts, value.chars().take(limit).collect());
        } else {
            field.edit(&mut self.drafts, value);
        }
    }

    /// A seat clicked on the map: in or out of the 선호 좌석 번호 draft,
    /// which 선호 좌석 저장 then saves as if typed.
    fn toggle_favorite(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        if let Some(draft) = toggle_favorite(&self.drafts.favorites, number, self.room_capacity()) {
            Field::Favorites.edit(&mut self.drafts, draft);
            cx.notify();
        }
    }

    fn room_capacity(&self) -> u32 {
        self.snapshot
            .as_ref()
            .and_then(|value| {
                value
                    .rooms
                    .iter()
                    .find(|room| room.id == value.preferences.view_room)
            })
            .map_or(0, |room| room.capacity)
    }

    fn save_field(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        let room = &value.preferences.view_room;
        let favorites = saved_favorites(value);
        let capacity = self.room_capacity();
        let action = match field {
            Field::Interval if self.drafts.interval_dirty(value) => {
                self.drafts.interval_value().map(Action::SaveInterval)
            }
            Field::Favorites => parse_favorites(&self.drafts.favorites, capacity)
                .ok()
                .filter(|numbers| numbers != favorites)
                .map(|numbers| Action::SaveFavorites(room.clone(), numbers)),
            Field::AlertMinimum if self.drafts.alert.dirty(saved_alert(value)) => self
                .drafts
                .alert
                .input(capacity, favorites)
                .map(|rule| Action::SaveAlert(room.clone(), rule)),
            _ => None,
        };
        if let Some(action) = action {
            self.act(action, cx);
        }
    }

    fn cancel_edit(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        match field {
            Field::Interval => self.drafts.reset_interval(value),
            Field::Favorites => self.drafts.reset_favorites(value),
            Field::AlertMinimum => self.drafts.alert = AlertDraft::saved(saved_alert(value)),
            Field::Search => self.drafts.search.clear(),
        }
        if matches!(field, Field::Favorites | Field::Search) {
            let input = self.inputs[field as usize].read(cx).focus_handle(cx);
            a11y::focus(&input, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{PendingReads, Read};

    #[test]
    fn each_queued_alert_reloads_after_the_action_and_before_worker_refresh() {
        let mut pending = PendingReads {
            alert_reloads: 2,
            changed: true,
        };
        let reload = Some(Read::Load {
            reset_editors: true,
        });
        assert_eq!(pending.next(true, false, false), None);
        // The first alert can supersede an older in-flight status poll.
        assert_eq!(pending.next(false, false, true), reload);
        assert_eq!(pending.next(false, true, false), None);
        assert_eq!(pending.next(false, false, false), reload);
        assert_eq!(pending.next(false, true, false), None);
        assert_eq!(pending.next(false, false, false), Some(Read::Changed));
        assert_eq!(pending.next(false, false, false), None);
    }
}
