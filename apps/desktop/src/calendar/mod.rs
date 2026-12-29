//! The calendar's selected day, range reads and explicit todo writes.

pub(crate) mod entry;
pub(crate) mod format;
pub(crate) mod time_field;
mod view;

pub(crate) use format::{notice_date_todo, TodoPrefill};

use crate::{
    a11y::{self, Opener},
    backend::Backend,
    clock::{self, ClockFormat},
    dialog, motion,
    reader::archive_error,
    tasks::TaskKey,
};
use format::{
    calendar_event_on, exported, month_weeks, notice_date_on, open_deadlines, reminder_options,
    task_day, DayItems, DeadlineState,
};
use gpui_kit::{
    component::{
        calendar::Date,
        date_picker::{DatePickerEvent, DatePickerState},
        input::{InputEvent, InputState, TextareaState},
        select::SelectEvent,
    },
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable as _, ScrollAnchor,
    ScrollHandle, SharedString, Subscription, Window,
};
use jiff::civil;
use rhythm_core::{
    app::App as Rhythm,
    storage::{
        calendar::{CalendarTodo, TodoInput},
        cybercampus::CybercampusTask,
        notice_dates::CalendarNoticeDates,
    },
};
use std::{future::Future, sync::Arc};
use time_field::{Choice, Filter, TimeChanged, TimeField};

const CALENDAR_NAME: &str = "Rhythm-calendar.ics";

#[derive(Clone)]
pub(crate) enum CalendarEvent {
    Notice(SharedString),
    Open(i64),
    /// A deadline in the day panel: 과제·마감 reveals its row.
    Tasks(TaskKey),
    /// The reminder caveat's 알림 켜기: 설정's notifications pane, or the
    /// extensions hub while its extension is off.
    Reminders,
    /// A todo form opened from outside the calendar (the reader or 과제·마감)
    /// was added: the window returns to where the person was.
    ExternalTodoSaved(String),
    /// That form was cancelled (취소, Escape): back to its origin, silently.
    ExternalFormCancelled,
    /// That form gave way to a day or month chosen in the calendar itself.
    ExternalFormAbandoned,
}

impl EventEmitter<CalendarEvent> for Calendar {}

#[derive(Clone, Copy)]
enum Layer {
    AllDeadlines,
    Academic,
}

struct Form {
    id: Option<i64>,
    /// The key (in `Calendar::controls`) of the button that opened the
    /// form, which focus returns to when it closes.
    opener: Option<SharedString>,
    /// Opened from the reader or 과제·마감 rather than from this page.
    external: bool,
    draft: TodoInput,
    caution: Option<&'static str>,
    title: Entity<InputState>,
    memo: Entity<TextareaState>,
    date: Option<Entity<DatePickerState>>,
    time: Entity<TimeField>,
    reminder: Filter,
    _subscriptions: Vec<Subscription>,
}

/// Who asked for a todo form: a control on the calendar page, or the
/// reader / 과제·마감, which the window returns to after save or cancel.
enum FormOwner {
    Internal(Option<SharedString>),
    External,
}

struct PendingForm {
    prefill: TodoPrefill,
    owner: FormOwner,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Idle,
    Writing,
    Refreshing,
}

pub(crate) struct Calendar {
    active: bool,
    selected: civil::Date,
    /// Which side the shown month entered from: later months from the
    /// right, earlier ones from the left.
    month_shift: f32,
    today: civil::Date,
    grid_focus: FocusHandle,
    clock: ClockFormat,
    notices: bool,
    /// Whether the proactive extension and notifications are both on, so a
    /// todo reminder can actually be delivered.
    reminders_on: bool,
    todos: Vec<CalendarTodo>,
    dates: CalendarNoticeDates,
    tasks: Arc<[CybercampusTask]>,
    open_tasks: Vec<(usize, DeadlineState)>,
    tasks_error: Option<SharedString>,
    generation: u64,
    form_generation: u64,
    loading: bool,
    activity: Activity,
    load_error: Option<SharedString>,
    error: Option<SharedString>,
    /// A prefill waiting for the next render, with the control or outside
    /// page that asked for it.
    pending: Option<PendingForm>,
    form: Option<Form>,
    /// The add form after it closed, drawn while it folds away and dropped
    /// once it is gone.
    closing: Option<Form>,
    day_anchor: ScrollAnchor,
    reveal_day: bool,
    /// The day panel's heading, where focus falls back to on this page.
    day_heading: FocusHandle,
    /// The day panel's buttons that open a form or the reader (할 일 추가,
    /// 할 일로 추가, 수정, 원문, the entries), kept while the form or the
    /// reader hides them so focus can return.
    controls: a11y::Handles<SharedString>,
    /// After a form closed or a todo was deleted: the focus then (the move
    /// gives way if the user has moved on) and the control focus returns
    /// to, else the day's heading.
    focus_after: Option<(Opener, Option<SharedString>)>,
    /// The 삭제 that asked, while its delete runs.
    delete_from: Option<Opener>,
    /// The focus when 저장 or 추가 was pressed, while the save runs.
    save_from: Option<Opener>,
}

