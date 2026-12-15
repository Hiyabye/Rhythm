//! The 오늘 page content.

use super::{
    format::{self, DayEntry},
    Today, TodayEvent,
};
use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, LiveRegion as _, Press as _},
    archive::PAGE_SIZE,
    calendar::{
        entry::{EntryKind, EntryRow},
        format::{
            calendar_event_key, calendar_event_meta, keyed_notice_dates, notice_date_meta,
            task_meta, task_time, timed_mark,
        },
    },
    clock::ClockFormat,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _, HoverOpacityExt as _},
    nav::{self, Link, Page, Pane},
    preview::{Preview, Subject},
    reader::{self, notice_date_mark},
    sidebar::link_target,
    theme::{self, radius, spacing, text, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::{civil::Date, ZonedDateTime};
use rhythm_core::storage::{
    notice_dates::NoticeDate,
    personalization::{PersonalizationRecommendations, PersonalizedRecommendation},
};

const WEEK_LOADING: &str = "오늘 공지를 불러오는 중입니다…";

impl Render for Today {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The wide week pane draws its entries before this, in the same
        // frame, so their handles count as drawn.
        self.pick_focus.prune(window);
        self.entry_focus.prune(window);
        self.apply_focus(window, cx);
        let palette = theme::palette(cx);
        if !self.recommendations && !self.week {
            return self.blank(cx).into_any_element();
        }
        let maintenance = self.maintenance();
        // Every part is scrolled into view as keyboard focus reaches it.
        div()
            .v_flex()
            .min_w_0()
            .gap(spacing::BLOCK_GAP)
            .when(self.archive_empty, |this| {
                this.section("today-first-run", first_run(palette, cx))
            })
            // Maintenance refuses every read: one neutral status stands in
            // for the page's failure alerts, whose retries would fail again.
            .when(maintenance, |this| {
                this.section(
                    "today-maintenance-unit",
                    a11y::live_status("today-maintenance", reader::MAINTENANCE_WAIT)
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_color(palette.secondary)
                        .child(
                            Button::new("today-maintenance-retry")
                                .link()
                                .small()
                                .label("다시 시도")
                                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    // Rereads the context, then the picks and
                                    // the week with it.
                                    cx.emit(TodayEvent::RetryContext);
                                })),
                        ),
                )
            })
            .when_some(
                self.context_error.clone().filter(|_| !maintenance),
                |this, error| {
                    this.section(
                        "today-context-error-unit",
                        a11y::alert("today-context-error", error)
                            .h_flex()
                            .flex_wrap()
                            .items_center()
                            .gap_3()
                            .text_color(palette.danger)
                            .child(
                                Button::new("today-context-retry")
                                    .link()
                                    .small()
                                    .label("다시 시도")
                                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                        cx.emit(TodayEvent::RetryContext);
                                    })),
                            ),
                    )
                },
            )
            .when(self.recommendations, |this| {
                this.when_some(
                    self.error.clone().filter(|_| !maintenance),
                    |this, error| {
                        this.section(
                            "today-error-unit",
                            a11y::alert("today-error", error)
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_3()
                                .text_color(palette.danger)
                                .child(
                                    Button::new("today-retry")
                                        .link()
                                        .small()
                                        .label("다시 시도")
                                        // Apart from the context alert's 다시 시도.
                                        .accessibility_label("나를 위한 소식 다시 시도")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.load(None, cx);
                                            cx.notify();
                                        })),
                                ),
                        )
                    },
                )
                .when_some(self.picks.as_ref(), |this, picks| {
                    if picks.items.is_empty() {
                        this.when(self.error.is_none(), |this| {
                            this.section("today-empty", self.empty(picks.has_preferences, cx))
                        })
                    } else {
                        this.section("today-picks", self.picks(picks, window, cx))
                    }
                })
            })
            .when(
                self.week && self.side_week_width(window).is_none(),
                |page| page.section("today-week", self.week_pane(cx)),
            )
            .into_any_element()
    }
}

fn week_width(window: &Window) -> Option<Pixels> {
    let width = window.viewport_size().width;
    (width > spacing::COMPACT_WIDTH).then(|| (width * 0.34).clamp(px(360.), px(520.)))
}

