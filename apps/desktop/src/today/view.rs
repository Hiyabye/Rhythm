//! The 오늘 page content.

use super::{
    format::{self, DayEntry},
    Today, TodayEvent,
};
use crate::a11y::RevealExt as _;
use crate::dday::format as dday_format;
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    calendar::{
        entry::{EntryKind, EntryRow},
        format::{
            calendar_event_key, calendar_event_meta, keyed_notice_dates, notice_date_meta,
            task_meta, task_time, timed_mark, todo_about,
        },
    },
    clock::{self, ClockFormat},
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _, HoverOpacityExt as _},
    nav::{Link, Pane},
    preview::{Preview, Subject},
    reader::{self, notice_date_mark},
    sidebar::link_target,
    states::{self, empty_state, error_line, footnote, loading_status},
    theme::{self, radius, spacing, text, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        tooltip::Tooltip,
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::{civil::Date, ToSpan as _, ZonedDateTime};
use rhythm_core::storage::{
    calendar::CalendarTodo,
    notice_dates::NoticeDate,
    personalization::{PersonalizationRecommendations, PersonalizedRecommendation},
};

const WEEK_LOADING: &str = "일정을 불러오는 중입니다…";

impl Render for Today {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The wide week pane draws its entries before this, in the same
        // frame, so their handles count as drawn.
        self.pick_focus.prune(window);
        self.entry_focus.prune(window);
        self.apply_focus(window, cx);
        let palette = theme::palette(cx);
        if !self.recommendations
            && !self.week
            && !self.dday
            && self.campus.meal.is_none()
            && self.campus.seats.is_none()
        {
            return self.blank(cx).into_any_element();
        }
        let maintenance = self.maintenance();
        let first_run_only = self.first_run_only();
        let show_agenda = self.week && !first_run_only;
        if show_agenda && self.calendar {
            self.ensure_quick_add(window, cx);
        }
        // Every part is scrolled into view as keyboard focus reaches it.
        div()
            .v_flex()
            .min_w_0()
            .gap(spacing::BLOCK_GAP)
            .children(
                self.announcement
                    .map(|message| a11y::announce_only("today-feedback-status", message)),
            )
            .when(self.archive_empty, |this| {
                this.section("today-first-run", first_run(self.receiving, palette, cx))
            })
            // Maintenance refuses every read: one neutral status stands in
            // for the page's failure alerts, whose retries would fail again.
            // Refused reads run again by themselves once it ends, so the line
            // offers no 다시 시도 then; a refused 관심 표시 alone waits for
            // the person, who keeps 다시 시도 (#779).
            .when(maintenance, |this| {
                let read_refused = self.read_refused();
                let wait = match read_refused {
                    true => reader::MAINTENANCE_RETRY,
                    false => reader::MAINTENANCE_WAIT,
                };
                this.section(
                    "today-maintenance-unit",
                    a11y::live_status("today-maintenance", wait)
                        .h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_3()
                        .text_color(palette.secondary)
                        .when(!read_refused, |line| {
                            line.child(states::retry("today-maintenance-retry").on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| {
                                    // Rereads the context, then the picks and
                                    // the week with it.
                                    cx.emit(TodayEvent::RetryContext);
                                }),
                            ))
                        }),
                )
            })
            .when_some(
                self.context_error.clone().filter(|_| !maintenance),
                |this, error| {
                    this.section(
                        "today-context-error-unit",
                        error_line(
                            "today-context-error",
                            error,
                            Some(states::retry("today-context-retry").on_click(cx.listener(
                                |_, _: &ClickEvent, _, cx| {
                                    cx.emit(TodayEvent::RetryContext);
                                },
                            ))),
                            palette,
                        )
                        .py_0(),
                    )
                },
            )
            .when(show_agenda, |this| {
                this.section("today-agenda", self.today_agenda(cx))
            })
            .when(self.dday, |this| {
                this.section("today-dday", self.dday_section(cx))
            })
            .when(
                self.campus.meal.is_some() || self.campus.seats.is_some(),
                |this| {
                    this.section(
                        "today-campus",
                        div()
                            .v_flex()
                            .gap_1()
                            .text_size(px(13.))
                            .text_color(palette.secondary)
                            .children(self.campus.meal.as_ref().map(|meal| {
                                a11y::text_node(
                                    div().min_w_0().max_w_full().truncate(),
                                    format!("다음 식사 · {meal}"),
                                )
                            }))
                            .children(self.campus.seats.as_ref().map(|seats| {
                                a11y::text_node(
                                    div().min_w_0().max_w_full().truncate(),
                                    format!("열람실 · {seats}"),
                                )
                            })),
                    )
                },
            )
            .when(self.recommendations, |this| {
                this.when_some(
                    self.error.clone().filter(|_| !maintenance),
                    |this, error| {
                        this.section(
                            "today-error-unit",
                            error_line(
                                "today-error",
                                error,
                                Some(
                                    states::retry("today-retry")
                                        // Apart from the context alert's 다시 시도.
                                        .accessibility_label("나를 위한 소식 다시 시도")
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.load(cx);
                                            cx.notify();
                                        })),
                                ),
                                palette,
                            )
                            .py_0(),
                        )
                    },
                )
                .when_some(
                    self.picks.as_ref().filter(|_| !self.archive_empty),
                    |this, picks| {
                        if picks.items.is_empty() {
                            this.when(self.error.is_none(), |this| {
                                this.section("today-empty", self.empty(picks.has_preferences, cx))
                            })
                        } else {
                            this.section("today-picks", self.picks(picks, window, cx))
                        }
                    },
                )
            })
            .when(
                show_agenda && self.side_week_width(window).is_none(),
                |page| page.section("today-week", self.week_pane(cx)),
            )
            .into_any_element()
    }
}

