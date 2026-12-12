//! The 식단 page shows the dormitory menu weeks
//! mirrored from the feed (`App::meals().weeks()`, no network).
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role, and names it only through `aria_label`, so every text the
//! page shows on its own carries both.

mod format;

use crate::a11y::RevealExt as _;
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    backend::Backend,
    clock::{wall_time, ClockFormat},
    dialog, fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, GlideTargetExt as _},
    reader::archive_error,
    settings::widgets::{error_line, segmented, Segment},
    theme::{self, radius, Palette},
};
use chrono::NaiveDate;
use format::{
    footnote, key_target, monday, range, row_label, rows, shift, short, status, switched_day,
    tab_label, unreadable, weekday, weeks, Row, WEEKDAYS,
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::meals::{MealStatus, MealWeek, Meals};

const LOADING: &str = "식단을 불러오는 중입니다…";
/// The selection indicator gliding between the day tabs.
const DAY_GLIDE: &str = "meal-day-glide";
const NOTE: &str =
    "식단은 서강대학교 공지와 함께 받아 옵니다. 서강대학교 공지를 끄면 새 메뉴표를 받지 않습니다.";
const WEEK_SWITCH: [Segment<bool>; 2] = [
    Segment {
        value: false,
        label: "이번 주",
        icon: None,
    },
    Segment {
        value: true,
        label: "다음 주",
        icon: None,
    },
];

pub(crate) enum MealsEvent {
    /// 확장 기능 설정: open 설정 → 확장 기능.
    Settings,
}

impl EventEmitter<MealsEvent> for MealsPage {}

struct Loaded {
    meals: Meals,
    today: NaiveDate,
}

pub(crate) struct MealsPage {
    /// `None` while the weeks load.
    result: Option<Result<Loaded, String>>,
    /// Why 메뉴표 원본 보기 could not open the image.
    open_error: Option<String>,
    show_next: bool,
    /// The selected day, Monday 0.
    selected: usize,
    /// The day panel last drawn (week, day) and how it entered.
    panel: Option<((bool, usize), Enter)>,
    /// Whether 서강대학교 공지 is on; the feed that carries the menu syncs
    /// only then.
    notices: bool,
    clock: ClockFormat,
    /// The day tabs' one tab stop, tracked by the selected tab.
    tabs: FocusHandle,
    _load: Task<()>,
}

impl MealsPage {
    pub(crate) fn new(notices: bool, clock: ClockFormat, cx: &mut Context<Self>) -> Self {
        let read = cx
            .global::<Backend>()
            .run(|app| async move { app.meals().weeks().await });
        // Dropped with the page, so an answer after it is gone goes nowhere.
        let load = cx.spawn(async move |this, cx| {
            let result = read.await.map_err(|error| archive_error(&error));
            let result = result.and_then(|meals| {
                let today = meals
                    .today
                    .parse()
                    .map_err(|_| "날짜 형식이 올바르지 않습니다.".to_owned())?;
                Ok(Loaded { meals, today })
            });
            let _ = this.update(cx, |this, cx| {
                if let Ok(loaded) = &result {
                    this.selected = weekday(loaded.today);
                }
                this.result = Some(result);
                cx.notify();
            });
        });
        Self {
            result: None,
            open_error: None,
            show_next: false,
            selected: 0,
            panel: None,
            notices,
            clock,
            tabs: cx.focus_handle().tab_stop(true),
            _load: load,
        }
    }

    pub(crate) fn set_context(
        &mut self,
        notices: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        if (self.notices, self.clock) != (notices, clock) {
            self.notices = notices;
            self.clock = clock;
            cx.notify();
        }
    }

    /// How the day panel enters: a later day (or the next week) from the
    /// right, an earlier one from the left; the first one shown fades in
    /// with the page. Kept per day, so a running entrance never changes
    /// course.
    fn panel_entrance(&mut self) -> Enter {
        let key = (self.show_next, self.selected);
        let position = |(next, day): (bool, usize)| usize::from(next) * 7 + day;
        let enter = match self.panel {
            Some((last, enter)) if last == key => return enter,
            Some((last, _)) => Enter::fade(motion::FLY).from(
                if position(key) > position(last) {
                    motion::STEP_SHIFT
                } else {
                    -motion::STEP_SHIFT
                },
                0.,
            ),
            None => Enter::fade(motion::ENTRY_FADE),
        };
        self.panel = Some((key, enter));
        enter
    }

    fn show_week(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.show_next == next {
            return;
        }
        self.show_next = next;
        if let Some(Ok(loaded)) = &self.result {
            self.selected = switched_day(next, loaded.today);
        }
        cx.notify();
    }

    fn open_image(&mut self, url: &str, cx: &mut Context<Self>) {
        self.open_error = dialog::open_original(url, cx)
            .err()
            .map(|error| archive_error(&error));
        cx.notify();
    }

    fn note(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("meals-note")
            .test_support()
            .role(Role::Note)
            .aria_label(NOTE)
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(4.))
            .text_size(px(13.))
            .line_height(relative(1.6))
            .text_color(palette.secondary)
            .child(NOTE)
            .child(
                Button::new("meals-settings")
                    .small()
                    .compact()
                    .ghost()
                    .text_size(px(13.))
                    .text_color(palette.accent)
                    .label("확장 기능 설정")
                    .on_click(
                        cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MealsEvent::Settings)),
                    ),
            )
    }

    fn image_button(&self, url: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let url = url.to_owned();
        Button::new("meals-image")
            .outline()
            .label("메뉴표 원본 보기")
            .child(icon(Name::External).size(px(16.)))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_image(&url, cx)))
    }

    fn loaded(
        &self,
        loaded: &Loaded,
        entrance: Enter,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<a11y::Reveal> {
        let palette = theme::palette(cx);
        let (current, next) = weeks(&loaded.meals, loaded.today);
        let this_monday = monday(loaded.today);
        let start = if self.show_next {
            shift(this_monday, 7)
        } else {
            this_monday
        };
        let heading = range(start);
        let toolbar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .id("meals-week")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(heading.clone())
                    .ml(px(4.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(650))
                    .tabular()
                    .child(heading),
            )
            .when(next.is_some(), |toolbar| {
                toolbar.child(segmented(
                    "meals-week-switch",
                    "주 선택",
                    &WEEK_SWITCH,
                    Some(self.show_next),
                    false,
                    cx.listener(|this, next: &bool, _, cx| this.show_week(*next, cx)),
                    cx,
                ))
            });
        let mut parts = vec![a11y::reveal("meals-toolbar", toolbar)];
        let week = if self.show_next { next } else { current };
        match week {
            None => parts.push(a11y::reveal(
                "meals-empty",
                empty(
                    Name::Meals,
                    "이번 주 식단이 아직 없습니다",
                    "기숙사 게시판에 이번 주 메뉴표가 올라오면 다음 동기화 때 받아 옵니다.".into(),
                    None,
                    palette,
                ),
            )),
            Some(week) if week.status == MealStatus::Unreadable => parts.push(a11y::reveal(
                "meals-unreadable",
                empty(
                    Name::Warning,
                    "메뉴표를 글자로 읽지 못했습니다",
                    unreadable(self.show_next),
                    Some(self.image_button(&week.image_url, cx).into_any_element()),
                    palette,
                ),
            )),
            Some(week) => {
                parts.push(a11y::reveal(
                    "meals-day-tabs",
                    self.day_tabs(week, loaded, palette, cx),
                ));
                if let Some(day) = week.days.get(self.selected) {
                    let narrow = window.viewport_size().width < px(560.);
                    let name = tab_label(self.selected, &day.day, self.is_today(&day.day, loaded));
                    parts.push(a11y::reveal(
                        "meals-panel",
                        div()
                            .id("meal-panel")
                            .test_support()
                            .role(Role::TabPanel)
                            .aria_label(name)
                            .child(
                                div()
                                    .id("meal-rows")
                                    .role(Role::List)
                                    .aria_label("식단")
                                    .v_flex()
                                    .children(
                                        rows(day, week).iter().enumerate().map(|(index, row)| {
                                            self.row(index, row, narrow, palette)
                                        }),
                                    )
                                    .enter(
                                        SharedString::from(format!(
                                            "meal-rows-{}-{}",
                                            self.show_next, self.selected
                                        )),
                                        entrance,
                                    ),
                            ),
                    ));
                }
                let note = footnote(week.low_resolution);
                parts.push(a11y::reveal(
                    "meals-footnote",
                    div()
                        .v_flex()
                        .items_start()
                        .gap(px(10.))
                        .child(
                            div()
                                .id("meals-footnote")
                                .role(Role::Label)
                                .aria_value(note.clone())
                                .text_size(px(11.5))
                                .line_height(relative(1.7))
                                .text_color(palette.muted)
                                .child(note),
                        )
                        .child(self.image_button(&week.image_url, cx)),
                ));
            }
        }
        parts
    }

    fn is_today(&self, day: &str, loaded: &Loaded) -> bool {
        !self.show_next && day == loaded.meals.today
    }

    /// The seven day tabs (`role="tablist"`): one tab stop on the selected
    /// tab; the arrows, Home and End move the selection and focus with it.
    fn day_tabs(
        &self,
        week: &MealWeek,
        loaded: &Loaded,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("meal-days")
            .test_support()
            .role(Role::TabList)
            .aria_label("요일")
            .h_flex()
            .gap(px(4.))
            .pb(px(8.))
            .border_b_1()
            .border_color(palette.line)
            .child(
                motion::glide(DAY_GLIDE)
                    .bg(palette.surface)
                    .rounded(radius::ROW)
                    .shadow_xs(),
            )
            .children(week.days.iter().take(7).enumerate().map(|(index, entry)| {
                let selected = self.selected == index;
                let today = self.is_today(&entry.day, loaded);
                div()
                    .id(("meal-tab", index))
                    .test_support()
                    .role(Role::Tab)
                    .aria_selected(selected)
                    .aria_label(tab_label(index, &entry.day, today))
                    .when(selected, |tab| {
                        tab.track_focus(&self.tabs).on_key_down(cx.listener(
                            |this, event: &KeyDownEvent, window, cx| {
                                let Some(target) =
                                    key_target(event.keystroke.key.as_str(), this.selected)
                                else {
                                    return;
                                };
                                cx.stop_propagation();
                                window.prevent_default();
                                // The tab stop moves to the new tab, so focus follows.
                                this.selected = target;
                                cx.notify();
                            },
                        ))
                    })
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .items_center()
                    .gap(px(2.))
                    .py(px(6.))
                    .border_1()
                    .border_color(transparent_black())
                    .rounded(radius::ROW)
                    .text_size(px(12.))
                    .text_color(if selected {
                        palette.accent
                    } else {
                        palette.secondary
                    })
                    // The `DAY_GLIDE` indicator paints the selected tab.
                    .when(!selected, |tab| {
                        tab.relative().child(motion::hover_layer(
                            "hover",
                            palette.hover,
                            radius::ROW,
                        ))
                    })
                    .focus_visible(|tab| tab.border_color(palette.accent))
                    .cursor_pointer()
                    .on_press(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.selected = index;
                        this.tabs.focus(window, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(fonts::weight(if today { 700 } else { 600 }))
                            .when(today && !selected, |weekday| {
                                weekday.text_color(palette.text)
                            })
                            .child(WEEKDAYS[index]),
                    )
                    .child(div().tabular().child(short(&entry.day)))
                    .glide_target(DAY_GLIDE, index, selected)
            }))
    }

    fn row(&self, index: usize, row: &Row, narrow: bool, palette: &Palette) -> impl IntoElement {
        let meal = row.meal;
        let name = div()
            .flex_shrink_0()
            .when(!narrow, |name| name.w(px(120.)))
            .v_flex()
            .text_size(px(13.))
            .font_weight(fonts::weight(600))
            .child(row.label)
            .when_some(row.detail, |name, detail| {
                name.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(fonts::weight(400))
                        .text_color(palette.secondary)
                        .child(detail),
                )
            });
        let items: Vec<AnyElement> = match status(meal) {
            Some(status) => vec![div()
                .text_color(palette.muted)
                .child(status)
                .into_any_element()],
            None => meal
                .items
                .iter()
                .map(|item| div().child(item.clone()).into_any_element())
                .collect(),
        };
        div()
            .id(("meal-row", index))
            .test_support()
            .role(Role::ListItem)
            .aria_label(row_label(row, self.clock))
            .map(|line| {
                if narrow {
                    line.v_flex().gap(px(4.))
                } else {
                    line.h_flex().items_start().gap(px(16.))
                }
            })
            .px(px(4.))
            .py(px(12.))
            .border_b_1()
            .border_color(palette.line)
            .child(name)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .items_baseline()
                    .gap_x(px(12.))
                    .gap_y(px(2.))
                    .text_size(px(14.))
                    .line_height(relative(1.6))
                    .children(items)
                    .when_some(meal.time.as_deref(), |cell, time| {
                        cell.child(
                            div()
                                .text_size(px(12.))
                                .text_color(palette.secondary)
                                .tabular()
                                .child(wall_time(time, self.clock)),
                        )
                    }),
            )
    }
}

