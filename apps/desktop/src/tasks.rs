//! The Cybercampus 과제·마감 page.

use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    backend::Backend,
    calendar::{format::task_todo, TodoPrefill},
    clock::{self, wall_time, ClockFormat, KST},
    fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _},
    nav::Link,
    preview::{Preview, Subject},
    reader::archive_error,
    settings::widgets::{disclosure, error_line, footnote, group_title},
    sidebar::link_target,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::{SignedDuration, Timestamp};
use rhythm_core::{
    archive::model::SourceInfo,
    storage::cybercampus::{kst_instant, CybercampusTask},
};
use std::{sync::Arc, time::Duration};

const OPEN: &str = "해야 할 일";
const HISTORY: &str = "제출했거나 마감이 지난 항목";
const DAY: SignedDuration = SignedDuration::from_hours(24);

pub(crate) enum TasksEvent {
    Settings,
    Calendar(TodoPrefill),
    Link(Link),
}

impl EventEmitter<TasksEvent> for TasksPage {}

#[derive(Clone)]
pub(crate) struct TaskKey {
    course: String,
    category: String,
    item: String,
}

impl From<&CybercampusTask> for TaskKey {
    fn from(task: &CybercampusTask) -> Self {
        Self {
            course: task.course_key.clone(),
            category: task.category.clone(),
            item: task.item_id.clone(),
        }
    }
}

impl TaskKey {
    fn matches(&self, task: &CybercampusTask) -> bool {
        self.course == task.course_key
            && self.category == task.category
            && self.item == task.item_id
    }
}

pub(crate) struct TasksPage {
    result: Option<Result<Vec<CybercampusTask>, String>>,
    history_open: bool,
    calendar: bool,
    enabled: Vec<&'static str>,
    sources: Arc<[SourceInfo]>,
    target: Option<TaskKey>,
    focus_from: Option<FocusHandle>,
    row_focus: FocusHandle,
    /// The rows' course links (by row ID), which show a hover preview.
    course_focus: a11y::Handles<SharedString>,
    highlight: Option<Task<()>>,
    clock: ClockFormat,
    now: Timestamp,
    _load: Task<()>,
    _clock: Task<()>,
}

