use super::time_field::Choice;
use super::{
    format::{
        calendar_event_meta, calendar_event_todo, day_label, month_weeks, notice_date_meta,
        reminder_label, reminder_options, shift_month, task_time, task_todo, WEEKDAYS,
    },
    notice_date_todo, Calendar, CalendarEvent, Form, Layer, TodoPrefill,
};
use crate::{
    clock,
    icon::{icon, Name},
    reader::notice_date_mark,
    theme::{self, radius, Palette},
};
use chrono::{Datelike as _, Days, Local, NaiveDate};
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
use rhythm_core::storage::calendar::CalendarTodo;

const CELL_LIMIT: usize = 3;

#[derive(Clone, Copy)]
enum EntryKind {
    Task,
    Todo,
    Academic,
    Notice,
}

impl EntryKind {
    fn color(self, palette: &Palette) -> Rgba {
        match self {
            Self::Task => palette.accent,
            Self::Todo => palette.text_2,
            Self::Academic => palette.secondary,
            Self::Notice => palette.muted,
        }
    }

    fn bar(self, palette: &Palette) -> Div {
        let color = self.color(palette);
        let bar = div().w(px(3.)).flex_shrink_0().self_stretch();
        match self {
            Self::Task | Self::Todo => bar.w(px(2.)).rounded(px(1.)).bg(color),
            Self::Academic => bar.border_l_1().border_r_1().border_color(color),
            Self::Notice => bar.w(px(2.)).relative().overflow_hidden().child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .v_flex()
                    .gap(px(3.))
                    .children((0..12).map(|_| div().h(px(3.)).bg(color))),
            ),
        }
    }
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
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!(
                        "{}년 {}월",
                        self.selected.year(),
                        self.selected.month()
                    )),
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
                                this.select(Local::now().date_naive(), cx);
                                this.grid_focus.focus(window, cx);
                            })),
                    )
                    .child(self.month_button(true, cx))
                    .child(
                        Button::new("calendar-export")
                            .small()
                            .outline()
                            .label("내보내기")
                            .tooltip(
                                "완료하지 않은 할 일과 남은 eClass 마감을 .ics 파일로 저장합니다.",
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

    fn layer_options(&self, cx: &mut Context<Self>) -> impl IntoIterator<Item = Div> {
        let palette = theme::palette(cx);
        let deadline_note = if self.dates.all_deadlines {
            "저장한 공지의 날짜와 모든 공지의 마감을 표시합니다."
        } else {
            "저장한 공지의 본문에서 찾은 날짜를 표시합니다."
        };
        [
            (
                Layer::AllDeadlines,
                "모든 공지의 마감 표시",
                self.dates.all_deadlines,
                format!("{deadline_note} 찾은 날짜는 틀릴 수 있으니 원문에서 확인하세요."),
            ),
            (
                Layer::Academic,
                "학사 일정 표시",
                self.dates.academic,
                if self.notices {
                    "학교가 게시한 학사 일정을 표시합니다."
                } else {
                    "학사 일정은 서강 공지 확장 기능이 켜져 있을 때 받습니다. 지금 보이는 일정은 마지막으로 받은 것입니다."
                }.into(),
            ),
        ].map(|(layer, label, checked, note)| {
            div().h_flex().w_full().min_w_0().flex_wrap().items_center().gap_x_3().gap_y_1()
                .child(Checkbox::new(label).label(label).checked(checked).disabled(self.busy())
                    .flex_none()
                    .on_click(cx.listener(move |this, checked, _, cx| this.set_layer(layer, *checked, cx))))
                .child(footnote(palette, note))
        })
    }

    fn grid(&self, narrow: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let palette = theme::palette(cx);
        div()
            .id("calendar-grid")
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
            .child(
                div()
                    .id("calendar-weekdays")
                    .role(Role::Row)
                    .h_flex()
                    .children(WEEKDAYS.map(|weekday| {
                        div()
                            .id(weekday)
                            .role(Role::ColumnHeader)
                            .flex_1()
                            .px_2()
                            .py_1()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.secondary)
                            .child(weekday)
                    })),
            )
            .children(
                month_weeks(self.selected)
                    .into_iter()
                    .enumerate()
                    .map(|(i, week)| {
                        div()
                            .id(("calendar-week", i))
                            .role(Role::Row)
                            .flex()
                            .items_stretch()
                            .border_t_1()
                            .border_color(palette.line)
                            .children(
                                week.into_iter()
                                    .enumerate()
                                    .map(|(j, day)| self.cell(day, j > 0, narrow, palette, cx)),
                            )
                    }),
            )
    }

    fn cell(
        &self,
        day: NaiveDate,
        border: bool,
        narrow: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = day == self.selected;
        let today = day == self.today;
        let items = self.items(day);
        let entries = items
            .tasks
            .iter()
            .map(|task| (EntryKind::Task, &task.title, false))
            .chain(
                items
                    .todos
                    .iter()
                    .map(|todo| (EntryKind::Todo, &todo.title, todo.done)),
            )
            .chain(
                items
                    .events
                    .iter()
                    .map(|event| (EntryKind::Academic, &event.title, false)),
            )
            .chain(
                items
                    .dates
                    .iter()
                    .map(|date| (EntryKind::Notice, &date.title, false)),
            );
        div()
            .id(SharedString::from(day.to_string()))
            .role(Role::GridCell)
            .aria_selected(selected)
            .aria_label(items.cell_label(day, self.today))
            .when(selected, |cell| {
                cell.track_focus(&self.grid_focus)
                    .focus_visible(|style| style.border_1().border_color(palette.accent))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        let day = this.selected;
                        let weekday = day.weekday().num_days_from_sunday();
                        let next = match event.keystroke.key.as_str() {
                            "left" => day - Days::new(1),
                            "right" => day + Days::new(1),
                            "up" => day - Days::new(7),
                            "down" => day + Days::new(7),
                            "home" => day - Days::new(weekday.into()),
                            "end" => day + Days::new((6 - weekday).into()),
                            "pageup" => shift_month(day, false),
                            "pagedown" => shift_month(day, true),
                            _ => return,
                        };
                        cx.stop_propagation();
                        window.prevent_default();
                        this.select(next, cx);
                    }))
            })
            .min_w_0()
            .flex_1()
            .min_h(px(if narrow { 64. } else { 92. }))
            .when(border, |cell| cell.border_l_1().border_color(palette.line))
            .when(selected, |cell| cell.bg(palette.soft))
            .hover(|cell| {
                cell.bg(if selected {
                    palette.soft
                } else {
                    palette.hover
                })
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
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
                            .when(today, |number| {
                                number
                                    .bg(palette.accent_fill)
                                    .text_color(palette.accent_text)
                            })
                            .child(day.day().to_string()),
                    )
                    .children(entries.take(CELL_LIMIT).map(|(kind, label, done)| {
                        div()
                            .flex()
                            .min_w_0()
                            .items_stretch()
                            .gap_1()
                            .child(kind.bar(palette))
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(16.))
                                    .when(matches!(kind, EntryKind::Notice), |text| {
                                        text.text_color(palette.secondary)
                                    })
                                    .when(done, |text| {
                                        text.line_through().text_color(palette.muted)
                                    })
                                    .child(label.clone()),
                            )
                    }))
                    .when(items.len() > CELL_LIMIT, |content| {
                        content.child(
                            footnote(palette, format!("+{}", items.len() - CELL_LIMIT)).px_1(),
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
            .map(|form| render_form(form, self.clock, busy, window, cx));
        let editing = self.form.as_ref().and_then(|form| form.id);
        let adding = self.form.is_some() && editing.is_none();
        let items = self.items(self.selected);
        let disabled = busy || self.form.is_some();
        let mut panel = div()
            .v_flex()
            .gap_2()
            .child(
                div()
                    .h_flex()
                    .justify_between()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .h_flex()
                            .flex_wrap()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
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
                                .small()
                                .primary()
                                .label("할 일 추가")
                                .icon(icon(Name::Plus))
                                .disabled(self.busy())
                                .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                        )
                    }),
            )
            .when_some(self.feedback.clone(), |panel, message| {
                panel.child(footnote(palette, message))
            })
            .when_some(
                self.error
                    .clone()
                    .or_else(|| self.load_error.clone())
                    .or_else(|| self.tasks_error.clone()),
                |panel, error| {
                    panel.child(
                        div()
                            .min_w_0()
                            .max_w_full()
                            .whitespace_normal()
                            .text_size(px(12.))
                            .text_color(palette.danger)
                            .child(error),
                    )
                },
            );
        let mut form = form;
        if adding {
            panel = panel.children(form.take());
        }
        let tasks = items
            .tasks
            .iter()
            .map(|task| {
                let id = SharedString::from(format!(
                    "task-{}-{}-{}",
                    task.course_key, task.category, task.item_id
                ));
                let mark = task_time(task).map_or_else(
                    || "마감".to_owned(),
                    |time| format!("마감 {}", clock::wall_time(time, self.clock)),
                );
                source_row(
                    id,
                    SourceRow {
                        kind: EntryKind::Task,
                        mark,
                        title: &task.title,
                        meta: format!("{} · 과제·마감에서 보기", task.course_name),
                        open: Some(CalendarEvent::Tasks),
                        prefill: task_todo(task),
                    },
                    disabled,
                    palette,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let todos = items
            .todos
            .iter()
            .map(|todo| {
                if editing == Some(todo.id) {
                    return div().children(form.take());
                }
                self.todo_row(todo, cx)
            })
            .collect::<Vec<_>>();
        let academic = items
            .events
            .iter()
            .map(|event| {
                let id =
                    SharedString::from(format!("academic-{}-{}", event.calendar_id, event.uid));
                source_row(
                    id,
                    SourceRow {
                        kind: EntryKind::Academic,
                        mark: "학사".into(),
                        title: &event.title,
                        meta: calendar_event_meta(event),
                        open: None,
                        prefill: Some(calendar_event_todo(event)),
                    },
                    disabled,
                    palette,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        let notices = items
            .dates
            .iter()
            .map(|notice| {
                let id =
                    SharedString::from(format!("notice-{}-{}", notice.document_id, notice.ordinal));
                source_row(
                    id,
                    SourceRow {
                        kind: EntryKind::Notice,
                        mark: notice_date_mark(notice, self.clock),
                        title: &notice.title,
                        meta: notice_date_meta(notice, self.clock),
                        open: Some(CalendarEvent::Open(notice.document_id)),
                        prefill: Some(notice_date_todo(notice)),
                    },
                    disabled,
                    palette,
                    cx,
                )
            })
            .collect::<Vec<_>>();
        panel.child(
            div()
                .v_flex()
                .gap(px(2.))
                .children(tasks)
                .children(todos)
                .children(academic)
                .children(notices)
                .when(items.len() == 0 && !adding && !self.loading, |list| {
                    list.child(footnote(palette, "일정 없음").px(px(6.)).py_2())
                }),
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
        let title = div()
            .h_flex()
            .flex_wrap()
            .items_start()
            .gap_1()
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .when_some(todo.time.as_deref(), |title, time| {
                title.child(mark(
                    palette,
                    EntryKind::Todo,
                    clock::wall_time(time, self.clock),
                ))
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
        let disabled = self.busy() || self.form.is_some();
        let buttons = div()
            .h_flex()
            .flex_shrink_0()
            .gap(px(2.))
            .when_some(todo.document_id, |buttons, id| {
                buttons.child(
                    text_button("원문", format!("{} 원문 보기", todo.title))
                        .disabled(self.form.is_some())
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(CalendarEvent::Open(id)))),
                )
            })
            .child(
                text_button("수정", format!("{} 수정", todo.title))
                    .disabled(disabled)
                    .on_click(cx.listener({
                        let todo = todo.clone();
                        move |this, _, window, cx| this.edit(&todo, window, cx)
                    })),
            )
            .child(
                text_button("삭제", format!("{} 삭제", todo.title))
                    .text_color(palette.danger)
                    .disabled(disabled)
                    .on_click(cx.listener({
                        let todo = todo.clone();
                        move |this, _, window, cx| this.remove(&todo, window, cx)
                    })),
            );
        div().child(
            div()
                .id(("calendar-todo", id as u64))
                .h_flex()
                .items_start()
                .gap_2()
                .p(px(6.))
                .rounded(radius::ROW)
                .hover(|row| row.bg(palette.hover))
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
                                        footnote(palette, format!("알림 {label}"))
                                            .flex_1()
                                            .text_size(px(11.)),
                                    ),
                            )
                        })
                        .when(!todo.memo.is_empty(), |body| {
                            body.child(footnote(palette, todo.memo.clone()))
                        }),
                )
                .child(buttons),
        )
    }
}

