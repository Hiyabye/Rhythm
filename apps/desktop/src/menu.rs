//! The app's actions that are not tied to a page, their key bindings, and
//! the macOS menu bar that shows them. Windows and Linux get the same
//! bindings for the window's actions (Ctrl in place of ⌘) without a menu bar.

use crate::{
    backend::Backend,
    nav::{self, Page},
    window::{go, Go},
};
use gpui_kit::*;

actions!(
    rhythm,
    [
        Quit,
        Hide,
        HideOthers,
        Minimize,
        ToggleFullScreen,
        CloseWindow,
        About,
        CheckForUpdates,
        OpenSettings,
        OpenSearch,
        Back
    ]
);

/// 이동's page entries and ⌘1…⌘9: the `n`th page the sidebar shows,
/// counted from 0.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = rhythm, no_json)]
pub(crate) struct ShowPage(pub(crate) usize);

/// `key` with ⌘ on macOS and Ctrl elsewhere, the platform's command
/// modifier (GPUI's `secondary-` needs the OS at run time).
#[cfg(target_os = "macos")]
macro_rules! command {
    ($key:literal) => {
        concat!("cmd-", $key)
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! command {
    ($key:literal) => {
        concat!("ctrl-", $key)
    };
}

/// The number keys of the first nine pages.
const NUMBERED: [&str; 9] = [
    command!("1"),
    command!("2"),
    command!("3"),
    command!("4"),
    command!("5"),
    command!("6"),
    command!("7"),
    command!("8"),
    command!("9"),
];

/// The main window's keys, on every platform (⌘ on macOS, Ctrl elsewhere).
/// A text field leaves them to the window: gpui-base's
/// single-line inputs pass on their own ⌘F (search) and ⌘[ (outdent), and
/// give ⌘, and the digits no meaning.
fn navigation_bindings() -> Vec<KeyBinding> {
    NUMBERED
        .iter()
        .enumerate()
        .map(|(index, keys)| KeyBinding::new(keys, ShowPage(index), None))
        .chain([
            KeyBinding::new(command!(","), OpenSettings, None),
            KeyBinding::new(command!("f"), OpenSearch, None),
            KeyBinding::new(command!("["), Back, None),
        ])
        .collect()
}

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
    // The main window's own moves. They are global, so a menu item works
    // with the window closed to the tray, and the window decides whether
    // they apply (`window::go`).
    cx.on_action(|ShowPage(index): &ShowPage, cx| go(Go::Page(*index), cx));
    cx.on_action(|_: &OpenSettings, cx| go(Go::Settings, cx));
    cx.on_action(|_: &OpenSearch, cx| go(Go::Search, cx));
    cx.on_action(|_: &Back, cx| go(Go::Back, cx));
    cx.on_action(|_: &About, cx| go(Go::About, cx));
    cx.on_action(|_: &CheckForUpdates, cx| go(Go::CheckForUpdates, cx));
    cx.bind_keys(navigation_bindings());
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
    }
    cx.set_global(MenuPages::default());
    show(&[], false, cx);
}

/// What the menu bar was last built from: the sidebar's pages, in its
/// order, whether 검색 is reachable (its 검색 entry and ⌘F reach the
/// sidebar's field, not a page entry) and whether 업데이트 확인… shows; and
/// whether a main window built it (else [`load`] did).
#[derive(Default, PartialEq)]
pub(crate) struct MenuPages {
    pub(crate) pages: Vec<Page>,
    pub(crate) search: bool,
    pub(crate) updater: bool,
    from_window: bool,
}

impl Global for MenuPages {}

/// Builds the menu bar from the profile, before and without a main window:
/// a hidden start (at login, or `--hidden`) still gets its 이동 pages and
/// 업데이트 확인…. A main window that has built it meanwhile knows better,
/// so its bar stays.
pub(crate) fn load(cx: &mut App) {
    let Some(backend) = cx.try_global::<Backend>() else {
        return;
    };
    let updater = backend.app.updater().configured();
    let read = backend.run(|app| async move {
        let snapshot = app.settings().snapshot().await?;
        // 휴지통 shows without a source extension only while it holds
        // notices; a failed count leaves it out until a window counts.
        let trashed = app
            .archive()
            .summary()
            .await
            .map_or(0, |summary| summary.trashed);
        let enabled: Vec<&'static str> = snapshot
            .extensions
            .iter()
            .filter(|extension| extension.enabled)
            .map(|extension| extension.id)
            .collect();
        Ok((enabled, trashed))
    });
    cx.spawn(async move |cx| {
        // A failed read leaves the bar to the first window.
        if let Ok((enabled, trashed)) = read.await {
            cx.update(|cx| {
                if !cx.global::<MenuPages>().from_window {
                    let search = nav::shown(Page::Search, &enabled, trashed);
                    rebuild(nav::primary(&enabled, trashed), search, updater, false, cx);
                }
            });
        }
    })
    .detach();
}

