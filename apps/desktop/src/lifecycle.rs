//! The app's lifecycle around the main window (#344): the tray, whether a
//! launch opens the window, and quitting on a termination signal.

use gpui_kit::{App, Global};
use rhythm_core::{app::App as Rhythm, lifecycle::LaunchMode};

/// Whether the tray was installed. Without it closing the main window quits,
/// and a login launch never stays hidden: nothing could bring the window back.
struct TrayAvailable(bool);

impl Global for TrayAvailable {}

pub(crate) fn tray_available(cx: &App) -> bool {
    cx.try_global::<TrayAvailable>().is_some_and(|tray| tray.0)
}

/// Installs the tray, then opens the main window unless this launch starts
/// hidden: a login launch with 로그인 후 창 숨기기 on, or a manual `--hidden`.
pub(crate) fn start(app: &Rhythm, cx: &mut App) {
    let tray = crate::tray::install(cx);
    cx.set_global(TrayAvailable(tray));
    let launch = LaunchMode::current();
    if launch.start_hidden(app.settings().lifecycle().start_hidden, tray) {
        return;
    }
    if launch.autostart {
        // Starting at login does not take focus from the app in use.
        crate::window::reveal_main(cx);
    } else {
        crate::window::show_main(cx);
    }
}

/// Quits normally on SIGTERM, SIGINT or SIGHUP, so the quit hook stops every
/// job and reaps the embedding server, as the Tauri app does (#273). SIGKILL
/// and crashes are left to `intelligence::stop_orphan` at the next launch.
#[cfg(unix)]
pub(crate) fn quit_on_signal(runtime: &tokio::runtime::Runtime, cx: &mut App) {
    use tokio::signal::unix::{signal, SignalKind};
    // The signal streams need the runtime's reactor; GPUI awaits only the end.
    let received = runtime.spawn(async {
        let (Ok(mut term), Ok(mut interrupt), Ok(mut hangup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
            signal(SignalKind::hangup()),
        ) else {
            eprintln!("종료 신호 처리를 설정하지 못했습니다.");
            return false;
        };
        tokio::select! {
            _ = term.recv() => {}
            _ = interrupt.recv() => {}
            _ = hangup.recv() => {}
        }
        true
    });
    cx.spawn(async move |cx| {
        if received.await.unwrap_or(false) {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}
