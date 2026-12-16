//! The Studium mini window's owner. One window opens only by 미니 창 열기, never at
//! launch. Opening, closing, the always-on-top level and showing the main
//! window start no seat check, and closing leaves a running check alone.
//!
//! Every open is a new generation. Turning Studium off captures the current
//! one under the Store lock (`StudiumViews::capture_close`) and closes only
//! that generation, so an old close never touches a window opened since.

use super::{mini_view::MiniView, worker::Views};
use crate::backend::Backend;
use gpui_kit::*;
use rhythm_core::{extensions::STUDIUM, storage::studium::MiniGeometry};
use std::sync::Arc;

/// The default and bounds of the mini window, in logical pixels (schema 30).
const DEFAULT: (u32, u32) = (380, 480);
const WIDTHS: (u32, u32) = (300, 1200);
const HEIGHTS: (u32, u32) = (260, 1400);
const POSITION_LIMIT: i32 = 100_000;

/// A captured mini-window generation; closing with it is a no-op once a
/// newer window has been opened (or the old one focused again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Ticket(u64);

/// Whether the mini window is open, its generation and always-on-top. Kept
/// in the display worker, behind a mutex that core's `capture_close` takes
/// under the Store lock; never lock the Store while holding it.
#[derive(Debug, Default)]
pub(crate) struct WindowState {
    generation: u64,
    open: bool,
    on_top: bool,
}

impl WindowState {
    /// Starts an open (a new window or focusing the open one); always-on-top
    /// starts off for a new window.
    pub(crate) fn reserve_open(&mut self) -> Result<u64, String> {
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("미니 창을 열 수 없습니다.")?;
        if !self.open {
            self.on_top = false;
        }
        self.open = true;
        Ok(self.generation)
    }

    pub(crate) fn ticket(&self) -> Ticket {
        Ticket(self.generation)
    }

    fn matches(&self, ticket: Ticket) -> bool {
        self.generation == ticket.0
    }

    /// Whether `generation` is still the open window's to create or focus.
    fn current(&self, generation: u64) -> bool {
        self.open && self.generation == generation
    }

    /// Undoes a reservation whose window could not be made, unless a newer
    /// open has replaced it or a window already exists.
    fn rollback_open(&mut self, generation: u64, window_exists: bool) {
        if self.generation == generation && !window_exists {
            self.open = false;
            self.on_top = false;
        }
    }

    /// Marks the window of `ticket` closed; false if a newer one replaced it.
    fn close(&mut self, ticket: Ticket) -> bool {
        if !self.matches(ticket) {
            return false;
        }
        self.open = false;
        self.on_top = false;
        true
    }

    fn set_on_top(&mut self, on_top: bool) {
        self.on_top = self.open && on_top;
    }
}

/// A display's usable area in logical pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Screen {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Placement {
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// `None`: centered on the primary display.
    pub(crate) position: Option<(i32, i32)>,
}

/// The saved size (or the default) within the bounds, at the saved position
/// when the whole window fits on one display; otherwise centered on the
/// primary display (the first screen), shrunk to fit it.
pub(crate) fn placement(saved: Option<&MiniGeometry>, screens: &[Screen]) -> Placement {
    let width = saved
        .map_or(DEFAULT.0, |saved| saved.width)
        .clamp(WIDTHS.0, WIDTHS.1);
    let height = saved
        .map_or(DEFAULT.1, |saved| saved.height)
        .clamp(HEIGHTS.0, HEIGHTS.1);
    let usable = |screen: &&Screen| {
        [screen.x, screen.y, screen.width, screen.height]
            .iter()
            .all(|value| value.is_finite())
            && screen.width > 0.
            && screen.height > 0.
    };
    if let Some(saved) = saved {
        let (x, y) = (f64::from(saved.x), f64::from(saved.y));
        let fits = |screen: &&Screen| {
            x >= f64::from(screen.x)
                && y >= f64::from(screen.y)
                && x + f64::from(width) <= f64::from(screen.x) + f64::from(screen.width)
                && y + f64::from(height) <= f64::from(screen.y) + f64::from(screen.height)
        };
        if screens.iter().filter(usable).any(|screen| fits(&screen)) {
            return Placement {
                width,
                height,
                position: Some((saved.x, saved.y)),
            };
        }
    }
    let fit = screens.iter().find(usable);
    Placement {
        width: fit.map_or(width, |screen| width.min(screen.width as u32).max(WIDTHS.0)),
        height: fit.map_or(height, |screen| {
            height.min(screen.height as u32).max(HEIGHTS.0)
        }),
        position: None,
    }
}

