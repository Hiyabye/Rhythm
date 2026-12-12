use super::*;
use crate::{
    app::{
        tests::{config, Views},
        Config, OpenError,
    },
    updater::tests::{
        pending_body, response, Script, KEY, LINUX_FILE, MACOS_FILE, PAYLOAD, SUPPORTED,
        WINDOWS_FILE,
    },
};
use std::path::Path;
use tokio::{
    sync::oneshot,
    time::{advance, timeout},
};

fn keyed() -> Config {
    Config {
        updater: Some(UpdaterConfig {
            public_key: KEY,
            current_version: "1.0.0",
            endpoint: None,
        }),
        ..config()
    }
}

fn open(root: &Path, script: &Script) -> App {
    let mut app = App::open_in_dir(root.join("data"), &root.join("resources"), keyed()).unwrap();
    client_mut(&mut app).set_transport(script.clone());
    app
}

fn client_mut(app: &mut App) -> &mut Client {
    let state = Arc::get_mut(&mut app.updater).unwrap();
    Arc::get_mut(state.client.as_mut().unwrap()).unwrap()
}

#[tokio::test]
async fn the_loopback_override_is_accepted_only_for_a_nonproduction_loopback_build() {
    let profile = tempfile::tempdir().unwrap();
    let data = profile.path().join("data");
    let configured = |identifier: &str, endpoint| {
        let mut config = keyed();
        config.identifier = identifier.into();
        config.updater.as_mut().unwrap().endpoint = Some(endpoint);
        config
    };
    const LOOPBACK: &str = "http://127.0.0.1:4117/local/latest.json";
    // Exercise the same guarded configuration path as App::open, but keep
    // even a build with the guard removed away from any real profile.
    let open = |config| App::open_in_dir(data.clone(), profile.path(), config);
    for production in [
        crate::paths::IDENTIFIER,
        "IO.github.hiyabye.Rhythm",
        "io.github.hiyabye.rhythm.",
    ] {
        assert!(matches!(
            open(configured(production, LOOPBACK)),
            Err(OpenError::Failed(_))
        ));
    }
    for bad in [
        "https://127.0.0.1:4117/latest.json",
        "http://127.0.0.1/latest.json",
        "http://127.0.0.1:0/latest.json",
        "http://127.0.0.1:65536/latest.json",
        "http://127.0.0.1:4117",
        "http://127.0.0.1:4117/",
        "http://127.1:4117/latest.json",
        "http://localhost:4117/latest.json",
        "http://127.0.0.1:4117@127.0.0.1:4117/latest.json",
        "http://@127.0.0.1:4117/latest.json",
        "http://127.0.0.1:4117/latest.json?",
        "http://127.0.0.1:4117/latest.json#",
        "http://127.0.0.1:4117/%2E%2e/latest.json",
    ] {
        let config = configured("io.github.hiyabye.rhythm.updater.test", bad);
        assert!(matches!(open(config), Err(OpenError::Failed(_))), "{bad}");
    }
    assert!(!data.exists());
    let app = App::open_in_dir(
        data,
        profile.path(),
        configured("io.github.hiyabye.rhythm.updater.test", LOOPBACK),
    )
    .unwrap();
    assert!(app.updater().configured());
}

#[tokio::test(start_paused = true)]
async fn unconfigured_updater_has_no_client_or_automatic_task() {
    let profile = tempfile::tempdir().unwrap();
    let app = App::open_in_dir(profile.path().join("data"), profile.path(), config()).unwrap();
    app.start(None);
    assert!(!app.updater().configured());
    assert_eq!(app.updater().check().await.unwrap_err(), NOT_CONFIGURED);
    assert_eq!(
        app.updater()
            .download(|_| panic!("unexpected progress"))
            .await
            .err()
            .as_deref(),
        Some(NOT_CONFIGURED)
    );
    assert_eq!(
        app.updater().auto_check().unwrap(),
        AutoCheck {
            enabled: true,
            available: None
        }
    );
    assert!(app.updater.client.is_none());
    assert!(app.updater.task.lock().unwrap().is_none());
    advance(FIRST_WAKE + HOURLY_WAKE).await;
    assert!(app.settings().update_check_due());
    app.shutdown().await;
}

