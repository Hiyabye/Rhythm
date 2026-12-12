//! Draws only the validated, normalized geometry in a Studium observation.

use super::{
    model::stale,
    view::{actions, button, heading, help, status, validation, warning},
};
use crate::a11y::{Press as _, RevealExt as _};
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    clock::{self, ClockFormat},
    fonts,
    theme::{self, radius},
};
use chrono::{DateTime, FixedOffset, Utc};
use gpui_kit::{base::Disableable as _, component::StyledExt as _, prelude::FluentBuilder as _, *};
use rhythm_core::studium::model::{RoomState, SeatData, SeatLayout, SeatPoint};
use std::{cell::Cell, collections::HashSet, rc::Rc};

const MAX_SEATS: u32 = 311;
const MAX_EXTENT: u32 = 8_192_000;
const PADDING: f32 = 24.;
const MIN_ZOOM: u16 = 50;
const MAX_ZOOM: u16 = 200;
const ZOOM_STEP: u16 = 25;
const DEFAULT_ZOOM: u16 = 100;

const MAP_HELP: &str = "번호의 상대 위치만 보여 줍니다. 실제 좌석 크기나 모양, 벽, 문은 나타내지 않습니다. 번호 목록도 함께 볼 수 있습니다.";
const SCROLL_HELP: &str =
    "배치도를 선택하고 방향키나 스크롤로 이동합니다. 좌석을 누르면 선호 좌석 번호에 넣거나 뺍니다. 확대, 이동, 검색은 새로 조회하지 않습니다.";
/// How far from a seat's marker-and-number centre a click still picks it,
/// in source pixels.
const HIT_RADIUS: f32 = 16.;

#[derive(Default)]
struct ViewState {
    identity: Option<String>,
    open: bool,
    zoom: Zoom,
}

impl ViewState {
    /// Returns whether the viewport must discard its current scroll offset.
    fn sync(&mut self, identity: Option<String>, issue: bool) -> bool {
        let changed = self.identity != identity;
        if changed {
            self.identity = identity;
            self.zoom = Zoom::default();
        }
        let was_open = self.open;
        if changed || issue {
            self.open = false;
        }
        changed || (was_open && !self.open)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Zoom(u16);

impl Default for Zoom {
    fn default() -> Self {
        Self(DEFAULT_ZOOM)
    }
}

impl Zoom {
    fn step(&mut self, increase: bool) {
        self.0 = if increase {
            (self.0 + ZOOM_STEP).min(MAX_ZOOM)
        } else {
            (self.0 - ZOOM_STEP).max(MIN_ZOOM)
        };
    }

    fn apply(self, source_px: f32) -> Pixels {
        px(source_px * f32::from(self.0) / 100.)
    }

    fn size(self, layout: &SeatLayout) -> Size<Pixels> {
        size(
            self.apply(source_px(layout.width) + 2. * PADDING),
            self.apply(source_px(layout.height) + 2. * PADDING),
        )
    }

    fn positions(self, seat: &SeatPoint) -> SeatPositions {
        let x = PADDING + source_px(seat.x);
        let y = PADDING + source_px(seat.y);
        SeatPositions {
            marker: point(self.apply(x), self.apply(y)),
            number: point(self.apply(x), self.apply(y + 13.)),
            star: point(self.apply(x + 11.), self.apply(y - 6.)),
        }
    }
}

/// The seat a click at `local` (canvas coordinates) lands on: the nearest
/// one whose marker and number lie within reach.
fn seat_at(layout: &SeatLayout, zoom: Zoom, local: Point<Pixels>) -> Option<u32> {
    let reach = f32::from(zoom.apply(HIT_RADIUS));
    layout
        .points
        .iter()
        .map(|seat| {
            let positions = zoom.positions(seat);
            let dx = f32::from(positions.marker.x - local.x);
            let dy = f32::from((positions.marker.y + positions.number.y) / 2. - local.y);
            (seat.number, dx.hypot(dy))
        })
        .filter(|(_, distance)| *distance <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(number, _)| number)
}

fn source_px(value: u32) -> f32 {
    value as f32 / 1000.
}

#[derive(Debug, PartialEq)]
struct SeatPositions {
    marker: Point<Pixels>,
    number: Point<Pixels>,
    star: Point<Pixels>,
}

fn valid_layout(layout: &SeatLayout, total: u32) -> bool {
    if !(1..=MAX_SEATS).contains(&total)
        || !(1..=MAX_EXTENT).contains(&layout.width)
        || !(1..=MAX_EXTENT).contains(&layout.height)
        || layout.points.len() != total as usize
    {
        return false;
    }
    let mut numbers = HashSet::with_capacity(layout.points.len());
    let mut positions = HashSet::with_capacity(layout.points.len());
    let (mut left, mut top) = (layout.width, layout.height);
    let (mut right, mut bottom) = (0, 0);
    for point in &layout.points {
        if !(1..=total).contains(&point.number)
            || !numbers.insert(point.number)
            || point.x > layout.width
            || point.y > layout.height
            || !positions.insert((point.x, point.y))
        {
            return false;
        }
        left = left.min(point.x);
        top = top.min(point.y);
        right = right.max(point.x);
        bottom = bottom.max(point.y);
    }
    left == 0 && top == 0 && right == layout.width && bottom == layout.height
}

fn layout_issue(data: &SeatData) -> Option<&str> {
    if let Some(error) = data
        .layout_error
        .as_deref()
        .filter(|error| !error.is_empty())
    {
        return Some(error);
    }
    if data.seat_numbers.is_none() {
        return Some("좌석 번호와 위치를 확인하지 못했습니다. 빈 좌석 수만 참고해 주세요.");
    }
    let Some(layout) = &data.layout else {
        return Some("이 조회에는 좌석 위치 정보가 없습니다. 번호 목록을 이용해 주세요.");
    };
    (!valid_layout(layout, data.total))
        .then_some("좌석 위치를 확인하지 못했습니다. 번호 목록을 이용해 주세요.")
}

fn summary(data: &SeatData, room: &str, matches: Option<bool>, stale: bool) -> String {
    let mut line = format!(
        "{room} · 전체 {}석 · 빈 좌석 {}석 · 사용 중 {}석",
        data.total, data.remaining, data.used
    );
    if let Some(matches) = matches {
        line.push_str(if matches {
            " · 검색 결과 1개"
        } else {
            " · 검색 결과 0개"
        });
    }
    if stale {
        line.push_str(" · 이전 조회 기준");
    }
    line
}

fn legend(search: bool) -> &'static [&'static str] {
    let labels = &[
        "○ 빈 좌석",
        "× 사용 중",
        "★ 선호 설정",
        "밑줄 검색한 빈 좌석",
    ];
    &labels[..if search { 4 } else { 3 }]
}

fn source_clock(value: &str, format: ClockFormat) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(value) else {
        return "확인 불가".into();
    };
    let seoul = at.with_timezone(&FixedOffset::east_opt(9 * 3600).unwrap());
    format!(
        "{} {}",
        seoul.format("%-m. %-d."),
        clock::time(seoul.time(), true, format)
    )
}

