use super::{
    first_free_scroll, fit_zoom, layout_issue, legend, mark, seat_at, summary, valid_layout,
    SeatMark, SeatPositions, ViewState, Zoom, MAX_EXTENT, MAX_SEATS,
};
use gpui_kit::{point, px, size};
use rhythm_core::studium::model::{SeatData, SeatLayout, SeatPoint};
use std::collections::HashSet;

fn layout() -> SeatLayout {
    SeatLayout {
        width: 20_000,
        height: 40_000,
        points: vec![
            SeatPoint {
                number: 1,
                x: 0,
                y: 0,
            },
            SeatPoint {
                number: 2,
                x: 20_000,
                y: 40_000,
            },
            SeatPoint {
                number: 3,
                x: 10_500,
                y: 15_500,
            },
        ],
    }
}

fn observation() -> SeatData {
    SeatData {
        total: 3,
        used: 2,
        remaining: 1,
        source_time: "2026-11-28T16:02:03Z".into(),
        seat_numbers: Some(vec![1]),
        source_url: String::new(),
        layout: Some(layout()),
        layout_error: None,
    }
}

#[test]
fn valid_layout_requires_bounded_dimensions_and_exactly_one_point_per_seat() {
    assert!(valid_layout(&layout(), 3));
    for total in [0, MAX_SEATS + 1, 2, 4] {
        assert!(!valid_layout(&layout(), total), "total {total}");
    }
    for extent in [0, MAX_EXTENT + 1] {
        assert!(!valid_layout(
            &SeatLayout {
                width: extent,
                ..layout()
            },
            3
        ));
        assert!(!valid_layout(
            &SeatLayout {
                height: extent,
                ..layout()
            },
            3
        ));
    }
    let max = SeatLayout {
        width: MAX_EXTENT,
        height: MAX_EXTENT,
        points: (1..=MAX_SEATS)
            .map(|number| {
                let coordinate = match number {
                    1 => 0,
                    MAX_SEATS => MAX_EXTENT,
                    _ => number,
                };
                SeatPoint {
                    number,
                    x: coordinate,
                    y: coordinate,
                }
            })
            .collect(),
    };
    assert!(valid_layout(&max, MAX_SEATS));
}

#[test]
fn valid_layout_rejects_invalid_numbers_coordinates_and_duplicates() {
    for (index, replacement) in [
        (
            2,
            SeatPoint {
                number: 1,
                x: 10_500,
                y: 15_500,
            },
        ),
        (
            2,
            SeatPoint {
                number: 3,
                x: 0,
                y: 0,
            },
        ),
        (
            2,
            SeatPoint {
                number: 0,
                x: 10_500,
                y: 15_500,
            },
        ),
        (
            2,
            SeatPoint {
                number: 4,
                x: 10_500,
                y: 15_500,
            },
        ),
        (
            2,
            SeatPoint {
                number: 3,
                x: 20_001,
                y: 15_500,
            },
        ),
        (
            2,
            SeatPoint {
                number: 3,
                x: 10_500,
                y: 40_001,
            },
        ),
        // Each missing edge is independently invalid.
        (
            0,
            SeatPoint {
                number: 1,
                x: 1,
                y: 0,
            },
        ),
        (
            0,
            SeatPoint {
                number: 1,
                x: 0,
                y: 1,
            },
        ),
        (
            1,
            SeatPoint {
                number: 2,
                x: 19_999,
                y: 40_000,
            },
        ),
        (
            1,
            SeatPoint {
                number: 2,
                x: 20_000,
                y: 39_999,
            },
        ),
    ] {
        let mut layout = layout();
        layout.points[index] = replacement.clone();
        assert!(!valid_layout(&layout, 3), "{replacement:?}");
    }
}

