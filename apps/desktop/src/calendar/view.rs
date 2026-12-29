use std::collections::HashMap;

use super::time_field::Choice;
use super::{
    entry::{EntryKind, EntryRow},
    format::{
        calendar_event_key, calendar_event_meta, calendar_event_todo, day_label,
        keyed_notice_dates, month_weeks, notice_date_meta, reminder_label, reminder_options,
        shift_month, task_meta, task_time, task_todo, timed_mark, DayEntry, WEEKDAYS,
    },
    notice_date_todo, Calendar, CalendarEvent, Form, FormOwner, Layer, TodoPrefill,
};
use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Opener, Press as _},
    clock,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, GlideTargetExt as _},
    preview::{Preview, Subject},
    reader::{notice_date_kind, notice_date_mark},
    settings::widgets::{popover, Hint},
    states::{error_line, footnote_style},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        date_picker::DatePicker,
        input::{Input, Textarea},
        select::Select,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::{civil::Date, ToSpan as _};
use rhythm_core::storage::calendar::CalendarTodo;

const CELL_LIMIT: usize = 2;

/// The selection indicator gliding between the days of a month; each month
/// has its own, so a new month slides in with the selection already on its
/// day.
fn day_glide(day: Date) -> SharedString {
    format!("calendar-day-glide-{}-{}", day.year(), day.month()).into()
}