impl Today {
    /// The width of the week pane beside the page, or `None` when the week
    /// belongs in the page: in a narrow window, and without the picks, which
    /// would leave the page empty.
    fn side_week_width(&self, window: &Window) -> Option<Pixels> {
        week_width(window).filter(|_| self.week && self.recommendations)
    }

    pub(crate) fn wide_week(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<a11y::RevealScope> {
        let width = self.side_week_width(window)?;
        let palette = theme::palette(cx);
        Some(a11y::reveal_scope(
            "week-scope",
            &self.week_scroll,
            div()
                .id("week-pane")
                .test_support()
                .track_scroll(&self.week_scroll)
                .v_flex()
                .w(width)
                .h_full()
                .flex_shrink_0()
                .overflow_y_scroll()
                .bg(palette.pane)
                .border_l_1()
                .border_color(palette.line)
                .px_5()
                .pt(px(30.))
                .pb_6()
                .child(self.week_pane(cx).flex_none())
                // With the page it sits beside, as 오늘 opens or the
                // reader closes.
                .enter("week-pane-fade", Enter::fade(motion::ENTRY_FADE)),
        ))
    }

    fn family(&self, id: &str) -> &str {
        self.sources
            .iter()
            .find(|source| source.definition.id == id)
            .map_or("other", |source| source.definition.family.as_str())
    }

    fn blank(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .items_center()
            .justify_center()
            .min_h(px(430.))
            .px_6()
            .text_center()
            .section(
                "today-blank-mark",
                div()
                    .mb_4()
                    .text_color(palette.secondary)
                    .child(icon(Name::Extensions).size(px(30.))),
            )
            .section(
                "today-blank-title",
                text::HEADLINE
                    .apply(a11y::heading("today-blank-heading", 2, "오늘을 채울 확장 기능을 켜 보세요"))
                    .track_focus(&self.heading_focus)
                    .mb_2(),
            )
            .section("today-blank-note", a11y::text_node(
                div().max_w(px(360.)).text_color(palette.secondary),
                "Rhythm은 필요한 기능만 켜서 씁니다. 학교 공지나 사이버캠퍼스를 연결하고, 나를 위한 소식이나 앞으로 7일을 켜면 이곳에 나타납니다.",
            ))
            .section(
                "today-blank-action",
                Button::new("open-extensions")
                    .mt_6()
                    .outline()
                    .label("확장 기능 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(TodayEvent::Settings(Pane::Extensions));
                    })),
            )
    }

    fn empty(&self, has_preferences: bool, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .items_start()
            .gap_2()
            .child(
                text::HEADLINE
                    .apply(a11y::heading("picks-heading", 2, "나를 위한 소식"))
                    .track_focus(&self.heading_focus),
            )
            .child(a11y::text_node(
                div().text_color(palette.secondary),
                format::empty_message(self.sources_on, has_preferences),
            ))
            .when(!has_preferences, |this| {
                this.child(personalization_link(cx))
            })
    }

    fn picks(
        &self,
        picks: &PersonalizationRecommendations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let palette = theme::palette(cx);
        let now = crate::clock::local_now();
        div()
            .v_flex()
            .section(
                "picks-title",
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(10.))
                    .gap_y(px(4.))
                    .pb_2()
                    .border_b_1()
                    .border_color(palette.line)
                    .child(
                        text::HEADLINE
                            .apply(a11y::heading("picks-heading", 2, "나를 위한 소식"))
                            .track_focus(&self.heading_focus),
                    )
                    .child(a11y::text_node(
                        text::META
                            .apply(div())
                            .flex_1()
                            .text_color(palette.secondary),
                        format::note(picks.has_preferences),
                    ))
                    .when(!picks.has_preferences, |this| {
                        this.child(personalization_link(cx))
                    }),
            )
            // Keyed by notice, so a dropped pick does not shift the units;
            // the picks below it move up into its place.
            .child(motion::flip_list(
                "picks-flip",
                div().v_flex().children(
                    picks
                        .items
                        .iter()
                        .map(|pick| {
                            a11y::reveal(
                                ("pick-unit", pick.item.id as u64),
                                self.row(pick, &now, window, cx),
                            )
                            .flip(("pick-flip", pick.item.id as u64))
                        })
                        .collect::<Vec<_>>(),
                ),
            ))
    }

    fn row(
        &self,
        pick: &PersonalizedRecommendation,
        now: &ZonedDateTime,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let item = &pick.item;
        let id = item.id;
        let key = id as u64;
        let group = SharedString::from(format!("today-pick-{id}"));
        let focus =
            window.use_keyed_state(("today-pick-focus", key), cx, |_, cx| cx.focus_handle());
        let focus = focus.read(cx).clone();
        let focused = a11y::keyboard_focus_within(("today-pick-reveal", key), &focus, window, cx);
        let family = self.family(&item.source_id);
        let read_status = if item.is_read {
            "읽음"
        } else {
            "읽지 않음"
        };
        // The meta line beside the title, read as the button's description.
        let feedback = pick.feedback.as_deref().map(|feedback| {
            if feedback == "interested" {
                "관심"
            } else {
                "관심 없음"
            }
        });
        let published = format::pick_date(Some(&item.published_at), now);
        let about = feedback
            .into_iter()
            .chain([item.source_name.as_str(), published.as_str()])
            .collect::<Vec<_>>()
            .join(" · ");
        div()
            .id(("today-pick", key))
            .track_focus(&focus)
            .group(group.clone())
            .h_flex()
            .relative()
            .items_center()
            .gap_3()
            .py_1()
            .pr_2()
            .min_h(px(38.))
            .border_b_1()
            .border_color(palette.line)
            .cursor_pointer()
            .child(motion::hover_layer("hover", palette.hover, px(0.)).group(group.clone()))
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(TodayEvent::Open(id))))
            .child(
                text::TITLE
                    .apply(div().id(("today-open", key)))
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .items_center()
                    .gap(px(5.))
                    .pl_2()
                    .py_1()
                    .rounded(radius::ROW)
                    .track_focus(&self.pick_focus.get(id, cx))
                    .role(accesskit::Role::Button)
                    .aria_label(format!("{} {read_status}", item.title))
                    .aria_description(about)
                    .focus_visible(|this| a11y::focus_ring(this, palette.accent))
                    .on_press(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        cx.emit(TodayEvent::Open(id));
                    }))
                    .child(
                        div()
                            .size(px(7.))
                            .flex_shrink_0()
                            .rounded_full()
                            .when(!item.is_read, |this| this.bg(palette.accent)),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!item.is_read, |this| {
                                this.font_weight(crate::fonts::weight(650))
                            })
                            .child(item.title.clone()),
                    ),
            )
            .child(
                text::META
                    .apply(div())
                    .id(("today-meta", key))
                    .h_flex()
                    .justify_end()
                    .flex_shrink_0()
                    .items_center()
                    .min_w(px(172.))
                    .max_w(relative(0.65))
                    .gap(px(6.))
                    .text_color(palette.secondary)
                    .when_some(feedback, |this, feedback| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .font_weight(crate::fonts::weight(600))
                                .text_color(palette.accent)
                                .child(feedback),
                        )
                    })
                    .child(
                        div()
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded(radius::BAR)
                            .bg(palette.family_color(family)),
                    )
                    .child(
                        div()
                            .max_w(px(148.))
                            .truncate()
                            .child(item.source_name.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(56.))
                            .text_right()
                            .tabular()
                            .child(published),
                    )
                    // Gives way to the feedback chips, which fade in over it.
                    .hover_opacity(group.clone(), if focused { 0. } else { 1. }, 0.),
            )
            .child(
                div()
                    .id(("today-feedback", key))
                    .absolute()
                    .right_2()
                    .top_0()
                    .h_full()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    // Also consumes clicks between the chips or while a write is pending.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .children(
                        [
                            ("interested", "관심 있어요"),
                            ("not_interested", "관심 없어요"),
                        ]
                        .map(|(value, label)| {
                            let pressed = pick.feedback.as_deref() == Some(value);
                            Button::new((value, key))
                                .small()
                                .ghost()
                                .label(label)
                                .accessibility_label(format!("{} {label}", item.title))
                                .selected(pressed)
                                .toggled(pressed)
                                .disabled(self.pending.contains(&id))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.set_feedback(
                                        id,
                                        (!pressed).then(|| value.into()),
                                        window,
                                        cx,
                                    );
                                }))
                        }),
                    )
                    .hover_opacity(group, if focused { 1. } else { 0. }, 1.),
            )
    }
}

