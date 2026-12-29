//! Opening, focusing and closing the main window. GPUI keeps no hidden
//! windows, so a closed main window is gone and the next show opens a new one.

use super::MainWindow;
use crate::{backend::Backend, nav::Page};
use gpui_kit::*;
use std::time::{Duration, Instant};

/// The open main window, if any. GPUI keeps no per-window hide, so a closed
/// window is gone and [`show_main`] opens a new one.
pub(super) struct MainWindowRef {
    pub(super) window: AnyWindowHandle,
    pub(super) view: WeakEntity<MainWindow>,
}

impl Global for MainWindowRef {}

/// The page the main window showed when it closed to the background. GPUI
/// keeps no hidden windows, so the next one opens on it instead.
struct LastPage(Page);

impl Global for LastPage {}

/// A main window that GPUI is still opening: `open_window` builds it on a
/// later turn of the event loop. A request in between joins it instead of
/// opening a second window; `focus` is whether any of them wanted focus.
struct MainOpening {
    focus: bool,
}

impl Global for MainOpening {}

/// Focuses the main window, opening it if it was closed.
pub(crate) fn show_main(cx: &mut App) {
    open_main(true, cx).detach();
}

/// The activation token of a click outside Rhythm (#647), kept for the
/// window that click asked for.
struct ActivationToken(String, Instant);

impl Global for ActivationToken {}

/// How long an activation token waits for its window. A raise takes it at
/// once, or once a new window has opened; an older one may have expired.
const TOKEN_WAIT: Duration = Duration::from_secs(10);

/// [`show_main`] for a click that came with an activation token.
pub(crate) fn show_main_activated(token: Option<String>, cx: &mut App) {
    if let Some(token) = token {
        hold_activation(token, cx);
    }
    show_main(cx);
}

/// Keeps `token` for the window this click asks for; [`activate`] takes it
/// within [`TOKEN_WAIT`].
pub(crate) fn hold_activation(token: String, cx: &mut App) {
    cx.set_global(ActivationToken(token, Instant::now()));
}

/// Brings `window` forward with focus. On Wayland it uses the activation
/// token a click outside Rhythm left, when one waits: GPUI's own request is
/// tied to the last press inside Rhythm, which the compositor refuses then.
pub(crate) fn activate(window: &mut Window, cx: &mut App) {
    let token = cx
        .has_global::<ActivationToken>()
        .then(|| cx.remove_global::<ActivationToken>())
        .filter(|ActivationToken(_, at)| at.elapsed() < TOKEN_WAIT)
        .map(|ActivationToken(token, _)| token);
    activate_with(window, token);
}

/// Brings `window` forward with focus, with `token`: the activation token of
/// the click that asked for this very window (the tray's 미니 창 열기), never
/// the one a click left for the main window.
pub(crate) fn activate_with(window: &mut Window, token: Option<String>) {
    #[cfg(target_os = "linux")]
    if let Some(token) = token {
        if crate::wayland_activation::activate(window, token) {
            return;
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = token;
    window.activate_window();
}

/// Opens the main window without taking focus, for a visible login launch.
pub(crate) fn reveal_main(cx: &mut App) {
    open_main(false, cx).detach();
}

/// The main window's content size when the screen has room for it.
const MAIN_SIZE: Size<Pixels> = Size {
    width: px(1180.),
    height: px(800.),
};
const MAIN_MIN_SIZE: Size<Pixels> = Size {
    width: px(640.),
    height: px(540.),
};
/// Room kept in the work area for the frame around the content: the bounds
/// GPUI takes are the content's, and Windows adds its title bar and borders
/// (39 by 16 px at 100 %, half of the height above the content). Without it a
/// work area no taller than the content (752 px on a 1280×800 screen) put the
/// title bar above the screen, out of reach.
const FRAME_ALLOWANCE: Size<Pixels> = Size {
    width: px(16.),
    height: px(48.),
};

/// The main window's bounds, centered in the display's work area `visible`
/// and small enough that the window with its frame fits in it, but never
/// below the minimum size.
fn fit_main_window(visible: Bounds<Pixels>) -> Bounds<Pixels> {
    let room = size(
        (visible.size.width - FRAME_ALLOWANCE.width).max(MAIN_MIN_SIZE.width),
        (visible.size.height - FRAME_ALLOWANCE.height).max(MAIN_MIN_SIZE.height),
    );
    Bounds::centered_at(visible.center(), MAIN_SIZE.min(&room))
}

/// Focuses or opens the main window. The task ends once a new window has
/// opened (or failed to).
fn open_main(focus: bool, cx: &mut App) -> Task<()> {
    // A Dock click after a refused open finds no core app to show.
    if !cx.has_global::<Backend>() {
        return Task::ready(());
    }
    if cx.has_global::<MainOpening>() {
        cx.global_mut::<MainOpening>().focus |= focus;
        return Task::ready(());
    }
    let open = cx
        .try_global::<MainWindowRef>()
        .filter(|main| main.view.upgrade().is_some())
        .map(|main| main.window);
    if let Some(window) = open {
        if !focus {
            return Task::ready(());
        }
        if window
            .update(cx, |_, window, cx| activate(window, cx))
            .is_ok()
        {
            cx.activate(true);
            return Task::ready(());
        }
    }
    let bounds = match cx.primary_display() {
        Some(display) => fit_main_window(display.visible_bounds()),
        None => Bounds::centered(None, MAIN_SIZE, cx),
    };
    // A frame the app draws itself takes its room out of the window's size.
    let bounds = Bounds::centered_at(bounds.center(), bounds.size + crate::decorations::room(cx));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(MAIN_MIN_SIZE + crate::decorations::min_room(cx)),
        titlebar: Some(TitlebarOptions {
            title: Some(crate::PRODUCT_NAME.into()),
            ..Default::default()
        }),
        focus,
        app_id: crate::window_app_id(),
        ..Default::default()
    };
    let page = cx
        .has_global::<LastPage>()
        .then(|| cx.remove_global::<LastPage>().0);
    cx.set_global(MainOpening { focus });
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        window.on_window_should_close(cx, should_close);
        crate::decorations::learn(window, cx);
        let view = cx.new(|cx| MainWindow::new(page.unwrap_or(Page::Today), window, cx));
        // Recorded right after this build, before any other task runs, so a
        // core event that comes before the open task ends reaches this
        // window instead of waiting as a `PendingRoute` for the next one.
        let main = MainWindowRef {
            window: window.window_handle(),
            view: view.downgrade(),
        };
        cx.defer(move |cx| cx.set_global(main));
        view
    });
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| {
            let wanted = cx.remove_global::<MainOpening>().focus;
            match opened {
                // A request for focus joined an open that started without
                // it, or came with an activation token the new window needs.
                Ok((window, _)) if wanted && (!focus || cx.has_global::<ActivationToken>()) => {
                    let _ = window.update(cx, |_, window, cx| activate(window, cx));
                }
                Ok(_) => {}
                Err(error) => eprintln!("메인 창을 열지 못했습니다: {error:#}"),
            }
            if wanted {
                cx.activate(true);
            }
        })
    })
}