#[derive(Debug, PartialEq, Eq)]
struct SeatMark {
    marker: &'static str,
    star: bool,
    underline: bool,
}

fn mark(
    number: u32,
    available: &HashSet<u32>,
    preferred: &HashSet<u32>,
    search: Option<u32>,
) -> SeatMark {
    let empty = available.contains(&number);
    SeatMark {
        marker: if empty { "○" } else { "×" },
        star: preferred.contains(&number),
        underline: empty && search == Some(number),
    }
}

struct Observation {
    data: SeatData,
    issue: Option<SharedString>,
    available: HashSet<u32>,
}

impl Observation {
    fn new(data: &SeatData) -> Self {
        Self {
            data: data.clone(),
            issue: layout_issue(data).map(|issue| SharedString::from(issue.to_owned())),
            available: data.seat_numbers.iter().flatten().copied().collect(),
        }
    }
}

/// A seat clicked on the map, for the page's 선호 좌석 번호 draft.
pub(super) struct ToggleSeat(pub u32);

impl EventEmitter<ToggleSeat> for SeatMap {}

pub(super) struct SeatMap {
    view: ViewState,
    /// The canvas as last painted, for reading a click's seat.
    canvas: Rc<Cell<Option<Bounds<Pixels>>>>,
    observation: Option<Observation>,
    room: &'static str,
    favorites: Vec<u32>,
    preferred: HashSet<u32>,
    search: Option<u32>,
    stale: bool,
    clock: ClockFormat,
    drawing: Option<Rc<Drawing>>,
    scroll: ScrollHandle,
    pub(super) room_heading: FocusHandle,
    toggle_focus: FocusHandle,
    content_focus: FocusHandle,
    zoom_out_focus: FocusHandle,
    zoom_in_focus: FocusHandle,
    reset_focus: FocusHandle,
    viewport_focus: FocusHandle,
}

pub(super) struct MapInput<'a> {
    pub room_id: &'a str,
    pub room_label: &'static str,
    pub job_id: Option<u64>,
    pub result: Option<&'a RoomState>,
    pub favorites: &'a [u32],
    pub search: Option<u32>,
    pub now: DateTime<Utc>,
    pub clock: ClockFormat,
}