/// What to save of a window: the position of its bounds and, while it is
/// windowed, its content size. A new window takes the saved size as its
/// content size (`WindowBounds::Windowed`), while macOS reports windowed
/// bounds as the frame, title bar included; saving that would grow the
/// window by one title bar at each reopen. A maximized or full-screen window
/// keeps its restore bounds, since the content then fills the screen.
/// `frame` is the room the window was opened with for a frame the app draws
/// itself (`decorations::room`), which the content never gets.
pub(crate) fn content_bounds(
    bounds: WindowBounds,
    content: Size<Pixels>,
    frame: Size<Pixels>,
) -> Bounds<Pixels> {
    match bounds {
        WindowBounds::Windowed(bounds) => Bounds::new(bounds.origin, content - frame),
        WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => {
            Bounds::new(bounds.origin, bounds.size - frame)
        }
    }
}

/// The geometry to save: the position and the content size in logical
/// pixels, held to the bounds the store accepts.
pub(crate) fn geometry(x: f32, y: f32, width: f32, height: f32) -> Option<MiniGeometry> {
    if ![x, y, width, height].iter().all(|value| value.is_finite()) {
        return None;
    }
    let limit = POSITION_LIMIT as f32;
    Some(MiniGeometry {
        x: x.round().clamp(-limit, limit) as i32,
        y: y.round().clamp(-limit, limit) as i32,
        width: width.round().clamp(WIDTHS.0 as f32, WIDTHS.1 as f32) as u32,
        height: height.round().clamp(HEIGHTS.0 as f32, HEIGHTS.1 as f32) as u32,
    })
}

/// The display worker, which holds the window state core reaches.
pub(crate) struct Owner(pub(crate) Arc<Views>);

impl Global for Owner {}

/// The open mini window: its handle, view and the room its size took for
/// its frame.
struct Open {
    window: AnyWindowHandle,
    view: WeakEntity<MiniView>,
    frame: Size<Pixels>,
}

impl Global for Open {}

/// A mini window that GPUI is still opening (`open_window` builds it on a
/// later turn of the event loop), with the latest reservation that joined
/// it instead of opening a second window and the activation token of the
/// latest tray click that asked for it.
#[derive(Debug, PartialEq, Eq)]
struct Opening {
    generation: u64,
    token: Option<String>,
}

impl Global for Opening {}

impl Opening {
    /// A later open joins this one: its reservation is the one to finish,
    /// and its token, if it brought one, raises the new window.
    fn join(&mut self, generation: u64, token: Option<String>) {
        self.generation = generation;
        if token.is_some() {
            self.token = token;
        }
    }
}

/// What `gpui_kit::open_window` hands back for the mini window.
type Opened = (AnyWindowHandle, Entity<MiniView>);

fn owner(cx: &App) -> Option<Arc<Views>> {
    cx.try_global::<Owner>().map(|owner| owner.0.clone())
}

/// Checks on the runtime that the gate is open and Studium is on, before
/// a mini-window action touches the window.
pub(crate) fn check_enabled(cx: &App) -> impl std::future::Future<Output = Result<(), String>> {
    let views = owner(cx);
    cx.global::<Backend>().run(move |_| async move {
        let views = views.ok_or("미니 창 상태에 접근하지 못했습니다.")?;
        let parts = views.parts();
        let _lease = parts.gate.shared().await?;
        let store = rhythm_core::storage::lock_store(&parts.store)?;
        parts.gate.ensure_open()?;
        if !store.enabled(STUDIUM)? {
            return Err("열람실 확장 기능이 꺼져 있습니다.".into());
        }
        Ok(())
    })
}