impl TasksPage {
    pub(crate) fn new(calendar: bool, clock: ClockFormat, cx: &mut Context<Self>) -> Self {
        let load = Self::load(cx);
        let timer = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_secs(60))
                .await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                break;
            }
        });
        Self {
            result: None,
            history_open: false,
            calendar,
            enabled: Vec::new(),
            sources: Arc::default(),
            target: None,
            focus_from: None,
            row_focus: cx.focus_handle(),
            course_focus: a11y::Handles::default(),
            highlight: None,
            clock,
            now: crate::clock::utc_now(),
            _load: load,
            _clock: timer,
        }
    }

    /// Reads the stored tasks; the answer replaces what the page shows.
    fn load(cx: &mut Context<Self>) -> Task<()> {
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.cybercampus().tasks().await });
        cx.spawn(async move |this, cx| {
            let result = read.await.map_err(|error| archive_error(&error));
            let _ = this.update(cx, |this, cx| {
                this.result = Some(result);
                cx.notify();
            });
        })
    }

    /// Reads the tasks again after a finished sync, keeping the shown ones
    /// until the answer arrives. A read still running is dropped.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self._load = Self::load(cx);
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        self.now = crate::clock::utc_now();
        cx.notify();
    }

    pub(crate) fn set_context(
        &mut self,
        calendar: bool,
        clock: ClockFormat,
        enabled: Vec<&'static str>,
        sources: &Arc<[SourceInfo]>,
        cx: &mut Context<Self>,
    ) {
        if (self.calendar, self.clock) != (calendar, clock)
            || self.enabled != enabled
            || !Arc::ptr_eq(&self.sources, sources)
        {
            self.calendar = calendar;
            self.clock = clock;
            self.enabled = enabled;
            self.sources = sources.clone();
            cx.notify();
        }
    }

    pub(crate) fn reveal_task(&mut self, key: TaskKey, from: FocusHandle, cx: &mut Context<Self>) {
        self.target = Some(key);
        self.focus_from = Some(from);
        cx.notify();
    }

    fn list(
        &self,
        tasks: Vec<&CybercampusTask>,
        open: bool,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = if open { OPEN } else { HISTORY };
        div()
            .id(label)
            .test_support()
            .role(Role::List)
            .aria_label(label)
            .v_flex()
            .w_full()
            .children(
                tasks
                    .into_iter()
                    .map(|task| self.row(task, open, palette, window, cx)),
            )
    }

    fn row(
        &self,
        task: &CybercampusTask,
        open: bool,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        let left = task
            .due_at
            .as_deref()
            .and_then(|due| time_left(due, self.now));
        let remaining_color = if urgent(open, left) {
            palette.danger
        } else {
            palette.text
        };
        let meta = Meta::of(task, open, self.now, self.clock);
        let id = SharedString::from(format!(
            "{}-{}-{}",
            task.course_key, task.category, task.item_id
        ));
        let course = Link::Course(meta.course.clone());
        let target = self.target.as_ref().is_some_and(|key| key.matches(task));
        let highlight = if target {
            motion::presence(
                (ElementId::from(id.clone()), "task-highlight"),
                self.highlight.is_some().then_some(()),
                window,
                cx,
            )
        } else {
            None
        };
        let row = div()
            .id(id.clone())
            .test_support()
            .role(Role::ListItem)
            .aria_label(meta.name(task))
            .aria_description(meta.description())
            .when(target, |row| {
                row.track_focus(&self.row_focus)
                    .focus_visible(|style| a11y::focus_ring(style, palette.accent))
            })
            .v_flex()
            .items_start()
            .gap_1()
            .px(px(22.))
            .py(px(11.))
            .border_b_1()
            .border_color(palette.line)
            .rounded(radius::PANEL)
            .relative()
            .child(motion::hover_layer("hover", palette.hover, radius::PANEL))
            .children(highlight.map(|shown| {
                shown
                    .fade_out(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius::PANEL)
                            .bg(palette.accent.opacity(0.16)),
                    )
                    .enter(
                        (ElementId::from(id.clone()), "task-highlight-in"),
                        Enter::fade(180),
                    )
            }))
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .items_baseline()
                    .gap_2()
                    .text_size(px(14.))
                    .font_weight(fonts::weight(600))
                    .line_height(relative(1.5))
                    .when(!task.label.is_empty(), |title| {
                        title.child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(task.label.clone()),
                        )
                    })
                    .child(div().min_w_0().child(task.title.clone())),
            )
            .child(
                div()
                    .h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .gap_x(px(10.))
                    .gap_y(px(2.))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(palette.secondary)
                    .when_else(
                        link_target(&course, &self.enabled, &self.sources).is_some(),
                        |line| {
                            let focus = self.course_focus.get(id.clone(), cx);
                            let subject = Subject::Course {
                                key: task.course_key.clone(),
                                name: meta.course.clone(),
                            };
                            line.child(
                                Preview::new(
                                    "task-course-preview",
                                    subject,
                                    self.clock,
                                    &focus,
                                    Button::new("task-course")
                                        .track_focus(&focus)
                                        .link()
                                        .max_w_full()
                                        .accessibility_label(meta.course.clone())
                                        .child(
                                            div()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_size(px(12.))
                                                .line_height(relative(1.5))
                                                .child(meta.course.clone()),
                                        )
                                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                            cx.emit(TasksEvent::Link(course.clone()));
                                        })),
                                )
                                .min_w_0()
                                .max_w_full(),
                            )
                        },
                        |line| line.child(div().child(meta.course.clone())),
                    )
                    .when_some(meta.week.clone(), |line, week| {
                        line.child(div().tabular().child(week))
                    })
                    .child(div().tabular().child(meta.due.clone()))
                    // Not tabular: Interlude's `tnum` widens the hyphen of `D-1` (#642).
                    .when_some(meta.left.clone(), |line, left| {
                        line.child(
                            div()
                                .text_color(remaining_color)
                                .font_weight(fonts::weight(650))
                                .child(left),
                        )
                    })
                    .when_some(meta.late.clone(), |line, late| {
                        line.child(div().tabular().child(late))
                    })
                    .child(div().tabular().child(meta.progress.clone())),
            )
            .when_some(
                (open && self.calendar).then(|| task_todo(task)).flatten(),
                |row, prefill| {
                    row.child(
                        Button::new("task-calendar")
                            .small()
                            .compact()
                            .ghost()
                            .text_size(px(13.))
                            .text_color(palette.accent)
                            .label("캘린더에 추가")
                            .accessibility_label(format!("{} 캘린더에 할 일로 추가", task.title))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(TasksEvent::Calendar(prefill.clone()));
                            })),
                    )
                },
            );
        a11y::reveal(id, row)
    }
}

