//! The tray icon and its menu (`tray-icon`, the crate the Tauri app uses).
//! It is created on the UI thread once GPUI's loop runs, which pumps the OS
//! messages it needs; menu clicks arrive on a channel a GPUI task drains.

use gpui_kit::{App, Global};
use tray_icon::{
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

/// Keeps the tray icon alive for the life of the app.
struct Tray(#[allow(dead_code, reason = "dropping it removes the icon")] TrayIcon);

impl Global for Tray {}

/// Installs the tray, returning whether it exists. Without it, closing the
/// window must quit: nothing else could bring a hidden window back on Windows.
pub(crate) fn install(cx: &mut App) -> bool {
    match build() {
        Ok((tray, open, quit)) => {
            cx.set_global(Tray(tray));
            serve(open, quit, cx);
            true
        }
        Err(error) => {
            eprintln!("Lifecycle: 시스템 트레이를 만들지 못했습니다: {error}");
            false
        }
    }
}

fn build() -> Result<(TrayIcon, MenuId, MenuId), String> {
    let open = MenuItem::new("Rhythm 열기", true, None);
    let quit = MenuItem::new("Rhythm 종료", true, None);
    let menu = Menu::new();
    menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit])
        .map_err(|error| error.to_string())?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(true)
        .with_tooltip("Rhythm")
        .with_icon(icon()?)
        // The monochrome template follows the macOS menu bar's appearance.
        .with_icon_as_template(cfg!(target_os = "macos"))
        .build()
        .map_err(|error| error.to_string())?;
    Ok((tray, open.id().clone(), quit.id().clone()))
}

fn icon() -> Result<Icon, String> {
    // The Tauri app's icons, until the cutover moves them (#356).
    #[cfg(target_os = "macos")]
    let png = include_bytes!("../../../src-tauri/icons/tray-template.png");
    #[cfg(not(target_os = "macos"))]
    let png = include_bytes!("../../../src-tauri/icons/32x32.png");
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).map_err(|error| error.to_string())
}

/// Runs the menu's clicks on the UI thread. muda calls the handler on the
/// thread that runs the OS loop, so it only forwards the ID.
fn serve(open: MenuId, quit: MenuId, cx: &mut App) {
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = sender.send(event.id);
    }));
    cx.spawn(async move |cx| {
        while let Some(id) = receiver.recv().await {
            if id == open {
                cx.update(crate::window::show_main);
            } else if id == quit {
                cx.update(|cx| cx.quit());
            }
        }
    })
    .detach();
}