impl Calendar {
    pub(crate) fn new(scroll: ScrollHandle, cx: &mut Context<Self>) -> Self {
        let today = clock::local_now().date();
        Self {
            active: false,
            selected: today,
            month_shift: 0.,
            today,
            grid_focus: cx.focus_handle().tab_stop(true),
            clock: ClockFormat::Twelve,
            notices: false,
            reminders_on: false,
            todos: Vec::new(),
            dates: CalendarNoticeDates {
                all_deadlines: false,
                academic: true,
                dates: Vec::new(),
                events: Vec::new(),
            },
            tasks: Arc::default(),
            open_tasks: Vec::new(),
            tasks_error: None,
            generation: 0,
            form_generation: 0,
            loading: false,
            activity: Activity::Idle,
            load_error: None,
            error: None,
            pending: None,
            form: None,
            closing: None,
            day_anchor: ScrollAnchor::for_handle(scroll),
            reveal_day: false,
            day_heading: cx.focus_handle(),
            controls: a11y::Handles::default(),
            focus_after: None,
            delete_from: None,
            save_from: None,
        }
    }

    pub(crate) fn day_heading(&self) -> FocusHandle {
        self.day_heading.clone()
    }

    /// The handle of the day panel's control `key`, drawn now.
    fn control(&self, key: impl Into<SharedString>, cx: &App) -> FocusHandle {
        self.controls.get(key.into(), cx)
    }

    /// The control the focused element is, for a form to return to.
    fn focused_control(&self, window: &Window, cx: &App) -> Option<SharedString> {
        window
            .focused(cx)
            .and_then(|focused| self.controls.key_of(&focused))
    }

