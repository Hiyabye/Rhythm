//! The 디데이 page of the `dday` extension (#785): named countdowns with a
//! local target date. Entries live only in the local store; this page never
//! reads the network or sends anything.

pub(crate) mod format;

use crate::{
    a11y::{self, Opener, RevealExt as _},
    backend::Backend,
    clock, dialog,
    icon::{icon, Name},
    motion,
    reader::archive_error,
    states::{self, empty_state, error_line, loading_status},
    theme::{self, radius, text, Palette},
};
use format::View;
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        calendar::Date,
        date_picker::{DatePicker, DatePickerEvent, DatePickerState},
        input::{Input, InputEvent, InputState},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::civil::Date as CivilDate;
use rhythm_core::storage::dday::CountdownInput;

/// The explanation behind the page title's ⓘ.
pub(crate) const HINT: &str =
    "시험, 신청 마감, 기념일처럼 중요한 날까지 남은 날을 세어 이 기기에만 저장합니다.";

const LOADING: &str = "디데이를 불러오는 중입니다…";
const EMPTY_TITLE: &str = "등록한 디데이가 없습니다";
const EMPTY_LINE: &str = "시험, 신청 마감, 기념일처럼 중요한 날을 세어 보세요.";
const LIST_HEADING: &str = "디데이 목록";

