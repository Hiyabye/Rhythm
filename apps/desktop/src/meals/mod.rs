//! The 식단 page shows the dormitory menu weeks
//! mirrored from the feed (`App::meals().weeks()`, no network).
//!
//! GPUI reports an element to assistive technology only when it has an id
//! and a role, and names it only through `aria_label`, so every text the
//! page shows on its own carries both.

mod format;

use crate::a11y::RevealExt as _;
use crate::states::{self, empty_state, error_line, loading_status};
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    backend::Backend,
    clock::{wall_time, ClockFormat},
    dialog, fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, GlideTargetExt as _},
    reader::archive_error,
    settings::widgets::{segmented, Segment},
    theme::{self, radius, Palette},
};
use format::{
    footnote, heading, key_target, menu, monday, next_meal, row_label, shift, status, switched_day,
    tab_date, tab_label, unreadable, weekday, weeks, MealKind, Row, CLOSED_DAY, WEEKDAYS,
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::civil::Date;
use rhythm_core::storage::meals::{MealStatus, MealWeek, Meals};

const LOADING: &str = "식단을 불러오는 중입니다…";
/// The selection indicator gliding between the day tabs.
const DAY_GLIDE: &str = "meal-day-glide";
/// The explanation behind the page title's ⓘ (DESIGN.md's Title-Only Rule).
pub(crate) const HINT: &str = "식단은 서강대학교 공지와 함께 받아 옵니다.";
/// What 서강대학교 공지 being off means for this page, shown only then.
const NOTE: &str = "서강대학교 공지가 꺼져 있어 새 메뉴표를 받지 않습니다.";
const EMPTY_TITLE: &str = "이번 주 식단이 아직 없습니다";
const EMPTY_LINE: &str = "학사 식당 메뉴표가 올라오면 자동으로 받아 옵니다.";
const NEED_NOTICES_TITLE: &str = "서강대학교 공지를 켜야 식단을 받을 수 있습니다";
const OPEN_SETTINGS: &str = "확장 기능 설정 열기";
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
    today: Date,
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
                let today = crate::clock::day(&meals.today)
                    .ok_or_else(|| "날짜 형식이 올바르지 않습니다.".to_owned())?;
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
                    .label(OPEN_SETTINGS)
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
        let title = heading(start);
        let toolbar = div()
            .h_flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .id("meals-week")
                    .test_support()
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(title.clone())
                    .ml(px(4.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(650))
                    .tabular()
                    .child(title),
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
            None if self.notices => parts.push(a11y::reveal(
                "meals-empty",
                empty_state("meals-empty", Name::Meals, EMPTY_TITLE).line(EMPTY_LINE),
            )),
            None => parts.push(a11y::reveal(
                "meals-empty",
                empty_state("meals-empty", Name::Meals, NEED_NOTICES_TITLE).action(
                    Button::new("meals-enable-notices")
                        .primary()
                        .label(OPEN_SETTINGS)
                        .child(icon(Name::Arrow).size(px(16.)))
                        .on_click(
                            cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MealsEvent::Settings)),
                        ),
                ),
            )),
            Some(week) if week.status == MealStatus::Unreadable => parts.push(a11y::reveal(
                "meals-unreadable",
                empty_state(
                    "meals-empty",
                    Name::Warning,
                    "메뉴표를 글자로 읽지 못했습니다",
                )
                .line(unreadable(self.show_next))
                .action(self.image_button(&week.image_url, cx)),
            )),
            Some(week) => {
                parts.push(a11y::reveal(
                    "meals-day-tabs",
                    self.day_tabs(week, loaded, palette, cx),
                ));
                if let Some(day) = week.days.get(self.selected) {
                    let narrow = window.viewport_size().width < px(560.);
                    let name = tab_label(self.selected, &day.day, self.is_today(&day.day, loaded));
                    let day_menu = menu(day, week);
                    let now = crate::clock::KST
                        .to_datetime(crate::clock::utc_now())
                        .time();
                    let next = self
                        .is_today(&day.day, loaded)
                        .then(|| next_meal(day, week, now))
                        .flatten();
                    parts.push(a11y::reveal(
                        "meals-panel",
                        div()
                            .id("meal-panel")
                            .test_support()
                            .role(Role::TabPanel)
                            .aria_label(name)
                            .child(
                                div()
                                    .v_flex()
                                    .gap(px(10.))
                                    .when(day_menu.closed, |content| {
                                        content.child(
                                            a11y::label("meal-closed", CLOSED_DAY)
                                                .px(px(4.))
                                                .py(px(12.))
                                                .text_size(px(13.))
                                                .line_height(relative(1.7))
                                                .text_color(palette.secondary),
                                        )
                                    })
                                    .when(!day_menu.rows.is_empty(), |content| {
                                        content.child(
                                            div()
                                                .id("meal-rows")
                                                .role(Role::List)
                                                .aria_label("식단")
                                                .v_flex()
                                                .children(day_menu.rows.iter().enumerate().map(
                                                    |(index, _)| {
                                                        self.row(
                                                            &day_menu.rows,
                                                            index,
                                                            next,
                                                            narrow,
                                                            palette,
                                                        )
                                                    },
                                                )),
                                        )
                                    })
                                    .enter(
                                        SharedString::from(format!(
                                            "meal-day-{}-{}",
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
                        .child(states::footnote(note, palette).mt_0())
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
                    .child(
                        div()
                            .tabular()
                            .when(today, |date| date.font_weight(fonts::weight(600)))
                            .when(today && !selected, |date| date.text_color(palette.text))
                            .child(tab_date(&entry.day, today)),
                    )
                    .glide_target(DAY_GLIDE, index, selected)
            }))
    }

    fn next_tag(palette: &Palette) -> impl IntoElement {
        div()
            .flex_shrink_0()
            .text_size(px(11.))
            .font_weight(fonts::weight(650))
            .text_color(palette.accent)
            .child("다음")
    }

    fn row(
        &self,
        rows: &[Row],
        index: usize,
        next: Option<MealKind>,
        narrow: bool,
        palette: &Palette,
    ) -> impl IntoElement {
        let row = &rows[index];
        let meal = row.meal;
        let starts_group =
            row.group.is_some() && (index == 0 || rows[index - 1].group != row.group);
        let is_next = next == Some(row.kind);
        // The tag sits beside the group label once, not on every breakfast
        // option.
        let marked = is_next && (row.group.is_none() || starts_group);
        let name = match row.group {
            None => {
                let label = div()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(if is_next { 700 } else { 600 }))
                    .when(is_next, |label| label.text_color(palette.text))
                    .child(row.label)
                    .when(marked, |label| label.child(Self::next_tag(palette)));
                div()
                    .flex_shrink_0()
                    .when(!narrow, |name| name.w(px(120.)))
                    .v_flex()
                    .gap(px(2.))
                    .child(label)
                    .when_some(row.detail, |name, detail| {
                        name.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(fonts::weight(400))
                                .text_color(palette.secondary)
                                .child(detail),
                        )
                    })
            }
            Some(group) => {
                let group_label = div()
                    .w(px(56.))
                    .flex_shrink_0()
                    .h_flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(13.))
                    .font_weight(fonts::weight(if is_next { 700 } else { 600 }))
                    .when(starts_group, |cell| {
                        let cell = cell.child(group);
                        if marked {
                            cell.child(Self::next_tag(palette))
                        } else {
                            cell
                        }
                    });
                let option = div()
                    .flex_1()
                    .min_w_0()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(fonts::weight(if is_next { 600 } else { 500 }))
                            .text_color(if is_next {
                                palette.text
                            } else {
                                palette.secondary
                            })
                            .child(row.label),
                    )
                    .when_some(row.detail, |option, detail| {
                        option.child(
                            div()
                                .text_size(px(11.))
                                .font_weight(fonts::weight(400))
                                .text_color(palette.secondary)
                                .child(detail),
                        )
                    });
                div()
                    .flex_shrink_0()
                    .when(!narrow, |name| name.w(px(120.)))
                    .h_flex()
                    .items_start()
                    .child(group_label)
                    .child(option)
            }
        };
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
            .aria_label(row_label(row, self.clock, marked))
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
        // The missing-week empty state carries its own way to turn notices
        // on; the notices-off note would only repeat it there.
        let no_week_shown = match &self.result {
            Some(Ok(loaded)) => {
                let (current, next) = weeks(&loaded.meals, loaded.today);
                (if self.show_next { next } else { current }).is_none()
            }
            _ => false,
        };
        let show_note = !self.notices && !no_week_shown;
        // Every part is scrolled into view as keyboard focus reaches it.
        let mut page = div()
            .v_flex()
            .gap(px(14.))
            .when(show_note, |page| {
                page.section("meals-notice-note", self.note(palette, cx))
            })
            .when_some(error, |page, error| {
                page.section(
                    "meals-error",
                    error_line("meals-error", error, None, palette),
                )
            });
        match &self.result {
            None => {
                page = page.section(
                    "meals-loading",
                    loading_status("meals-loading", LOADING, palette),
                )
            }
            Some(Err(_)) => {}
            Some(Ok(loaded)) => page = page.children(self.loaded(loaded, entrance, window, cx)),
        }
        page
    }
}