/// 미니 창 열기: makes the mini window, or focuses the open one. Refused
/// while Studium is off or the operation gate is closed. `token` is the
/// activation token of a click outside Rhythm (the tray's, on Linux), used
/// only for this window so that Wayland raises it (#647).
pub(crate) fn open(token: Option<String>, cx: &mut App) -> Task<Result<(), String>> {
    let Some(views) = owner(cx) else {
        return Task::ready(Err("미니 창 상태에 접근하지 못했습니다.".into()));
    };
    let reserve = cx.global::<Backend>().run(move |_| async move {
        let parts = views.parts();
        let _lease = parts.gate.shared().await?;
        // Under the Store lock, so that the reservation is ordered against
        // Studium turning off, which captures its close ticket under it.
        let store = rhythm_core::storage::lock_store(&parts.store)?;
        parts.gate.ensure_open()?;
        if !store.enabled(STUDIUM)? {
            return Err("열람실 확장 기능이 꺼져 있습니다.".into());
        }
        let geometry = store.studium_mini_geometry()?;
        let generation = views.windows()?.reserve_open()?;
        Ok((generation, geometry))
    });
    cx.spawn(async move |cx| {
        let (generation, geometry) = reserve.await?;
        let opening = cx.update(|cx| {
            let result = open_now(generation, geometry.as_ref(), token, cx);
            if result.is_err() {
                rollback(generation, cx);
            }
            result
        })?;
        let Some(opening) = opening else {
            return Ok(());
        };
        let opened = opening.await;
        cx.update(|cx| finish_open(opened, cx))
    })
}

/// Starts an open as 미니 창 열기 does once its reservation is made, and
/// closes the current window in the same turn, before GPUI builds the new
/// one. For the view tests.
#[cfg(test)]
pub(crate) fn open_and_close_before_build(cx: &mut App) -> Task<Result<(), String>> {
    let views = owner(cx).expect("the display worker owns the mini window");
    let generation = views
        .windows()
        .and_then(|mut state| state.reserve_open())
        .expect("the open is reserved");
    let opening = open_now(generation, None, None, cx)
        .expect("the open starts")
        .expect("no window is open or opening");
    close_current(cx);
    cx.spawn(async move |cx| {
        let opened = opening.await;
        cx.update(|cx| finish_open(opened, cx))
    })
}

/// Undoes the reservation `generation` when its window could not be made.
fn rollback(generation: u64, cx: &mut App) {
    let exists = cx.has_global::<Open>();
    if let Some(views) = owner(cx) {
        if let Ok(mut state) = views.windows() {
            state.rollback_open(generation, exists);
        }
    }
}