#[test]
fn layout_issue_prefers_the_source_error_then_numbers_then_geometry() {
    let mut data = observation();
    assert_eq!(layout_issue(&data), None);
    data.layout_error = Some("원본 오류".into());
    data.seat_numbers = None;
    data.layout = None;
    assert_eq!(layout_issue(&data), Some("원본 오류"));
    data.layout_error = Some(String::new());
    assert_eq!(
        layout_issue(&data),
        Some("좌석 번호와 위치를 확인하지 못했습니다. 빈 좌석 수만 참고해 주세요.")
    );
    data.seat_numbers = Some(Vec::new());
    assert_eq!(
        layout_issue(&data),
        Some("이 확인 결과에는 좌석 위치 정보가 없습니다. 번호 목록을 이용해 주세요.")
    );
    data.layout = Some(SeatLayout {
        width: 0,
        ..layout()
    });
    assert_eq!(
        layout_issue(&data),
        Some("좌석 위치를 확인하지 못했습니다. 번호 목록을 이용해 주세요.")
    );
}

#[test]
fn summary_and_legend_follow_search_and_freshness() {
    let data = observation();
    assert_eq!(
        summary(&data, "열람실", None, false),
        "열람실 · 전체 3석 · 빈 좌석 1석 · 사용 중 2석"
    );
    assert_eq!(
        summary(&data, "열람실", Some(true), false),
        "열람실 · 전체 3석 · 빈 좌석 1석 · 사용 중 2석 · 검색 결과 1개"
    );
    assert_eq!(
        summary(&data, "열람실", Some(false), true),
        "열람실 · 전체 3석 · 빈 좌석 1석 · 사용 중 2석 · 검색 결과 0개 · 이전 확인 기준"
    );
    assert_eq!(
        summary(&data, "열람실", None, true),
        "열람실 · 전체 3석 · 빈 좌석 1석 · 사용 중 2석 · 이전 확인 기준"
    );
    assert_eq!(legend(false), ["○ 빈 좌석", "× 사용 중", "★ 선호 좌석"]);
    assert_eq!(
        legend(true),
        [
            "○ 빈 좌석",
            "× 사용 중",
            "★ 선호 좌석",
            "밑줄 검색한 빈 좌석"
        ]
    );
}

#[test]
fn zoom_steps_stop_at_both_bounds() {
    let mut zoom = Zoom::default();
    for expected in [75, 50, 50] {
        zoom.step(false);
        assert_eq!(zoom, Zoom(expected));
    }
    for expected in [75, 100, 125, 150, 175, 200, 200] {
        zoom.step(true);
        assert_eq!(zoom, Zoom(expected));
    }
}

#[test]
fn only_a_new_identity_or_issue_requests_a_scroll_reset() {
    let mut view = ViewState::default();
    let identity = || Some("1:7:source:checked".into());
    assert!(view.sync(identity(), false));
    assert!(!view.open);
    view.open = true;
    view.zoom.step(true);
    assert!(!view.sync(identity(), false));
    assert!(view.open);
    assert_eq!(view.zoom, Zoom(125));
    assert!(view.sync(identity(), true));
    assert!(!view.open);
    assert_eq!(view.zoom, Zoom(125));

    for next in [
        "2:7:source:checked",
        "1:8:source:checked",
        "1:7:new-source:checked",
        "1:7:source:received",
    ] {
        view.sync(identity(), false);
        view.open = true;
        view.zoom.step(true);
        assert!(view.sync(Some(next.into()), false), "{next}");
        assert!(!view.open);
        assert_eq!(view.zoom, Zoom(100));
    }
}

#[test]
fn marks_show_state_independent_of_color_and_only_underline_empty_matches() {
    let available = HashSet::from([1, 3]);
    let preferred = HashSet::from([2, 3]);
    assert_eq!(
        mark(1, &available, &preferred, None),
        SeatMark {
            marker: "○",
            star: false,
            underline: false
        }
    );
    assert_eq!(
        mark(2, &available, &preferred, Some(2)),
        SeatMark {
            marker: "×",
            star: true,
            underline: false
        }
    );
    assert_eq!(
        mark(3, &available, &preferred, Some(3)),
        SeatMark {
            marker: "○",
            star: true,
            underline: true
        }
    );
    assert_eq!(
        mark(4, &available, &preferred, Some(1)),
        SeatMark {
            marker: "×",
            star: false,
            underline: false
        }
    );
}

