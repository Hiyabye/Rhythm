//! The title bar a window draws itself where the compositor leaves
//! decorations to the app, as GNOME does on Wayland (#647). macOS, Windows,
//! X11 and compositors with server-side decorations keep the system's, so
//! there `frame` returns the content unchanged.

use gpui_kit::{
    component::{StyledExt as _, TitleBar},
    *,
};

/// Puts a title bar with the window's title and the desktop's window buttons
/// above a window's content. The frame itself (shadow, border, resize edges)
/// comes from gpui-component's root, which wraps every window. The close
/// button runs `on_close`, so the window keeps its own close decision instead
/// of only being removed.
pub(crate) fn frame(
    content: impl IntoElement,
    title: impl Into<SharedString>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
    window: &Window,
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
                .child(
                    div()
                        .flex_1()
                        .h_flex()
                        .justify_center()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.into()),
                ),
        )
        .child(div().flex_1().min_h_0().child(content))
        .into_any_element()
}
