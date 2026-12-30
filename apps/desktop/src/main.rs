//! The GPUI desktop app (#339), built on `rhythm-core`. It opens the core app
//! (or the refused-open window), sets up the UI, the tray, the app menu and
//! the single-instance listener, shows the main window and stops the core app
//! at quit.
// A release build is a GUI app on Windows, with no console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod a11y;
mod activation;
#[cfg(target_os = "linux")]
mod appimage;
mod archive;
mod autostart;
mod backend;
mod backup;
mod calendar;
mod cli;
mod clock;
mod dday;
mod decorations;
mod dialog;
mod fonts;
#[cfg(test)]
mod glossary_tests;
mod icon;
// `build.rs` picks the build's identity with it; the crate only tests it.
#[cfg(test)]
mod identity;
mod instance;
#[cfg(target_os = "linux")]
mod launcher;
mod lifecycle;
mod mail;
mod meals;
mod menu;
mod motion;
mod nav;
mod preview;
mod progress;
mod reader;
mod settings;
mod setup;
mod shell;
mod sidebar;
mod startup;
mod states;
mod studium;
mod tasks;
mod theme;
mod today;
mod tray;
#[cfg(test)]
mod ui_test;
mod updater;
#[cfg(target_os = "linux")]
mod wayland_activation;
mod window;
mod window_level;

use backend::Backend;
use gpui_kit::*;
use rhythm_core::app::{App as Rhythm, Config, UpdaterConfig};
use std::sync::Arc;

/// `Rhythm/<version>`: this crate carries the release version.
const USER_AGENT: &str = concat!("Rhythm/", env!("CARGO_PKG_VERSION"));

/// The build's identity (`identity.rs`, chosen by `build.rs`). Only a
/// release-profile build without debug assertions and without
/// `RHYTHM_VALIDATION_BUILD` is the production app, which opens the real
/// profile; every other build is the validation app, which honors
/// `RHYTHM_VALIDATION_DATA_DIR` (`rhythm_core::paths`).
const IDENTIFIER: &str = env!("RHYTHM_BUILD_IDENTIFIER");

/// The build's product name: Rhythm, or Rhythm Validation for every
/// validation build. The app's own chrome (window titles, the tray, the
/// macOS app menu) shows it, so a validation app running beside the
/// production one can be told apart (#618); the brand rows stay "Rhythm".
/// On Windows it also names the Start Menu shortcut the notification
/// identity looks for; only the production app is `Rhythm`, so the
/// validation app never reads the installed app's.
const PRODUCT_NAME: &str = env!("RHYTHM_BUILD_PRODUCT_NAME");

/// Every window's `app_id` on Linux: the build's identifier, by which the
/// desktop groups its windows. GPUI raises a Wayland window
/// (`activate_window`) only when it has one (#647). Other platforms keep
/// their own identity (the AUMID on Windows), so it stays unset there.
fn window_app_id() -> Option<String> {
    cfg!(target_os = "linux").then(|| IDENTIFIER.into())
}

fn init_gpui_kit(cx: &mut App) {
    gpui_kit::init(cx);
    gpui_kit::component::set_locale("ko");
}

