//! The tray icon and its menu use the `tray-icon` crate.
//! It is created on the UI thread once GPUI's loop runs, which pumps the OS
//! messages it needs; menu clicks arrive on a channel a GPUI task drains.
//! Besides 열기 and 종료, the menu offers 받은 소식, 과제·마감, 오늘 마감 (from
//! the counts the window already polls) and 설정…. While Studium is on, the
//! display worker puts the 열람실 현황 submenu and a summary tooltip on it
//! (#349): a row per room, then 지금 확인 and 미니 창 열기, the only two
//! actions, each an explicit click.

use crate::{
    backend::Backend,
    nav::Page,
    studium::{
        mini,
        summary::{self, Summary},
    },
    window::{go_with_token, Go},
};
use gpui_kit::{App, Global};
use std::sync::Arc;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
    Icon, TrayIcon, TrayIconBuilder,
};

/// Fixed, so that a menu rebuilt for a new summary keeps its actions.
const OPEN: &str = "open";
const QUIT: &str = "quit";
const SETTINGS: &str = "settings";
const INBOX: &str = "inbox";
const TASKS: &str = "tasks";
const DUE_TODAY: &str = "due_today";
const STUDIUM_CHECK: &str = "studium.check";
const STUDIUM_MINI: &str = "studium.mini";

/// The page entries and counts from the main window's last context read.
/// `None` hides that page's entry (its extension is off or the page is not
/// in the sidebar); zero keeps the entry and leaves its count out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) inbox: Option<u64>,
    pub(crate) tasks: Option<u64>,
    /// Shown only when a deadline is today (and 기회 is shown).
    pub(crate) due_today: Option<u64>,
}

/// Keeps the tray icon alive for the life of the app, with the summary and
/// counts its menu shows now.
struct Tray {
    icon: TrayIcon,
    summary: Summary,
    counts: Counts,
}

impl Global for Tray {}

/// Installs the tray, returning whether it exists. Without it, closing the
/// window must quit: nothing else could bring a hidden window back on Windows.
pub(crate) fn install(cx: &mut App) -> bool {
    match build() {
        Ok(icon) => {
            cx.set_global(Tray {
                icon,
                summary: Summary::default(),
                counts: Counts::default(),
            });
            serve(cx);
            true
        }
        Err(error) => {
            eprintln!("Lifecycle: 시스템 트레이를 만들지 못했습니다: {error}");
            false
        }
    }
}

fn build() -> Result<TrayIcon, String> {
    let builder = TrayIconBuilder::new()
        .with_menu(Box::new(menu(&Counts::default(), &Summary::default())?))
        .with_menu_on_left_click(true)
        .with_tooltip(crate::PRODUCT_NAME);
    let icon = icon()?;
    // The monochrome template follows the macOS menu bar's appearance.
    #[cfg(target_os = "macos")]
    let builder = builder.with_icon_templated(icon);
    #[cfg(not(target_os = "macos"))]
    let builder = builder.with_icon(icon);
    builder.build().map_err(|error| error.to_string())
}

/// 「<product> 열기」 and 「<product> 종료」 for the build's product name.
fn labels(product: &str) -> [String; 2] {
    [format!("{product} 열기"), format!("{product} 종료")]
}

/// One entry of the tray menu or its 열람실 현황 submenu.
#[derive(Debug, PartialEq, Eq)]
enum Entry {
    /// A room's summary, shown disabled: it only displays.
    Row(String),
    Separator,
    Action {
        id: &'static str,
        label: String,
        enabled: bool,
    },
}