impl Calendar {
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        div()
            .h_flex()
            .justify_between()
            .items_center()
            .flex_wrap()
            .gap_2()
            .child(
                a11y::heading(
                    "calendar-month-heading",
                    2,
                    format!("{}년 {}월", self.selected.year(), self.selected.month()),
                )
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .tabular(),
            )
            .child(
                div()
                    .h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(self.month_button(false, cx))
                    .child(
                        Button::new("calendar-today")
                            .small()
                            .outline()
                            .label("오늘")
                            .accessibility_label("오늘로 이동")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.select(clock::local_now().date(), cx);
                                this.grid_focus.focus(window, cx);
                            })),
                    )
                    .child(self.month_button(true, cx))
                    .child(self.layer_options(cx))
                    .child(
                        Button::new("calendar-export")
                            .small()
                            .outline()
                            .label("내보내기")
                            .tooltip(
                                "완료하지 않은 할 일과 남은 사이버캠퍼스 마감을 .ics 파일로 저장합니다.",
                            )
                            .disabled(self.busy())
                            .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                    ),
            )
    }

    fn month_button(&self, forward: bool, cx: &mut Context<Self>) -> Button {
        let (label, arrow) = if forward {
            ("다음 달", icon(Name::Arrow))
        } else {
            (
                "이전 달",
                icon(Name::Arrow).rotate(Radians(std::f32::consts::PI)),
            )
        };
        Button::new(label)
            .small()
            .ghost()
            .icon(arrow)
            .accessibility_label(label)
            .tooltip(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select(shift_month(this.selected, forward), cx);
            }))
    }

    /// The two layer checkboxes in the toolbar's 표시 popover. 모든 공지의
    /// 마감 표시 explains itself in its ⓘ; 학사 일정 표시 carries the note
    /// only while 서강대학교 공지 is off, when what it shows is no longer
    /// kept current.
    fn layer_options(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let all = div()
            .h_flex()
            .min_w_0()
            .items_center()
            .gap(px(2.))
            .child(
                Checkbox::new("모든 공지의 마감 표시")
                    .label("모든 공지의 마감 표시")
                    .checked(self.dates.all_deadlines)
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.set_layer(Layer::AllDeadlines, *checked, cx)
                    })),
            )
            .child(Hint::new(
                "모든 공지의 마감 표시",
                "구독한 게시판 공지의 본문에서 찾은 마감도 표시합니다. 찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요.",
            ));
        let academic = div()
            .v_flex()
            .min_w_0()
            .gap_1()
            .child(
                Checkbox::new("학사 일정 표시")
                    .label("학사 일정 표시")
                    .checked(self.dates.academic)
                    .disabled(self.busy())
                    .on_click(cx.listener(|this, checked, _, cx| {
                        this.set_layer(Layer::Academic, *checked, cx)
                    })),
            )
            .when(!self.notices, |row| {
                row.child(a11y::text_node(
                    footnote_style(palette),
                    "학사 일정은 서강대학교 공지가 켜져 있을 때 받습니다. 지금 보이는 일정은 마지막으로 받은 것입니다.",
                ))
            });
        popover("calendar-layers", false, palette)
            .anchor(Anchor::TopRight)
            .trigger(
                Button::new("calendar-layers-trigger")
                    .small()
                    .outline()
                    .label("표시")
                    .disabled(self.busy()),
            )
            .child(div().v_flex().gap_2().child(all).child(academic))
    }

    fn grid(&self, narrow: bool, cx: &mut Context<Self>) -> a11y::Node {
        let palette = theme::palette(cx);
        div()
            .id("calendar-grid")
            .test_support()
            .role(Role::Grid)
            .aria_label(format!(
                "{}년 {}월",
                self.selected.year(),
                self.selected.month()
            ))
            .v_flex()
            .border_1()
            .border_color(palette.line)
            .rounded(radius::PANEL)
            .overflow_hidden()
            .child(motion::glide(day_glide(self.selected)).bg(palette.soft))
            .child(
                div()
                    .id("calendar-weekdays")
                    .role(Role::Row)
                    .h_flex()
                    .children(WEEKDAYS.map(|weekday| {
                        div()
                            .id(weekday)
                            .role(Role::ColumnHeader)
                            .aria_label(format!("{weekday}요일"))
                            .flex_1()
                            .px_2()
                            .py_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.secondary)
                            .child(weekday)
                    })),
            )
            // Each week row is scrolled into view as the grid's roving
            // focus reaches it. A new month enters from the side it lies
            // on, within the grid's frame.
            .child(
                div()
                    .v_flex()
                    .children(
                        month_weeks(self.selected)
                            .into_iter()
                            .enumerate()
                            .map(|(i, week)| {
                                let start = week[0];
                                let row = div()
                                    .id(("calendar-week", i))
                                    .role(Role::Row)
                                    .flex()
                                    .items_stretch()
                                    .border_t_1()
                                    .border_color(palette.line)
                                    .children(week.into_iter().enumerate().map(|(j, day)| {
                                        self.cell(day, j > 0, narrow, palette, cx).glide_target(
                                            day_glide(self.selected),
                                            SharedString::from(day.to_string()),
                                            day == self.selected,
                                        )
                                    }));
                                a11y::reveal(format!("calendar-week-{start}"), row)
                            })
                            .collect::<Vec<_>>(),
                    )
                    .enter(
                        SharedString::from(format!(
                            "calendar-month-{}-{}",
                            self.selected.year(),
                            self.selected.month()
                        )),
                        Enter::fade(motion::FLY).from(self.month_shift, 0.),
                    ),
            )
    }

    fn cell(
        &self,
        day: Date,
        border: bool,
        narrow: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> a11y::Node {
        let selected = day == self.selected;
        let today = day == self.today;
        let items = self.items(day);
        let entries: Vec<(EntryKind, String, bool)> = items
            .tasks
            .iter()
            .map(|(task, _)| (EntryKind::Task, task.title.clone(), false))
            .chain(
                items
                    .todos
                    .iter()
                    .map(|todo| (EntryKind::Todo, todo.title.clone(), todo.done)),
            )
            .chain(
                items
                    .events
                    .iter()
                    .map(|event| (EntryKind::Academic, event.title.clone(), false)),
            )
            .chain(items.dates.iter().map(|date| {
                let label = if date.label.is_empty() {
                    notice_date_kind(date).to_owned()
                } else {
                    date.label.clone()
                };
                (EntryKind::Notice, label, false)
            }))
            .collect();
        div()
            .id(SharedString::from(day.to_string()))
            .test_support()
            .role(Role::GridCell)
            .aria_selected(selected)
            .aria_label(items.cell_label(day, self.today))
            .when(selected, |cell| {
                cell.track_focus(&self.grid_focus)
                    .focus_visible(|style| style.border_1().border_color(palette.accent))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let day = this.selected;
                        let weekday = i64::from(day.weekday().to_sunday_zero_offset());
                        if matches!(event.keystroke.key.as_str(), "enter" | "return") {
                            cx.stop_propagation();
                            window.prevent_default();
                            // The same key's selection press would close a
                            // form opened now, so open it after that frame.
                            let calendar = cx.entity().downgrade();
                            window.defer(cx, move |window, cx| {
                                if let Some(calendar) = calendar.upgrade() {
                                    calendar.update(cx, |this, cx| this.add(window, cx));
                                }
                            });
                            return;
                        }
                        let next = match event.keystroke.key.as_str() {
                            "left" => day - 1.day(),
                            "right" => day + 1.day(),
                            "up" => day - 7.days(),
                            "down" => day + 7.days(),
                            "home" => day - weekday.days(),
                            "end" => day + (6 - weekday).days(),
                            "pageup" => shift_month(day, false),
                            "pagedown" => shift_month(day, true),
                            _ => return,
                        };
                        cx.stop_propagation();
                        window.prevent_default();
                        this.select(next, cx);
                        a11y::recheck_reveal(window);
                    }))
            })
            .min_w_0()
            .flex_1()
            .min_h(px(if narrow { 64. } else { 92. }))
            .when(border, |cell| cell.border_l_1().border_color(palette.line))
            // The `day_glide` indicator paints the selected day.
            .when(!selected, |cell| {
                cell.relative()
                    .child(motion::hover_layer("hover", palette.hover, px(0.)))
            })
            .cursor_pointer()
            .on_press(cx.listener(move |this, _, window, cx| {
                this.select(day, cx);
                this.grid_focus.focus(window, cx);
            }))
            .child(
                div()
                    .v_flex()
                    .gap(px(3.))
                    .px(px(5.))
                    .pt_1()
                    .pb(px(6.))
                    .when(day.month() != self.selected.month(), |content| {
                        content.opacity(0.45)
                    })
                    .child(
                        div()
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .text_size(px(13.))
                            .tabular()
                            .when(today, |number| {
                                number
                                    .bg(palette.accent_fill)
                                    .text_color(palette.accent_text)
                            })
                            .child(day.day().to_string()),
                    )
                    .children(
                        entries
                            .into_iter()
                            .take(CELL_LIMIT)
                            .map(|(kind, label, done)| {
                                let text = div()
                                    .min_w_0()
                                    .flex_1()
                                    .whitespace_normal()
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .when(matches!(kind, EntryKind::Notice), |text| {
                                        text.text_color(palette.secondary)
                                    })
                                    .when(done, |text| {
                                        text.line_through().text_color(palette.muted)
                                    })
                                    .child(label);
                                let content = if matches!(kind, EntryKind::Todo) {
                                    div()
                                        .h_flex()
                                        .items_start()
                                        .gap(px(4.))
                                        .min_w_0()
                                        .flex_1()
                                        .child(if done {
                                            icon(Name::Check)
                                                .size(px(10.))
                                                .mt(px(3.))
                                                .flex_shrink_0()
                                                .text_color(palette.secondary)
                                                .into_any_element()
                                        } else {
                                            div()
                                                .size(px(9.))
                                                .mt(px(4.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .border_1()
                                                .border_color(palette.secondary)
                                                .into_any_element()
                                        })
                                        .child(text)
                                        .into_any_element()
                                } else {
                                    text.into_any_element()
                                };
                                div()
                                    .flex()
                                    .min_w_0()
                                    .items_stretch()
                                    .gap_1()
                                    .child(kind.bar(palette))
                                    .child(content)
                            }),
                    )
                    .when(items.len() > CELL_LIMIT, |content| {
                        content.child(
                            small(palette, format!("+{}", items.len() - CELL_LIMIT))
                                .px_1()
                                .tabular(),
                        )
                    }),
            )
    }

    fn day_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let busy = self.busy();
        let form = self
            .form
            .as_mut()
            .map(|form| render_form(form, self.clock, busy, self.reminders_on, window, cx));
        let editing = self.form.as_ref().and_then(|form| form.id);
        let adding = self.form.is_some() && editing.is_none();
        // The add form grows in under the header and folds away when it
        // closes, drawn from `closing` while it leaves.
        let add_form = motion::presence("day-form-presence", adding.then_some(()), window, cx);
        if add_form.is_none() {
            self.closing = None;
        }
        let closing = self
            .closing
            .as_mut()
            .filter(|_| add_form.is_some() && !adding)
            .map(|closing| render_form(closing, self.clock, busy, self.reminders_on, window, cx));
        let items = self.items(self.selected);
        let disabled = busy || self.form.is_some();
        // Every part is scrolled into view as keyboard focus reaches it.
        let mut panel = div()
            .v_flex()
            .gap_2()
            .section(
                "day-header",
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("calendar-day-heading")
                            .test_support()
                            .track_focus(&self.day_heading)
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label(if self.selected == self.today {
                                format!("{} · 오늘", day_label(self.selected))
                            } else {
                                day_label(self.selected)
                            })
                            .h_flex()
                            .flex_wrap()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular()
                            .child(day_label(self.selected))
                            .when(self.selected == self.today, |heading| {
                                heading.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette.secondary)
                                        .child(" · 오늘"),
                                )
                            }),
                    )
                    .when(self.form.is_none(), |header| {
                        header.child(
                            Button::new("calendar-add")
                                .track_focus(&self.control("add", cx))
                                .small()
                                .primary()
                                .label("할 일 추가")
                                .icon(icon(Name::Plus))
                                .disabled(self.busy())
                                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                        )
                    }),
            )
            .when_some(
                self.error
                    .clone()
                    .or_else(|| self.load_error.clone())
                    .or_else(|| self.tasks_error.clone()),
                |panel, error| {
                    panel.section(
                        "day-error",
                        error_line("calendar-error", error, None, palette).py_0(),
                    )
                },
            );
        let mut form = form;
        if let Some(shown) = add_form {
            let element = if adding { form.take() } else { closing };
            if let Some(element) = element {
                panel = panel.child(a11y::reveal("day-form-unit", shown.reveal(element, px(8.))));
            }
        }
        // The day panel lists every kind in one time order; the grid keeps
        // its own kind order in each cell.
        let notice_keys = keyed_notice_dates(items.dates.iter().copied())
            .map(|(notice, key)| (notice as *const _, key))
            .collect::<HashMap<_, _>>();
        let rows = items
            .entries()
            .into_iter()
            .map(|entry| match entry {
                DayEntry::Task(task, state) => {
                    let id = SharedString::from(format!(
                        "task-{}-{}-{}",
                        task.course_key, task.category, task.item_id
                    ));
                    source_row(
                        self,
                        id,
                        SourceRow {
                            entry: EntryRow {
                                kind: EntryKind::Task,
                                mark: Some(timed_mark("마감", task_time(task), self.clock)),
                                title: &task.title,
                                meta: task_meta(task, state),
                                unread: false,
                            },
                            open: Some(CalendarEvent::Tasks(task.into())),
                            preview: Some(Subject::task(task)),
                            prefill: task_todo(task),
                        },
                        disabled,
                        palette,
                        cx,
                    )
                }
                DayEntry::Todo(todo) => {
                    let id = todo.id as u64;
                    // The row opens into its form and closes back, the slot
                    // easing between their heights while the new one fades in.
                    let (key, row) = if editing == Some(todo.id) {
                        ("form", div().children(form.take()))
                    } else {
                        ("row", self.todo_row(todo, cx))
                    };
                    let row = row.enter(
                        SharedString::from(format!("day-todo-fade-{id}-{key}")),
                        Enter::fade(motion::ENTRY_FADE),
                    );
                    a11y::reveal(
                        ("day-todo", id),
                        motion::morph(("day-todo-slot", id), key, row),
                    )
                }
                DayEntry::Academic(event) => source_row(
                    self,
                    calendar_event_key(event).into(),
                    SourceRow {
                        entry: EntryRow {
                            kind: EntryKind::Academic,
                            mark: Some("학사".into()),
                            title: &event.title,
                            meta: calendar_event_meta(event),
                            unread: false,
                        },
                        open: None,
                        preview: None,
                        prefill: Some(calendar_event_todo(event)),
                    },
                    disabled,
                    palette,
                    cx,
                ),
                DayEntry::Date(notice) => {
                    let id = notice_keys
                        .get(&(notice as *const _))
                        .cloned()
                        .unwrap_or_default();
                    source_row(
                        self,
                        id.into(),
                        SourceRow {
                            entry: EntryRow {
                                kind: EntryKind::Notice,
                                mark: Some(notice_date_mark(notice, self.clock)),
                                title: &notice.title,
                                meta: notice_date_meta(notice, self.clock),
                                unread: false,
                            },
                            open: Some(CalendarEvent::Open(notice.document_id)),
                            preview: Some(Subject::Notice(notice.document_id)),
                            prefill: Some(notice_date_todo(notice)),
                        },
                        disabled,
                        palette,
                        cx,
                    )
                }
            })
            .collect::<Vec<_>>();
        panel.section(
            "day-entries",
            div().v_flex().gap(px(2.)).children(rows).when(
                items.len() == 0 && !adding && !self.loading,
                |list| {
                    list.child(
                        a11y::text_node(small_style(palette), "일정 없음")
                            .px(px(6.))
                            .py_2(),
                    )
                },
            ),
        )
    }

    fn todo_row(&self, todo: &CalendarTodo, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let id = todo.id;
        let done_checkbox = Checkbox::new(("done", id as u64))
            .checked(todo.done)
            .accessibility_label(format!(
                "{} {}",
                todo.title,
                if todo.done {
                    "완료함"
                } else {
                    "완료 표시"
                }
            ))
            .disabled(self.busy())
            .on_click(cx.listener(move |this, done, _, cx| this.toggle(id, *done, cx)));
        let disabled = self.busy() || self.form.is_some();
        let edit_focus = self.control(format!("todo-{id}:edit"), cx);
        let title_body = div()
            .h_flex()
            .flex_wrap()
            .items_start()
            .gap_1()
            .w_full()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .when_some(todo.time.as_deref(), |title, time| {
                title.child(EntryKind::Todo.mark(clock::wall_time(time, self.clock), palette))
            })
            .child(
                div()
                    .min_w_0()
                    .max_w_full()
                    .whitespace_normal()
                    .when(todo.done, |title| {
                        title.line_through().text_color(palette.muted)
                    })
                    .child(todo.title.clone()),
            );
        let title = Button::new(("calendar-todo-title", id as u64))
            .track_focus(&edit_focus)
            .small()
            .compact()
            .ghost()
            .min_w_0()
            .w_full()
            .justify_start()
            .px(px(2.))
            .py(px(1.))
            .accessibility_label(format!("{} 수정", todo.title))
            .disabled(disabled)
            .on_click(cx.listener({
                let todo = todo.clone();
                move |this, _, window, cx| this.edit(&todo, window, cx)
            }))
            .child(title_body);
        let buttons = div().h_flex().flex_shrink_0().gap(px(2.)).when_some(
            todo.document_id,
            |buttons, id| {
                let focus = self.control(format!("todo-{}:open", todo.id), cx);
                buttons.child(Preview::new(
                    "todo-open-preview",
                    Subject::Notice(id),
                    self.clock,
                    &focus,
                    text_button("원문", format!("{} 원문 보기", todo.title))
                        .track_focus(&focus)
                        .disabled(self.form.is_some())
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CalendarEvent::Open(id)))),
                ))
            },
        );
        // Named by its time, title and state; the reminder and memo lines
        // are its description.
        let name = format!(
            "{}{}{}",
            todo.time
                .as_deref()
                .map(|time| format!("{} ", clock::wall_time(time, self.clock)))
                .unwrap_or_default(),
            todo.title,
            if todo.done { ", 완료함" } else { "" }
        );
        let about = todo
            .reminder_minutes
            .map(|minutes| {
                format!(
                    "알림 {}",
                    reminder_label(minutes, todo.time.is_some(), self.clock)
                )
            })
            .into_iter()
            .chain((!todo.memo.is_empty()).then(|| todo.memo.clone()))
            .collect::<Vec<_>>()
            .join(" · ");
        div().child(
            div()
                .id(("calendar-todo", id as u64))
                .test_support()
                .role(Role::ListItem)
                .aria_label(name)
                .when(!about.is_empty(), |row| row.aria_description(about))
                .h_flex()
                .items_start()
                .gap_2()
                .p(px(6.))
                .rounded(radius::ROW)
                .relative()
                .child(motion::hover_layer("hover", palette.hover, radius::ROW))
                .child(done_checkbox)
                .child(
                    div()
                        .v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(2.))
                        .child(title)
                        .when_some(todo.reminder_minutes, |body, minutes| {
                            let label = reminder_label(minutes, todo.time.is_some(), self.clock);
                            body.child(
                                div()
                                    .h_flex()
                                    .min_w_0()
                                    .gap(px(3.))
                                    .text_color(palette.secondary)
                                    .child(icon(Name::Bell).size(px(12.)))
                                    .child(
                                        small(palette, format!("알림 {label}"))
                                            .flex_1()
                                            .text_size(px(11.)),
                                    ),
                            )
                        })
                        .when(!todo.memo.is_empty(), |body| {
                            body.child(small(palette, todo.memo.clone()))
                        }),
                )
                .child(buttons),
        )
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(pending) = self.pending.take() {
            self.open_form(
                None,
                pending.prefill.todo,
                Some(pending.prefill.caution),
                pending.owner,
                window,
                cx,
            );
        }
        self.settle_focus(window, cx);
        let narrow = window.viewport_size().width <= px(1000.);
        if std::mem::take(&mut self.reveal_day) && narrow {
            self.day_anchor.scroll_to(window, cx);
            // The anchor changes the offset after prepaint, so draw that offset as well.
            window.on_next_frame(|window, _| window.refresh());
        }
        let month = div()
            .v_flex()
            .min_w_0()
            .gap(px(10.))
            .when(!narrow, |month| month.flex_1())
            .child(a11y::reveal("calendar-toolbar-unit", self.toolbar(cx)))
            .section("calendar-grid", self.grid(narrow, cx));
        let panel = self
            .day_panel(window, cx)
            .id("calendar-day-panel")
            .anchor_scroll(narrow.then(|| self.day_anchor.clone()))
            .when(!narrow, |panel| {
                panel.w(px(340.)).min_w(px(260.)).max_w(relative(0.42))
            });
        div()
            .id("calendar-page")
            .flex()
            .items_start()
            .gap_6()
            .when(narrow, |page| page.flex_col())
            .when(self.form.is_some(), |page| {
                page.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.end_form(Opener::record(window, cx), cx);
                        cx.notify();
                    }
                }))
            })
            .child(month.when(narrow, |month| month.w_full()))
            .child(panel.when(narrow, |panel| panel.w_full()))
    }
}