#[tokio::test]
async fn malformed_build_config_fails_open_before_creating_a_profile() {
    let profile = tempfile::tempdir().unwrap();
    let data = profile.path().join("data");
    for (key, version, error) in [
        (
            "not base64",
            "1.0.0",
            "이 빌드의 업데이트 서명 키가 올바르지 않습니다.",
        ),
        (KEY, "1.0", "이 빌드의 앱 버전이 올바르지 않습니다."),
    ] {
        let config = || Config {
            updater: Some(UpdaterConfig {
                public_key: key,
                current_version: version,
                endpoint: None,
            }),
            ..config()
        };
        let result = App::open_in_dir(data.clone(), profile.path(), config());
        assert!(matches!(result, Err(OpenError::Failed(message)) if message == error));
        assert!(!data.exists());
        assert!(matches!(App::open(config()), Err(OpenError::Failed(message)) if message == error));
    }
}

#[tokio::test(start_paused = true)]
async fn checks_and_downloads_share_one_flight_and_shutdown_joins_it() {
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let entered = Arc::new(Notify::new());
    script.push(Ok(pending_body(entered.clone())));
    let app = Arc::new(open(profile.path(), &script));
    let first = tokio::spawn({
        let app = app.clone();
        async move { app.updater().check().await }
    });
    entered.notified().await;
    assert_eq!(app.updater().check().await.unwrap_err(), ALREADY_RUNNING);
    assert_eq!(
        app.updater().download(|_| {}).await.err().as_deref(),
        Some(ALREADY_RUNNING)
    );
    app.start(None);
    tick(FIRST_WAKE).await;
    assert_eq!(script.requests().len(), 1);
    assert!(app.settings().update_check_due());
    app.shutdown().await;
    assert!(!app.updater.slot.running());
    assert_eq!(
        first.await.unwrap().unwrap_err(),
        Error::Cancelled.message()
    );
    assert_eq!(
        app.updater().check().await.unwrap_err(),
        Error::Cancelled.message()
    );
    tick(HOURLY_WAKE).await;
    assert_eq!(script.requests().len(), 1);
}

#[tokio::test]
async fn manual_check_remembers_success_and_clears_an_old_result_when_up_to_date() {
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let app = open(profile.path(), &script);
    assert!(app.updater().configured());
    script.manifest("9.9.9");
    let result = app.updater().check().await;
    if SUPPORTED {
        let update = result.unwrap().unwrap();
        assert_eq!(update.version, "9.9.9");
        assert_eq!(app.updater().auto_check().unwrap().available, Some(update));
    } else {
        assert_eq!(result.unwrap_err(), Error::NoTarget.message());
    }
    assert!(
        app.settings().update_check_due(),
        "manual checks do not write the auto timestamp"
    );
    script.push(Err(Error::Network));
    assert_eq!(
        app.updater().check().await.unwrap_err(),
        "업데이트 정보를 확인하지 못했습니다. 네트워크 연결을 확인한 뒤 다시 시도해 주세요. 현재 앱과 데이터는 그대로입니다."
    );
    assert_eq!(
        app.updater().auto_check().unwrap().available.is_some(),
        SUPPORTED
    );
    script.manifest("1.0.0");
    assert_eq!(app.updater().check().await, Ok(None));
    assert_eq!(app.updater().auto_check().unwrap().available, None);
    assert_eq!(script.requests().len(), 3);
}

#[tokio::test(start_paused = true)]
async fn download_rechecks_with_maintenance_then_releases_on_cancel_and_success() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let app = Arc::new(open(profile.path(), &script));
    let entered = Arc::new(Notify::new());
    script.manifest("9.9.9");
    script.push(Ok(pending_body(entered.clone())));
    let job = tokio::spawn({
        let app = app.clone();
        async move { app.updater().download(|_| {}).await }
    });
    entered.notified().await;
    assert!(app.exclusive_maintenance().await.is_err());
    assert_eq!(app.updater().check().await.unwrap_err(), ALREADY_RUNNING);
    app.updater().cancel();
    assert_eq!(
        job.await.unwrap().err().as_deref(),
        Some(Error::Cancelled.message())
    );
    drop(app.exclusive_maintenance().await.unwrap());

    script.manifest("9.9.9");
    script.push(Ok(response(PAYLOAD)));
    let mut events = Vec::new();
    let (info, kind, name, bytes) = app
        .updater()
        .download(|progress| events.push(progress))
        .await
        .unwrap()
        .into_parts();
    assert_eq!(info.version, "9.9.9");
    assert_eq!(
        kind,
        if cfg!(target_os = "macos") {
            PackageKind::MacAppArchive
        } else if cfg!(windows) {
            PackageKind::WindowsNsis
        } else {
            PackageKind::LinuxAppImage
        }
    );
    assert_eq!(
        name,
        if cfg!(target_os = "macos") {
            MACOS_FILE
        } else if cfg!(windows) {
            WINDOWS_FILE
        } else {
            LINUX_FILE
        }
    );
    assert_eq!(bytes, PAYLOAD);
    assert!(matches!(
        events.first(),
        Some(Progress::Downloading {
            downloaded: 0,
            total: Some(_)
        })
    ));
    assert_eq!(events.last(), Some(&Progress::Verifying));
    assert_eq!(
        script
            .requests()
            .iter()
            .map(|(_, accept)| *accept)
            .collect::<Vec<_>>(),
        [
            "application/json",
            "application/octet-stream",
            "application/json",
            "application/octet-stream"
        ]
    );
    drop(app.exclusive_maintenance().await.unwrap());
    app.shutdown().await;
}