    /// Returns focus after a form closed or a todo was deleted, then drops
    /// the handles of controls no longer drawn (keeping the open form's
    /// opener, hidden under it).
    fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.focus_after.take() {
            if from.unmoved(window, cx) {
                let target = to
                    .and_then(|key| self.controls.find(&key))
                    .unwrap_or_else(|| self.day_heading.clone());
                a11y::focus(&target, window, cx);
            }
        }
        let opener = self.form.as_ref().and_then(|form| form.opener.clone());
        self.controls
            .prune_keeping(window, |key| opener.as_ref() == Some(key));
    }

    /// Closes the form the user ended, with focus going back to the button
    /// that opened it. A form opened from the reader or 과제·마감 tells the
    /// window to take the person back there.
    fn end_form(&mut self, from: Opener, cx: &mut Context<Self>) {
        let external = self.form.as_ref().is_some_and(|form| form.external);
        let opener = self.form.as_ref().and_then(|form| form.opener.clone());
        self.close_form();
        self.focus_after = Some((from, opener));
        if external {
            cx.emit(CalendarEvent::ExternalFormCancelled);
        }
    }

    pub(crate) fn set_visible(
        &mut self,
        active: bool,
        notices: bool,
        clock: ClockFormat,
        reminders_on: bool,
        cx: &mut Context<Self>,
    ) {
        if self.active != active {
            self.active = active;
            if active {
                self.tick(cx);
                self.reload(cx);
            } else {
                self.generation += 1;
                // The month shows in place when the page opens again.
                self.month_shift = 0.;
                self.close_form();
                self.reveal_day = false;
                self.error = None;
                self.load_error = None;
                if self.activity == Activity::Refreshing {
                    self.activity = Activity::Idle;
                }
            }
        }
        if self.notices != notices || self.clock != clock || self.reminders_on != reminders_on {
            self.notices = notices;
            self.clock = clock;
            self.reminders_on = reminders_on;
            cx.notify();
        }
    }

    pub(crate) fn set_tasks(
        &mut self,
        tasks: Arc<[CybercampusTask]>,
        error: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        self.tasks = tasks;
        self.tasks_error = error.map(|error| archive_error(error).into());
        self.update_open_tasks();
        cx.notify();
    }

    fn update_open_tasks(&mut self) -> bool {
        let open = open_deadlines(&self.tasks, clock::utc_now());
        if open == self.open_tasks {
            return false;
        }
        self.open_tasks = open;
        true
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let today = clock::local_now().date();
        let deadlines_changed = self.update_open_tasks();
        if self.today != today || deadlines_changed {
            self.today = today;
            cx.notify();
        }
    }

    pub(crate) fn show_day(&mut self, day: &str, cx: &mut Context<Self>) {
        if let Some(day) = clock::day(day) {
            self.select(day, cx);
            self.reveal_day = true;
        }
    }

    /// Opens the form prefilled, from outside the calendar (a notice's
    /// date, a task). Saving or cancelling returns to where the person was.
    pub(crate) fn prefill(&mut self, prefill: TodoPrefill, cx: &mut Context<Self>) {
        self.prefill_from(prefill, FormOwner::External, cx);
    }

    fn prefill_from(&mut self, prefill: TodoPrefill, owner: FormOwner, cx: &mut Context<Self>) {
        self.show_day(&prefill.todo.day, cx);
        self.pending = Some(PendingForm { prefill, owner });
        cx.notify();
    }

    fn select(&mut self, day: civil::Date, cx: &mut Context<Self>) {
        let range_changed = self.move_to(day);
        let external = self.form.as_ref().is_some_and(|form| form.external);
        self.close_form();
        if external {
            cx.emit(CalendarEvent::ExternalFormAbandoned);
        }
        self.reveal_day = false;
        if range_changed {
            self.reload(cx);
        }
        cx.notify();
    }

    /// Selects `day`; a month change sets the side the new month enters
    /// from. Returns whether the month changed.
    fn move_to(&mut self, day: civil::Date) -> bool {
        let (from, to) = (
            (self.selected.year(), self.selected.month()),
            (day.year(), day.month()),
        );
        if from != to {
            self.month_shift = if to > from {
                motion::STEP_SHIFT
            } else {
                -motion::STEP_SHIFT
            };
        }
        self.selected = day;
        from != to
    }

    /// The reader opened over the calendar: the month is drawn afresh when
    /// it closes, so it shows in place rather than replaying its last turn.
    pub(crate) fn settle_month(&mut self) {
        self.month_shift = 0.;
    }

    fn close_form(&mut self) {
        self.form_generation += 1;
        if let Some(form) = self.form.take().filter(|form| form.id.is_none()) {
            self.closing = Some(form);
        }
        self.pending = None;
    }

    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.active {
            return;
        }
        let weeks = month_weeks(self.selected);
        let from = weeks[0][0].to_string();
        let to = weeks.last().unwrap()[6].to_string();
        debug_assert!(weeks.len() * 7 <= 62);
        self.generation += 1;
        let generation = self.generation;
        self.loading = true;
        let task = cx.global::<Backend>().run(move |app| async move {
            let calendar = app.calendar();
            tokio::try_join!(
                calendar.todos(&from, &to),
                calendar.notice_dates(&from, &to)
            )
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                if this.activity == Activity::Refreshing {
                    this.activity = Activity::Idle;
                }
                match result {
                    Ok((todos, dates)) => {
                        this.todos = todos;
                        this.dates = dates;
                        this.load_error = None;
                    }
                    Err(error) => this.load_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn items(&self, day: civil::Date) -> DayItems<'_> {
        let day = day.to_string();
        DayItems {
            tasks: self
                .open_tasks
                .iter()
                .map(|&(index, state)| (&self.tasks[index], state))
                .filter(|(task, _)| task_day(task) == Some(&day))
                .collect(),
            todos: {
                let mut todos: Vec<_> = self.todos.iter().filter(|todo| todo.day == day).collect();
                // Finished work goes after what is still open, keeping the
                // store's time order within each group.
                todos.sort_by_key(|todo| todo.done);
                todos
            },
            events: self
                .dates
                .events
                .iter()
                .filter(|event| calendar_event_on(event, &day))
                .collect(),
            dates: self
                .dates
                .dates
                .iter()
                .filter(|date| notice_date_on(date, &day))
                .collect(),
        }
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let draft = TodoInput {
            day: self.selected.to_string(),
            ..TodoInput::default()
        };
        let opener = self.focused_control(window, cx);
        self.open_form(None, draft, None, FormOwner::Internal(opener), window, cx);
    }

    fn edit(&mut self, todo: &CalendarTodo, window: &mut Window, cx: &mut Context<Self>) {
        let draft = TodoInput {
            title: todo.title.clone(),
            day: todo.day.clone(),
            time: todo.time.clone(),
            memo: todo.memo.clone(),
            reminder_minutes: todo.reminder_minutes,
            document_id: todo.document_id,
        };
        let opener = self.focused_control(window, cx);
        self.open_form(
            Some(todo.id),
            draft,
            None,
            FormOwner::Internal(opener),
            window,
            cx,
        );
    }

    /// Opens the todo form with focus in its 제목.
    fn open_form(
        &mut self,
        id: Option<i64>,
        draft: TodoInput,
        caution: Option<&'static str>,
        owner: FormOwner,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (opener, external) = match owner {
            FormOwner::Internal(opener) => (opener, false),
            FormOwner::External => (None, true),
        };
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("예: 장학금 서류 내기")
                .default_value(draft.title.clone())
                .validate(|text, _| text.chars().count() <= 200)
        });
        let memo = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(2)
                .default_value(draft.memo.clone())
        });
        let date = (id.is_some() || caution.is_some()).then(|| {
            cx.new(|cx| {
                let mut state = DatePickerState::new(window, cx).date_format("%Y-%m-%d");
                state.set_date(Date::Single(draft.day.parse().ok()), window, cx);
                state
            })
        });
        let time = cx.new(|cx| TimeField::new(draft.time.as_deref(), true, window, cx));
        let reminder = Filter::new(window, cx);
        let title_events = cx.subscribe_in(
            &title,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            },
        );
        let mut subscriptions = vec![
            title_events,
            cx.subscribe_in(&memo, window, |_, memo, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    // The component only offers a validation hook for single-line inputs.
                    let text = memo.read(cx).value();
                    if let Some((end, _)) = text.char_indices().nth(2000) {
                        memo.update(cx, |memo, cx| {
                            memo.set_value(text[..end].to_owned(), window, cx)
                        });
                    }
                }
            }),
            cx.subscribe(&time, |this, source, event: &TimeChanged, cx| {
                if let Some(form) = this.form.as_mut().filter(|form| form.time == source) {
                    form.draft.time.clone_from(&event.0);
                    let options = reminder_options(form.draft.time.is_some());
                    if form
                        .draft
                        .reminder_minutes
                        .is_some_and(|minutes| !options.contains(&minutes))
                    {
                        form.draft.reminder_minutes = None;
                    }
                    cx.notify();
                }
            }),
            cx.subscribe(
                &reminder.state,
                |this, source, event: &SelectEvent<Vec<Choice>>, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    if let Some(form) = this
                        .form
                        .as_mut()
                        .filter(|form| form.reminder.state == source)
                    {
                        form.draft.reminder_minutes = *value;
                        cx.notify();
                    }
                },
            ),
        ];
        if let Some(date) = &date {
            subscriptions.push(
                cx.subscribe(date, |this, source, event: &DatePickerEvent, cx| {
                    let DatePickerEvent::Change(value) = event;
                    let Some(date) = value.start() else { return };
                    if let Some(form) = this
                        .form
                        .as_mut()
                        .filter(|form| form.date.as_ref() == Some(&source))
                    {
                        form.draft.day = date.date().to_string();
                        cx.notify();
                    }
                }),
            );
        }
        // The input joins the focus tree when this form is rendered.
        let field = title.downgrade();
        window.on_next_frame(move |window, cx| {
            if let Some(title) = field.upgrade() {
                title.update(cx, |title, cx| title.focus(window, cx));
                let handle = title.read(cx).focus_handle(cx);
                a11y::reveal_focus(&handle, window, cx);
            }
        });
        self.form_generation += 1;
        self.closing = None;
        self.form = Some(Form {
            id,
            opener,
            external,
            draft,
            caution,
            title,
            memo,
            date,
            time,
            reminder,
            _subscriptions: subscriptions,
        });
        cx.notify();
    }

    fn submit(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(form) = self.form.as_ref().filter(|_| !self.busy()) else {
            return;
        };
        let mut todo = form.draft.clone();
        todo.title = form.title.read(cx).value().to_string();
        if todo.title.trim().is_empty() {
            return;
        }
        todo.memo = form.memo.read(cx).value().to_string();
        let id = form.id;
        self.save_from = Some(Opener::record(window, cx));
        self.write(cx, move |app| async move {
            let calendar = app.calendar();
            let saved = match id {
                Some(id) => calendar.update_todo(id, &todo).await?,
                None => calendar.create_todo(&todo).await?,
            };
            Ok(Write::Saved(saved.day, id.is_some()))
        });
    }

    fn set_layer(&mut self, layer: Layer, enabled: bool, cx: &mut Context<Self>) {
        self.write(cx, move |app| async move {
            let calendar = app.calendar();
            match layer {
                Layer::AllDeadlines => calendar.set_all_deadlines(enabled).await?,
                Layer::Academic => calendar.set_academic(enabled).await?,
            };
            Ok(Write::Reload(None))
        });
    }

    fn toggle(&mut self, id: i64, done: bool, cx: &mut Context<Self>) {
        self.write(cx, move |app| async move {
            app.calendar().set_todo_done(id, done).await?;
            Ok(Write::Reload(None))
        });
    }

    fn remove(&mut self, id: i64, title: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.activity = Activity::Writing;
        let from = Opener::record(window, cx);
        let confirmed = dialog::confirm_with_error(
            &format!("'{title}' 할 일을 삭제할까요?"),
            "",
            "삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = confirmed.await;
            let _ = this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                match answer {
                    Ok(true) => {
                        // Its row goes, so focus goes to the day's heading.
                        if this.active {
                            this.close_form();
                            this.focus_after = Some((from.clone(), None));
                            this.delete_from = Some(from);
                        }
                        this.write(cx, move |app| async move {
                            app.calendar().delete_todo(id).await?;
                            Ok(Write::Reload(Some("할 일을 삭제했습니다.")))
                        })
                    }
                    Ok(false) => {}
                    Err(_) => this.error = Some("확인 창을 열지 못해 삭제하지 않았습니다.".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_from_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, title)) = self.form.as_ref().and_then(|form| {
            form.id
                .map(|id| (id, form.title.read(cx).value().to_string()))
        }) else {
            return;
        };
        self.remove(id, title, window, cx);
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.activity = Activity::Writing;
        self.error = None;
        let destination = dialog::save_path(CALENDAR_NAME, cx);
        cx.spawn(async move |this, cx| {
            let destination = destination.await;
            let _ = this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                match destination {
                    Ok(Some(destination)) => this.write(cx, move |app| async move {
                        let export = app.calendar().export(&destination).await?;
                        Ok(Write::Exported(exported(export.todos, export.deadlines)))
                    }),
                    Ok(None) => cx.notify(),
                    Err(error) => {
                        this.error = Some(error.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn write<F, Fut>(&mut self, cx: &mut Context<Self>, call: F)
    where
        F: FnOnce(Arc<Rhythm>) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Write, String>> + Send + 'static,
    {
        if self.busy() || !self.active {
            return;
        }
        self.activity = Activity::Writing;
        self.error = None;
        let form_generation = self.form_generation;
        let task = cx.global::<Backend>().run(call);
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                if this.active {
                    match result {
                        Ok(Write::Saved(day, editing)) => {
                            if let Some(message) = format::saved_feedback(
                                form_generation,
                                this.form_generation,
                                editing,
                            ) {
                                let external = this.form.as_ref().is_some_and(|form| form.external);
                                if external {
                                    // The window returns to the reader or
                                    // 과제·마감 and confirms there.
                                    this.close_form();
                                    if let Some(day) = clock::day(&day) {
                                        this.move_to(day);
                                    }
                                    cx.emit(CalendarEvent::ExternalTodoSaved(day));
                                } else {
                                    let from = this.save_from.take().unwrap_or_default();
                                    this.end_form(from, cx);
                                    if let Some(day) = clock::day(&day) {
                                        this.move_to(day);
                                    }
                                    cx.emit(CalendarEvent::Notice(message.into()));
                                }
                            }
                            this.activity = Activity::Refreshing;
                            this.reload(cx);
                        }
                        Ok(Write::Reload(message)) => {
                            if let Some(from) = this.delete_from.take() {
                                this.focus_after = Some((from, None));
                            }
                            if let Some(message) = message {
                                cx.emit(CalendarEvent::Notice(message.into()));
                            }
                            this.activity = Activity::Refreshing;
                            this.reload(cx);
                        }
                        Ok(Write::Exported(message)) => {
                            cx.emit(CalendarEvent::Notice(message.into()))
                        }
                        Err(error) => this.error = Some(archive_error(&error).into()),
                    }
                }
                this.save_from = None;
                this.delete_from = None;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn busy(&self) -> bool {
        self.activity != Activity::Idle
    }
}

enum Write {
    Saved(String, bool),
    Reload(Option<&'static str>),
    Exported(String),
}