/// The page shortcuts above the settings entry, from the counts the window
/// already polls. A page that is not shown has no entry; an entry with no
/// count shows only its name.
fn shortcut_entries(counts: &Counts) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Some(unread) = counts.inbox {
        let label = if unread == 0 {
            "받은 소식".to_owned()
        } else {
            format!(
                "받은 소식 — {} {}개",
                crate::sidebar::count_label(Page::Inbox),
                crate::archive::count(unread)
            )
        };
        entries.push(Entry::Action {
            id: INBOX,
            label,
            enabled: true,
        });
    }
    if let Some(open) = counts.tasks {
        let label = if open == 0 {
            "과제·마감".to_owned()
        } else {
            format!(
                "과제·마감 — {} {}개",
                crate::sidebar::count_label(Page::Tasks),
                crate::archive::count(open)
            )
        };
        entries.push(Entry::Action {
            id: TASKS,
            label,
            enabled: true,
        });
    }
    if let Some(count) = counts.due_today.filter(|count| *count > 0) {
        entries.push(Entry::Action {
            id: DUE_TODAY,
            label: format!(
                "{} {}개",
                crate::sidebar::count_label(Page::Opportunities),
                crate::archive::count(count)
            ),
            enabled: true,
        });
    }
    entries
}

/// The 열람실 현황 submenu, empty while Studium is off: the rows, then 지금
/// 확인 (disabled while a check runs) and 미니 창 열기.
fn studium_entries(summary: &Summary) -> Vec<Entry> {
    if summary.rows.is_empty() {
        return Vec::new();
    }
    let mut entries: Vec<_> = summary.rows.iter().cloned().map(Entry::Row).collect();
    entries.extend([
        Entry::Separator,
        Entry::Action {
            id: STUDIUM_CHECK,
            label: "지금 확인".into(),
            enabled: !summary.running,
        },
        Entry::Action {
            id: STUDIUM_MINI,
            label: "미니 창 열기".into(),
            enabled: true,
        },
    ]);
    entries
}

fn items(entries: Vec<Entry>) -> Vec<Box<dyn tray_icon::menu::IsMenuItem>> {
    use tray_icon::menu::IsMenuItem;
    entries
        .into_iter()
        .enumerate()
        .map(|(index, entry)| -> Box<dyn IsMenuItem> {
            match entry {
                Entry::Row(row) => Box::new(MenuItem::with_id(
                    format!("studium.summary.{index}"),
                    row,
                    false,
                    None,
                )),
                Entry::Separator => Box::new(PredefinedMenuItem::separator()),
                Entry::Action { id, label, enabled } => {
                    Box::new(MenuItem::with_id(id, label, enabled, None))
                }
            }
        })
        .collect()
}

/// 「<product> 열기」, the page shortcuts, the 열람실 현황 submenu while
/// Studium is on, 설정… and 「<product> 종료」 (with the build's product name).
fn menu(counts: &Counts, summary: &Summary) -> Result<Menu, String> {
    use tray_icon::menu::IsMenuItem;
    let [open, quit] = labels(crate::PRODUCT_NAME);
    let mut items: Vec<Box<dyn IsMenuItem>> =
        vec![Box::new(MenuItem::with_id(OPEN, open, true, None))];
    let shortcuts = shortcut_entries(counts);
    if !shortcuts.is_empty() {
        items.push(Box::new(PredefinedMenuItem::separator()));
        items.extend(self::items(shortcuts));
    }
    let studium = studium_entries(summary);
    if !studium.is_empty() {
        let entries = self::items(studium);
        let refs: Vec<&dyn IsMenuItem> = entries.iter().map(AsRef::as_ref).collect();
        let submenu =
            Submenu::with_items("열람실 현황", true, &refs).map_err(|error| error.to_string())?;
        items.push(Box::new(PredefinedMenuItem::separator()));
        items.push(Box::new(submenu));
    }
    items.push(Box::new(PredefinedMenuItem::separator()));
    items.push(Box::new(MenuItem::with_id(SETTINGS, "설정…", true, None)));
    items.push(Box::new(PredefinedMenuItem::separator()));
    items.push(Box::new(MenuItem::with_id(QUIT, quit, true, None)));
    let refs: Vec<&dyn IsMenuItem> = items.iter().map(AsRef::as_ref).collect();
    let menu = Menu::new();
    menu.append_items(&refs)
        .map_err(|error| error.to_string())?;
    Ok(menu)
}