/// Rebuilds the menu bar when the sidebar's pages or the updater changed,
/// so 이동 always lists what the sidebar shows. The main window calls it
/// on every frame; an unchanged list costs a comparison.
pub(crate) fn sync(
    items: Vec<&'static nav::Item<Page>>,
    search: bool,
    updater: bool,
    cx: &mut App,
) {
    rebuild(items, search, updater, true, cx);
}

/// Replaces the bar after the current frame, outside the window's drawing.
fn rebuild(
    items: Vec<&'static nav::Item<Page>>,
    search: bool,
    updater: bool,
    from_window: bool,
    cx: &mut App,
) {
    let pages: Vec<Page> = items.iter().map(|item| item.id).collect();
    let last = cx.global_mut::<MenuPages>();
    last.from_window |= from_window;
    last.search = search;
    if last.pages == pages && last.updater == updater {
        return;
    }
    last.pages = pages;
    last.updater = updater;
    cx.defer(move |cx| show(&items, updater, cx));
}

/// Whether 검색 is reachable, as the menu was last built.
pub(crate) fn search_shown(cx: &App) -> bool {
    cx.try_global::<MenuPages>().is_some_and(|menu| menu.search)
}

/// The page 이동's `index`th entry opens, as the menu was last built.
pub(crate) fn page_at(index: usize, cx: &App) -> Option<Page> {
    cx.try_global::<MenuPages>()
        .and_then(|menu| menu.pages.get(index).copied())
}

#[cfg(target_os = "macos")]
fn show(items: &[&nav::Item<Page>], updater: bool, cx: &mut App) {
    cx.set_menus(menus(items, updater));
    register_window_menu();
}

/// The window menu's title.
#[cfg(any(test, target_os = "macos"))]
const WINDOW_MENU: &str = "윈도우";

/// Makes 윈도우 AppKit's Window menu, so macOS lists the open windows in it.
/// GPUI does this only for a menu titled "Window" (#768), and builds a new
/// menu bar on every `set_menus`, so this follows each one.
#[cfg(target_os = "macos")]
fn register_window_menu() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    // GPUI builds menus on its UI thread, the AppKit main thread.
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    let Some(bar) = app.mainMenu() else {
        return;
    };
    let menu = (0..bar.numberOfItems())
        .filter_map(|index| bar.itemAtIndex(index))
        .find(|item| item.title().to_string() == WINDOW_MENU)
        .and_then(|item| item.submenu());
    app.setWindowsMenu(menu.as_deref());
}

#[cfg(not(target_os = "macos"))]
fn show(_: &[&nav::Item<Page>], _: bool, _: &mut App) {}