fn block_verification(app: &mut App) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
    let (entered, wait_for_entry) = oneshot::channel();
    let (release, wait_for_release) = oneshot::channel();
    let barrier = Mutex::new(Some((entered, wait_for_release)));
    client_mut(app).before_verify = Some(Box::new(move || {
        let (entered, wait_for_release) = barrier.lock().unwrap().take().unwrap();
        entered.send(()).unwrap();
        let _ = wait_for_release.blocking_recv();
    }));
    (wait_for_entry, release)
}

#[tokio::test]
async fn dropped_download_leaves_maintenance_with_the_verifier_until_it_exits() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.manifest("9.9.9");
    script.push(Ok(response(PAYLOAD)));
    let mut app = open(profile.path(), &script);
    let (entered, release) = block_verification(&mut app);
    let app = Arc::new(app);
    let download = tokio::spawn({
        let app = app.clone();
        async move { app.updater().download(|_| {}).await }
    });
    timeout(Duration::from_secs(5), entered)
        .await
        .unwrap()
        .unwrap();

    download.abort();
    assert!(matches!(download.await, Err(error) if error.is_cancelled()));
    assert!(app.updater.slot.running());
    assert!(app.exclusive_maintenance().await.is_err());

    release.send(()).unwrap();
    timeout(Duration::from_secs(5), app.updater.slot.wait())
        .await
        .unwrap();
    drop(app.exclusive_maintenance().await.unwrap());
    app.shutdown().await;
}

#[tokio::test]
async fn shutdown_joins_a_running_verification() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.manifest("9.9.9");
    script.push(Ok(response(PAYLOAD)));
    let mut app = open(profile.path(), &script);
    let (entered, release) = block_verification(&mut app);
    let app = Arc::new(app);
    let views = Arc::new(Views::default());
    app.start(Some(views.clone()));
    let download = tokio::spawn({
        let app = app.clone();
        async move { app.updater().download(|_| {}).await }
    });
    timeout(Duration::from_secs(5), entered)
        .await
        .unwrap()
        .unwrap();
    let mut shutdown = tokio::spawn({
        let app = app.clone();
        async move { app.shutdown().await }
    });
    assert!(timeout(Duration::from_millis(100), &mut shutdown)
        .await
        .is_err());
    assert!(app.exiting());
    assert!(app.updater.slot.running());
    assert!(app.exclusive_maintenance().await.is_err());
    // Exit must join the updater before it shuts down other app components.
    assert_eq!(views.shutdowns.load(Ordering::Acquire), 0);

    release.send(()).unwrap();
    timeout(Duration::from_secs(5), shutdown)
        .await
        .unwrap()
        .unwrap();
    assert!(!app.updater.slot.running());
    assert!(app.operation_gate.ensure_open().is_ok());
    assert_eq!(views.shutdowns.load(Ordering::Acquire), 1);
    assert_eq!(
        download.await.unwrap().err().as_deref(),
        Some(Error::Cancelled.message())
    );
}

#[tokio::test]
async fn verifier_task_failure_has_a_generic_error_and_releases_maintenance() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.manifest("9.9.9");
    script.push(Ok(response(PAYLOAD)));
    let mut app = open(profile.path(), &script);
    client_mut(&mut app).before_verify =
        Some(Box::new(|| panic!("injected verifier task failure")));
    assert_eq!(
        app.updater().download(|_| {}).await.err().as_deref(),
        Some("현재 앱과 데이터는 그대로입니다. 잠시 후 다시 시도해 주세요.")
    );
    assert!(!app.updater.slot.running());
    drop(app.exclusive_maintenance().await.unwrap());
}

