//! The app's actions that are not tied to a page, and the macOS app menu that
//! shows them (Windows has no app menu).

use gpui_kit::*;

actions!(
    rhythm,
    [
        Quit,
        Hide,
        HideOthers,
        Minimize,
        ToggleFullScreen,
        CloseWindow
    ]
);

pub(crate) fn install(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &Minimize, cx| with_active(cx, |window, _| window.minimize_window()));
    cx.on_action(|_: &ToggleFullScreen, cx| {
        with_active(cx, |window, _| window.toggle_fullscreen())
    });
    // GPUI can only remove a window, which skips its close callback, so this
    // makes the same decision as the window's close button.
    cx.on_action(|_: &CloseWindow, cx| with_active(cx, crate::window::close));
    #[cfg(target_os = "macos")]
    {
        cx.bind_keys([
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
            KeyBinding::new("cmd-w", CloseWindow, None),
        ]);
        cx.set_menus(menus());
    }
}

#[cfg(target_os = "macos")]
fn menus() -> Vec<Menu> {
    use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    vec![
        Menu {
            name: crate::PRODUCT_NAME.into(),
            items: vec![
                MenuItem::action(format!("{} 가리기", crate::PRODUCT_NAME), Hide),
                MenuItem::action("다른 앱 가리기", HideOthers),
                MenuItem::separator(),
                MenuItem::action(format!("{} 종료", crate::PRODUCT_NAME), Quit),
            ],
            disabled: false,
        },
        Menu {
            name: "편집".into(),
            items: vec![
                MenuItem::os_action("실행 취소", Undo, OsAction::Undo),
                MenuItem::os_action("다시 실행", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("오려두기", Cut, OsAction::Cut),
                MenuItem::os_action("복사하기", Copy, OsAction::Copy),
                MenuItem::os_action("붙여넣기", Paste, OsAction::Paste),
                MenuItem::os_action("모두 선택", SelectAll, OsAction::SelectAll),
            ],
            disabled: false,
        },
        Menu {
            name: "윈도우".into(),
            items: vec![
                MenuItem::action("최소화", Minimize),
                MenuItem::action("전체 화면", ToggleFullScreen),
                MenuItem::action("윈도우 닫기", CloseWindow),
            ],
            disabled: false,
        },
    ]
}

/// Runs `f` on the active window, if there is one. A menu action is
/// dispatched through that window, which cannot be updated until the
/// dispatch ends, so `f` runs right after it.
fn with_active(cx: &mut App, f: impl FnOnce(&mut Window, &mut App) + 'static) {
    if let Some(window) = cx.active_window() {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        });
    }
}