fn main() {
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|argument| argument.to_string_lossy().into_owned())
        .collect();
    // The agent CLI (#585) answers and exits before any part of the app
    // starts: no window, launch handoff, notification identity or launcher.
    if args.first().map(String::as_str) == Some(cli::SUBCOMMAND) {
        // Core falls back to the production identity without it.
        #[cfg(windows)]
        rhythm_core::windows_identity::init(IDENTIFIER, Some(PRODUCT_NAME));
        std::process::exit(cli::main(&args[1..]));
    }
    // The uninstaller's last call before it deletes the app (not for an update).
    #[cfg(windows)]
    if args.first().map(String::as_str) == Some(cli::REMOVE_COMMAND) {
        std::process::exit(cli::path_command::uninstall());
    }
    // Read and remove before the runtime starts any threads or children.
    let relaunch = instance::take_update_relaunch();
    #[cfg(windows)]
    {
        // Before any notification URI is read: its prefixes come from here.
        rhythm_core::windows_identity::init(IDENTIFIER, Some(PRODUCT_NAME));
        if let Err(error) = rhythm_core::notification::windows::initialize_process_identity() {
            eprintln!("Windows 알림 프로세스 식별자를 설정하지 못했습니다: {error}");
        }
        dialog::start_in_documents();
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("rhythm-core")
        .build()
    {
        Ok(runtime) => Arc::new(runtime),
        Err(error) => {
            eprintln!("Rhythm을 시작하지 못했습니다: {error}");
            std::process::exit(1);
        }
    };
    let (shell, commands) = shell::GpuiShell::new();
    // Before the UI starts: it takes the data-directory lock, then opens the store.
    let shell = Arc::new(shell);
    let open = || {
        Rhythm::open(Config {
            identifier: IDENTIFIER.into(),
            user_agent: USER_AGENT,
            updater: option_env!("RHYTHM_UPDATER_PUBKEY")
                .map(str::trim)
                .filter(|key| !key.is_empty())
                .map(|public_key| UpdaterConfig {
                    public_key,
                    current_version: env!("CARGO_PKG_VERSION"),
                    endpoint: option_env!("RHYTHM_UPDATER_ENDPOINT"),
                }),
            runtime: runtime.handle().clone(),
            shell: shell.clone(),
        })
    };
    let forward = || {
        let token = instance::activation_token();
        let handed = rhythm_core::paths::data_root(IDENTIFIER)
            .map(|root| runtime.block_on(instance::forward(&root, &args, token.as_deref())));
        match handed {
            Ok(Ok(())) => true,
            Ok(Err(error)) | Err(error) => {
                eprintln!("{error}");
                false
            }
        }
    };
    let Some(opened) = instance::open_or_forward(relaunch, open, forward, std::thread::sleep)
    else {
        return;
    };
    #[cfg(windows)]
    if opened.is_ok() {
        runtime.spawn_blocking(updater::cleanup_staging);
    }
    #[cfg(target_os = "linux")]
    if opened.is_ok() {
        runtime.spawn_blocking(launcher::install);
    }
    let snapshot = opened
        .as_ref()
        .ok()
        .and_then(|app| runtime.block_on(app.settings().snapshot()).ok());
    // Read before the first window, so a saved light or dark theme never
    // flashes the other one.
    let saved_theme = snapshot
        .as_ref()
        .map(|snapshot| snapshot.settings.theme.clone());
    // At every launch, even one that opens no window: a moved app or
    // AppImage needs a fresh launcher, a switched-off one none.
    if let Some(snapshot) = &snapshot {
        let cli = snapshot
            .extensions
            .iter()
            .any(|extension| extension.id == rhythm_core::extensions::CLI && extension.enabled);
        runtime.spawn_blocking(move || cli::path_command::sync(cli));
    }

    // gpui-component's own icons (check marks, select carets), which its
    // controls load by asset path.
    let application = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    application.on_reopen(window::show_main);
    application.run(move |cx: &mut App| {
        init_gpui_kit(cx);
        // Right after `gpui_component::init`, which starts GPUI's system
        // notifications: their delegate would otherwise take every click,
        // including the one that launched Rhythm (#625).
        #[cfg(target_os = "macos")]
        let unclaimed_clicks = activation::listen_for_unclaimed_clicks();
        dialog::init(cx);
        a11y::init(cx);
        reader::init(cx);
        preview::init(cx);
        fonts::register(cx);
        theme::set(saved_theme.unwrap_or_else(|| "system".into()), cx);
        // Closing the last window quits only when the app decides to
        // (`window::should_close`), on every platform.
        cx.set_quit_mode(QuitMode::Explicit);
        menu::install(cx);
        let app = match opened {
            Ok(app) => Arc::new(app),
            Err(error) => return startup::show(error, cx),
        };
        shell::serve(commands, cx);
        shell::forward_events(app.events(), cx);
        cx.set_global(Backend {
            app: app.clone(),
            runtime: runtime.clone(),
        });
        menu::load(cx);
        cx.on_app_quit(|cx| {
            // While the mini window still exists.
            studium::mini::save_on_exit(cx);
            // Blocks the UI thread until every job and loop has stopped. The
            // shell's commands only queue, so
            // nothing core waits for needs this thread.
            if let Some(backend) = cx.try_global::<Backend>() {
                backend.runtime.block_on(backend.app.shutdown());
            }
            async {}
        })
        .detach();
        instance::listen(app.data_root(), &runtime, cx);
        instance::serve_cli(app.clone(), &runtime);
        lifecycle::start(&app, cx);
        activation::dispatch(&args, cx);
        #[cfg(target_os = "macos")]
        activation::serve_unclaimed_clicks(unclaimed_clicks, app.clone(), &runtime);
        #[cfg(unix)]
        lifecycle::quit_on_signal(&runtime, cx);
        app.start(Some(studium::worker::Views::new(
            app.studium_view_parts(),
            runtime.handle().clone(),
            cx,
        )));
    });
}

