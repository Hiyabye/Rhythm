//! 설정 › 열람실 (#742 C7): the seat-check configuration that moved out of
//! the page. Every change saves at once and confirms with the settings save
//! notice, except the typed favorites and alert minimum fields, whose save
//! and cancel buttons appear only while they are being edited.

use super::{
    model::{
        automatic_status, favorite_availability, join_numbers, notification_block, parse_favorites,
        saved_alert, saved_favorites, selected, AlertDraft, AlertKind, NotificationFix,
        ALERT_KINDS,
    },
    view::{actions, button, status, validation},
};
use crate::{
    a11y::RevealExt as _,
    backend::Backend,
    clock::{self, ClockFormat},
    nav::Pane,
    reader::archive_error,
    settings::{
        enter_guard::{EnterGuard, Step},
        widgets::{group_title, sync_select, trailing_select, Choice, Group, Hint, Row},
    },
    states::{error_line, loading_status, retry},
    theme,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        checkbox::Checkbox,
        input::{Input, InputEvent, InputState},
        select::{SelectEvent, SelectState},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::{
    app::App as Rhythm,
    notification::permission::Authorization,
    proactive::NotificationActivation,
    storage::proactive::ProactiveSettings,
    studium::model::{AlertRuleInput, Snapshot},
};
use std::time::Duration;

/// The automatic check interval presets (user decision, #742 D8). A profile
/// saved before the presets keeps its value as one extra choice until the
/// person picks a preset.
pub(super) const INTERVAL_PRESETS: [(u32, &str); 7] = [
    (2, "2분마다"),
    (3, "3분마다"),
    (5, "5분마다"),
    (10, "10분마다"),
    (15, "15분마다"),
    (30, "30분마다"),
    (60, "60분마다"),
];

const SAVED_TARGETS: &str = "확인할 열람실을 저장했습니다.";
const SAVED_INTERVAL: &str = "자동 확인 간격을 저장했습니다.";
const SAVED_FAVORITES: &str = "선호 좌석을 저장했습니다.";
const SAVED_ALERT: &str = "좌석 알림 조건을 저장했습니다.";

const FAVORITES_LABEL: &str = "선호 좌석 번호";
const MINIMUM_LABEL: &str = "알림을 보낼 최소 빈 좌석 수";
const ALERT_LABEL: &str = "이 열람실 좌석 알림";
const ALERT_KIND_LABEL: &str = "알림 조건";
const ROOM_LABEL: &str = "설정할 열람실";
const INTERVAL_LABEL: &str = "자동 확인 간격";

const FAVORITES_INPUT: &str = "선호 좌석 번호 입력";
const MINIMUM_INPUT: &str = "알림을 보낼 최소 빈 좌석 수 입력";
const ROOM_SELECT: &str = "설정할 열람실 선택";
const KIND_SELECT: &str = "알림 조건 선택";
const INTERVAL_SELECT: &str = "자동 확인 간격 선택";

/// A message the settings pane emits to the window.
pub(crate) enum PaneEvent {
    /// The shared settings save notice.
    Notice(&'static str),
    /// A blocking alert policy's fix button opens another settings pane.
    Open(Pane),
    /// A pending seat-notification click carried by the proactive snapshot.
    Activation(NotificationActivation),
}

impl EventEmitter<PaneEvent> for StudiumSettingsPane {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Favorites,
    AlertMinimum,
}

impl Field {
    const ALL: [Self; 2] = [Self::Favorites, Self::AlertMinimum];
}

#[derive(Clone, Copy, Default)]
struct Reset {
    favorites: bool,
    alert: bool,
}

enum Action {
    SaveTargets(Vec<String>, String),
    SetViewRoom(&'static str),
    SaveInterval(u32),
    SaveFavorites(String, Vec<u32>),
    SaveAlert(String, AlertRuleInput),
}

impl Action {
    fn notice(&self) -> Option<&'static str> {
        match self {
            Self::SaveTargets(..) => Some(SAVED_TARGETS),
            Self::SaveInterval(_) => Some(SAVED_INTERVAL),
            Self::SaveFavorites(..) => Some(SAVED_FAVORITES),
            Self::SaveAlert(..) => Some(SAVED_ALERT),
            Self::SetViewRoom(_) => None,
        }
    }

    fn reset(&self) -> Reset {
        match self {
            Self::SaveFavorites(..) => Reset {
                favorites: true,
                ..Reset::default()
            },
            Self::SaveAlert(..) => Reset {
                alert: true,
                ..Reset::default()
            },
            Self::SaveTargets(..) | Self::SetViewRoom(_) => Reset {
                favorites: true,
                alert: true,
            },
            Self::SaveInterval(_) => Reset::default(),
        }
    }

    async fn run(self, app: &Rhythm) -> Result<Snapshot, String> {
        let studium = app.studium();
        match self {
            Self::SaveTargets(rooms, view) => studium.save_preferences(&rooms, &view).await,
            Self::SetViewRoom(room) => studium.set_view_room(room).await,
            Self::SaveInterval(minutes) => studium.save_interval(minutes).await,
            Self::SaveFavorites(room, numbers) => studium.save_favorites(&room, &numbers).await,
            Self::SaveAlert(room, rule) => studium.save_alert(&room, &rule).await,
        }
    }
}

struct NotificationContext {
    enabled: bool,
    settings: Option<ProactiveSettings>,
    authorization: Authorization,
    error: Option<String>,
    generation: u64,
}

impl Default for NotificationContext {
    fn default() -> Self {
        Self {
            enabled: false,
            settings: None,
            authorization: Authorization::Unknown,
            error: None,
            generation: 0,
        }
    }
}

type Select<T> = Entity<SelectState<Vec<Choice<T>>>>;

pub(crate) struct StudiumSettingsPane {
    clock: ClockFormat,
    proactive: bool,
    snapshot: Option<Snapshot>,
    loading: bool,
    busy: bool,
    error: Option<String>,
    generation: u64,
    favorites: String,
    favorites_editing: bool,
    alert: AlertDraft,
    notification: NotificationContext,
    now: Timestamp,
    inputs: [Entity<InputState>; 2],
    input_values: [String; 2],
    enter: [EnterGuard; 2],
    room_choices: Vec<&'static str>,
    room_select: Select<&'static str>,
    alert_select: Select<AlertKind>,
    interval_choices: Vec<u32>,
    interval_select: Select<u32>,
    _inputs: [Subscription; 2],
    _selects: [Subscription; 3],
    _clock: Task<()>,
    _poll: Option<Task<()>>,
}

impl StudiumSettingsPane {
    pub(crate) fn new(
        clock: ClockFormat,
        proactive: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let inputs = Field::ALL.map(|field| {
            cx.new(|cx| {
                let input = InputState::new(window, cx);
                match field {
                    Field::Favorites => input.placeholder("예: 1, 42 84"),
                    Field::AlertMinimum => input,
                }
            })
        });
        let input_events = Field::ALL.map(|field| {
            cx.subscribe_in(
                &inputs[field as usize],
                window,
                move |this: &mut Self, input, event: &InputEvent, window, cx| {
                    this.input_event(field, input, event, window, cx);
                },
            )
        });
        let room_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let room_event = cx.subscribe(
            &room_select,
            |this: &mut Self, _, event: &SelectEvent<Vec<Choice<&'static str>>>, cx| {
                let SelectEvent::Confirm(Some(room)) = event else {
                    return;
                };
                let room = *room;
                if this
                    .snapshot
                    .as_ref()
                    .is_some_and(|value| value.preferences.view_room.as_str() != room)
                {
                    this.act(Action::SetViewRoom(room), cx);
                }
            },
        );
        let alert_select =
            cx.new(|cx| SelectState::new(Choice::list(&ALERT_KINDS), None, window, cx));
        let alert_event = cx.subscribe(
            &alert_select,
            |this: &mut Self, _, event: &SelectEvent<Vec<Choice<AlertKind>>>, cx| {
                if let SelectEvent::Confirm(Some(kind)) = event {
                    this.set_alert_kind(*kind, cx);
                }
            },
        );
        let interval_select = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let interval_event = cx.subscribe(
            &interval_select,
            |this: &mut Self, _, event: &SelectEvent<Vec<Choice<u32>>>, cx| {
                let SelectEvent::Confirm(Some(minutes)) = event else {
                    return;
                };
                let minutes = *minutes;
                let stored = this
                    .snapshot
                    .as_ref()
                    .map(|value| value.automatic.interval_minutes);
                if stored.is_some_and(|stored| stored != minutes) {
                    this.act(Action::SaveInterval(minutes), cx);
                }
            },
        );
        let clock_task = cx.spawn(async move |this, cx| loop {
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
        let mut this = Self {
            clock,
            proactive,
            snapshot: None,
            loading: false,
            busy: false,
            error: None,
            generation: 0,
            favorites: String::new(),
            favorites_editing: false,
            alert: AlertDraft::default(),
            notification: NotificationContext::default(),
            now: Timestamp::now(),
            inputs,
            input_values: Default::default(),
            enter: Default::default(),
            room_choices: Vec::new(),
            room_select,
            alert_select,
            interval_choices: Vec::new(),
            interval_select,
            _inputs: input_events,
            _selects: [room_event, alert_event, interval_event],
            _clock: clock_task,
            _poll: None,
        };
        this.set_context(clock, proactive, cx);
        this.load(cx);
        this
    }

    pub(crate) fn set_context(
        &mut self,
        clock: ClockFormat,
        proactive: bool,
        cx: &mut Context<Self>,
    ) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
        if self.notification.enabled != proactive || self.proactive != proactive {
            self.proactive = proactive;
            self.notification = NotificationContext {
                enabled: proactive,
                generation: self.notification.generation.wrapping_add(1),
                ..NotificationContext::default()
            };
            self.load_notification_context(cx);
            cx.notify();
        }
    }

    /// The window became active again: the OS permission may have been
    /// answered outside the app. A local read only.
    pub(crate) fn window_activated(&mut self, cx: &mut Context<Self>) {
        self.now = Timestamp::now();
        if self.notification.enabled {
            self.load_notification_context(cx);
        }
        cx.notify();
    }

    /// The display worker or another window saw Studium change.
    pub(crate) fn request_changed_state(&mut self, cx: &mut Context<Self>) {
        if !self.busy && !self.loading {
            self.read(false, cx);
        }
    }

    fn load_notification_context(&mut self, cx: &mut Context<Self>) {
        if !self.notification.enabled {
            return;
        }
        let context = &mut self.notification;
        context.generation = context.generation.wrapping_add(1);
        context.error = None;
        let generation = context.generation;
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
                let (settings, authorization) =
                    response.unwrap_or_else(|error| (Err(error.clone()), Err(error)));
                context.authorization = authorization.unwrap_or(Authorization::Unavailable);
                match settings {
                    Ok(value) => {
                        context.settings = Some(value.settings);
                        if let Some(activation) = value.pending_activation {
                            cx.emit(PaneEvent::Activation(activation));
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

    fn load(&mut self, cx: &mut Context<Self>) {
        self.generation = self.generation.wrapping_add(1);
        self.loading = true;
        self.error = None;
        self.read(true, cx);
    }

    fn read(&mut self, reset: bool, cx: &mut Context<Self>) {
        let generation = self.generation;
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.studium().snapshot().await });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(value) => {
                        let reset = if reset {
                            Reset {
                                favorites: true,
                                alert: true,
                            }
                        } else {
                            Reset::default()
                        };
                        this.apply(value, reset, cx);
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, value: Snapshot, reset: Reset, cx: &mut Context<Self>) {
        let previous = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.preferences.view_room.clone());
        let room_changed = previous.as_deref() != Some(value.preferences.view_room.as_str());
        if room_changed || reset.favorites {
            self.favorites_editing = false;
        }
        if room_changed || reset.alert {
            self.alert.editing = false;
        }
        if !self.favorites_editing {
            self.favorites = join_numbers(saved_favorites(&value));
        }
        if !self.alert.editing {
            self.alert = AlertDraft::saved(saved_alert(&value));
        }
        if value.running && self._poll.is_none() {
            self._poll = Some(cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if !this.busy
                            && !this.loading
                            && this.snapshot.as_ref().is_some_and(|value| value.running)
                        {
                            this.read(false, cx);
                        }
                    })
                    .is_err()
                {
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
        let notice = action.notice();
        let reset = action.reset();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { action.run(&app).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.apply(value, reset, cx);
                        if let Some(notice) = notice {
                            cx.emit(PaneEvent::Notice(notice));
                        }
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
                this.busy = false;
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
                    match field {
                        Field::Favorites => {
                            let capacity = self.room_capacity();
                            let limit = (if capacity == 0 { 311 } else { capacity } * 5) as usize;
                            self.favorites = value.chars().take(limit).collect();
                            self.favorites_editing = true;
                        }
                        Field::AlertMinimum => {
                            self.alert.minimum = value;
                            self.alert.editing = true;
                        }
                    }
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

    fn save_field(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        let room = value.preferences.view_room.clone();
        match field {
            Field::Favorites => self.save_favorites(&room, cx),
            Field::AlertMinimum => self.save_alert(&room, cx),
        }
    }

    fn save_favorites(&mut self, room: &str, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        let capacity = self.room_capacity();
        match parse_favorites(&self.favorites, capacity) {
            Ok(numbers) if numbers != saved_favorites(value) => {
                self.act(Action::SaveFavorites(room.to_owned(), numbers), cx);
            }
            Ok(_) => {
                self.favorites_editing = false;
                cx.notify();
            }
            Err(_) => {}
        }
    }

    fn save_alert(&mut self, room: &str, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        let capacity = self.room_capacity();
        let favorites = saved_favorites(value);
        match self.alert.input(capacity, favorites) {
            Some(rule) if self.alert.dirty(saved_alert(value)) => {
                self.act(Action::SaveAlert(room.to_owned(), rule), cx);
            }
            Some(_) => {
                self.alert.editing = false;
                cx.notify();
            }
            None => {}
        }
    }

    fn toggle_room(&mut self, id: &'static str, checked: bool, cx: &mut Context<Self>) {
        let Some(value) = &self.snapshot else {
            return;
        };
        if self.busy || value.running {
            return;
        }
        let rooms: Vec<String> = value
            .rooms
            .iter()
            .filter(|room| {
                if room.id == id {
                    checked
                } else {
                    value
                        .preferences
                        .room_ids
                        .iter()
                        .any(|selected| selected == room.id)
                }
            })
            .map(|room| room.id.to_owned())
            .collect();
        if rooms.is_empty() {
            return;
        }
        let view = if rooms
            .iter()
            .any(|room| room == &value.preferences.view_room)
        {
            value.preferences.view_room.clone()
        } else {
            rooms[0].clone()
        };
        self.act(Action::SaveTargets(rooms, view), cx);
    }

    fn set_alert_kind(&mut self, kind: AlertKind, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        let capacity = self.room_capacity();
        let favorites = saved_favorites(value).to_vec();
        let room = value.preferences.view_room.clone();
        self.alert.kind = kind;
        self.alert.editing = true;
        if let Some(rule) = self.alert.input(capacity, &favorites) {
            if self.alert.dirty(saved_alert(value)) {
                self.act(Action::SaveAlert(room, rule), cx);
                return;
            }
        }
        cx.notify();
    }

    fn toggle_alert(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        let capacity = self.room_capacity();
        let favorites = saved_favorites(value).to_vec();
        let room = value.preferences.view_room.clone();
        self.alert.enabled = enabled;
        self.alert.editing = true;
        let rule = self.alert.input(capacity, &favorites).or_else(|| {
            if enabled {
                None
            } else {
                // Turning an alert off never depends on the typed minimum.
                saved_alert(value).map(|saved| AlertRuleInput {
                    enabled: false,
                    kind: saved.kind.clone(),
                    minimum: saved.minimum,
                })
            }
        });
        if let Some(rule) = rule {
            if rule.enabled != saved_alert(value).is_some_and(|saved| saved.enabled)
                || self.alert.dirty(saved_alert(value))
            {
                self.act(Action::SaveAlert(room, rule), cx);
                return;
            }
        }
        cx.notify();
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

    fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for field in Field::ALL {
            let index = field as usize;
            let draft = match field {
                Field::Favorites => self.favorites.as_str(),
                Field::AlertMinimum => self.alert.minimum.as_str(),
            };
            if self.input_values[index] != draft {
                let draft = draft.to_owned();
                self.input_values[index].clone_from(&draft);
                self.inputs[index].update(cx, |input, cx| input.set_value(draft, window, cx));
            }
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        let rooms: Vec<(&'static str, &'static str)> =
            selected(value).map(|room| (room.id, room.label)).collect();
        let same_rooms = self.room_choices.len() == rooms.len()
            && self
                .room_choices
                .iter()
                .zip(&rooms)
                .all(|(shown, (id, _))| shown == id);
        let view_room = selected(value)
            .find(|room| room.id == value.preferences.view_room)
            .map_or("", |room| room.id);
        let kind = self.alert.kind;
        let intervals = {
            let mut intervals: Vec<u32> = INTERVAL_PRESETS.iter().map(|&(m, _)| m).collect();
            let saved = value.automatic.interval_minutes;
            if !intervals.contains(&saved) {
                intervals.push(saved);
                intervals.sort_unstable();
            }
            intervals
        };
        let saved_interval = value.automatic.interval_minutes;
        if !same_rooms {
            self.room_select.update(cx, |state, cx| {
                state.set_items(Choice::list(&rooms), window, cx)
            });
            self.room_choices = rooms.iter().map(|&(id, _)| id).collect();
        }
        sync_select(&self.room_select, &view_room, self.busy, window, cx);
        sync_select(&self.alert_select, &kind, self.busy, window, cx);
        if self.interval_choices != intervals {
            let items: Vec<Choice<u32>> = intervals
                .iter()
                .map(|&minutes| {
                    let title = INTERVAL_PRESETS
                        .iter()
                        .find(|&&(preset, _)| preset == minutes)
                        .map_or_else(
                            || format!("{minutes}분마다"),
                            |&(_, label)| label.to_owned(),
                        );
                    Choice::owned(minutes, title)
                })
                .collect();
            self.interval_select
                .update(cx, |state, cx| state.set_items(items, window, cx));
            self.interval_choices = intervals;
        }
        sync_select(
            &self.interval_select,
            &saved_interval,
            self.busy,
            window,
            cx,
        );
    }
}

impl Render for StudiumSettingsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        if self.loading && self.snapshot.is_none() {
            return div().v_flex().section(
                "studium-settings-loading",
                loading_status(
                    "studium-settings-loading",
                    "열람실 설정을 불러오는 중입니다…",
                    &palette,
                ),
            );
        }
        self.sync_controls(window, cx);
        let error = self.error.clone();
        let busy = self.busy;
        if self.snapshot.is_none() {
            let retry = retry("studium-settings-retry")
                .on_click(cx.listener(|this, _, _, cx| this.load(cx)));
            return div().v_flex().section(
                "studium-settings-error",
                error_line(
                    "studium-settings-error",
                    error.unwrap_or_default(),
                    Some(retry),
                    &palette,
                ),
            );
        }
        let value = self.snapshot.as_ref().expect("checked above");
        let room = selected(value).find(|room| room.id == value.preferences.view_room);
        let capacity = room.map_or(0, |room| room.capacity);
        let favorites_saved = saved_favorites(value);
        let saved_rule = saved_alert(value);
        let parsed = parse_favorites(&self.favorites, capacity);
        let favorites_dirty = parsed
            .as_ref()
            .map_or(true, |numbers| numbers != favorites_saved);
        let favorites_error = parsed.as_ref().err().cloned();
        let alert_valid = self.alert.input(capacity, favorites_saved).is_some();
        let alert_dirty = self.alert.dirty(saved_rule);
        let preferred_needs_favorites = self.alert.enabled
            && self.alert.kind == AlertKind::Preferred
            && favorites_saved.is_empty();
        let minimum_invalid = self.alert.enabled
            && self.alert.kind == AlertKind::Remaining
            && self
                .alert
                .effective_minimum()
                .is_none_or(|minimum| !(1..=capacity).contains(&minimum));
        let saved_result = value
            .results
            .iter()
            .find(|state| state.room_id == value.preferences.view_room)
            .and_then(|state| state.result.as_ref());
        let availability = favorite_availability(favorites_saved, saved_result, self.now);
        let rooms_busy = busy || value.running;
        let mut hint = String::new();
        if let Some(settings) = self
            .notification
            .settings
            .as_ref()
            .filter(|settings| settings.quiet_hours.enabled)
        {
            let quiet = &settings.quiet_hours;
            hint.push_str(&format!(
                "조용한 시간 {}–{}(PC 현지 시각)에는 알리지 않습니다. ",
                clock::wall_time(&quiet.start, self.clock),
                clock::wall_time(&quiet.end, self.clock),
            ));
        }
        hint.push_str("조건을 처음 만족할 때 한 번 알립니다. 조용한 시간과 10분당 3회 제한을 따릅니다. 알림을 받은 뒤 자리가 찰 수 있습니다.");
        let policy = if self.alert.enabled {
            notification_block(
                self.proactive,
                self.notification
                    .settings
                    .as_ref()
                    .map(|settings| settings.notifications_enabled),
                self.notification.authorization,
            )
        } else {
            None
        };
        let rooms = value.rooms.iter().enumerate().map(|(index, room)| {
            let id = room.id;
            let checked = value
                .preferences
                .room_ids
                .iter()
                .any(|selected| selected == id);
            let last = checked && value.preferences.room_ids.len() == 1;
            Row::new(room.label)
                .key(format!("studium-room-{id}"))
                .detail(format!("전체 {}석", room.capacity))
                .control(
                    Checkbox::new(("studium-room", index))
                        .checked(checked)
                        .disabled(rooms_busy || last)
                        .accessibility_label(format!("{}, 전체 {}석", room.label, room.capacity))
                        .on_click(cx.listener(move |this, checked, _, cx| {
                            this.toggle_room(id, *checked, cx);
                        })),
                )
        });
        let interval_row = Row::new(INTERVAL_LABEL)
            .key("studium-interval")
            .detail(automatic_status(value, self.clock))
            .control(trailing_select(
                &self.interval_select,
                px(150.),
                INTERVAL_SELECT,
                busy,
            ));
        div()
            .v_flex()
            .when_some(error, |pane, error| {
                pane.section(
                    "studium-settings-error",
                    error_line("studium-settings-error", error, None, &palette),
                )
            })
            .child(group_title(
                "확인할 열람실",
                Some(Hint::new(
                    "확인할 열람실",
                    "지금 확인을 누를 때만 학교에 요청합니다. 선택을 바꾸기만 해서는 확인하지 않습니다. 확인 결과는 앱을 끄면 지워집니다.",
                )),
            ))
            .section(
                "studium-rooms",
                Group::new("studium-rooms")
                    .list("확인할 열람실")
                    .rows(rooms),
            )
            .child(group_title(
                "자동 확인",
                Some(Hint::new(
                    "자동 확인",
                    "시작하면 저장한 열람실을 바로 확인합니다. 이미 확인 중이면 그 확인이 끝난 뒤 저장한 간격만큼 기다립니다. 일시 중지하면 진행 중인 자동 확인은 취소되고, 직접 시작한 확인은 계속됩니다. 앱을 다시 실행하면 자동 확인은 꺼집니다.",
                )),
            ))
            .section(
                "studium-automatic",
                Group::new("studium-automatic").row(interval_row),
            )
            .when_some(value.automatic.error.clone(), |pane, error| {
                pane.section(
                    "studium-settings-automatic-error",
                    error_line("studium-settings-automatic-error", error, None, &palette),
                )
            })
            .child(group_title(
                "선호 좌석",
                Some(Hint::new(
                    "선호 좌석",
                    "확인한 빈 번호 중 선호 좌석을 ★로 강조합니다. 좌석 배치도에서 좌석을 누르면 바로 저장합니다.",
                )),
            ))
            .section(
                "studium-favorites",
                Group::new("studium-favorites")
                    .row(
                        Row::new(ROOM_LABEL)
                            .key("studium-favorites-room")
                            .control(trailing_select(
                                &self.room_select,
                                px(180.),
                                ROOM_SELECT,
                                busy,
                            )),
                    )
                    .row(
                        Row::new(FAVORITES_LABEL)
                            .key("studium-favorites")
                            .control(
                                div().flex_none().w(px(200.)).child(
                                    Input::new(&self.inputs[Field::Favorites as usize])
                                        .small()
                                        .w_full()
                                        .aria_label(FAVORITES_INPUT)
                                        .disabled(busy),
                                ),
                            )
                            .when(self.favorites_editing, |row| {
                                row.control(
                                    button("studium-favorites-save", "선호 좌석 저장")
                                        .disabled(
                                            busy
                                                || favorites_error.is_some()
                                                || !favorites_dirty,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let room = this
                                                .snapshot
                                                .as_ref()
                                                .map(|value| value.preferences.view_room.clone());
                                            if let Some(room) = room {
                                                this.save_favorites(&room, cx);
                                            }
                                        })),
                                )
                                .control(
                                    button("studium-favorites-cancel", "선호 좌석 변경 취소")
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(value) = &this.snapshot {
                                                this.favorites = join_numbers(saved_favorites(value));
                                            }
                                            this.favorites_editing = false;
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .when_some(favorites_error, |pane, error| {
                pane.section(
                    "studium-favorites-invalid",
                    validation("studium-favorites-invalid", error, &palette),
                )
            })
            .when_some(availability, |pane, line| {
                pane.section(
                    "studium-favorites-availability",
                    status("studium-favorites-availability", line, &palette),
                )
            })
            .child(group_title(
                "좌석 알림",
                Some(Hint::new("좌석 알림", hint)),
            ))
            .section(
                "studium-alert",
                Group::new("studium-alert")
                    .row(
                        Row::new(ALERT_LABEL)
                            .key("studium-alert-toggle")
                            .control(
                                Checkbox::new("studium-alert-toggle")
                                    .accessibility_label(format!("{ALERT_LABEL} 사용 설정"))
                                    .checked(self.alert.enabled)
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, checked, _, cx| {
                                        this.toggle_alert(*checked, cx);
                                    })),
                            ),
                    )
                    .when(self.alert.enabled, |group| {
                        group.row(
                            Row::new(ALERT_KIND_LABEL)
                                .key("studium-alert-kind")
                                .control(trailing_select(
                                    &self.alert_select,
                                    px(200.),
                                    KIND_SELECT,
                                    busy,
                                )),
                        )
                    })
                    .when(
                        self.alert.enabled && self.alert.kind == AlertKind::Remaining,
                        |group| {
                            group.row(
                                Row::new(MINIMUM_LABEL)
                                    .key("studium-alert-minimum")
                                    .control(
                                        div().flex_none().w(px(110.)).child(
                                            Input::new(&self.inputs[Field::AlertMinimum as usize])
                                                .small()
                                                .w_full()
                                                .aria_label(MINIMUM_INPUT)
                                                .disabled(busy),
                                        ),
                                    )
                                    .when(self.alert.editing, |row| {
                                        row.control(
                                            button("studium-alert-save", "알림 조건 저장")
                                                .disabled(busy || !alert_valid || !alert_dirty)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let room = this.snapshot.as_ref().map(|value| {
                                                        value.preferences.view_room.clone()
                                                    });
                                                    if let Some(room) = room {
                                                        this.save_alert(&room, cx);
                                                    }
                                                })),
                                        )
                                        .control(
                                            button("studium-alert-cancel", "알림 조건 변경 취소")
                                                .disabled(busy)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if let Some(value) = &this.snapshot {
                                                        this.alert = AlertDraft::saved(saved_alert(
                                                            value,
                                                        ));
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                        },
                    ),
            )
            .when(preferred_needs_favorites, |pane| {
                pane.section(
                    "studium-alert-favorites-required",
                    validation(
                        "studium-alert-favorites-required",
                        "선호 좌석 알림을 켜려면 이 열람실의 선호 번호를 먼저 저장해 주세요.",
                        &palette,
                    ),
                )
            })
            .when(minimum_invalid, |pane| {
                pane.section(
                    "studium-alert-invalid",
                    validation(
                        "studium-alert-invalid",
                        format!("1부터 {capacity} 사이의 정수를 입력해 주세요."),
                        &palette,
                    ),
                )
            })
            .when(
                self.alert.enabled
                    && self.alert.kind == AlertKind::Preferred
                    && self.alert.editing,
                |pane| {
                    pane.section(
                        "studium-alert-actions",
                        actions()
                            .child(
                                button("studium-alert-save", "알림 조건 저장")
                                    .disabled(busy || !alert_valid || !alert_dirty)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let room = this.snapshot.as_ref().map(|value| {
                                            value.preferences.view_room.clone()
                                        });
                                        if let Some(room) = room {
                                            this.save_alert(&room, cx);
                                        }
                                    })),
                            )
                            .child(
                                button("studium-alert-cancel", "알림 조건 변경 취소")
                                    .disabled(busy)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(value) = &this.snapshot {
                                            this.alert =
                                                AlertDraft::saved(saved_alert(value));
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                },
            )
            .when(self.alert.enabled, |pane| {
                pane.when_some(self.notification.error.clone(), |pane, error| {
                    pane.section(
                        "studium-notification-error",
                        error_line("studium-notification-error", error, None, &palette),
                    )
                })
                .when_some(policy, |pane, (line, fix)| {
                    let label = match fix {
                        Some(NotificationFix::Extensions) => "확장 기능 설정 열기",
                        Some(NotificationFix::Notifications) => "알림 설정 열기",
                        None => "",
                    };
                    pane.section(
                        "studium-notification-policy",
                        actions()
                            .child(status("studium-notification-policy", line, &palette))
                            .when_some(fix, |row, fix| {
                                row.child(
                                    button("studium-notification-fix", label).on_click(
                                        cx.listener(move |_, _, _, cx| {
                                            cx.emit(PaneEvent::Open(match fix {
                                                NotificationFix::Extensions => Pane::Extensions,
                                                NotificationFix::Notifications => {
                                                    Pane::Notifications
                                                }
                                            }));
                                        }),
                                    ),
                                )
                            }),
                    )
                })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::INTERVAL_PRESETS;

    #[test]
    fn interval_presets_are_the_decision_list() {
        assert_eq!(
            INTERVAL_PRESETS.map(|(minutes, _)| minutes),
            [2, 3, 5, 10, 15, 30, 60]
        );
    }

    #[test]
    fn an_old_interval_keeps_a_choice_until_a_preset_is_picked() {
        let mut intervals: Vec<u32> = INTERVAL_PRESETS.iter().map(|&(m, _)| m).collect();
        let saved = 17;
        assert!(!intervals.contains(&saved));
        intervals.push(saved);
        intervals.sort_unstable();
        assert!(intervals.contains(&17));
        assert_eq!(intervals.len(), 8);
    }
}