/// The page the closed main window opens on: the one it showed last.
pub(super) fn closed_page(cx: &App) -> Page {
    cx.try_global::<LastPage>()
        .map_or(Page::Today, |last| last.0)
}

/// Opens the closed main window on `page`: a menu item chosen while the
/// window was closed to the tray. One that is opening already keeps its page.
pub(super) fn show_main_on(page: Page, cx: &mut App) {
    if !cx.has_global::<MainOpening>() {
        cx.set_global(LastPage(page));
    }
    show_main(cx);
}

/// Opens the main window on `page`, for the view tests (`ui_test.rs`); it is
/// in place once the returned task has finished.
#[cfg(test)]
pub(crate) fn open_on(page: Page, cx: &mut App) -> Task<()> {
    cx.set_global(LastPage(page));
    open_main(true, cx)
}

/// The open main window, for the view tests.
#[cfg(test)]
pub(crate) fn main_window(cx: &App) -> (AnyWindowHandle, WeakEntity<MainWindow>) {
    let main = cx.global::<MainWindowRef>();
    (main.window, main.view.clone())
}

/// Opens a static capture window without a MainWindowRef, so core events do not reach it.
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn open_for_screenshot(
    page: Page,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<MainWindow>)>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds {
            origin: Default::default(),
            size: size(px(1280.), px(800.)),
        })),
        focus: false,
        show: false,
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| MainWindow::new(page, window, cx))
    })
}

/// The main window's close button (and Alt+F4 on Windows). With 창을 닫아도
/// 계속 실행 on and a tray to come back from, only the window closes;
/// otherwise closing it quits.
fn should_close(_: &mut Window, cx: &mut App) -> bool {
    let background = crate::lifecycle::tray_available(cx)
        && cx
            .try_global::<Backend>()
            .is_some_and(|backend| backend.app.settings().lifecycle().close_to_background);
    if background {
        let page = cx
            .try_global::<MainWindowRef>()
            .and_then(|main| main.view.upgrade())
            .map(|view| view.read(cx).page);
        if let Some(page) = page {
            cx.set_global(LastPage(page));
        }
    } else {
        // Not from inside the platform's close callback.
        cx.defer(|cx| cx.quit());
    }
    true
}

/// 윈도우 닫기 in the app menu. GPUI can only remove a window, which skips
/// its close callback, so this makes the same decision.
pub(crate) fn close(window: &mut Window, cx: &mut App) {
    // After a refused open the only window is the startup one, which quits.
    if !cx.has_global::<Backend>() {
        crate::startup::refused();
    }
    let main = cx
        .try_global::<MainWindowRef>()
        .is_some_and(|main| main.window == window.window_handle());
    if !main {
        // The mini window saves its geometry and records the close first.
        crate::studium::mini::before_remove(window, cx);
    }
    if !main || should_close(window, cx) {
        window.remove_window();
    }
}

#[cfg(test)]
mod tests {
    use super::{fit_main_window, FRAME_ALLOWANCE, MAIN_SIZE};
    use gpui_kit::{point, px, size, Bounds};

    #[test]
    fn the_main_window_and_its_frame_fit_the_work_area() {
        // A 1280×800 screen with the taskbar below: the content shrinks so
        // the frame's half above it stays on the screen.
        let work_area = Bounds::new(point(px(0.), px(0.)), size(px(1280.), px(752.)));
        let bounds = fit_main_window(work_area);
        assert_eq!(
            bounds.size,
            size(px(1180.), px(752.) - FRAME_ALLOWANCE.height)
        );
        assert!(bounds.origin.y >= FRAME_ALLOWANCE.height / 2.);
        assert!(bounds.bottom() + FRAME_ALLOWANCE.height / 2. <= work_area.bottom());

        // A large screen keeps the full size, centered in the work area,
        // which need not start at the origin.
        let work_area = Bounds::new(point(px(1920.), px(40.)), size(px(1920.), px(1040.)));
        let bounds = fit_main_window(work_area);
        assert_eq!(bounds.size, MAIN_SIZE);
        assert_eq!(bounds.center(), work_area.center());

        // A work area smaller than the minimum keeps the minimum size.
        let work_area = Bounds::new(point(px(0.), px(0.)), size(px(600.), px(500.)));
        assert_eq!(fit_main_window(work_area).size, size(px(640.), px(540.)));
    }
}