/// Focuses the open window, or starts opening one and returns that task.
fn open_now(
    generation: u64,
    saved: Option<&MiniGeometry>,
    token: Option<String>,
    cx: &mut App,
) -> Result<Option<Task<Result<Opened>>>, String> {
    let views = owner(cx).ok_or("미니 창 상태에 접근하지 못했습니다.")?;
    views.parts().gate.ensure_open()?;
    // A close that ran since the reservation (Studium turned off) wins.
    if !views.windows()?.current(generation) {
        return Err("미니 창 요청이 취소되었습니다.".into());
    }
    if cx.has_global::<Opening>() {
        cx.global_mut::<Opening>().join(generation, token);
        return Ok(None);
    }
    if let Some(open) = cx.try_global::<Open>().map(|open| open.window) {
        let raise = token.clone();
        if open
            .update(cx, |_, window, _| {
                crate::window::activate_with(window, raise)
            })
            .is_ok()
        {
            cx.activate(true);
            return Ok(None);
        }
        // GPUI no longer has it, so a new window replaces it.
        cx.remove_global::<Open>();
    }
    let screens: Vec<_> = cx
        .primary_display()
        .into_iter()
        .chain(cx.displays())
        .map(|display| {
            let area = display.visible_bounds();
            Screen {
                x: f32::from(area.origin.x),
                y: f32::from(area.origin.y),
                width: f32::from(area.size.width),
                height: f32::from(area.size.height),
            }
        })
        .collect();
    let placement = placement(saved, &screens);
    let frame = crate::decorations::room(cx);
    let inner = size(px(placement.width as f32), px(placement.height as f32)) + frame;
    let bounds = match placement.position {
        Some((x, y)) => Bounds::new(point(px(x as f32), px(y as f32)), inner),
        None => Bounds::centered(None, inner, cx),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(
            size(px(WIDTHS.0 as f32), px(HEIGHTS.0 as f32)) + crate::decorations::min_room(cx),
        ),
        titlebar: Some(TitlebarOptions {
            title: Some(format!("{} · 열람실", crate::PRODUCT_NAME).into()),
            ..Default::default()
        }),
        focus: true,
        app_id: crate::window_app_id(),
        ..Default::default()
    };
    cx.set_global(Opening { generation, token });
    Ok(Some(gpui_kit::open_window(
        options,
        cx,
        move |window, cx| {
            window.on_window_should_close(cx, closing);
            crate::decorations::learn(window, cx);
            let view = cx.new(|cx| MiniView::new(window, cx));
            // Recorded right after this build, before any other task runs, so a
            // close or refresh that comes before the open task ends reaches it.
            let open = Open {
                window: window.window_handle(),
                view: view.downgrade(),
                frame,
            };
            cx.defer(move |cx| cx.set_global(open));
            view
        },
    )))
}

/// Ends an open that `open_now` started.
fn finish_open(opened: Result<Opened>, cx: &mut App) -> Result<(), String> {
    let Opening { generation, token } = cx.remove_global::<Opening>();
    let window = match opened {
        Ok((window, _)) => window,
        Err(error) => {
            eprintln!("Studium: 미니 창을 만들지 못했습니다: {error:#}");
            rollback(generation, cx);
            return Err("미니 창을 만들지 못했습니다.".into());
        }
    };
    let views = owner(cx).ok_or("미니 창 상태에 접근하지 못했습니다.")?;
    // A close that ran while the window opened (Studium turned off) wins.
    // One that ran after the build has removed it already.
    if !views.windows()?.open {
        if cx
            .try_global::<Open>()
            .is_some_and(|open| open.window == window)
        {
            cx.remove_global::<Open>();
        }
        let _ = window.update(cx, |_, window, _| window.remove_window());
        return Err("미니 창 요청이 취소되었습니다.".into());
    }
    // A new window from a click outside Rhythm needs that click's token to
    // come forward on Wayland; without one GPUI's own focus request stands.
    if token.is_some() {
        let _ = window.update(cx, |_, window, _| {
            crate::window::activate_with(window, token)
        });
    }
    cx.activate(true);
    views.refresh_display();
    Ok(())
}

/// The window's close button (and Alt+F4): saves the geometry and records
/// the close. The window then goes; a running check keeps running.
fn closing(window: &mut Window, cx: &mut App) -> bool {
    forget(window, cx);
    true
}

/// Saves and forgets the mini window `window`, if it is the open one.
fn forget(window: &Window, cx: &mut App) {
    let Some(frame) = cx
        .try_global::<Open>()
        .filter(|open| open.window == window.window_handle())
        .map(|open| open.frame)
    else {
        return;
    };
    cx.remove_global::<Open>();
    let Some(views) = owner(cx) else {
        return;
    };
    let ticket = match views.windows() {
        Ok(state) => state.ticket(),
        Err(_) => return,
    };
    save_geometry(&views, ticket, window, frame);
    if let Ok(mut state) = views.windows() {
        state.close(ticket);
    }
    views.refresh_display();
}

/// 윈도우 닫기 in the app menu removes a window without its close callback,
/// so it records the mini window's close here first.
pub(crate) fn before_remove(window: &Window, cx: &mut App) {
    forget(window, cx);
}