pub(crate) enum DdayEvent {
    Notice(&'static str),
}

impl EventEmitter<DdayEvent> for DdayPage {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Idle,
    Writing,
}

struct Form {
    id: Option<i64>,
    opener: Option<SharedString>,
    draft: CountdownInput,
    title: Entity<InputState>,
    date: Entity<DatePickerState>,
    _subscriptions: Vec<Subscription>,
}

pub(crate) struct DdayPage {
    entries: Option<Vec<rhythm_core::storage::dday::Countdown>>,
    loading: bool,
    load_error: Option<SharedString>,
    error: Option<SharedString>,
    form: Option<Form>,
    /// A just-closed form, drawn while it folds away.
    closing: Option<Form>,
    activity: Activity,
    generation: u64,
    heading_focus: FocusHandle,
    controls: a11y::Handles<SharedString>,
    /// Where focus goes after a form closes or a row is removed.
    focus_after: Option<(Opener, Option<SharedString>)>,
    delete_from: Option<Opener>,
    save_from: Option<Opener>,
    /// The local day the shown D-day values were last drawn for.
    shown_day: CivilDate,
}

impl DdayPage {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            entries: None,
            loading: true,
            load_error: None,
            error: None,
            form: None,
            closing: None,
            activity: Activity::Idle,
            generation: 0,
            heading_focus: cx.focus_handle(),
            controls: a11y::Handles::default(),
            focus_after: None,
            delete_from: None,
            save_from: None,
            shown_day: clock::local_now().date(),
        };
        page.reload(cx);
        page
    }

    fn busy(&self) -> bool {
        self.activity != Activity::Idle
    }

    /// Moves the D-N values at local midnight without reopening the page.
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let today = clock::local_now().date();
        if self.shown_day != today {
            self.shown_day = today;
            cx.notify();
        }
    }

    fn control(&self, key: impl Into<SharedString>, cx: &App) -> FocusHandle {
        self.controls.get(key.into(), cx)
    }

    fn focused_control(&self, window: &Window, cx: &App) -> Option<SharedString> {
        window
            .focused(cx)
            .and_then(|focused| self.controls.key_of(&focused))
    }

    fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((from, to)) = self.focus_after.take() {
            if from.unmoved(window, cx) {
                let target = to
                    .and_then(|key| self.controls.find(&key))
                    .unwrap_or_else(|| self.heading_focus.clone());
                a11y::focus(&target, window, cx);
            }
        }
        let opener = self.form.as_ref().and_then(|form| form.opener.clone());
        self.controls
            .prune_keeping(window, |key| opener.as_ref() == Some(key));
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        if self.entries.is_none() {
            self.loading = true;
        }
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.dday().list().await });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |this, cx| {
                if generation != this.generation {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(entries) => {
                        this.entries = Some(entries);
                        this.load_error = None;
                    }
                    Err(error) => {
                        let message: SharedString = archive_error(&error).into();
                        if this.entries.is_none() {
                            this.load_error = Some(message);
                        } else {
                            this.error = Some(message);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_form(
        &mut self,
        id: Option<i64>,
        draft: CountdownInput,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let opener = self.focused_control(window, cx).or_else(|| {
            Some(SharedString::from(match id {
                Some(id) => format!("edit-{id}"),
                None => "add".to_owned(),
            }))
        });
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("예: 기말고사")
                .default_value(draft.title.clone())
                .validate(|text, _| text.chars().count() <= 100)
        });
        let date = cx.new(|cx| {
            let mut state = DatePickerState::new(window, cx).date_format("%Y-%m-%d");
            state.set_date(Date::Single(draft.target_day.parse().ok()), window, cx);
            state
        });
        let title_events = cx.subscribe_in(
            &title,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => this.submit(window, cx),
                _ => {}
            },
        );
        let date_events = cx.subscribe(&date, |this, source, event: &DatePickerEvent, cx| {
            let DatePickerEvent::Change(value) = event;
            let Some(date) = value.start() else { return };
            if let Some(form) = this.form.as_mut().filter(|form| form.date == source) {
                form.draft.target_day = date.date().to_string();
                cx.notify();
            }
        });
        let field = title.downgrade();
        window.on_next_frame(move |window, cx| {
            if let Some(title) = field.upgrade() {
                title.update(cx, |title, cx| title.focus(window, cx));
                let handle = title.read(cx).focus_handle(cx);
                a11y::reveal_focus(&handle, window, cx);
            }
        });
        self.closing = None;
        self.error = None;
        self.form = Some(Form {
            id,
            opener,
            draft,
            title,
            date,
            _subscriptions: vec![title_events, date_events],
        });
        cx.notify();
    }

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let today = clock::local_now().date().to_string();
        self.open_form(
            None,
            CountdownInput {
                title: String::new(),
                target_day: today,
            },
            window,
            cx,
        );
    }

    fn open_edit(
        &mut self,
        id: i64,
        title: &str,
        target_day: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_form(
            Some(id),
            CountdownInput {
                title: title.to_owned(),
                target_day: target_day.to_owned(),
            },
            window,
            cx,
        );
    }

    fn close_form(&mut self) {
        if let Some(form) = self.form.take() {
            self.closing = Some(form);
        }
    }

    fn cancel_form(&mut self, from: Opener, cx: &mut Context<Self>) {
        let opener = self.form.as_ref().and_then(|form| form.opener.clone());
        self.close_form();
        self.focus_after = Some((from, opener));
        cx.notify();
    }

    fn submit(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(form) = self.form.as_ref() else {
            return;
        };
        let title = form.title.read(cx).value().trim().to_owned();
        if title.is_empty() {
            return;
        }
        let input = CountdownInput {
            title,
            target_day: form.draft.target_day.clone(),
        };
        let id = form.id;
        self.save_from = Some(Opener::record(window, cx));
        self.error = None;
        self.activity = Activity::Writing;
        let task = cx.global::<Backend>().run(move |app| async move {
            let dday = app.dday();
            match id {
                Some(id) => {
                    dday.update(id, &input).await?;
                    Ok::<bool, String>(true)
                }
                None => {
                    dday.create(&input).await?;
                    Ok(false)
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                match result {
                    Ok(editing) => {
                        let from = this.save_from.take().unwrap_or_default();
                        let opener = this.form.as_ref().and_then(|form| form.opener.clone());
                        this.close_form();
                        this.focus_after = Some((from, opener));
                        cx.emit(DdayEvent::Notice(if editing {
                            "디데이를 저장했습니다."
                        } else {
                            "디데이를 추가했습니다."
                        }));
                        this.reload(cx);
                    }
                    Err(error) => {
                        this.save_from = None;
                        this.error = Some(archive_error(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, id: i64, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        self.activity = Activity::Writing;
        self.error = None;
        let from = Opener::record(window, cx);
        let confirmed = dialog::confirm_with_error(
            &format!("'{title}' 디데이를 삭제할까요?"),
            "",
            "삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
        cx.spawn(async move |this, cx| {
            let answer = confirmed.await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(true) => this.delete(id, from, cx),
                Ok(false) => {
                    this.activity = Activity::Idle;
                    cx.notify();
                }
                Err(_) => {
                    this.activity = Activity::Idle;
                    this.error = Some("확인 창을 열지 못해 삭제하지 않았습니다.".into());
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn delete(&mut self, id: i64, from: Opener, cx: &mut Context<Self>) {
        self.activity = Activity::Writing;
        self.delete_from = Some(from);
        let task = cx
            .global::<Backend>()
            .run(move |app| async move { app.dday().delete(id).await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.activity = Activity::Idle;
                match result {
                    Ok(()) => {
                        if let Some(from) = this.delete_from.take() {
                            this.focus_after = Some((from, None));
                        }
                        cx.emit(DdayEvent::Notice("디데이를 삭제했습니다."));
                        this.reload(cx);
                    }
                    Err(error) => {
                        this.delete_from = None;
                        this.error = Some(archive_error(&error).into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_button(&self, disabled: bool, cx: &mut Context<Self>) -> Button {
        Button::new("dday-add")
            .track_focus(&self.control("add", cx))
            .small()
            .primary()
            .label("디데이 추가")
            .icon(icon(Name::Plus))
            .disabled(disabled)
            .on_click(cx.listener(|this, _, window, cx| this.open_add(window, cx)))
    }

    fn row(
        &self,
        view: &View,
        disabled: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = view.id;
        let edit_focus = self.control(format!("edit-{id}"), cx);
        let delete_focus = self.control(format!("delete-{id}"), cx);
        let title = view.title.clone();
        div()
            .id(("dday-row", id as u64))
            .test_support()
            .role(Role::ListItem)
            .aria_label(format!(
                "{} · {} · {}",
                view.title, view.target_label, view.badge
            ))
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_3()
            .px(px(4.))
            .py_2()
            .border_b_1()
            .border_color(palette.line)
            .child(
                text::TITLE
                    .apply(div().flex_1().min_w(px(160.)).whitespace_normal())
                    .child(view.title.clone()),
            )
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_2()
                    .child(a11y::text_node(
                        div().text_size(px(12.5)).text_color(palette.secondary),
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
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        Button::new(("dday-edit", id as u64))
                            .track_focus(&edit_focus)
                            .small()
                            .compact()
                            .ghost()
                            .label("수정")
                            .accessibility_label(format!("{title} 수정"))
                            .disabled(disabled)
                            .on_click(cx.listener({
                                let title = view.title.clone();
                                let target = view.target_day.clone();
                                move |this, _, window, cx| {
                                    this.open_edit(id, &title, &target, window, cx)
                                }
                            })),
                    )
                    .child(
                        Button::new(("dday-delete", id as u64))
                            .track_focus(&delete_focus)
                            .small()
                            .compact()
                            .ghost()
                            .label("삭제")
                            .accessibility_label(format!("{title} 삭제"))
                            .disabled(disabled)
                            .on_click(cx.listener({
                                let title = view.title.clone();
                                move |this, _, window, cx| this.remove(id, &title, window, cx)
                            })),
                    ),
            )
    }
}

fn render_form(form: &Form, busy: bool, cx: &mut Context<DdayPage>) -> Div {
    let palette = theme::palette(cx);
    let title_blank = form.title.read(cx).value().trim().is_empty();
    div()
        .v_flex()
        .gap_2()
        .p(px(10.))
        .border_1()
        .border_color(palette.line)
        .rounded(radius::PANEL)
        .bg(palette.surface)
        .section(
            "dday-name-field",
            field(
                "이름",
                Input::new(&form.title)
                    .small()
                    .aria_label("이름")
                    .disabled(busy),
                palette,
            ),
        )
        .section(
            "dday-date-field",
            field(
                "날짜",
                // gpui-component's DatePicker takes no accessible name, so a
                // labelled group carries it.
                div()
                    .id("dday-date")
                    .role(Role::Group)
                    .aria_label("날짜")
                    .child(
                        DatePicker::new(&form.date)
                            .small()
                            .w(px(124.))
                            .disabled(busy),
                    ),
                palette,
            ),
        )
        .section(
            "dday-actions",
            div()
                .h_flex()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("dday-cancel")
                        .small()
                        .outline()
                        .label("취소")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let from = Opener::record(window, cx);
                            this.cancel_form(from, cx);
                        })),
                )
                .child(
                    Button::new("dday-save")
                        .small()
                        .primary()
                        .label(if form.id.is_some() {
                            "저장"
                        } else {
                            "추가"
                        })
                        .disabled(busy || title_blank)
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                ),
        )
}

fn field(label: &'static str, control: impl IntoElement, palette: &Palette) -> Div {
    div()
        .v_flex()
        .gap_1()
        .child(
            div()
                .text_size(px(11.5))
                .text_color(palette.secondary)
                .child(label),
        )
        .child(control)
}

impl Render for DdayPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_focus(window, cx);
        let palette = theme::palette(cx);
        let busy = self.busy();
        let form_active = self.form.is_some();
        let mut form = self.form.as_ref().map(|form| render_form(form, busy, cx));
        let shown_form =
            motion::presence("dday-form-presence", form_active.then_some(()), window, cx);
        if shown_form.is_none() {
            self.closing = None;
        }
        let closing = self
            .closing
            .as_ref()
            .filter(|_| shown_form.is_some() && !form_active)
            .map(|form| render_form(form, busy, cx));
        let entries = self.entries.clone();
        let has_entries = entries.as_ref().is_some_and(|entries| !entries.is_empty());
        let disabled = busy || form_active;
        let today = clock::local_now().date();
        let views = entries
            .as_deref()
            .map(|entries| format::views(entries, today))
            .unwrap_or_default();
        let error = self
            .error
            .clone()
            .or_else(|| entries.is_some().then(|| self.load_error.clone()).flatten());

        let mut page = div()
            .id("dday-page")
            .test_support()
            .v_flex()
            .gap(px(14.))
            .when(form_active, |page| {
                page.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" && !this.busy() {
                        cx.stop_propagation();
                        window.prevent_default();
                        let from = Opener::record(window, cx);
                        this.cancel_form(from, cx);
                    }
                }))
            });
        if entries.is_none() && self.load_error.is_some() {
            let message = self.load_error.clone().unwrap_or_default();
            page = page.section(
                "dday-header",
                text::HEADLINE
                    .apply(a11y::heading("dday-list-heading", 2, LIST_HEADING))
                    .track_focus(&self.heading_focus),
            );
            page = page.section(
                "dday-load-error",
                empty_state("dday-empty", Name::Dday, "디데이를 불러오지 못했습니다").error(
                    "dday-error",
                    message,
                    states::retry("dday-retry")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
                ),
            );
            return page;
        }
        if entries.is_some() {
            let mut header = div()
                .h_flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    text::HEADLINE
                        .apply(a11y::heading("dday-list-heading", 2, LIST_HEADING))
                        .track_focus(&self.heading_focus),
                );
            if has_entries && !form_active {
                header = header.child(self.add_button(busy, cx));
            }
            page = page.section("dday-header", header);
        }
        if let Some(error) = error {
            page = page.section(
                "dday-error-unit",
                error_line(
                    "dday-error",
                    error,
                    Some(
                        states::retry("dday-retry")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
                    ),
                    palette,
                )
                .py_0(),
            );
        }
        if let Some(shown) = shown_form {
            let element = if form_active { form.take() } else { closing };
            if let Some(element) = element {
                page = page.child(a11y::reveal(
                    "dday-form-unit",
                    shown.reveal(element, px(8.)),
                ));
            }
        }
        match entries.as_deref() {
            None => {
                page = page.section(
                    "dday-loading",
                    loading_status("dday-loading", LOADING, palette),
                );
            }
            Some([]) => {
                let mut empty = empty_state("dday-empty", Name::Dday, EMPTY_TITLE).line(EMPTY_LINE);
                if !form_active {
                    empty = empty.action(self.add_button(busy, cx));
                }
                page = page.section("dday-empty", empty);
            }
            Some(_) => {
                page = page.section(
                    "dday-list",
                    div()
                        .id("dday-list")
                        .test_support()
                        .role(Role::List)
                        .aria_label(LIST_HEADING)
                        .v_flex()
                        .children(
                            views
                                .iter()
                                .map(|view| self.row(view, disabled, palette, cx)),
                        ),
                );
            }
        }
        page
    }
}
