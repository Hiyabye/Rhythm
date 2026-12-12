//! The title bar a window draws itself where the compositor leaves
//! decorations to the app, as GNOME does on Wayland (#647). macOS, Windows,
//! X11 and compositors with server-side decorations keep the system's, so
//! there `frame` returns the content unchanged.

use gpui_kit::{
    component::{StyledExt as _, TitleBar},
    *,
};

/// How far the pointer travels with the button down before the title moves
/// the window: GPUI's Linux double-click distance, so a press that can still
/// be half of a double-click never hands the pointer to the compositor.
const MOVE_THRESHOLD: Pixels = px(5.);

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