impl Render for Calendar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(prefill) = self.pending.take() {
            self.open_form(None, prefill.todo, Some(prefill.caution), window, cx);
        }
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
            .child(self.toolbar(cx))
            .children(self.layer_options(cx))
            .child(self.grid(narrow, cx));
        let panel = self
            .day_panel(window, cx)
            .id("calendar-day-panel")
            .anchor_scroll(narrow.then(|| self.day_anchor.clone()))
            .when(!narrow, |panel| {
                panel.w(px(340.)).min_w(px(260.)).max_w(relative(0.42))
            });
        div()
            .flex()
            .items_start()
            .gap_6()
            .when(narrow, |page| page.flex_col())
            .child(month.when(narrow, |month| month.w_full()))
            .child(panel.when(narrow, |panel| panel.w_full()))
    }
}

struct SourceRow<'a> {
    kind: EntryKind,
    mark: String,
    title: &'a str,
    meta: String,
    open: Option<CalendarEvent>,
    prefill: Option<TodoPrefill>,
}

fn source_row(
    id: SharedString,
    row: SourceRow<'_>,
    disabled: bool,
    palette: &Palette,
    cx: &mut Context<Calendar>,
) -> Stateful<Div> {
    let title = row.title.to_owned();
    div()
        .id(id)
        .h_flex()
        .items_start()
        .gap_1()
        .child(
            div()
                .id("calendar-source")
                .flex()
                .items_stretch()
                .flex_1()
                .min_w_0()
                .gap_2()
                .px(px(6.))
                .py(px(5.))
                .rounded(radius::ROW)
                .when_some(row.open, |button, event| {
                    button
                        .cursor_pointer()
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label(format!("{} {title}", row.mark))
                        .aria_description(row.meta.clone())
                        .hover(|button| button.bg(palette.hover))
                        .focus_visible(|button| button.bg(palette.soft))
                        .on_click(cx.listener(move |_, _, _, cx| match event {
                            CalendarEvent::Open(id) => cx.emit(CalendarEvent::Open(id)),
                            CalendarEvent::Tasks => cx.emit(CalendarEvent::Tasks),
                        }))
                })
                .child(row.kind.bar(palette))
                .child(
                    div()
                        .v_flex()
                        .min_w_0()
                        .flex_1()
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap_1()
                                .child(mark(palette, row.kind, row.mark))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .min_w_0()
                                        .line_clamp(2)
                                        .child(title.clone()),
                                ),
                        )
                        .child(footnote(palette, row.meta).truncate()),
                ),
        )
        .when_some(row.prefill, |source, prefill| {
            source.child(
                text_button("할 일로 추가", format!("{title} 할 일로 추가"))
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, _, cx| this.prefill(prefill.clone(), cx))),
            )
        })
}