fn today_dday_row(view: &dday_format::View, palette: &Palette) -> impl IntoElement {
    div()
        .id(("today-dday-row", view.id as u64))
        .test_support()
        .role(Role::ListItem)
        .aria_label(format!(
            "{} · {} · {}",
            view.title, view.target_label, view.badge
        ))
        .h_flex()
        .items_center()
        .justify_between()
        .gap_3()
        .px(px(4.))
        .py(px(6.))
        .child(
            text::TITLE
                .apply(div().min_w_0().flex_1().whitespace_normal())
                .child(view.title.clone()),
        )
        .child(
            div()
                .h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(a11y::text_node(
                    div().text_size(px(12.)).text_color(palette.secondary),
                    view.target_label.clone(),
                ))
                .child(a11y::text_node(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(radius::PILL)
                        .bg(palette.soft)
                        .text_color(palette.accent)
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD),
                    view.badge.clone(),
                )),
        )
}

fn week_width(window: &Window) -> Option<Pixels> {
    let width = window.viewport_size().width;
    (width > spacing::COMPACT_WIDTH).then(|| (width * 0.34).clamp(px(360.), px(520.)))
}

impl Today {
    fn first_run_only(&self) -> bool {
        if !self.archive_empty
            || self.tasks_failed
            || self.context_error.is_some()
            || self.campus.meal.is_some()
            || self.campus.seats.is_some()
        {
            return false;
        }
        if self.tasks.as_ref().is_some_and(|tasks| !tasks.is_empty()) {
            return false;
        }
        self.week_load.as_ref().is_none_or(|load| {
            !load.data.failed
                && load.data.todos.is_empty()
                && load
                    .data
                    .dates
                    .as_ref()
                    .is_none_or(|dates| dates.dates.is_empty() && dates.events.is_empty())
        })
    }

