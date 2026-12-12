//! The tray icon and its menu use the `tray-icon` crate.
//! It is created on the UI thread once GPUI's loop runs, which pumps the OS
//! messages it needs; menu clicks arrive on a channel a GPUI task drains.
//! While Studium is on, the display worker puts the read-only 열람실 현황
//! submenu and a summary tooltip on it (#349).

use crate::studium::summary::{self, Summary};
use gpui_kit::{App, Global};
use std::sync::Arc;
use tray_icon::{
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu},
    Icon, TrayIcon, TrayIconBuilder,
};

/// Fixed, so that a menu rebuilt for a new summary keeps its actions.
const OPEN: &str = "open";
const QUIT: &str = "quit";

/// Keeps the tray icon alive for the life of the app, with the summary its
/// menu and tooltip show now.
struct Tray {
    icon: TrayIcon,
    applied: Option<Summary>,
}

impl Global for Tray {}

/// Installs the tray, returning whether it exists. Without it, closing the
/// window must quit: nothing else could bring a hidden window back on Windows.
pub(crate) fn install(cx: &mut App) -> bool {
    match build() {
        Ok(icon) => {
            cx.set_global(Tray {
                icon,
                applied: None,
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
        .with_menu(Box::new(menu(&[])?))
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

/// 「Rhythm 열기」, the 열람실 현황 submenu when there are rows, and 「Rhythm
/// 종료」 (with the build's product name).
fn menu(rows: &[String]) -> Result<Menu, String> {
    let [open, quit] = labels(crate::PRODUCT_NAME);
    let open = MenuItem::with_id(OPEN, open, true, None);
    let quit = MenuItem::with_id(QUIT, quit, true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator()])
        .map_err(|error| error.to_string())?;
    if !rows.is_empty() {
        let items: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                MenuItem::with_id(format!("studium.summary.{index}"), row, false, None)
            })
            .collect();
        let refs: Vec<&dyn tray_icon::menu::IsMenuItem> = items
            .iter()
            .map(|item| item as &dyn tray_icon::menu::IsMenuItem)
            .collect();
        let submenu =
            Submenu::with_items("열람실 현황", true, &refs).map_err(|error| error.to_string())?;
        menu.append_items(&[&submenu, &PredefinedMenuItem::separator()])
            .map_err(|error| error.to_string())?;
    }
    menu.append(&quit).map_err(|error| error.to_string())?;
    Ok(menu)
}

/// Shows the Studium summary on the tray, if one is installed; it never
/// installs one. The menu is replaced only when the rows or the tooltip
/// change, because replacing it closes it while it is open.
pub(crate) fn show_summary(next: Summary, cx: &mut App) -> Result<(), String> {
    let Some(tray) = cx.try_global::<Tray>() else {
        return Ok(());
    };
    if !summary::changed(tray.applied.as_ref(), &next) {
        return Ok(());
    }
    tray.icon.set_menu(Some(Box::new(menu(&next.rows)?)));
    tray.icon
        .set_tooltip(Some(&next.tooltip))
        .map_err(|error| error.to_string())?;
    cx.global_mut::<Tray>().applied = Some(next);
    Ok(())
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
            }
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::labels;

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