impl SeatMap {
    pub(super) fn new(cx: &mut Context<Self>) -> Self {
        Self {
            view: ViewState::default(),
            canvas: Rc::default(),
            observation: None,
            room: "열람실",
            favorites: Vec::new(),
            preferred: HashSet::new(),
            search: None,
            stale: false,
            clock: ClockFormat::Twelve,
            drawing: None,
            scroll: ScrollHandle::new(),
            room_heading: cx.focus_handle(),
            toggle_focus: cx.focus_handle(),
            content_focus: cx.focus_handle(),
            zoom_out_focus: cx.focus_handle(),
            zoom_in_focus: cx.focus_handle(),
            reset_focus: cx.focus_handle().tab_stop(true),
            viewport_focus: cx.focus_handle().tab_stop(true),
        }
    }

    pub(super) fn sync(
        &mut self,
        input: MapInput<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = input
            .result
            .and_then(|state| state.result.as_ref().map(|data| (state, data)));
        let data = result.map(|(_, data)| data);
        let data_changed = data
            != self
                .observation
                .as_ref()
                .map(|observation| &observation.data);
        let appearance_changed =
            data_changed || input.favorites != self.favorites || input.search != self.search;
        if data_changed {
            self.observation = data.map(Observation::new);
        }
        if input.favorites != self.favorites {
            self.favorites.clear();
            self.favorites.extend_from_slice(input.favorites);
            self.preferred.clear();
            self.preferred.extend(input.favorites.iter().copied());
        }
        if appearance_changed {
            self.drawing = None;
        }
        let is_stale = data.is_some_and(|data| stale(&data.source_time, input.now));
        let text_changed =
            self.stale != is_stale || self.clock != input.clock || self.room != input.room_label;
        self.room = input.room_label;
        self.search = input.search;
        self.stale = is_stale;
        self.clock = input.clock;
        let identity = result.map(|(state, data)| {
            format!(
                "{}:{}:{}:{}",
                input.room_id,
                input.job_id.unwrap_or(0),
                data.source_time,
                state.checked_at.as_deref().unwrap_or("")
            )
        });
        let usable = self
            .observation
            .as_ref()
            .is_some_and(|observation| observation.issue.is_none());
        let reset_scroll = self.view.sync(identity, !usable);
        if reset_scroll {
            self.scroll = ScrollHandle::new();
        }
        if window.is_window_active()
            && ((reset_scroll && self.content_focus.contains_focused(window, cx))
                || (!usable && self.toggle_focus.is_focused(window)))
        {
            if usable {
                a11y::focus(&self.toggle_focus, window, cx);
            } else {
                a11y::focus(&self.room_heading, window, cx);
            }
        }
        if reset_scroll || appearance_changed || text_changed {
            cx.notify();
        }
    }

    fn click(&mut self, event: &ClickEvent, cx: &mut Context<Self>) {
        let (Some(position), Some(bounds)) = (event.mouse_position(), self.canvas.get()) else {
            return;
        };
        let Some(layout) = self
            .observation
            .as_ref()
            .filter(|observation| observation.issue.is_none())
            .and_then(|observation| observation.data.layout.as_ref())
        else {
            return;
        };
        if let Some(number) = seat_at(layout, self.view.zoom, position - bounds.origin) {
            cx.emit(ToggleSeat(number));
        }
    }