impl Render for TasksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        self.course_focus.prune(window);
        // Every part is scrolled into view as keyboard focus reaches it.
        let page = div()
            .v_flex()
            .max_w(px(820.))
            .gap(px(12.))
            .section("tasks-note", footnote("사이버캠퍼스에서 마지막으로 가져온 과제와 할 일입니다. 제출은 사이버캠퍼스에서 해 주세요. 새로고침하면 최신 상태로 바뀝니다.", cx));
        let tasks = match &self.result {
            None => {
                return page.section(
                    "tasks-loading",
                    a11y::live_status("tasks-loading", "과제와 마감을 불러오는 중입니다…")
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            }
            // A failed read is not an empty list.
            Some(Err(error)) => {
                return page.section(
                    "tasks-error",
                    error_line("tasks-error", error.clone(), palette),
                )
            }
            Some(Ok(tasks)) if tasks.is_empty() => {
                return page.section("tasks-empty", empty(palette, cx))
            }
            Some(Ok(tasks)) => tasks,
        };
        let (upcoming, rest) = split(tasks, self.now);
        let pending_target = self.target.as_ref().filter(|_| self.focus_from.is_some());
        let target_in_history =
            pending_target.is_some_and(|key| rest.iter().any(|task| key.matches(task)));
        let history_presence = if rest.is_empty() {
            None
        } else {
            motion::presence(
                "task-history-presence",
                self.history_open.then_some(()),
                window,
                cx,
            )
        };
        if target_in_history && !self.history_open {
            // Start from the closed presence so the history unfolds on entry.
            self.history_open = true;
            window.request_animation_frame();
        }
        let ready = if target_in_history {
            history_presence
                .as_ref()
                .is_some_and(motion::Presence::is_fully_revealed)
        } else {
            pending_target.is_some_and(|key| upcoming.iter().any(|task| key.matches(task)))
        };
        if let Some(from) = ready.then(|| self.focus_from.take()).flatten() {
            // The next frame can reveal the row against the full scroll range.
            let row = self.row_focus.clone();
            window.on_next_frame(move |window, cx| {
                if from.is_focused(window) && row.is_rendered(window) {
                    a11y::focus(&row, window, cx);
                }
            });
            self.highlight = Some(cx.spawn(async |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(1_380))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.highlight = None;
                    cx.notify();
                });
            }));
        } else if !target_in_history {
            self.focus_from = None;
        }
        let upcoming_heading = group_title(heading(OPEN, upcoming.len()), None);
        let upcoming = if upcoming.is_empty() {
            a11y::text_node(
                div()
                    .text_size(px(12.5))
                    .line_height(relative(1.7))
                    .text_color(palette.secondary),
                "해야 할 일이 없습니다.",
            )
            .into_any_element()
        } else {
            self.list(upcoming, true, palette, window, cx)
                .into_any_element()
        };
        page.section("tasks-upcoming-title", upcoming_heading)
            .section("tasks-upcoming", upcoming)
            .when(!rest.is_empty(), |page| {
                let history = disclosure(
                    "task-history",
                    heading(HISTORY, rest.len()),
                    self.history_open,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.history_open = !this.history_open;
                        this.focus_from = None;
                        cx.notify();
                    }),
                    cx,
                )
                .py_2()
                .text_size(px(13.));
                #[cfg(test)]
                let history = gpui_kit::test::TestSupportExt::test_support(history);
                let list = history_presence.map(|shown| {
                    shown.reveal(
                        div()
                            .w_full()
                            .child(self.list(rest, false, palette, window, cx)),
                        px(0.),
                    )
                });
                page.section(
                    "tasks-history",
                    div().v_flex().items_start().child(history).children(list),
                )
            })
    }
}