fn render_form(
    form: &mut Form,
    clock: clock::ClockFormat,
    busy: bool,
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
    div().v_flex().gap_2().p(px(10.)).border_1().border_color(palette.line)
        .rounded(radius::PANEL).bg(palette.surface)
        .when_some(form.caution, |form, caution| {
            form.child(footnote(palette, caution).p_2().rounded(radius::ROW).bg(palette.soft))
        })
        .child(field("제목", Input::new(&form.title).small().aria_label("제목").disabled(busy), palette))
        .child(div().h_flex().flex_wrap().items_start().gap_2()
            .when_some(form.date.as_ref(), |row, date| {
                row.child(field("날짜", DatePicker::new(date).small().w(px(124.)).disabled(busy), palette).flex_none())
            })
            .child(field("시간 (선택)", form.time.clone(), palette).flex_none())
            .child(field("알림", Select::new(&form.reminder.state).small().w(px(138.))
                .accessibility_label("알림").disabled(busy), palette).flex_none()))
        .when(form.draft.reminder_minutes.is_some(), |form| {
            form.child(footnote(palette, "알림·백그라운드에서 알림을 켜 두고 Rhythm이 열려 있는 동안 보냅니다. 앱이 꺼져 있던 사이의 알림은 할 일 시간 전이면 다음 실행 때 보냅니다."))
        })
        .child(field("메모 (선택)", Textarea::new(&form.memo).aria_label("메모 (선택)").disabled(busy), palette))
        .child(div().h_flex().justify_end().gap(px(6.))
            .child(Button::new("calendar-cancel").small().outline().label("취소").disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_form();
                    cx.notify();
                })))
            .child(Button::new("calendar-save").small().primary()
                .label(if form.id.is_some() { "저장" } else { "추가" })
                .disabled(busy || title_blank)
                .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))))
}

fn field(label: &'static str, control: impl IntoElement, palette: &Palette) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(footnote(palette, label))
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

fn mark(palette: &Palette, kind: EntryKind, label: String) -> Div {
    div()
        .px_1()
        .rounded(px(4.))
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(palette.soft)
        .text_color(match kind {
            EntryKind::Notice => palette.secondary,
            _ => kind.color(palette),
        })
        .child(label)
}

fn footnote(palette: &Palette, message: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .whitespace_normal()
        .text_size(px(11.5))
        .text_color(palette.secondary)
        .child(message.into())
}