fn personalization_link(cx: &mut Context<Today>) -> Button {
    Button::new("today-personalization")
        .small()
        .link()
        .role(Role::Button)
        .label("관심 분야 설정")
        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
            cx.emit(TodayEvent::Settings(Pane::Personalization));
        }))
}

/// While the archive is empty: one action that resumes setup instead of a
/// written guide (#588).
fn first_run(palette: &Palette, cx: &mut Context<Today>) -> Div {
    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_3()
        .max_w(spacing::SETTINGS_PANE)
        .px_5()
        .py_4()
        .border_1()
        .border_color(palette.line)
        .rounded(radius::CARD)
        .bg(palette.pane)
        .child(
            text::HEADLINE
                .apply(a11y::heading(
                    "first-run-heading",
                    2,
                    "아직 받은 공지가 없습니다",
                ))
                .text_color(palette.text),
        )
        .child(
            Button::new("today-open-setup")
                .primary()
                .label("초기 설정 이어서 하기")
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TodayEvent::Setup))),
        )
}

impl Today {
    fn week_pane(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let now = crate::clock::local_now();
        let today = now.date();
        let days = format::week_days(today);
        let last = days[6];
        let empty = format::WeekData::default();
        let current = self.week_load.as_ref().and_then(|load| load.for_day(today));
        let data = current.unwrap_or(&empty);
        let clock = self.clock.unwrap_or(ClockFormat::Twelve);
        let tasks = self.tasks.as_deref().unwrap_or_default();
        let mut later_dates = data.later_dates(last).peekable();
        // A day is free only when every layer loaded.
        let failed = self.tasks_failed || current.is_some_and(|data| data.failed);
        let maintenance = self.maintenance();

        div()
            .v_flex()
            .min_w_0()
            .section(
                "week-title",
                div()
                    .id("week-title-row")
                    .test_support()
                    .h_flex()
                    .items_baseline()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .gap_y(px(4.))
                    .pb_2()
                    .border_b_1()
                    .border_color(palette.line)
                    .child(text::HEADLINE.apply(a11y::heading("week-heading", 2, "앞으로 7일")))
                    .child(a11y::text_node(
                        text::META.apply(div()).text_color(palette.secondary).tabular(),
                        format::range_note(today, last),
                    )),
            )
            // 오늘 shows maintenance once, as a status, above the picks.
            .when(failed && !maintenance, |pane| {
                pane.section(
                    "week-error-unit",
                    a11y::alert("week-error", "일부 일정을 불러오지 못했습니다.")
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .mt_2()
                        .text_color(palette.danger)
                        .child(
                            Button::new("week-retry")
                                .link()
                                .small()
                                .label("다시 시도")
                                // Apart from the page's other 다시 시도.
                                .accessibility_label("앞으로 7일 다시 시도")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.retry_week(cx);
                                })),
                        ),
                )
            })
            .when(current.is_none(), |pane| {
                pane.section(
                    "week-loading",
                    week_note(palette, WEEK_LOADING)
                        .id("week-loading")
                        .role(Role::Status)
                        .aria_label(WEEK_LOADING)
                        .test_support()
                        .live(accesskit::Live::Polite)
                        .mt_2(),
                )
            })
            .children(days.into_iter().map(|day| {
                let items = data.items(day, &now, tasks, self.calendar);
                let empty = current.is_some() && !failed && items.is_empty();
                let id = SharedString::from(format!("week-day-{day}"));
                let link = Link::Day(day.to_string());
                let linked = link_target(&link, &self.enabled, &[]).is_some();
                let row = div()
                    .id(id.clone())
                    .h_flex()
                    .items_start()
                    .gap(px(6.))
                    .py(px(6.))
                    .when(day != last, |row| row.border_b_1().border_color(palette.line))
                    .child(Self::day_label(day, today, empty, linked.then_some(link), palette, cx))
                    .child(
                        div()
                            .v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .when(empty, |list| {
                                let status = text::META
                                    .apply(div())
                                    .h(px(30.))
                                    .h_flex()
                                    .items_center()
                                    .px(px(6.))
                                    .text_color(palette.muted);
                                if linked {
                                    list.child(status.child(a11y::label("empty-day", "일정 없음")))
                                } else {
                                    // The plain day label already includes the status.
                                    list.child(status.child("일정 없음"))
                                }
                            })
                            .children(
                                items
                                    .into_iter()
                                    .map(|entry| self.week_entry(entry, day, clock, cx)),
                            ),
                    );
                a11y::reveal(id, row)
            }))
            .when(data.truncated(&now), |pane| {
                pane.section(
                    "week-truncated",
                    a11y::text_node(week_note_style(palette), format!(
                        "오늘 공지가 많아 최근 {PAGE_SIZE}건만 표시합니다. 전체는 받은 소식에서 볼 수 있습니다."
                    ))
                    .mt_3(),
                )
            })
            .when(later_dates.peek().is_some(), |pane| {
                pane.section("week-later-title",
                    a11y::heading("week-later-heading", 3, "이후 공지 날짜")
                        .mt_3()
                        .pt_3()
                        .pb_1()
                        .border_t_1()
                        .border_color(palette.line)
                        .text_size(px(12.))
                        .font_weight(crate::fonts::weight(650))
                        .text_color(palette.secondary),
                )
                .section("week-later-dates",
                    div()
                        .id("week-later-dates")
                        .v_flex()
                        .min_w_0()
                        .gap(px(2.))
                        .children(keyed_notice_dates(later_dates).map(|(date, key)| {
                            let prefix = crate::clock::day(&date.day).map(format::short_day);
                            week_notice_date(self, date, format!("week-later-{key}"), prefix.as_deref(), clock, cx)
                        })),
                )
            })
            .section("week-note", a11y::text_node(week_note_style(palette), data.footnote(self.tasks.is_some(), self.calendar, self.week_all_deadlines)).mt_3())
    }

    fn week_entry(
        &self,
        entry: DayEntry<'_>,
        day: Date,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        let (id, row, event, preview) = match entry {
            DayEntry::Task(task, state) => (
                format!(
                    "week-task-{}-{}-{}",
                    task.course_key, task.category, task.item_id
                ),
                EntryRow {
                    kind: EntryKind::Task,
                    mark: Some(timed_mark("마감", task_time(task), clock)),
                    title: &task.title,
                    meta: task_meta(task, state),
                    unread: false,
                },
                TodayEvent::Tasks(task.into()),
                Some(Subject::task(task)),
            ),
            DayEntry::Todo(todo) => (
                format!("week-todo-{}", todo.id),
                EntryRow {
                    kind: EntryKind::Todo,
                    mark: Some(timed_mark("할 일", todo.time.as_deref(), clock)),
                    title: &todo.title,
                    meta: "캘린더에서 보기".into(),
                    unread: false,
                },
                TodayEvent::CalendarDay(day.to_string()),
                None,
            ),
            DayEntry::Academic(event) => (
                // An event spanning several days shows on each of them.
                format!("week-{day}-{}", calendar_event_key(event)),
                EntryRow {
                    kind: EntryKind::Academic,
                    mark: Some("학사".into()),
                    title: &event.title,
                    meta: calendar_event_meta(event),
                    unread: false,
                },
                TodayEvent::CalendarDay(day.to_string()),
                None,
            ),
            DayEntry::Notice(item) => (
                format!("week-{}", item.id),
                EntryRow {
                    kind: EntryKind::Published(
                        theme::palette(cx).family_color(self.family(&item.source_id)),
                    ),
                    mark: None,
                    title: &item.title,
                    meta: item.source_name.clone(),
                    unread: !item.is_read,
                },
                TodayEvent::Open(item.id),
                Some(Subject::Notice(item.id)),
            ),
            DayEntry::More(count) => {
                let palette = theme::palette(cx);
                let label = format!("외 {count}건 · 받은 소식에서 모두 보기");
                let note = week_note_style(palette)
                    .pl(px(17.))
                    .pr(px(6.))
                    .pt(px(2.))
                    .pb_1();
                let note = if nav::shown(Page::Inbox, &self.enabled, 0) {
                    note.h_flex()
                        .child(
                            Button::new(SharedString::from(label.clone()))
                                .link()
                                .max_w_full()
                                .accessibility_label(label.clone())
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_size(px(11.))
                                        .line_height(relative(1.6))
                                        .child(label),
                                )
                                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                    cx.emit(TodayEvent::Inbox);
                                })),
                        )
                        .into_any_element()
                } else {
                    a11y::text_node(note.text_color(palette.secondary), label).into_any_element()
                };
                return a11y::reveal("week-more", note);
            }
            DayEntry::Date(date, key) => {
                // A ranged date shows on each of its days.
                let id = format!("week-{day}-{key}");
                return a11y::reveal(
                    id.clone(),
                    week_notice_date(self, date, id, None, clock, cx),
                );
            }
        };
        let element = entry_button(self, id.clone(), row, event, preview, clock, cx);
        a11y::reveal(id, element)
    }
}

