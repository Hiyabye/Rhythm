//! The 열람실 page. All observation reads are local and page-owned.

pub(crate) mod mini;
mod mini_view;
#[cfg(test)]
pub(crate) use mini_view::{MiniReadPause, MiniView};
mod model;
mod seat_map;
pub(crate) mod settings;
pub(crate) mod summary;
mod view;
pub(crate) mod worker;

use crate::{
    backend::Backend,
    clock::ClockFormat,
    reader::archive_error,
    settings::enter_guard::{EnterGuard, Step},
};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use jiff::Timestamp;
use model::*;
use rhythm_core::{app::App as Rhythm, studium::model::Snapshot};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Load,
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
            return Some(Read::Load);
        }
        if !polling && std::mem::take(&mut self.changed) {
            return Some(Read::Changed);
        }
        None
    }
}

enum Action {
    SetViewRoom(&'static str),
    Start,
    Cancel(u64),
    AutomaticStart,
    AutomaticPause,
    MapFavorite {
        room: String,
        numbers: Vec<u32>,
        message: SharedString,
    },
}

impl Action {
    fn map_notice(&self) -> Option<SharedString> {
        match self {
            Self::MapFavorite { message, .. } => Some(message.clone()),
            _ => None,
        }
    }

    async fn run(self, app: &Rhythm) -> Result<Snapshot, String> {
        let studium = app.studium();
        match self {
            Self::SetViewRoom(room) => studium.set_view_room(room).await,
            Self::Start => studium.start().await,
            Self::Cancel(job) => studium.cancel(job).await,
            Self::AutomaticStart => studium.automatic_start().await,
            Self::AutomaticPause => studium.automatic_pause().await,
            Self::MapFavorite { room, numbers, .. } => {
                studium.save_favorites(&room, &numbers).await
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Field {
    Search,
}

impl Field {
    const ALL: [Self; 1] = [Self::Search];
}

pub(crate) struct StudiumPage {
    snapshot: Option<Snapshot>,
    loading: bool,
    busy: bool,
    polling: bool,
    pending_reads: PendingReads,
    generation: u64,
    error: Option<String>,
    poll_error: Option<String>,
    event_error: Option<String>,
    /// 미니 창 열기: running and its error.
    mini_busy: bool,
    mini_error: Option<String>,
    clock: ClockFormat,
    now: Timestamp,
    inputs: [Entity<InputState>; 1],
    /// Last committed or programmatically assigned value. The live buffer
    /// can contain IME marked text that has yet to emit a Change.
    input_values: [String; 1],
    enter: [EnterGuard; 1],
    search: String,
    /// The last map click's confirmation, beside the map.
    favorite_notice: Option<SharedString>,
    map: Entity<seat_map::SeatMap>,
    start_focus: FocusHandle,
    cancel_focus: FocusHandle,
    keep_action_focus: bool,
    _inputs: [Subscription; 1],
    _map: Subscription,
    _clock: Task<()>,
    _poll: Option<Task<()>>,
}

impl StudiumPage {
    pub(crate) fn new(clock: ClockFormat, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let inputs = [cx.new(|cx| InputState::new(window, cx))];
        let input_events = Field::ALL.map(|field| {
            cx.subscribe_in(
                &inputs[field as usize],
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    this.input_event(field, input, event, window, cx);
                },
            )
        });
        let map = cx.new(seat_map::SeatMap::new);
        let map_event = cx.subscribe(&map, |this, _, event: &seat_map::ToggleSeat, cx| {
            this.toggle_favorite(event.0, cx);
        });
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
            snapshot: None,
            loading: false,
            busy: false,
            polling: false,
            pending_reads: PendingReads::default(),
            generation: 0,
            error: None,
            poll_error: None,
            event_error: None,
            mini_busy: false,
            mini_error: None,
            clock,
            now: Timestamp::now(),
            inputs,
            input_values: Default::default(),
            enter: Default::default(),
            search: String::new(),
            favorite_notice: None,
            map,
            start_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            keep_action_focus: false,
            _inputs: input_events,
            _map: map_event,
            _clock: clock_task,
            _poll: None,
        };
        this.load(cx);
        this
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        self.now = Timestamp::now();
        cx.notify();
    }

    pub(crate) fn set_clock(&mut self, clock: ClockFormat, cx: &mut Context<Self>) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
    }

    /// 미니 창 열기: opens the mini window or focuses the open one.
    fn open_mini(&mut self, cx: &mut Context<Self>) {
        if self.mini_busy {
            return;
        }
        self.mini_busy = true;
        self.mini_error = None;
        let open = mini::open(None, cx);
        cx.spawn(async move |this, cx| {
            let result = open.await;
            let _ = this.update(cx, |this, cx| {
                this.mini_busy = false;
                // The window itself shows that it opened.
                if let Err(error) = result {
                    this.mini_error = Some(archive_error(&error));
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
        self.poll_error = None;
        self.search.clear();
        self.favorite_notice = None;
        self.read(Read::Load, cx);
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
            Some(Read::Load) => self.load(cx),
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
        if !matches!(kind, Read::Load) {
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
                        Read::Load => {
                            this.loading = false;
                            match result {
                                Ok(value) => this.apply(value, cx),
                                Err(error) => this.error = Some(archive_error(&error)),
                            }
                        }
                        Read::Poll | Read::Changed => match result {
                            Ok(value) => {
                                this.poll_error = None;
                                this.apply(value, cx);
                            }
                            Err(error) => this.poll_error = Some(archive_error(&error)),
                        },
                    }
                    cx.notify();
                }
                if !matches!(kind, Read::Load) {
                    this.polling = false;
                }
                this.read_pending(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn apply(&mut self, value: Snapshot, cx: &mut Context<Self>) {
        let previous = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.preferences.view_room.as_str());
        if previous != Some(value.preferences.view_room.as_str()) {
            self.search.clear();
            self.favorite_notice = None;
        }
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
        let notice = action.map_notice();
        if notice.is_some() {
            self.favorite_notice = None;
        }
        let task = cx
            .global::<Backend>()
            .run(|app| async move { action.run(&app).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(value) => {
                        this.apply(value, cx);
                        if let Some(notice) = notice {
                            this.favorite_notice = Some(notice);
                        }
                    }
                    Err(error) => this.error = Some(archive_error(&error)),
                }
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
        _field: Field,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let index = 0;
        match self.enter[index].event(event) {
            Step::AwaitFrame => {
                let value = input.read(cx).text().to_string();
                self.input_values[index].clone_from(&value);
                if !self.busy && !self.loading {
                    self.search = value;
                }
                let view = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |this, _| this.enter[index].frame());
                });
                cx.notify();
            }
            Step::Submit | Step::Redraw | Step::Nothing => {}
        }
    }

    /// A seat clicked on the map saves its favorite state at once, and the
    /// confirmation shows beside the map. No school request is made.
    fn toggle_favorite(&mut self, number: u32, cx: &mut Context<Self>) {
        if self.busy || self.loading {
            return;
        }
        let Some(value) = &self.snapshot else {
            return;
        };
        let room = value.preferences.view_room.clone();
        let capacity = self.room_capacity();
        if number == 0 || number > capacity {
            return;
        }
        let favorites = saved_favorites(value).to_vec();
        let (numbers, added) = toggled_seat(&favorites, number);
        let message = if added {
            format!("{number}번을 선호 좌석에 넣었습니다.")
        } else {
            format!("{number}번을 선호 좌석에서 뺐습니다.")
        };
        self.act(
            Action::MapFavorite {
                room,
                numbers,
                message: message.into(),
            },
            cx,
        );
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
        let reload = Some(Read::Load);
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