/// Closes the window of `ticket`, if no newer window has replaced it: for
/// core when Studium turns off.
pub(crate) fn close(ticket: Ticket, cx: &mut App) {
    let Some(views) = owner(cx) else {
        return;
    };
    if !views.windows().is_ok_and(|state| state.matches(ticket)) {
        return;
    }
    if let Some((open, frame)) = cx
        .try_global::<Open>()
        .map(|open| (open.window, open.frame))
    {
        cx.remove_global::<Open>();
        let _ = open.update(cx, |_, window, _| {
            save_geometry(&views, ticket, window, frame);
            window.remove_window();
        });
    }
    if let Ok(mut state) = views.windows() {
        state.close(ticket);
    }
    views.refresh_display();
}

/// Closes the current window as core's close does, for the view tests (the
/// window has no close button of its own: the OS one closes it).
#[cfg(test)]
pub(crate) fn close_current(cx: &mut App) {
    if let Some(ticket) =
        owner(cx).and_then(|views| views.windows().ok().map(|state| state.ticket()))
    {
        close(ticket, cx);
    }
}

/// Saves the open window's geometry at exit, before core shuts down.
pub(crate) fn save_on_exit(cx: &mut App) {
    let (Some(views), Some((open, frame))) = (
        owner(cx),
        cx.try_global::<Open>()
            .map(|open| (open.window, open.frame)),
    ) else {
        return;
    };
    let Ok(ticket) = views.windows().map(|state| state.ticket()) else {
        return;
    };
    let _ = open.update(cx, |_, window, _| {
        save_geometry(&views, ticket, window, frame)
    });
}

/// Stores the window's geometry while `ticket` is still the current
/// generation. A short Store write on the UI thread; skipped while the
/// operation gate is closed.
fn save_geometry(views: &Views, ticket: Ticket, window: &Window, frame: Size<Pixels>) {
    let bounds = content_bounds(window.window_bounds(), window.viewport_size(), frame);
    let Some(geometry) = geometry(
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y),
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
    ) else {
        return;
    };
    let parts = views.parts();
    let Ok(store) = parts.store.lock() else {
        return;
    };
    if parts.gate.ensure_open().is_err() {
        return;
    }
    // Store, then window state: the order `capture_close` takes them in.
    if views.windows().is_ok_and(|state| state.matches(ticket)) {
        if let Err(error) = store.studium_save_mini_geometry(&geometry) {
            eprintln!("Studium: 미니 창 위치 저장 실패: {error}");
        }
    }
}

/// Sets the open window's level after the view's check, and records it.
pub(crate) fn set_on_top(window: &Window, on_top: bool, cx: &mut App) -> Result<(), String> {
    let views = owner(cx).ok_or("미니 창 상태에 접근하지 못했습니다.")?;
    let current = cx
        .try_global::<Open>()
        .is_some_and(|open| open.window == window.window_handle());
    if !current || !views.windows()?.open {
        return Err("미니 창이 열려 있지 않습니다.".into());
    }
    crate::window_level::set_always_on_top(window, on_top).map_err(|error| {
        eprintln!("Studium: 항상 위 표시 실패: {error}");
        "항상 위 표시를 바꾸지 못했습니다.".to_string()
    })?;
    views.windows()?.set_on_top(on_top);
    Ok(())
}

/// The display worker's change signal: the mini view reads its state again.
pub(crate) fn refresh(cx: &mut App) {
    if let Some(view) = cx.try_global::<Open>().and_then(|open| open.view.upgrade()) {
        view.update(cx, |view, cx| view.request_refresh(cx));
    }
}

/// The worker's channel closed: the view says it no longer gets changes.
pub(crate) fn updates_closed(cx: &mut App) {
    if let Some(view) = cx.try_global::<Open>().and_then(|open| open.view.upgrade()) {
        view.update(cx, |view, cx| view.updates_closed(cx));
    }
}

/// Applies a theme or clock-format change to the open mini view.
pub(crate) fn apply_event(event: &rhythm_core::shell::Event, cx: &mut App) {
    if let Some(view) = cx.try_global::<Open>().and_then(|open| open.view.upgrade()) {
        view.update(cx, |view, cx| view.apply_event(event, cx));
    }
}

#[cfg(test)]
mod tests;