/// An entry that opens `event`, with a hover preview of `preview` when it
/// points to a notice or task.
fn entry_button(
    today: &Today,
    id: String,
    row: EntryRow<'_>,
    event: TodayEvent,
    preview: Option<Subject>,
    clock: ClockFormat,
    cx: &mut Context<Today>,
) -> AnyElement {
    let id = SharedString::from(id);
    let focus = today.entry_focus.get(id.clone(), cx);
    let button = row
        .render(id.clone(), theme::palette(cx), Some(&focus))
        .on_press(cx.listener(move |_, _, _, cx| cx.emit(event.clone())));
    match preview {
        Some(subject) => Preview::new(
            SharedString::from(format!("{id}-preview")),
            subject,
            clock,
            &focus,
            button,
        )
        .flex()
        .min_w_0()
        .into_any_element(),
        None => button.into_any_element(),
    }
}

fn week_notice_date(
    today: &Today,
    date: &NoticeDate,
    id: String,
    prefix: Option<&str>,
    clock: ClockFormat,
    cx: &mut Context<Today>,
) -> AnyElement {
    let mark = notice_date_mark(date, clock);
    let mark = match prefix {
        Some(prefix) => format!("{prefix} · {mark}"),
        None => mark,
    };
    entry_button(
        today,
        id,
        EntryRow {
            kind: EntryKind::Notice,
            mark: Some(mark),
            title: &date.title,
            meta: notice_date_meta(date, clock),
            unread: false,
        },
        TodayEvent::Open(date.document_id),
        Some(Subject::Notice(date.document_id)),
        clock,
        cx,
    )
}