    fn scroll_key(&self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let step = px(40.);
        let delta = match event.keystroke.key.as_str() {
            "left" => point(step, px(0.)),
            "right" => point(-step, px(0.)),
            "up" => point(px(0.), step),
            "down" => point(px(0.), -step),
            _ => return,
        };
        let next = self.scroll.offset() + delta;
        let max = self.scroll.max_offset();
        self.scroll.set_offset(point(
            next.x.clamp(-max.x, px(0.)),
            next.y.clamp(-max.y, px(0.)),
        ));
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for SeatMap {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let Some(observation) = &self.observation else {
            return div();
        };
        let issue = observation.issue.clone();
        let open = self.view.open && issue.is_none();
        // Every line (the toggle, the controls, the viewport) is scrolled
        // into view as keyboard focus reaches it.
        let mut map = div()
            .min_w_0()
            .v_flex()
            .gap(px(10.))
            .py(px(14.))
            .border_t_1()
            .border_b_1()
            .border_color(palette.line)
            .section(
                "studium-map-header",
                actions()
                    .justify_between()
                    .child(heading("studium-map-title", "좌석 배치도", 13.))
                    .child(
                        button(
                            "studium-map-toggle",
                            if open {
                                "좌석 배치도 닫기"
                            } else {
                                "좌석 배치도 열기"
                            },
                        )
                        .aria_expanded(open)
                        .track_focus(&self.toggle_focus.clone().tab_stop(issue.is_none()))
                        .disabled(issue.is_some())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.view.open = !this.view.open;
                            if !this.view.open {
                                this.scroll = ScrollHandle::new();
                            }
                            cx.notify();
                        })),
                    ),
            );
        if let Some(issue) = issue {
            return map.section(
                "studium-map-issue",
                validation("studium-map-issue", issue, &palette),
            );
        }
        if !open {
            return map;
        }
        let data = &observation.data;
        let layout = data
            .layout
            .as_ref()
            .expect("open maps have a validated layout");
        let zoom = self.view.zoom;
        let colors = [palette.accent, palette.secondary, palette.text];
        if self
            .drawing
            .as_ref()
            .is_none_or(|drawing| drawing.zoom != zoom || drawing.colors != colors)
        {
            self.drawing = Some(Rc::new(Drawing::new(
                layout,
                observation,
                &self.preferred,
                self.search,
                zoom,
                colors,
                window,
            )));
        }
        let drawing = self.drawing.as_ref().unwrap().clone();
        let size = zoom.size(layout);
        let painted = self.canvas.clone();
        let summary = summary(
            data,
            self.room,
            self.search
                .map(|number| observation.available.contains(&number)),
            self.stale,
        );
        let labels = legend(self.search.is_some());
        map = map.section(
            "studium-map-content",
            div()
                .id("studium-map-content")
                .track_focus(&self.content_focus)
                .v_flex()
                .gap(px(10.))
                .child(
                    status("studium-map-summary", summary.clone(), &palette)
                        .text_color(palette.text),
                )
                .child(
                    help(
                        format!(
                            "원본 기준 시각 · 한국시간: {}",
                            source_clock(&data.source_time, self.clock)
                        ),
                        &palette,
                    )
                    .tabular(),
                )
                .when(self.stale, |content| {
                    content.child(warning(
                        "studium-map-stale",
                        "이전 조회의 위치와 상태입니다. 현재 빈자리 여부는 확인되지 않았습니다.",
                        &palette,
                    ))
                })
                .child(help(MAP_HELP, &palette))
                .child(
                    actions()
                        .id("studium-map-legend")
                        .role(Role::List)
                        .aria_label("배치도 기호")
                        .gap(px(14.))
                        .text_size(px(12.))
                        .children(labels.iter().enumerate().map(|(index, &label)| {
                            let item = div()
                                .id(("studium-map-symbol", index))
                                .role(Role::ListItem)
                                .aria_label(label);
                            if let Some(rest) = label.strip_prefix("밑줄") {
                                let mut example =
                                    div().font_weight(fonts::weight(750)).child("밑줄");
                                example.text_style().underline = Some(UnderlineStyle {
                                    thickness: px(2.),
                                    ..Default::default()
                                });
                                item.h_flex()
                                    .gap(px(3.))
                                    .child(example)
                                    .child(rest.trim_start())
                            } else {
                                item.child(label)
                            }
                        })),
                )
                .child(
                    actions()
                        .id("studium-map-controls")
                        .role(Role::Group)
                        .aria_label("배치도 보기 조절")
                        .child(
                            button("studium-map-zoom-out", "배치도 축소")
                                .track_focus(
                                    &self.zoom_out_focus.clone().tab_stop(zoom.0 > MIN_ZOOM),
                                )
                                .disabled(zoom.0 == MIN_ZOOM)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.zoom.step(false);
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("studium-map-zoom")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(format!("배치도 확대 비율 {}%", zoom.0))
                                .min_w(px(40.))
                                .text_center()
                                .text_size(px(12.))
                                .tabular()
                                .child(format!("{}%", zoom.0)),
                        )
                        .child(
                            button("studium-map-zoom-in", "배치도 확대")
                                .track_focus(
                                    &self.zoom_in_focus.clone().tab_stop(zoom.0 < MAX_ZOOM),
                                )
                                .disabled(zoom.0 == MAX_ZOOM)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.zoom.step(true);
                                    cx.notify();
                                })),
                        )
                        .child(
                            button("studium-map-reset", "배치도 보기 초기화")
                                .track_focus(&self.reset_focus)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.view.zoom = Zoom::default();
                                    this.scroll = ScrollHandle::new();
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    div()
                        .id("studium-map-viewport")
                        .test_support()
                        .role(Role::Region)
                        .aria_label(format!("{} 좌석 배치도 · 방향키로 이동", self.room))
                        .aria_description(format!("{summary}. {}. {MAP_HELP}", labels.join(", ")))
                        .track_focus(&self.viewport_focus)
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            this.scroll_key(event, cx)
                        }))
                        // Only a pointer picks a seat; Enter, Space and a
                        // screen reader's press carry no position, and the
                        // 선호 좌석 번호 field is their way to pick.
                        .on_press({
                            let view = cx.entity().downgrade();
                            move |event, _, cx| {
                                let _ = view.update(cx, |this, cx| this.click(event, cx));
                            }
                        })
                        .min_w_0()
                        .w_full()
                        .max_h(px(420.))
                        .overflow_scroll()
                        .track_scroll(&self.scroll)
                        .border_1()
                        .border_color(palette.line_strong)
                        .rounded(radius::ROW)
                        .bg(palette.field)
                        .focus_visible(move |style| style.border_color(palette.accent))
                        .child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, (), window, cx| {
                                    painted.set(Some(bounds));
                                    drawing.paint(bounds, window, cx)
                                },
                            )
                            .flex_none()
                            .w(size.width)
                            .h(size.height),
                        ),
                )
                .child(help(SCROLL_HELP, &palette)),
        );
        map
    }
}