    /// The width of the week pane beside the page, or `None` when the week
    /// belongs in the page: in a narrow window, and without the picks, which
    /// would leave the page empty.
    fn side_week_width(&self, window: &Window) -> Option<Pixels> {
        week_width(window).filter(|_| self.week && self.recommendations && !self.archive_empty)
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

    fn blank(&self, cx: &mut Context<Self>) -> impl IntoElement {
        empty_state("today-blank", Name::Extensions, "오늘을 채울 확장 기능을 켜 보세요")
            .focus(&self.heading_focus)
            .line("Rhythm은 필요한 기능만 켜서 씁니다. 학교 공지나 사이버캠퍼스를 연결하고, 나를 위한 소식이나 앞으로 7일을 켜면 이곳에 나타납니다.")
            .action(
                Button::new("open-extensions")
                    .primary()
                    .label("확장 기능 설정 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(TodayEvent::Settings(Pane::Extensions));
                    })),
            )
    }

    fn empty(&self, has_preferences: bool, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let subscribed = self.sources.iter().any(|source| {
            source.subscribed
                && source
                    .extension
                    .as_deref()
                    .is_some_and(|extension| self.enabled.contains(&extension))
        });
        let boards = if self.enabled.contains(&rhythm_core::extensions::NOTICES) {
            Pane::Boards
        } else {
            Pane::Cybercampus
        };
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
                if !self.sources_on {
                    "공지를 받으려면 서강대학교 공지나 사이버캠퍼스를 켜세요."
                } else if !subscribed {
                    "구독한 게시판이 없습니다."
                } else if self.subscribed_empty == Some(true) {
                    "구독한 게시판에 아직 공지가 없습니다."
                } else if self.subscribed_empty == Some(false) && has_preferences {
                    "관심사와 맞는 새 소식이 없습니다."
                } else {
                    "추천할 소식이 없습니다."
                },
            ))
            .when(!self.sources_on, |this| {
                this.child(
                    Button::new("today-enable-sources")
                        .link()
                        .role(Role::Button)
                        .label("확장 기능 설정 열기")
                        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                            cx.emit(TodayEvent::Settings(Pane::Extensions))
                        })),
                )
            })
            .when(
                self.sources_on && (!subscribed || self.subscribed_empty == Some(true)),
                |this| {
                    this.child(
                        Button::new("today-choose-boards")
                            .link()
                            .role(Role::Button)
                            .label("게시판 고르기")
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(TodayEvent::Settings(boards))
                            })),
                    )
                },
            )
            .when(self.sources_on && subscribed && !has_preferences, |this| {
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
                            .apply(a11y::heading(
                                "picks-heading",
                                2,
                                if self.cold_start {
                                    "최근 공지"
                                } else {
                                    "나를 위한 소식"
                                },
                            ))
                            .track_focus(&self.heading_focus),
                    )
                    .when(self.cold_start, |this| this.child(personalization_link(cx))),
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
        let compact = window.viewport_size().width <= px(800.);
        let source_name = SharedString::from(format!("{} · {}", item.title, item.source_name));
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
                    .when(compact, |title| {
                        title.tooltip(move |window, cx| {
                            Tooltip::new(source_name.clone()).build(window, cx)
                        })
                    })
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
                            .id(("today-source", key))
                            .size(px(8.))
                            .flex_shrink_0()
                            .rounded(radius::BAR)
                            .bg(palette.family_color(family)),
                    )
                    .when(!compact, |meta| {
                        meta.child(
                            div()
                                .max_w(px(148.))
                                .truncate()
                                .child(item.source_name.clone()),
                        )
                    })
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
                                .disabled(self.feedback_pending(id))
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
        .label("관심사 정하기")
        .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
            cx.emit(TodayEvent::Settings(Pane::Personalization));
        }))
}

/// While the archive is empty: one action that resumes setup instead of a
/// written guide (#588).
fn first_run(receiving: bool, palette: &Palette, cx: &mut Context<Today>) -> Div {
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
                    if receiving {
                        "공지를 받는 중입니다…"
                    } else {
                        "아직 받은 공지가 없습니다"
                    },
                ))
                .text_color(palette.text),
        )
        .when(!receiving, |card| {
            card.child(
                Button::new("today-open-setup")
                    .primary()
                    .label("초기 설정 이어서 하기")
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TodayEvent::Setup))),
            )
        })
}