fn empty(palette: &Palette, cx: &Context<TasksPage>) -> Div {
    div()
        .v_flex()
        .items_center()
        .justify_center()
        .min_h(px(430.))
        .px(px(24.))
        .pt(px(60.))
        .pb(px(90.))
        .child(
            icon(Name::Check)
                .size(px(30.))
                .mb(px(16.))
                .text_color(palette.secondary),
        )
        .child(
            a11y::heading("tasks-empty-title", 2, "가져온 과제가 없습니다")
                .mb(px(8.))
                .text_size(px(17.))
                .font_weight(fonts::weight(600)),
        )
        .child(a11y::text_node(
            div()
                .max_w(px(360.))
                .text_center()
                .text_size(px(13.))
                .line_height(relative(1.7))
                .text_color(palette.secondary),
            "사이버캠퍼스에 로그인하고 새로고침을 누르면 이번 학기 과제와 마감을 가져옵니다.",
        ))
        .child(
            div().mt(px(23.)).child(
                Button::new("tasks-settings")
                    .outline()
                    .label("사이버캠퍼스 설정 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TasksEvent::Settings)),
                    ),
            ),
        )
}

pub(crate) fn split(
    tasks: &[CybercampusTask],
    now: Timestamp,
) -> (Vec<&CybercampusTask>, Vec<&CybercampusTask>) {
    // By the real end time: a day-only deadline ends at 23:59:59 KST, after
    // any time that day. Tasks without a readable deadline go last in both.
    let end = |task: &CybercampusTask| task.due_at.as_deref().and_then(kst_instant);
    let (mut open, mut rest): (Vec<_>, Vec<_>) = tasks.iter().partition(|task| task.open(now));
    open.sort_by_key(|task| {
        let end = end(task);
        (end.is_none(), end)
    });
    rest.sort_by_key(|task| std::cmp::Reverse(end(task)));
    (open, rest)
}

/// A row's meta line, shown as separate items. The deadline and time left
/// are read with the title as the row's name. The remaining items form its
/// description.
struct Meta {
    course: String,
    week: Option<String>,
    due: String,
    /// Only on open rows.
    left: Option<String>,
    late: Option<String>,
    progress: String,
}

impl Meta {
    fn of(task: &CybercampusTask, open: bool, now: Timestamp, clock: ClockFormat) -> Self {
        let due = task.due_at.as_deref();
        Self {
            course: task.course_name.clone(),
            week: task
                .week
                .filter(|week| *week != 0)
                .map(|week| format!("{week}주차")),
            due: due.map_or_else(
                || "마감 정보 없음".to_owned(),
                |due| format!("마감 {}", when(due, clock)),
            ),
            left: due
                .and_then(|due| time_left(due, now))
                .filter(|_| open)
                .map(|left| remaining(left, now)),
            late: task
                .late_due_at
                .as_deref()
                .map(|late| format!("지각 제출 {}까지", when(late, clock))),
            progress: progress(task, clock),
        }
    }

    /// Its kind and title, as the title line shows them, then the deadline.
    fn name(&self, task: &CybercampusTask) -> String {
        let mut name = if task.label.is_empty() {
            task.title.clone()
        } else {
            format!("{} {}", task.label, task.title)
        };
        name.push_str(&format!(", {}", self.due));
        if let Some(left) = &self.left {
            name.push_str(&format!(", {left}"));
        }
        name
    }

    fn description(&self) -> String {
        [
            Some(&self.course),
            self.week.as_ref(),
            self.late.as_ref(),
            Some(&self.progress),
        ]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" · ")
    }
}

fn heading(label: &str, count: usize) -> String {
    format!("{label} {count}개")
}

pub(crate) fn when(value: &str, clock: ClockFormat) -> String {
    let Some(date) = value.get(..10).and_then(clock::day) else {
        return value.to_owned();
    };
    let weekday =
        ["일", "월", "화", "수", "목", "금", "토"][date.weekday().to_sunday_zero_offset() as usize];
    let day = format!("{}월 {}일 ({weekday})", date.month(), date.day());
    match value.get(11..16) {
        Some(time) => format!("{day} {}", wall_time(time, clock)),
        None => day,
    }
}

fn time_left(due: &str, now: Timestamp) -> Option<SignedDuration> {
    Some(kst_instant(due)? - now)
}

fn remaining(left: SignedDuration, now: Timestamp) -> String {
    if left < SignedDuration::ZERO {
        "마감 지남".into()
    } else if left < DAY {
        format!("{}시간 남음", left.as_hours())
    } else {
        let today = KST.to_datetime(now).date();
        let due = KST.to_datetime(now + left).date();
        format!("D-{}", (due - today).get_days())
    }
}

fn urgent(open: bool, left: Option<SignedDuration>) -> bool {
    open && left.is_some_and(|left| left < DAY)
}