#[cfg(test)]
mod packaging_tests {
    use super::identity::{self, Build, Identity, Kind};
    use super::{IDENTIFIER, PRODUCT_NAME};

    /// The vendored `Button` eases its hover colors (#570); re-vendoring
    /// `gpui-component` must port that change, as its README says.
    #[test]
    fn the_vendored_button_keeps_its_eased_hover() {
        let button = include_str!("../../../vendor/gpui-component/src/button/button.rs");
        for part in [
            "fn eased_colors(",
            "fn hover_tracker(",
            "ReducedMotion::Continue",
        ] {
            assert!(button.contains(part), "vendored Button lost `{part}`");
        }
        assert!(
            !button.contains(".hover(|this| {"),
            "vendored Button switches hover colors instantly again"
        );
        let motion = include_str!("motion/mod.rs");
        for constant in [
            "RHYTHM_HOVER_IN_MS: u64 = 80;",
            "RHYTHM_HOVER_OUT_MS: u64 = 180;",
        ] {
            assert!(button.contains(constant), "{constant}");
        }
        assert!(motion.contains("HOVER_IN: u64 = 80;") && motion.contains("HOVER_OUT: u64 = 180;"));
    }

    #[test]
    fn every_component_locale_key_has_a_korean_translation() {
        let yaml = include_str!("../../../vendor/gpui-component/locales/ui.yml");
        let mut section = "";
        let mut key = "";
        let mut keys = Vec::new();
        let mut translated = Vec::new();
        for line in yaml.lines() {
            if line.starts_with("  ") && !line.starts_with("    ") && line.ends_with(':') {
                key = line.trim().trim_end_matches(':');
            } else if !line.starts_with(' ') && line.ends_with(':') {
                section = line.trim_end_matches(':');
            } else if line.starts_with("    en:") {
                keys.push(format!("{section}.{key}"));
            } else if line.starts_with("  en:") {
                // A top-level key (such as `Copy`) holds its translations directly.
                keys.push(section.to_string());
            } else if let Some(value) = line.strip_prefix("    ko:") {
                let value = value.trim();
                assert!(
                    !value.is_empty() && !matches!(value, "\"\"" | "''"),
                    "{section}.{key}"
                );
                translated.push(format!("{section}.{key}"));
            } else if let Some(value) = line.strip_prefix("  ko:") {
                let value = value.trim();
                assert!(
                    !value.is_empty() && !matches!(value, "\"\"" | "''"),
                    "{section}"
                );
                translated.push(section.to_string());
            }
        }
        assert_eq!(keys.len(), 133, "the vendored locale key count");
        let missing: Vec<_> = keys
            .iter()
            .filter(|key| !translated.contains(key))
            .collect();
        assert!(
            missing.is_empty(),
            "locale keys without ko entries ({}): {}",
            missing.len(),
            missing
                .iter()
                .map(|key| key.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }

    /// The uninstaller runs the app with the flag it handles (#585).
    #[test]
    fn the_uninstaller_removes_the_cli_command_with_the_apps_flag() {
        let script = include_str!("../../../scripts/installer-template.nsi");
        let call = format!(
            "ExecWait '\"$INSTDIR\\${{MAINBINARYNAME}}.exe\" {}'",
            super::cli::REMOVE_COMMAND
        );
        assert_eq!(script.matches(&call).count(), 1, "{call}");
    }

    #[test]
    fn compiled_identity_matches_the_manifest_for_this_build() {
        let kind = Kind::select(Build {
            release_profile: env!("RHYTHM_BUILD_PROFILE") == "release",
            debug_assertions: cfg!(debug_assertions),
            switch: option_env!("RHYTHM_VALIDATION_BUILD"),
        })
        .unwrap();
        if cfg!(debug_assertions) || env!("RHYTHM_BUILD_PROFILE") != "release" {
            assert_eq!(kind, Kind::Validation);
        }
        assert_eq!(
            identity::from_manifest(include_str!("../Cargo.toml"), kind),
            Ok(Identity {
                identifier: IDENTIFIER,
                product_name: PRODUCT_NAME,
            })
        );
    }
}