/// The menu bar: the app menu, 편집, 이동 with the sidebar's pages
/// (`items`, in its order) and 윈도우. 업데이트 확인… shows only in a build
/// with an updater key, the builds that run the update check.
#[cfg(any(test, target_os = "macos"))]
fn menus(items: &[&nav::Item<Page>], updater: bool) -> Vec<Menu> {
    use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    let product = crate::PRODUCT_NAME;
    let mut app = vec![MenuItem::action(format!("{product} 정보"), About)];
    if updater {
        app.push(MenuItem::action("업데이트 확인…", CheckForUpdates));
    }
    app.extend([
        MenuItem::separator(),
        MenuItem::action("설정…", OpenSettings),
        MenuItem::separator(),
        MenuItem::action(format!("{product} 가리기"), Hide),
        MenuItem::action("다른 앱 가리기", HideOthers),
        MenuItem::separator(),
        MenuItem::action(format!("{product} 종료"), Quit),
    ]);
    let mut go: Vec<MenuItem> = items
        .iter()
        .enumerate()
        .map(|(index, item)| MenuItem::action(item.label, ShowPage(index)))
        .collect();
    if !go.is_empty() {
        go.push(MenuItem::separator());
    }
    go.extend([
        MenuItem::action("뒤로", Back),
        MenuItem::action("검색", OpenSearch),
    ]);
    vec![
        Menu {
            name: product.into(),
            items: app,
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
            name: "이동".into(),
            items: go,
            disabled: false,
        },
        Menu {
            name: WINDOW_MENU.into(),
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

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings in GPUI's `test`, which shadows `#[test]`.
    use super::{menus, navigation_bindings, ShowPage};
    use crate::nav;
    use gpui_kit::{KeyBinding, Keystroke, Menu, MenuItem, OperatingSystem};
    use rhythm_core::extensions::BUILT_IN;

    /// A menu's entries: an action's name and the key bound to it (`⌘3`),
    /// `-` for a separator.
    fn entries(menu: &Menu, bindings: &[KeyBinding]) -> Vec<String> {
        menu.items
            .iter()
            .map(|item| match item {
                MenuItem::Separator => "-".to_owned(),
                MenuItem::Action { name, action, .. } => {
                    let key = bindings
                        .iter()
                        .find(|binding| binding.action().partial_eq(action.as_ref()))
                        .map(|binding| format!(" {}", binding.keystrokes()[0].unparse(OS)));
                    format!("{name}{}", key.unwrap_or_default())
                }
                _ => "?".to_owned(),
            })
            .collect()
    }

    const OS: OperatingSystem = if cfg!(target_os = "macos") {
        OperatingSystem::Mac
    } else if cfg!(windows) {
        OperatingSystem::Windows
    } else {
        OperatingSystem::Linux
    };

    /// `keys` with the platform's command modifier, as a binding spells it.
    fn key(keys: &str) -> String {
        let keys = keys.replace(
            "secondary-",
            if OS == OperatingSystem::Mac {
                "cmd-"
            } else {
                "ctrl-"
            },
        );
        Keystroke::parse_with_os(&keys, OS)
            .expect("a keystroke")
            .unparse(OS)
    }

    fn menu<'a>(menus: &'a [Menu], name: &str) -> &'a Menu {
        menus
            .iter()
            .find(|menu| menu.name.as_ref() == name)
            .unwrap_or_else(|| panic!("no {name} menu"))
    }

    #[test]
    fn the_app_menu_shows_the_update_check_only_with_a_key() {
        let bindings = navigation_bindings();
        let keyed = menus(&[], true);
        assert_eq!(
            entries(menu(&keyed, crate::PRODUCT_NAME), &bindings),
            [
                format!("{} 정보", crate::PRODUCT_NAME),
                "업데이트 확인…".into(),
                "-".into(),
                format!("설정… {}", key("secondary-,")),
                "-".into(),
                format!("{} 가리기", crate::PRODUCT_NAME),
                "다른 앱 가리기".into(),
                "-".into(),
                format!("{} 종료", crate::PRODUCT_NAME),
            ]
        );
        let keyless = menus(&[], false);
        let app = entries(menu(&keyless, crate::PRODUCT_NAME), &bindings);
        assert!(!app.iter().any(|entry| entry == "업데이트 확인…"));
        assert_eq!(app[1], "-");
        // 편집 and 윈도우 stay, around the new 이동.
        let names: Vec<&str> = keyed.iter().map(|menu| menu.name.as_ref()).collect();
        assert_eq!(names, [crate::PRODUCT_NAME, "편집", "이동", "윈도우"]);
    }

    #[test]
    fn go_lists_the_sidebar_s_pages_and_numbers_the_first_nine() {
        let bindings = navigation_bindings();
        let pages = nav::primary(&["calendar", "meals"], 0);
        assert_eq!(
            entries(menu(&menus(&pages, false), "이동"), &bindings),
            [
                format!("오늘 {}", key("secondary-1")),
                format!("캘린더 {}", key("secondary-2")),
                format!("식단 {}", key("secondary-3")),
                "-".into(),
                format!("뒤로 {}", key("secondary-[")),
                format!("검색 {}", key("secondary-f")),
            ]
        );
        // Every extension on: eleven pages (검색 is the field, reached by its
        // own entry), and only the first nine get a number.
        let all: Vec<&str> = BUILT_IN.iter().map(|extension| extension.id).collect();
        let pages = nav::primary(&all, 0);
        assert_eq!(pages.len(), 11);
        let go = entries(menu(&menus(&pages, false), "이동"), &bindings);
        for (index, (entry, page)) in go.iter().zip(&pages).enumerate() {
            if index < 9 {
                let number = key(&format!("secondary-{}", index + 1));
                assert_eq!(*entry, format!("{} {number}", page.label));
            } else {
                assert_eq!(*entry, page.label, "no number past ⌘9");
            }
        }
    }

    #[test]
    fn number_keys_stop_at_nine() {
        let numbered: Vec<usize> = navigation_bindings()
            .iter()
            .filter_map(|binding| binding.action().as_any().downcast_ref::<ShowPage>())
            .map(|ShowPage(index)| *index)
            .collect();
        assert_eq!(numbered, (0..9).collect::<Vec<_>>());
    }
}