/// Shows the Studium summary on the tray, if one is installed; it never
/// installs one. The menu is replaced only when the rows or the running
/// state change, because replacing it closes it while it is open; the
/// tooltip, whose freshness changes by the minute, is set on its own.
pub(crate) fn show_summary(next: Summary, cx: &mut App) -> Result<(), String> {
    let Some(tray) = cx.try_global::<Tray>() else {
        return Ok(());
    };
    if summary::menu_changed(Some(&tray.summary), &next) {
        tray.icon
            .set_menu(Some(Box::new(menu(&tray.counts, &next)?)));
    }
    if tray.summary.tooltip != next.tooltip {
        tray.icon
            .set_tooltip(Some(&next.tooltip))
            .map_err(|error| error.to_string())?;
    }
    cx.global_mut::<Tray>().summary = next;
    Ok(())
}

/// Shows the page entries from the window's context read, if a tray is
/// installed; it never installs one. The menu is replaced only when the
/// counts or the pages shown change.
pub(crate) fn show_counts(next: Counts, cx: &mut App) -> Result<(), String> {
    let Some(tray) = cx.try_global::<Tray>() else {
        return Ok(());
    };
    if tray.counts != next {
        tray.icon
            .set_menu(Some(Box::new(menu(&next, &tray.summary)?)));
    }
    cx.global_mut::<Tray>().counts = next;
    Ok(())
}

/// The tray's 지금 확인: one explicit check of the selected rooms, the same
/// call as the 열람실 page's button. The tray has nowhere to show an error,
/// so a refusal is logged.
fn start_check(cx: &mut App) {
    let start = cx
        .global::<Backend>()
        .run(|app| async move { app.studium().start().await.map(drop) });
    cx.spawn(async move |_| {
        if let Err(error) = start.await {
            eprintln!("열람실: 트레이에서 좌석 확인을 시작하지 못했습니다: {error}");
        }
    })
    .detach();
}

/// The tray's 미니 창 열기: opens the mini window or focuses the open one,
/// as the page's button does, with the click's activation token (Linux) for
/// that window alone; a refusal is logged.
fn open_mini(token: Option<String>, cx: &mut App) {
    let open = mini::open(token, cx);
    cx.spawn(async move |_| {
        if let Err(error) = open.await {
            eprintln!("열람실: 트레이에서 미니 창을 열지 못했습니다: {error}");
        }
    })
    .detach();
}

