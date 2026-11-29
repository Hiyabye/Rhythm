//! Keeps a window above the others (the Studium mini window's 「항상 위에
//! 표시」). GPUI sets a window's level only at creation (`WindowKind::PopUp`),
//! so this sets the native level of an existing window: the `NSWindow` level
//! on macOS, `SetWindowPos` on Windows.

use gpui_kit::Window;

/// Puts `window` above normal windows, or back among them.
#[cfg(target_os = "macos")]
pub(crate) fn set_always_on_top(window: &Window, on_top: bool) -> Result<(), String> {
    use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    // GPUI's own `Window::window_handle` is its app-level handle.
    let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return Err("AppKit 창이 아닙니다.".into());
    };
    // SAFETY: GPUI hands out the content view of a window it still owns, and
    // we are on the UI thread (GPUI's `Window` is only reachable there), the
    // AppKit main thread; the view outlives this call.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    let ns_window = view.window().ok_or("창을 찾지 못했습니다.")?;
    ns_window.setLevel(if on_top {
        NSFloatingWindowLevel
    } else {
        NSNormalWindowLevel
    });
    Ok(())
}

/// Puts `window` in or out of the topmost band, without moving, resizing or
/// activating it.
#[cfg(windows)]
pub(crate) fn set_always_on_top(window: &Window, on_top: bool) -> Result<(), String> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        },
    };
    let handle = HasWindowHandle::window_handle(window).map_err(|error| error.to_string())?;
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return Err("Win32 창이 아닙니다.".into());
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    // SAFETY: the handle is a live window GPUI owns; the flags keep its
    // position, size and activation, so only the Z-order band changes.
    unsafe {
        SetWindowPos(
            hwnd,
            Some(if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST }),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    }
    .map_err(|error| error.to_string())
}

#[cfg(not(any(target_os = "macos", windows)))]
pub(crate) fn set_always_on_top(_: &Window, _: bool) -> Result<(), String> {
    Err("이 운영체제에서는 항상 위에 표시할 수 없습니다.".into())
}