impl Today {
    fn day_label(
        day: Date,
        today: Date,
        empty: bool,
        link: Option<Link>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_today = day == today;
        let label = format::week_day_label(day, today);
        let container = div().h_flex().w(px(58.)).h(px(30.)).flex_shrink_0();
        let weekday = text::LABEL.apply(div()).child(label);
        let number = div()
            .size(px(26.))
            .flex_shrink_0()
            .h_flex()
            .justify_center()
            .rounded_full()
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .tabular()
            .when(is_today, |number| {
                number
                    .bg(palette.accent_fill)
                    .text_color(palette.accent_text)
            })
            .child(day.day().to_string());
        if let Some(link) = link {
            let link = Button::new("day-link")
                .link()
                .small()
                .accessibility_label(format!("{label} {}", day.day()))
                .child(div().h_flex().gap_1().child(weekday).child(number))
                .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                    cx.emit(TodayEvent::Link(link.clone()));
                }));
            container.child(link)
        } else {
            let mut name = format::week_day_name(day, today);
            if empty {
                name.push_str(", 일정 없음");
            }
            container.child(
                div()
                    .id("day-label")
                    .test_support()
                    .role(Role::Label)
                    .aria_value(name)
                    .h_flex()
                    .gap_1()
                    .child(weekday.text_color(if is_today {
                        palette.accent
                    } else {
                        palette.secondary
                    }))
                    .child(number),
            )
        }
    }
}

fn week_note(palette: &Palette, message: impl Into<SharedString>) -> Div {
    week_note_style(palette).child(message.into())
}

fn week_note_style(palette: &Palette) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .text_size(px(11.))
        .line_height(relative(1.6))
        .text_color(palette.muted)
}