fn icon() -> Result<Icon, String> {
    #[cfg(target_os = "macos")]
    let png = include_bytes!("../../../assets/icons/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    let png = include_bytes!("../../../assets/icons/32x32.png");
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = image.dimensions();
    // Keep the template at 18 points, the height tray-icon previously used.
    // Windows ignores the scale and uses the existing 32×32 icon.
    Icon::from_rgba_with_scale(image.into_raw(), width, height, f64::from(height) / 18.0)
        .map_err(|error| error.to_string())
}

/// Runs the menu's clicks on the UI thread. muda calls the handler on the
/// thread that runs the OS loop, so it only forwards the ID, and on Linux the
/// click's activation token, which the window needs to come forward on
/// Wayland (#647; the vendored tray-icon keeps it).
fn serve(cx: &mut App) {
    let (open, quit) = (MenuId::new(OPEN), MenuId::new(QUIT));
    let (check, mini) = (MenuId::new(STUDIUM_CHECK), MenuId::new(STUDIUM_MINI));
    let (settings, inbox) = (MenuId::new(SETTINGS), MenuId::new(INBOX));
    let (tasks, due_today) = (MenuId::new(TASKS), MenuId::new(DUE_TODAY));
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    MenuEvent::set_event_handler(Some(Arc::new(move |event| {
        #[cfg(target_os = "linux")]
        let token = tray_icon::take_xdg_activation_token();
        #[cfg(not(target_os = "linux"))]
        let token = None;
        let _ = sender.send((event.id, token));
    })));
    cx.spawn(async move |cx| {
        while let Some((id, token)) = receiver.recv().await {
            if id == open {
                cx.update(|cx| crate::window::show_main_activated(token, cx));
            } else if id == quit {
                cx.update(|cx| cx.quit());
            } else if id == check {
                cx.update(start_check);
            } else if id == mini {
                cx.update(|cx| open_mini(token, cx));
            } else if id == settings {
                cx.update(|cx| go_with_token(Go::Settings, token, cx));
            } else if id == inbox {
                cx.update(|cx| go_with_token(Go::Open(Page::Inbox), token, cx));
            } else if id == tasks {
                cx.update(|cx| go_with_token(Go::Open(Page::Tasks), token, cx));
            } else if id == due_today {
                cx.update(|cx| go_with_token(Go::Open(Page::Opportunities), token, cx));
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::{
        labels, shortcut_entries, studium_entries, Counts, Entry, Summary, DUE_TODAY, INBOX,
        STUDIUM_CHECK, STUDIUM_MINI, TASKS,
    };

    #[test]
    fn the_studium_submenu_offers_its_two_actions_only_while_studium_is_on() {
        assert_eq!(studium_entries(&Summary::default()), []);
        let summary = |running| Summary {
            rows: vec![
                "로욜라 인벤툼 I · 빈 12석 · 12/15 오후 3:05".into(),
                "K관 열람실 · 확인 실패".into(),
            ],
            tooltip: String::new(),
            running,
        };
        let entries = |check| {
            vec![
                Entry::Row("로욜라 인벤툼 I · 빈 12석 · 12/15 오후 3:05".into()),
                Entry::Row("K관 열람실 · 확인 실패".into()),
                Entry::Separator,
                Entry::Action {
                    id: STUDIUM_CHECK,
                    label: "지금 확인".into(),
                    enabled: check,
                },
                Entry::Action {
                    id: STUDIUM_MINI,
                    label: "미니 창 열기".into(),
                    enabled: true,
                },
            ]
        };
        assert_eq!(studium_entries(&summary(false)), entries(true));
        // A running check disables 지금 확인; 미니 창 열기 stays.
        assert_eq!(studium_entries(&summary(true)), entries(false));
    }

    #[test]
    fn the_page_shortcuts_show_the_window_counts_and_omit_off_pages() {
        let action = |id, label: &str| Entry::Action {
            id,
            label: label.into(),
            enabled: true,
        };
        assert_eq!(
            shortcut_entries(&Counts {
                inbox: Some(1200),
                tasks: Some(3),
                due_today: Some(2),
            }),
            [
                action(INBOX, "받은 소식 — 읽지 않은 공지 1,200개"),
                action(TASKS, "과제·마감 — 남은 과제 3개"),
                action(DUE_TODAY, "오늘 마감 2개"),
            ]
        );
        // A zero count keeps the page's entry without a count; a page whose
        // extension is off has no entry, nor does a day with no deadline.
        assert_eq!(
            shortcut_entries(&Counts {
                inbox: Some(0),
                tasks: Some(0),
                due_today: Some(0),
            }),
            [action(INBOX, "받은 소식"), action(TASKS, "과제·마감")]
        );
        assert_eq!(shortcut_entries(&Counts::default()), []);
    }

    #[test]
    fn the_menu_names_the_build() {
        assert_eq!(labels("Rhythm"), ["Rhythm 열기", "Rhythm 종료"]);
        assert_eq!(
            labels("Rhythm Validation"),
            ["Rhythm Validation 열기", "Rhythm Validation 종료"]
        );
        // Test builds are validation builds.
        assert_eq!(labels(crate::PRODUCT_NAME)[1], "Rhythm Validation 종료");
    }
}