#[tokio::test]
async fn network_errors_name_the_failed_download_stage() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let app = open(profile.path(), &script);
    script.push(Err(Error::Network));
    assert_eq!(
        app.updater().download(|_| {}).await.err().as_deref(),
        Some("업데이트 정보를 다시 확인하지 못했습니다. 네트워크 연결을 확인한 뒤 다시 시도해 주세요. 현재 앱과 데이터는 그대로입니다.")
    );
    script.manifest("9.9.9");
    script.push(Err(Error::Network));
    assert_eq!(
        app.updater().download(|_| {}).await.err().as_deref(),
        Some("업데이트를 내려받거나 검증하지 못했습니다. 네트워크 연결을 확인한 뒤 다시 시도해 주세요. 현재 앱과 데이터는 그대로입니다.")
    );
}

#[tokio::test]
async fn failed_verification_never_returns_staged_bytes() {
    if !SUPPORTED {
        return;
    }
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let app = open(profile.path(), &script);
    script.manifest("9.9.9");
    script.push(Ok(response(b"modified")));
    let result = app.updater().download(|_| {}).await;
    assert_eq!(
        result.err().as_deref(),
        Some(Error::Signature.message()),
        "tampered package must never leave core"
    );
    drop(app.exclusive_maintenance().await.unwrap());
    script.manifest("1.0.0");
    assert_eq!(
        app.updater().download(|_| {}).await.err().as_deref(),
        Some(NO_UPDATE)
    );
}

async fn tick(duration: Duration) {
    advance(duration).await;
    tokio::task::yield_now().await;
}

#[tokio::test(start_paused = true)]
async fn auto_loop_waits_a_minute_records_only_success_and_stops_at_shutdown() {
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    script.push(Err(Error::Network));
    script.manifest(if SUPPORTED { "9.9.9" } else { "1.0.0" });
    let app = open(profile.path(), &script);
    let mut events = app.events();
    app.start(None);
    tokio::task::yield_now().await;
    tick(Duration::from_secs(59)).await;
    assert!(script.requests().is_empty());
    tick(Duration::from_secs(1)).await;
    assert_eq!(script.requests().len(), 1);
    assert!(app.settings().update_check_due());
    assert!(events.try_recv().is_err());

    tick(HOURLY_WAKE).await;
    assert_eq!(script.requests().len(), 2);
    assert!(!app.settings().update_check_due());
    if SUPPORTED {
        let Event::UpdateAvailable(info) = events.try_recv().unwrap() else {
            panic!("expected update event")
        };
        assert_eq!(info.version, "9.9.9");
        assert_eq!(app.updater().auto_check().unwrap().available, Some(info));
    } else {
        assert!(events.try_recv().is_err());
    }
    tick(HOURLY_WAKE).await;
    assert_eq!(script.requests().len(), 2);
    app.shutdown().await;
    assert!(app.updater.task.lock().unwrap().is_none());
    tick(HOURLY_WAKE).await;
    assert_eq!(script.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn auto_loop_skips_while_disabled_and_during_maintenance() {
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let app = open(profile.path(), &script);
    app.settings().set_update_check(false).unwrap();
    app.start(None);
    tokio::task::yield_now().await;
    tick(FIRST_WAKE).await;
    assert!(script.requests().is_empty());

    app.settings().set_update_check(true).unwrap();
    let maintenance = app.exclusive_maintenance().await.unwrap();
    tick(HOURLY_WAKE).await;
    assert!(script.requests().is_empty());
    drop(maintenance);
    script.manifest("1.0.0");
    tick(HOURLY_WAKE).await;
    assert_eq!(script.requests().len(), 1);
    assert!(!app.settings().update_check_due());
    app.shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn automatic_timeout_does_not_record_or_hold_maintenance() {
    let profile = tempfile::tempdir().unwrap();
    let script = Script::default();
    let entered = Arc::new(Notify::new());
    script.push(Ok(pending_body(entered.clone())));
    let app = open(profile.path(), &script);
    app.start(None);
    entered.notified().await;
    assert!(app.updater.slot.running());
    // The automatic request is still pending while maintenance can acquire.
    drop(app.exclusive_maintenance().await.unwrap());
    assert!(app.updater.slot.running());
    tick(Duration::from_millis(29_999)).await;
    assert!(
        app.updater.slot.running(),
        "the check must still be running at 29.999 seconds"
    );
    assert_eq!(app.updater().auto_check().unwrap().available, None);
    tick(Duration::from_millis(2)).await;
    assert!(!app.updater.slot.running());
    assert!(app.settings().update_check_due());

    let retry = Arc::new(Notify::new());
    script.push(Ok(pending_body(retry.clone())));
    tick(HOURLY_WAKE).await;
    retry.notified().await;
    assert!(app.updater.slot.running());
    app.shutdown().await;
    assert!(!app.updater.slot.running());
    assert!(app.settings().update_check_due());
}