/// The scroll region lays out one fixed-size canvas. Shaped text and scaled
/// positions are shared across wheel frames and only visible seats are painted.
struct Drawing {
    zoom: Zoom,
    colors: [Rgba; 3],
    empty: ShapedLine,
    occupied: ShapedLine,
    favorite: ShapedLine,
    seats: Vec<DrawnSeat>,
}

struct DrawnSeat {
    positions: SeatPositions,
    empty: bool,
    star: bool,
    number: ShapedLine,
}

impl Drawing {
    fn new(
        layout: &SeatLayout,
        observation: &Observation,
        preferred: &HashSet<u32>,
        search: Option<u32>,
        zoom: Zoom,
        colors: [Rgba; 3],
        window: &Window,
    ) -> Self {
        let [accent, secondary, text] = colors;
        let shape =
            |value: SharedString, font_size, weight, color: Rgba, number, underline: bool| {
                let mut font = font(fonts::FAMILY);
                font.weight = fonts::weight(weight);
                if number {
                    font.features = theme::text::tabular();
                }
                let run = TextRun {
                    len: value.len(),
                    font,
                    color: color.into(),
                    underline: underline.then(|| UnderlineStyle {
                        thickness: zoom.apply(2.),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                window
                    .text_system()
                    .shape_line(value, zoom.apply(font_size), &[run], None)
            };
        let seats = layout
            .points
            .iter()
            .map(|seat| {
                let mark = mark(seat.number, &observation.available, preferred, search);
                let empty = mark.marker == "○";
                DrawnSeat {
                    positions: zoom.positions(seat),
                    empty,
                    star: mark.star,
                    number: shape(
                        seat.number.to_string().into(),
                        10.,
                        if mark.underline { 750 } else { 500 },
                        if empty { accent } else { secondary },
                        true,
                        mark.underline,
                    ),
                }
            })
            .collect();
        Self {
            zoom,
            colors,
            seats,
            empty: shape("○".into(), 16., 650, accent, false, false),
            occupied: shape("×".into(), 16., 650, secondary, false, false),
            favorite: shape("★".into(), 9., 400, text, false, false),
        }
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let visible = window.content_mask().bounds;
        let margin = self.zoom.apply(PADDING);
        for seat in &self.seats {
            let center = bounds.origin + seat.positions.marker;
            if center.x < visible.left() - margin
                || center.x > visible.right() + margin
                || center.y < visible.top() - margin
                || center.y > visible.bottom() + margin
            {
                continue;
            }
            let marker = if seat.empty {
                &self.empty
            } else {
                &self.occupied
            };
            paint_text(
                marker,
                center,
                // SVG `dominant-baseline: central`; GPUI's descent is positive.
                (marker.ascent + marker.descent) / 2.,
                window,
                cx,
            );
            paint_text(
                &seat.number,
                bounds.origin + seat.positions.number,
                seat.number.ascent,
                window,
                cx,
            );
            if seat.star {
                paint_text(
                    &self.favorite,
                    bounds.origin + seat.positions.star,
                    self.favorite.ascent,
                    window,
                    cx,
                );
            }
        }
    }
}

fn paint_text(
    line: &ShapedLine,
    anchor: Point<Pixels>,
    top_offset: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    let origin = anchor - point(line.width() / 2., top_offset);
    let _ = line.paint(
        origin,
        line.ascent + line.descent,
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

#[cfg(test)]
mod tests;
