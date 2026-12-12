//! The title bar a window draws itself where the compositor leaves
//! decorations to the app, as GNOME does on Wayland (#647). macOS, Windows,
//! X11 and compositors with server-side decorations keep the system's, so
//! there `frame` returns the content unchanged.

use gpui_kit::{
    component::{StyledExt as _, TitleBar, TITLE_BAR_HEIGHT},
    *,
};

/// How far the pointer travels with the button down before the title moves
/// the window: GPUI's Linux double-click distance, so a press that can still
/// be half of a double-click never hands the pointer to the compositor.
const MOVE_THRESHOLD: Pixels = px(5.);

/// gpui-component's shadow margin on Linux (`SHADOW_SIZE` in its
/// `window_border.rs`), which its root also hands GPUI as the client inset
/// from the first render on.
const SHADOW: Pixels = px(20.);
/// The frame's border on each side that is not tiled (`BORDER_SIZE`).
const BORDER: Pixels = px(1.);

/// The room a client-decorated window takes around its content when it is
/// tiled on no side: the shadow margin and border of gpui-component's frame
/// on every side, and the title bar. Zero where the system draws the frame.
fn frame_room(window: &Window) -> Size<Pixels> {
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return Size::default();
    }
    let edge = window.client_inset().unwrap_or(SHADOW) + BORDER;
    size(edge + edge, edge + edge + TITLE_BAR_HEIGHT)
}

/// The `frame_room` of the last window built.
struct Room(Size<Pixels>);

impl Global for Room {}

/// What to add to the content size a new window should have. GPUI sizes a
/// client-decorated window by its whole surface, frame included, so a window
/// opened at its content size shows that much less content. Growing it once
/// it exists does not hold: GNOME's next configure carries the first frame's
/// size back. GPUI cannot tell which frame a window gets before it exists, so
/// this is what the windows built so far got; zero before the first one.
pub(crate) fn room(cx: &App) -> Size<Pixels> {
    cx.try_global::<Room>()
        .map_or(Size::default(), |room| room.0)
}

/// What to add to the minimum content size a new window should keep. GPUI
/// hands the minimum to the compositor as the window's visible size, inside
/// the shadow margin, so a client-decorated window adds only its border and
/// title bar; zero where `room` is.
pub(crate) fn min_room(cx: &App) -> Size<Pixels> {
    if room(cx) == Size::default() {
        return Size::default();
    }
    size(BORDER + BORDER, BORDER + BORDER + TITLE_BAR_HEIGHT)
}

/// Records the frame of a window being built, for the windows that follow.
/// Call it from each window's build closure.
pub(crate) fn learn(window: &Window, cx: &mut App) {
    cx.set_global(Room(frame_room(window)));
}

/// Puts a title bar with the window's title and the desktop's window buttons
/// above a window's content. The frame itself (shadow, border, resize edges)
/// comes from gpui-component's root, which wraps every window. The close
/// button runs `on_close`, so the window keeps its own close decision instead
/// of only being removed.
pub(crate) fn frame(
    content: impl IntoElement,
    title: impl Into<SharedString>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return content.into_any_element();
    }
    div()
        .v_flex()
        .size_full()
        .child(
            TitleBar::new()
                .on_close_window(move |_, window, cx| on_close(window, cx))
                .child(title_area(title.into(), window, cx)),
        )
        .child(div().flex_1().min_h_0().child(content))
        .into_any_element()
}

/// The title, filling the bar between the window buttons. It takes left
/// presses from `TitleBar`, which starts a window move on the first pointer
/// motion: on Wayland the compositor then holds the pointer until release, so
/// the app never sees the click and a double-click never completes. Here a
/// move starts only past `MOVE_THRESHOLD`, and the second press of a
/// double-click maximizes or restores the window.
fn title_area(title: SharedString, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let press = window.use_keyed_state("window-title-press", cx, |_, _| None::<Point<Pixels>>);
    div()
        .id("window-title")
        .flex_1()
        .h_full()
        .h_flex()
        .justify_center()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .child(title)
        .on_mouse_down(MouseButton::Left, {
            let press = press.clone();
            move |event, window, cx| {
                cx.stop_propagation();
                if event.click_count == 2 {
                    press.update(cx, |press, _| *press = None);
                    window.zoom_window();
                } else {
                    press.update(cx, |press, _| *press = Some(event.position));
                }
            }
        })
        .on_mouse_up(MouseButton::Left, {
            let press = press.clone();
            move |_, _, cx| press.update(cx, |press, _| *press = None)
        })
        .on_mouse_move(move |event, window, cx| {
            let Some(start) = *press.read(cx) else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                press.update(cx, |press, _| *press = None);
                return;
            }
            let moved = event.position - start;
            if moved.x.abs() > MOVE_THRESHOLD || moved.y.abs() > MOVE_THRESHOLD {
                press.update(cx, |press, _| *press = None);
                window.start_window_move();
            }
        })
}