struct SourceRow<'a> {
    entry: EntryRow<'a>,
    open: Option<CalendarEvent>,
    /// What the entry previews while hovered or focused; only for an entry
    /// that opens something.
    preview: Option<Subject>,
    prefill: Option<TodoPrefill>,
}

fn source_row(
    calendar: &Calendar,
    id: SharedString,
    row: SourceRow<'_>,
    disabled: bool,
    palette: &Palette,
    cx: &mut Context<Calendar>,
) -> a11y::Reveal {
    let title = row.entry.title.to_owned();
    let open = row
        .open
        .is_some()
        .then(|| calendar.control(format!("{id}:open"), cx));
    let todo_key = SharedString::from(format!("{id}:todo"));
    let entry = row
        .entry
        .render("calendar-source", palette, open.as_ref())
        .when_some(row.open, |button, event| {
            button.on_press(cx.listener(move |_, _, _, cx| cx.emit(event.clone())))
        });
    let entry = match (row.preview, &open) {
        (Some(subject), Some(focus)) => Preview::new(
            "calendar-source-preview",
            subject,
            calendar.clock,
            focus,
            entry,
        )
        .flex()
        .flex_1()
        .min_w_0()
        .into_any_element(),
        _ => entry.into_any_element(),
    };
    let element = div()
        .id(id.clone())
        .h_flex()
        .items_start()
        .gap_1()
        .child(entry)
        .when_some(row.prefill, |source, prefill| {
            source.child(
                text_button("할 일로 추가", format!("{title} 할 일로 추가"))
                    .track_focus(&calendar.control(todo_key.clone(), cx))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.prefill_from(
                            prefill.clone(),
                            FormOwner::Internal(Some(todo_key.clone())),
                            cx,
                        )
                    })),
            )
        });
    a11y::reveal(id, element)
}