#[test]
fn canvas_and_anchors_scale_with_zoom() {
    let layout = layout();
    for (zoom, canvas, marker, number, star) in [
        (
            50,
            (34., 44.),
            (17.25, 19.75),
            (17.25, 26.25),
            (22.75, 16.75),
        ),
        (100, (68., 88.), (34.5, 39.5), (34.5, 52.5), (45.5, 33.5)),
        (200, (136., 176.), (69., 79.), (69., 105.), (91., 67.)),
    ] {
        let p = |(x, y)| point(px(x), px(y));
        let zoom = Zoom(zoom);
        assert_eq!(zoom.size(&layout), size(px(canvas.0), px(canvas.1)));
        assert_eq!(
            zoom.positions(&layout.points[2]),
            SeatPositions {
                marker: p(marker),
                number: p(number),
                star: p(star)
            }
        );
    }
}

#[gpui_kit::test]
fn arrow_keys_pan_the_viewport_and_repeat_reset_keeps_keyboard_focus(
    cx: &mut gpui_kit::TestAppContext,
) {
    use super::{MapInput, SeatMap};
    use gpui_kit::{
        test::TestWindowExt as _, AppContext as _, Bounds, Role, WindowBounds, WindowOptions,
    };
    use rhythm_core::studium::model::{RoomState, RoomStatus};

    let opening = cx.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::set("light".into(), cx);
        crate::fonts::register(cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(560.), px(650.)),
                    cx,
                ))),
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(SeatMap::new),
        )
    });
    cx.run_until_parked();
    let (handle, entity) = crate::ui_test::ready(opening).unwrap();
    cx.update_window(handle, |_, window, cx| {
        window.activate_window();
        let mut data = observation();
        let layout = data.layout.as_mut().unwrap();
        layout.width *= 40;
        layout.height *= 20;
        for point in &mut layout.points {
            point.x *= 40;
            point.y *= 20;
        }
        let result = RoomState {
            room_id: "5".into(),
            status: RoomStatus::Ready,
            result: Some(data),
            error: None,
            checked_at: None,
        };
        entity.update(cx, |map, cx| {
            map.sync(
                MapInput {
                    room_id: "5",
                    room_label: "로욜라 인벤툼 II",
                    job_id: Some(1),
                    result: Some(&result),
                    favorites: &[],
                    search: None,
                    now: jiff::Timestamp::now(),
                },
                window,
                cx,
            );
        });
        window.render_frame(cx);
        assert_eq!(window.find("studium-map-toggle").expanded(), Some(false));
        let toggle = entity.read(cx).toggle_focus.clone();
        toggle.focus(window, cx);
        window.press("enter", cx);
        window.render_frame(cx);
        assert_eq!(window.find("studium-map-toggle").expanded(), Some(true));
        // Opening fits the whole room in the viewport, clamped to 50–100%.
        assert_eq!(
            window.find("studium-map-zoom").label(),
            Some("배치도 확대 비율 50%"),
        );
        let zoom_in = entity.read(cx).zoom_in_focus.clone();
        zoom_in.focus(window, cx);
        for expected in [
            "배치도 확대 비율 75%",
            "배치도 확대 비율 100%",
            "배치도 확대 비율 125%",
        ] {
            window.render_frame(cx);
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(window.find("studium-map-zoom").label(), Some(expected));
        }
        for iteration in 0..2 {
            if iteration > 0 {
                // The reset returns to the fit zoom (50% here), where the
                // canvas is no wider than the viewport; zoom in again so
                // both axes can pan.
                let zoom_in = entity.read(cx).zoom_in_focus.clone();
                zoom_in.focus(window, cx);
                for _ in 0..3 {
                    window.render_frame(cx);
                    window.press("enter", cx);
                    window.render_frame(cx);
                }
                assert_eq!(
                    window.find("studium-map-zoom").label(),
                    Some("배치도 확대 비율 125%"),
                );
            }
            let viewport = entity.read(cx).viewport_focus.clone();
            viewport.focus(window, cx);
            window.render_frame(cx);
            window.press("right", cx);
            window.press("down", cx);
            window.render_frame(cx);
            // The viewport scrolls one painted canvas, so no accessibility
            // node carries the position, and the clamp needs the laid-out
            // `max_offset`. This focused map test reads the handle instead.
            let offset = entity.read(cx).scroll.offset();
            assert!(
                offset.x < px(0.),
                "Right pans the map horizontally: offset {offset:?}"
            );
            assert!(
                offset.y < px(0.),
                "Down pans the map vertically: offset {offset:?}"
            );
            let viewport = window.find("studium-map-viewport");
            assert_eq!(viewport.role(), Some(Role::Region));
            assert_eq!(viewport.focused(), Some(true));
            window.press("shift-tab", cx);
            window.render_frame(cx);
            assert_eq!(window.find("studium-map-reset").focused(), Some(true));
            window.press("enter", cx);
            window.render_frame(cx);
            assert_eq!(entity.read(cx).scroll.offset(), point(px(0.), px(0.)));
            assert_eq!(
                window.find("studium-map-zoom").label(),
                Some("배치도 확대 비율 50%"),
            );
            assert_eq!(window.find("studium-map-reset").focused(), Some(true));
        }
    })
    .unwrap();
}