impl Today {
    fn dday_section(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let today = crate::clock::local_now().date();
        let mut section = div()
            .id("today-dday")
            .test_support()
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .items_baseline()
                    .justify_between()
                    .gap_2()
                    .pb_2()
                    .border_b_1()
                    .border_color(palette.line)
                    .child(text::HEADLINE.apply(a11y::heading("today-dday-heading", 2, "디데이")))
                    .child(
                        Button::new("today-dday-open")
                            .small()
                            .link()
                            .role(Role::Button)
                            .label("디데이 페이지 열기")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(TodayEvent::Dday))),
                    ),
            );
        if let Some(error) = self.countdown_error.clone() {
            return section.child(
                error_line(
                    "today-dday-error",
                    error,
                    Some(states::retry("today-dday-retry").on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(TodayEvent::RetryContext)),
                    )),
                    palette,
                )
                .py_0(),
            );
        }
        match self.countdowns.as_deref() {
            None => section.child(loading_status(
                "today-dday-loading",
                "디데이를 불러오는 중입니다…",
                palette,
            )),
            Some([]) => section.child(
                text::META
                    .apply(div())
                    .text_color(palette.secondary)
                    .child("등록한 디데이가 없습니다."),
            ),
            Some(entries) => {
                let views = dday_format::views(entries, today);
                section = section.child(
                    div()
                        .id("today-dday-list")
                        .test_support()
                        .role(Role::List)
                        .aria_label("디데이")
                        .v_flex()
                        .children(
                            views
                                .iter()
                                .take(5)
                                .map(|view| today_dday_row(view, palette)),
                        ),
                );
                if views.len() > 5 {
                    section = section.child(
                        text::META
                            .apply(div())
                            .text_color(palette.secondary)
                            .child(format!("외 {}개", views.len() - 5)),
                    );
                }
                section
            }
        }
    }

    fn today_agenda(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let now = crate::clock::local_now();
        let day = now.date();
        let current = self.week_load.as_ref().and_then(|load| load.for_day(day));
        let clock = self.clock.unwrap_or(ClockFormat::Twelve);
        let overdue: &[CalendarTodo] = current.map_or(&[], |data| data.overdue.as_slice());
        let items = current.map(|data| {
            data.items(
                day,
                &now,
                self.tasks.as_deref().unwrap_or_default(),
                self.calendar,
            )
            .into_iter()
            .filter(|entry| match entry {
                DayEntry::Task(..) | DayEntry::Todo(..) => true,
                DayEntry::Date(date, _) => date.kind == "deadline",
                _ => false,
            })
            .collect::<Vec<_>>()
        });
        let loaded = current.is_some();
        let failed = self.tasks_failed || current.is_some_and(|data| data.failed);
        let empty = overdue.is_empty() && items.as_ref().is_none_or(|items| items.is_empty());
        div()
            .id("today-agenda")
            .test_support()
            .v_flex()
            .child(text::HEADLINE.apply(a11y::heading("today-agenda-heading", 2, "오늘 할 일")))
            // Overdue undone todos carry into today, each with its original
            // date, before today's own work.
            .children(
                overdue
                    .iter()
                    .map(|todo| self.overdue_entry(todo, day, clock, cx)),
            )
            .when_some(items, |this, items| {
                this.children(items.into_iter().map(|entry| match entry {
                    DayEntry::Todo(todo) => self.todo_entry(todo, clock, cx),
                    entry => self.week_entry(entry, day, clock, cx),
                }))
            })
            .when(empty && loaded && !failed, |this| {
                this.child(
                    text::META
                        .apply(div())
                        .text_color(palette.secondary)
                        .child("오늘 할 일이 없습니다."),
                )
            })
            .when_some(self.agenda_error().map(str::to_owned), |this, error| {
                this.section(
                    "today-agenda-error-unit",
                    error_line("today-agenda-error", error, None, palette).py_0(),
                )
            })
            .when(self.calendar, |this| this.child(self.quick_add_row(cx)))
    }

    /// One-line quick add under today's agenda: Enter or 추가 saves an
    /// untimed todo for today, with no detour to the calendar page.
    fn quick_add_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(input) = self.quick_add().cloned() else {
            return div().into_any_element();
        };
        let blank = input.read(cx).value().trim().is_empty();
        let pending = self.quick_add_pending();
        div()
            .id("today-quick-add")
            .test_support()
            .h_flex()
            .items_center()
            .gap_2()
            .pt_1()
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&input)
                        .small()
                        .w_full()
                        .aria_label("할 일 추가")
                        .disabled(pending),
                ),
            )
            .child(
                Button::new("today-quick-add-submit")
                    .small()
                    .outline()
                    .label("추가")
                    .disabled(pending || blank)
                    .on_click(cx.listener(|this, _, window, cx| this.submit_quick_add(window, cx))),
            )
            .into_any_element()
    }

    fn week_pane(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let now = crate::clock::local_now();
        let today = now.date();
        let days = format::week_days(today + 1.day());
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
                        text::META
                            .apply(div())
                            .text_color(palette.secondary)
                            .tabular(),
                        format::range_note(days[0], last),
                    )),
            )
            // 오늘 shows maintenance once, as a status, above the picks.
            .when(failed && !maintenance, |pane| {
                pane.section(
                    "week-error-unit",
                    error_line(
                        "week-error",
                        "일부 일정을 불러오지 못했습니다.",
                        Some(
                            states::retry("week-retry")
                                // Apart from the page's other 다시 시도.
                                .accessibility_label("앞으로 7일 다시 시도")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.retry_week(cx);
                                })),
                        ),
                        palette,
                    )
                    .py_0()
                    .mt_2(),
                )
            })
            .when(current.is_none(), |pane| {
                pane.section(
                    "week-loading",
                    loading_status("week-loading", WEEK_LOADING, palette).mt_2(),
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
                    .py(if empty { px(2.) } else { px(6.) })
                    .when(day != last, |row| {
                        row.border_b_1().border_color(palette.line)
                    })
                    .child(Self::day_label(
                        day,
                        today,
                        empty,
                        linked.then_some(link),
                        palette,
                        cx,
                    ))
                    .child(
                        div().v_flex().flex_1().min_w_0().gap(px(2.)).children(
                            items
                                .into_iter()
                                .map(|entry| self.week_entry(entry, day, clock, cx)),
                        ),
                    );
                a11y::reveal(id, row)
            }))
            .when(later_dates.peek().is_some(), |pane| {
                pane.section(
                    "week-later-title",
                    div()
                        .mt_3()
                        .pt_3()
                        .pb_1()
                        .border_t_1()
                        .border_color(palette.line)
                        .child(
                            states::section_heading("week-later-heading", "이후 공지 날짜")
                                .level(3),
                        ),
                )
                .section(
                    "week-later-dates",
                    div()
                        .id("week-later-dates")
                        .v_flex()
                        .min_w_0()
                        .gap(px(2.))
                        .children(keyed_notice_dates(later_dates).map(|(date, key)| {
                            let prefix = crate::clock::day(&date.day).map(format::short_day);
                            week_notice_date(
                                self,
                                date,
                                format!("week-later-{key}"),
                                prefix.as_deref(),
                                clock,
                                cx,
                            )
                        })),
                )
            })
            .section(
                "week-note",
                footnote(
                    "공지에서 찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요.",
                    palette,
                ),
            )
    }

    /// An undone todo on 오늘 or in the week pane: a completion checkbox and
    /// the row that opens its calendar day. The meta line is the reminder or
    /// memo, never an instruction.
    fn todo_entry(
        &self,
        todo: &CalendarTodo,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        self.todo_entry_with_mark(
            todo,
            timed_mark("할 일", todo.time.as_deref(), clock),
            todo_about(todo, clock),
            false,
            clock,
            cx,
        )
    }

    /// An overdue todo carried into today: its original date is the mark and
    /// the time, reminder and memo follow in the meta line.
    fn overdue_entry(
        &self,
        todo: &CalendarTodo,
        today: Date,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        let mark = clock::day(&todo.day)
            .map(|day| format::overdue_day_label(day, today))
            .unwrap_or_else(|| todo.day.clone());
        self.todo_entry_with_mark(
            todo,
            mark,
            format::overdue_meta(todo, clock),
            true,
            clock,
            cx,
        )
    }

    fn todo_entry_with_mark(
        &self,
        todo: &CalendarTodo,
        mark: String,
        meta: String,
        overdue: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        let id = SharedString::from(if overdue {
            format!("overdue-todo-{}", todo.id)
        } else {
            format!("week-todo-{}", todo.id)
        });
        let button = entry_button(
            self,
            id.to_string(),
            EntryRow {
                kind: EntryKind::Todo,
                mark: Some(mark),
                title: &todo.title,
                meta,
                unread: false,
            },
            TodayEvent::CalendarDay(todo.day.clone()),
            None,
            clock,
            cx,
        );
        let todo_id = todo.id;
        let pending = self.todo_pending(todo_id);
        let checkbox = Checkbox::new(("today-todo-done", todo_id as u64))
            .checked(todo.done)
            .accessibility_label(format!("{} 완료 표시", todo.title))
            .disabled(pending || todo.done)
            .on_click(cx.listener(move |this, done, _, cx| this.set_todo_done(todo_id, *done, cx)));
        let row = div()
            .h_flex()
            .items_start()
            .gap(px(2.))
            .w_full()
            .child(div().pl(px(6.)).pt(px(6.)).child(checkbox))
            .child(button);
        a11y::reveal(id, row)
    }

    fn week_entry(
        &self,
        entry: DayEntry<'_>,
        day: Date,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) -> a11y::Reveal {
        let (id, row, event, preview) = match entry {
            DayEntry::Todo(todo) => return self.todo_entry(todo, clock, cx),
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
            let group = SharedString::from(format!("week-day-link-{day}"));
            let link = Button::new("day-link")
                .ghost()
                .role(Role::Link)
                .small()
                .group(group.clone())
                .accessibility_label(format!(
                    "{label} {}{}",
                    day.day(),
                    if empty { ", 일정 없음" } else { "" }
                ))
                .child(
                    div()
                        .v_flex()
                        .child(div().h_flex().gap_1().child(weekday).child(number))
                        .child(
                            div()
                                .h(px(1.))
                                .bg(palette.secondary)
                                .hover_opacity(group, 0., 1.),
                        ),
                )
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