impl Render for MealsPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        // Only a shown week counts: the day picked while loading is not
        // where the panel came from.
        let entrance = if matches!(self.result, Some(Ok(_))) {
            self.panel_entrance()
        } else {
            Enter::fade(motion::ENTRY_FADE)
        };
        let error = match &self.result {
            Some(Err(error)) => Some(error.clone()),
            _ => self.open_error.clone(),
        };
        // Every part is scrolled into view as keyboard focus reaches it.
        let mut page = div()
            .v_flex()
            .max_w(px(820.))
            .gap(px(14.))
            .when(!self.notices, |page| {
                page.section("meals-notice-note", self.note(palette, cx))
            })
            .when_some(error, |page, error| {
                page.section("meals-error", error_line("meals-error", error, palette))
            });
        match &self.result {
            None => {
                page = page.section(
                    "meals-loading",
                    div()
                        .id("meals-loading")
                        .role(Role::Status)
                        .aria_label(LOADING)
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .child(LOADING),
                )
            }
            Some(Err(_)) => {}
            Some(Ok(loaded)) => page = page.children(self.loaded(loaded, entrance, window, cx)),
        }
        page
    }
}

/// `.empty-state`: an icon, a heading, its explanation and an optional
/// button.
fn empty(
    name: Name,
    title: &'static str,
    text: String,
    button: Option<AnyElement>,
    palette: &Palette,
) -> Div {
    div()
        .v_flex()
        .items_center()
        .justify_center()
        .min_h(px(430.))
        .px(px(24.))
        .pt(px(60.))
        .pb(px(90.))
        .child(
            icon(name)
                .size(px(30.))
                .mb(px(16.))
                .text_color(palette.secondary),
        )
        .child(
            div()
                .id("meals-empty-title")
                .test_support()
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(title)
                .mb(px(8.))
                .text_size(px(17.))
                .font_weight(fonts::weight(600))
                .child(title),
        )
        .child(
            div()
                .id("meals-empty-text")
                .role(Role::Label)
                .aria_value(text.clone())
                .max_w(px(360.))
                .text_center()
                .text_size(px(13.))
                .line_height(relative(1.7))
                .text_color(palette.secondary)
                .child(text),
        )
        .children(button.map(|button| div().mt(px(23.)).child(button)))
}