#[test]
fn a_click_picks_the_nearest_seat_within_reach_at_any_zoom() {
    let layout = layout();
    let at = |zoom: u16, x: f32, y: f32| seat_at(&layout, Zoom(zoom), point(px(x), px(y)));
    // Seat 1's marker is at the 24 px padding and its number 13 px below:
    // the middle of the two picks it, and so does its marker.
    assert_eq!(at(100, 24., 30.5), Some(1));
    assert_eq!(at(100, 24., 24.), Some(1));
    // Seat 3 sits at (34.5, 39.5): a point between 1 and 3 goes to the nearer.
    assert_eq!(at(100, 32., 40.), Some(3));
    // Out of reach of every seat.
    assert_eq!(at(100, 24., 60.), None);
    assert_eq!(at(100, 200., 200.), None);
    // At 200% every distance doubles, reach included.
    assert_eq!(at(200, 48., 61.), Some(1));
    assert_eq!(at(200, 48., 140.), None);
}

#[test]
fn opening_the_map_fits_the_room_and_shows_the_first_free_seat() {
    let layout = layout();
    // The whole room fits: 68 x 88 source-scaled pixels.
    assert_eq!(fit_zoom(&layout, 100., 100.), Zoom(100));
    // A smaller viewport shrinks it, never past 50%.
    assert_eq!(fit_zoom(&layout, 60., 100.), Zoom(88));
    assert_eq!(fit_zoom(&layout, 34., 44.), Zoom(50));
    assert_eq!(fit_zoom(&layout, 10., 10.), Zoom(50));
    // A room smaller than its source size never grows past 100%.
    assert_eq!(fit_zoom(&layout, 1000., 1000.), Zoom(100));

    // Seat 1 is free at (24, 30.5) on the 68 x 88 canvas. In a small
    // viewport the first free seat is scrolled to the middle, clamped to
    // the canvas; with no free seat the top left stays.
    let first = HashSet::from([1]);
    let offset = first_free_scroll(&layout, &first, Zoom(100), 40., 40.);
    assert_eq!(offset, point(px(-4.), px(-10.5)));
    let third = HashSet::from([3]);
    let offset = first_free_scroll(&layout, &third, Zoom(100), 40., 40.);
    assert_eq!(offset, point(px(-14.5), px(-26.)));
    assert_eq!(
        first_free_scroll(&layout, &HashSet::new(), Zoom(100), 40., 40.),
        point(px(0.), px(0.))
    );
    // A viewport larger than the canvas clamps to the top left.
    assert_eq!(
        first_free_scroll(&layout, &first, Zoom(100), 400., 400.),
        point(px(0.), px(0.))
    );
}
