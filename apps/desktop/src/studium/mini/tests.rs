//! Placement, geometry and close-generation rules, in logical pixels. No window
//! or display exists here.
use super::{
    content_bounds, geometry, placement, MiniGeometry, Opening, Placement, Screen, WindowState,
};
use gpui_kit::{point, px, size, Bounds, Size, WindowBounds};

fn screen(x: f32, y: f32, width: f32, height: f32) -> Screen {
    Screen {
        x,
        y,
        width,
        height,
    }
}

fn saved(x: i32, y: i32, width: u32, height: u32) -> MiniGeometry {
    MiniGeometry {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn a_saved_window_on_a_secondary_display_keeps_its_place_and_size() {
    let screens = [
        screen(0., 0., 1440., 875.),
        screen(-1920., -200., 1920., 1055.),
    ];
    assert_eq!(
        placement(Some(&saved(-1800, 100, 380, 480)), &screens),
        Placement {
            width: 380,
            height: 480,
            position: Some((-1800, 100)),
        }
    );
    // Flush with the right and bottom edges still fits.
    assert_eq!(
        placement(Some(&saved(1060, 395, 380, 480)), &screens).position,
        Some((1060, 395))
    );
}

#[test]
fn an_off_screen_or_overlapping_window_is_centered_and_shrunk_to_the_primary_display() {
    let primary = [screen(0., 0., 600., 450.)];
    assert_eq!(
        placement(Some(&saved(4000, -1500, 1000, 1200)), &primary),
        Placement {
            width: 600,
            height: 450,
            position: None,
        }
    );
    // Partly past the edge of every display.
    let two = [screen(0., 0., 1440., 875.), screen(1440., 0., 1920., 1080.)];
    assert_eq!(
        placement(Some(&saved(1300, 100, 380, 480)), &two),
        Placement {
            width: 380,
            height: 480,
            position: None,
        }
    );
    // The primary display (first) decides the fitted size.
    assert_eq!(
        placement(Some(&saved(9000, 0, 1200, 1400)), &two),
        Placement {
            width: 1200,
            height: 875,
            position: None,
        }
    );
    // Never below the minimum, even on a tiny display.
    assert_eq!(
        placement(None, &[screen(0., 0., 200., 100.)]),
        Placement {
            width: 300,
            height: 260,
            position: None,
        }
    );
}

#[test]
fn no_saved_geometry_or_no_usable_display_uses_the_bounded_default() {
    for screens in [
        vec![],
        vec![screen(0., 0., f32::NAN, 900.)],
        vec![screen(0., 0., 0., 0.)],
    ] {
        assert_eq!(
            placement(None, &screens),
            Placement {
                width: 380,
                height: 480,
                position: None,
            }
        );
    }
    assert_eq!(
        placement(None, &[screen(0., 0., 1440., 875.)]),
        Placement {
            width: 380,
            height: 480,
            position: None,
        }
    );
    let corrupt = saved(i32::MAX, i32::MIN, u32::MAX, 0);
    assert_eq!(
        placement(Some(&corrupt), &[]),
        Placement {
            width: 1200,
            height: 260,
            position: None,
        }
    );
}

#[test]
fn saved_geometry_is_rounded_and_held_to_the_schema_bounds() {
    assert_eq!(
        geometry(-1800.4, 99.6, 379.5, 480.2),
        Some(saved(-1800, 100, 380, 480))
    );
    assert_eq!(
        geometry(250_000., -250_000., 100., 5000.),
        Some(saved(100_000, -100_000, 300, 1400))
    );
    assert_eq!(geometry(0., 0., 2000., 10.), Some(saved(0, 0, 1200, 260)));
    assert_eq!(geometry(f32::NAN, 0., 380., 480.), None);
    assert_eq!(geometry(0., 0., f32::INFINITY, 480.), None);
}

#[test]
fn a_windowed_window_saves_its_content_size_at_its_frame_origin() {
    // macOS reports the frame (a 28-point title bar) as windowed bounds.
    let frame = Bounds::new(point(px(100.), px(50.)), size(px(380.), px(508.)));
    let content = size(px(380.), px(480.));
    let kept = content_bounds(WindowBounds::Windowed(frame), content, Size::default());
    assert_eq!(kept, Bounds::new(point(px(100.), px(50.)), content));
    // Saved and reopened, it keeps 380×480 instead of gaining a title bar.
    assert_eq!(
        geometry(
            f32::from(kept.origin.x),
            f32::from(kept.origin.y),
            f32::from(kept.size.width),
            f32::from(kept.size.height),
        ),
        Some(saved(100, 50, 380, 480))
    );
    // Maximized or full screen: the restore bounds, not the screen-sized content.
    let restore = Bounds::new(point(px(10.), px(20.)), size(px(400.), px(500.)));
    let screen = size(px(1440.), px(875.));
    assert_eq!(
        content_bounds(WindowBounds::Maximized(restore), screen, Size::default()),
        restore
    );
    assert_eq!(
        content_bounds(WindowBounds::Fullscreen(restore), screen, Size::default()),
        restore
    );
}

#[test]
fn a_frame_the_app_draws_is_left_out_of_the_saved_size() {
    // GNOME on Wayland: the surface holds the shadow, border and title bar
    // around the 380×480 content the window was opened with.
    let room = size(px(42.), px(76.));
    let surface = size(px(422.), px(556.));
    let windowed = Bounds::new(point(px(0.), px(0.)), surface);
    assert_eq!(
        content_bounds(WindowBounds::Windowed(windowed), surface, room).size,
        size(px(380.), px(480.))
    );
    // Maximized: the restore bounds are the floating surface.
    assert_eq!(
        content_bounds(
            WindowBounds::Maximized(windowed),
            size(px(2048.), px(1100.)),
            room
        )
        .size,
        size(px(380.), px(480.))
    );
}

#[test]
fn an_old_close_ticket_never_closes_a_newer_window() {
    let mut state = WindowState::default();
    let first = state.reserve_open().unwrap();
    assert!(state.current(first));
    let captured = state.ticket();
    // Focusing (or reopening) makes a new generation before the old close runs.
    let second = state.reserve_open().unwrap();
    state.set_on_top(true);
    assert!(!state.close(captured));
    assert!(state.current(second));
    assert!(state.on_top);
    assert!(!state.current(first));
    // The current ticket closes it and resets always-on-top.
    assert!(state.close(state.ticket()));
    assert!(!state.open);
    assert!(!state.on_top);
}

#[test]
fn a_close_before_the_window_exists_cancels_its_open() {
    let mut state = WindowState::default();
    let generation = state.reserve_open().unwrap();
    // Studium turned off after the reservation: core's close runs first.
    assert!(state.close(state.ticket()));
    assert!(!state.current(generation));
}

#[test]
fn always_on_top_starts_off_for_each_new_window() {
    let mut state = WindowState::default();
    state.reserve_open().unwrap();
    state.set_on_top(true);
    assert!(state.on_top);
    // Focusing the open window keeps it.
    state.reserve_open().unwrap();
    assert!(state.on_top);
    state.close(state.ticket());
    state.reserve_open().unwrap();
    assert!(!state.on_top);
    // A closed window cannot be on top.
    state.close(state.ticket());
    state.set_on_top(true);
    assert!(!state.on_top);
}

#[test]
fn a_failed_creation_rolls_back_only_its_own_uncreated_generation() {
    let mut state = WindowState::default();
    let first = state.reserve_open().unwrap();
    state.rollback_open(first, false);
    assert!(!state.open);
    let stale = state.reserve_open().unwrap();
    let current = state.reserve_open().unwrap();
    state.rollback_open(stale, false);
    assert!(state.current(current));
    // An existing window survives its focus failing.
    state.rollback_open(current, true);
    assert!(state.current(current));
    state.rollback_open(current, false);
    assert!(!state.open);
}

#[test]
fn an_open_that_joins_keeps_the_latest_reservation_and_click_token() {
    let mut opening = Opening {
        generation: 1,
        token: Some("first".into()),
    };
    // A page click brings no token and leaves the tray click's in place.
    opening.join(2, None);
    assert_eq!(
        opening,
        Opening {
            generation: 2,
            token: Some("first".into())
        }
    );
    opening.join(3, Some("second".into()));
    assert_eq!(
        opening,
        Opening {
            generation: 3,
            token: Some("second".into())
        }
    );
}