pub(crate) fn progress(task: &CybercampusTask, clock: ClockFormat) -> String {
    if let Some(submitted) = &task.submitted_at {
        let status = task.status.as_deref().unwrap_or("제출");
        return format!("{status} · {}", when(submitted, clock));
    }
    task.status.clone().unwrap_or_else(|| {
        if task.pending {
            "미완료"
        } else {
            "제출 기록 없음"
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::{
        heading, progress, remaining, split, time_left, urgent, when, Meta, HISTORY, OPEN,
    };
    use crate::clock::ClockFormat::{Twelve, TwentyFour};
    use jiff::Timestamp;
    use rhythm_core::storage::cybercampus::CybercampusTask;

    fn utc(value: &str) -> Timestamp {
        value.parse().unwrap()
    }

    fn task(id: &str, due: Option<&str>) -> CybercampusTask {
        CybercampusTask {
            course_key: "course".into(),
            course_name: "자료구조".into(),
            category: "assignment".into(),
            item_id: id.into(),
            label: "과제".into(),
            title: "보고서 제출".into(),
            week: None,
            opens_at: None,
            due_at: due.map(str::to_owned),
            late_due_at: None,
            status: None,
            submitted_at: None,
            pending: false,
            updated_at: String::new(),
        }
    }

    #[test]
    fn rows_are_read_with_their_kind_and_meta_line() {
        let now = utc("2026-11-29T03:00:00Z");
        let mut open = task("open", Some("2026-11-29T20:00"));
        open.week = Some(13);
        open.pending = true;
        let meta = Meta::of(&open, true, now, Twelve);
        assert_eq!(
            meta.name(&open),
            "과제 보고서 제출, 마감 11월 29일 (일) 오후 8:00, 8시간 남음"
        );
        assert_eq!(meta.description(), "자료구조 · 13주차 · 미완료");
        let mut done = task("done", None);
        done.label = String::new();
        done.late_due_at = Some("2026-12-01T18:00".into());
        let meta = Meta::of(&done, false, now, TwentyFour);
        assert_eq!(meta.name(&done), "보고서 제출, 마감 정보 없음");
        assert_eq!(
            meta.description(),
            "자료구조 · 지각 제출 12월 1일 (화) 18:00까지 · 제출 기록 없음"
        );
    }

    #[test]
    fn open_tasks_sort_soonest_first_and_history_sorts_newest_first() {
        let mut late = task("late", Some("2026-11-29T09:00"));
        late.late_due_at = Some("2026-12-01T18:00".into());
        let mut pending = task("pending", None);
        pending.pending = true;
        let mut submitted = task("submitted", Some("2026-12-02"));
        submitted.pending = true;
        submitted.submitted_at = Some("2026-11-29T09:30".into());
        let tasks = [
            pending,
            task("old", Some("2026-11-28")),
            task("undated", None),
            task("later", Some("2026-12-01")),
            submitted,
            task("soon", Some("2026-11-29T20:00")),
            late,
        ];
        let (open, rest) = split(&tasks, utc("2026-11-29T03:00:00Z"));
        assert!(open
            .iter()
            .map(|task| task.item_id.as_str())
            .eq(["late", "soon", "later", "pending"]));
        assert!(rest
            .iter()
            .map(|task| task.item_id.as_str())
            .eq(["submitted", "old", "undated"]));
        assert_eq!(heading(OPEN, open.len()), "해야 할 일 4개");
        assert_eq!(
            heading(HISTORY, rest.len()),
            "제출했거나 마감이 지난 항목 3개"
        );
    }

    #[test]
    fn a_day_only_deadline_sorts_at_the_end_of_its_day() {
        // A day-only deadline ends at 23:59:59 KST, after any time that day,
        // though its text sorts before it.
        // The sort is stable, so the 23:59 rows come after the day-only ones
        // in the input: only their time can put them first.
        let tasks = [
            task("day", Some("2026-12-15")),
            task("last", Some("2026-12-15T23:59")),
            task("evening", Some("2026-12-15T18:00")),
            task("midnight", Some("2026-12-16T00:00")),
            task("past-day", Some("2026-11-20")),
            task("past-last", Some("2026-11-20T23:59")),
            task("past-evening", Some("2026-11-20T18:00")),
            task("undated", None),
        ];
        let (open, history) = split(&tasks, utc("2026-11-29T03:00:00Z"));
        let ids = |rows: Vec<&CybercampusTask>| {
            rows.iter()
                .map(|task| task.item_id.clone())
                .collect::<Vec<_>>()
        };
        // The same order as core's `cybercampus_tasks`.
        assert_eq!(ids(open), ["evening", "last", "day", "midnight"]);
        assert_eq!(
            ids(history),
            ["past-day", "past-last", "past-evening", "undated"]
        );
    }

    #[test]
    fn equal_deadlines_keep_input_order_in_both_lists() {
        let tasks: Vec<_> = (0..64)
            .flat_map(|index| {
                let (upcoming_due, past_due) = if index % 2 == 0 {
                    ("2026-11-30", "2026-11-28")
                } else {
                    ("2026-11-29T18:00", "2026-11-29T09:00")
                };
                let id = index.to_string();
                [task(&id, Some(upcoming_due)), task(&id, Some(past_due))]
            })
            .collect();
        // The odd rows sort first in both lists. Within each date the IDs
        // should stay in insertion order.
        let expected: Vec<_> = (1..64)
            .step_by(2)
            .chain((0..64).step_by(2))
            .map(|index| index.to_string())
            .collect();
        let (open, history) = split(&tasks, utc("2026-11-29T03:00:00Z"));
        for rows in [open, history] {
            let ids: Vec<_> = rows.iter().map(|task| task.item_id.as_str()).collect();
            assert_eq!(ids, expected);
        }
    }

    #[test]
    fn date_only_deadline_moves_to_history_at_kst_midnight() {
        let tasks = [task("date-only", Some("2026-11-29"))];
        let last_second = utc("2026-11-29T14:59:59Z"); // 23:59:59 KST
        let (open, history) = split(&tasks, last_second);
        assert_eq!(open.len(), 1);
        assert!(history.is_empty());
        let due = open[0].due_at.as_deref().unwrap();
        assert_eq!(
            remaining(time_left(due, last_second).unwrap(), last_second),
            "0시간 남음"
        );

        let midnight = utc("2026-11-29T15:00:00Z"); // 00:00:00 KST on 11/30
        let (open, history) = split(&tasks, midnight);
        assert!(open.is_empty());
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].item_id, "date-only");
    }

    #[test]
    fn dates_keep_their_weekday_and_times_follow_the_clock() {
        for format in [Twelve, TwentyFour] {
            assert_eq!(when("2026-11-29", format), "11월 29일 (일)");
        }
        assert_eq!(
            when("2026-11-30T00:05", Twelve),
            "11월 30일 (월) 오전 12:05"
        );
        assert_eq!(when("2026-11-29T14:05", Twelve), "11월 29일 (일) 오후 2:05");
        assert_eq!(when("2026-11-29T14:05", TwentyFour), "11월 29일 (일) 14:05");
    }

    #[test]
    fn remaining_time_uses_hours_below_a_day_and_kst_days_above() {
        let now = utc("2026-11-29T15:00:00Z"); // 11/30 00:00 KST
        for (due, label, is_urgent) in [
            ("2026-11-29T23:59", "마감 지남", true),
            ("2026-11-30T00:00", "0시간 남음", true),
            ("2026-11-30T23:59", "23시간 남음", true),
            ("2026-12-01T00:00", "D-1", false),
        ] {
            let left = time_left(due, now);
            assert_eq!(remaining(left.unwrap(), now), label);
            assert_eq!(urgent(true, left), is_urgent);
            assert!(!urgent(false, left));
        }
        assert!(!urgent(true, None));
        // The same deadline is D-2 a minute earlier, when KST is still on 11/29.
        let before_midnight = utc("2026-11-29T14:59:00Z");
        let left = time_left("2026-12-01T00:00", before_midnight).unwrap();
        assert_eq!(remaining(left, before_midnight), "D-2");
    }

    #[test]
    fn progress_prefers_submission_time_then_status_then_pending() {
        let mut task = task("item", None);
        assert_eq!(progress(&task, Twelve), "제출 기록 없음");
        task.pending = true;
        assert_eq!(progress(&task, Twelve), "미완료");
        task.status = Some("채점 완료".into());
        assert_eq!(progress(&task, Twelve), "채점 완료");
        task.submitted_at = Some("2026-11-29T18:00".into());
        assert_eq!(
            progress(&task, Twelve),
            "채점 완료 · 11월 29일 (일) 오후 6:00"
        );
        task.status = None;
        assert_eq!(progress(&task, TwentyFour), "제출 · 11월 29일 (일) 18:00");
    }
}