fn render_form(
    form: &mut Form,
    clock: clock::ClockFormat,
    busy: bool,
    reminders_on: bool,
    window: &mut Window,
    cx: &mut Context<Calendar>,
) -> Div {
    let palette = theme::palette(cx);
    let timed = form.draft.time.is_some();
    let reminder_choices = std::iter::once(Choice::new(None, "알림 없음"))
        .chain(
            reminder_options(timed)
                .iter()
                .map(|&minutes| Choice::new(Some(minutes), reminder_label(minutes, timed, clock))),
        )
        .collect();
    form.reminder
        .sync(reminder_choices, form.draft.reminder_minutes, window, cx);
    form.time
        .update(cx, |time, cx| time.configure(clock, busy, cx));
    let title_blank = form.title.read(cx).value().trim().is_empty();
    let delete = form.id.map(|_| {
        let title = form.title.read(cx).value().to_string();
        Button::new("calendar-delete")
            .small()
            .ghost()
            .label("삭제")
            .text_color(palette.danger)
            .accessibility_label(format!("{title} 삭제"))
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| this.remove_from_form(window, cx)))
    });
    // Every field is scrolled into view as keyboard focus reaches it.
    div().v_flex().gap_2().p(px(10.)).border_1().border_color(palette.line)
        .rounded(radius::PANEL).bg(palette.surface)
        .when_some(form.caution, |form, caution| {
            form.section("todo-caution", a11y::text_node(footnote_style(palette), caution).p_2().rounded(radius::ROW).bg(palette.soft))
        })
        .section("todo-title", field("제목", Input::new(&form.title).small().aria_label("제목").disabled(busy), palette))
        .section("todo-schedule", div().h_flex().flex_wrap().items_start().gap_2()
            .when_some(form.date.as_ref(), |row, date| {
                // gpui-component's DatePicker takes no accessible name, so a
                // labelled group carries it.
                let picker = div().id("calendar-date").role(Role::Group).aria_label("날짜")
                    .child(DatePicker::new(date).small().w(px(124.)).disabled(busy));
                row.child(field("날짜", picker, palette).flex_none())
            })
            .child(field("시간", form.time.clone(), palette).flex_none())
            .child(div().v_flex().gap_1().flex_none()
                .child(div().h_flex().items_center().gap(px(2.)).child(small(palette, "알림"))
                    // Negative margins keep the ⓘ from pushing this select
                    // below the 날짜 and 시간 fields beside it.
                    .child(div().my(px(-5.)).child(Hint::new("알림", "Rhythm이 열려 있을 때 보냅니다. 꺼져 있던 사이의 알림은 할 일 시간 전이면 다음 실행 때 보냅니다."))))
                .child(Select::new(&form.reminder.state).small().w(px(138.))
                    .accessibility_label("알림").disabled(busy))))
        // The caveat appears only when the reminder cannot be delivered, and
        // leads to where that can change.
        .when(form.draft.reminder_minutes.is_some() && !reminders_on, |form| {
            form.section(
                "todo-reminder-note",
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(a11y::text_node(
                        footnote_style(palette),
                        "알림이 꺼져 있어 이 알림은 보내지 않습니다.",
                    ))
                    .child(
                        Button::new("calendar-reminders")
                            .small()
                            .link()
                            .role(Role::Button)
                            .label("알림 켜기")
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(CalendarEvent::Reminders);
                            })),
                    ),
            )
        })
        .section("todo-memo", field("메모 (선택)", a11y::multi_line(Textarea::new(&form.memo).aria_label("메모 (선택)").disabled(busy)), palette))
        .section("todo-actions", div().h_flex().items_center().justify_between().gap(px(6.))
            .child(div().h_flex().when_some(delete, |left, delete| left.child(delete)))
            .child(div().h_flex().gap(px(6.))
                .child(Button::new("calendar-cancel").small().outline().label("취소").disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.end_form(Opener::record(window, cx), cx);
                        cx.notify();
                    })))
                .child(Button::new("calendar-save").small().primary()
                    .label(if form.id.is_some() { "저장" } else { "추가" })
                    .disabled(busy || title_blank)
                    .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))))))
}

fn field(label: &'static str, control: impl IntoElement, palette: &Palette) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(small(palette, label))
        .child(control)
}

fn text_button(label: &'static str, accessible: String) -> Button {
    Button::new(label)
        .small()
        .compact()
        .ghost()
        .label(label)
        .accessibility_label(accessible)
}

/// Small secondary text: field labels, a cell's overflow count, a todo's
/// reminder and memo.
fn small(palette: &Palette, message: impl Into<SharedString>) -> Div {
    small_style(palette).child(message.into())
}

fn small_style(palette: &Palette) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .text_size(px(11.5))
        .text_color(palette.secondary)
}
