use super::*;
use tokio::time::timeout;

fn fake(mode: &str) -> (tempfile::TempDir, Worker, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let (executable, model) = test_worker::fake_engine(directory.path(), mode);
    (directory, Worker::embedding(&executable), model)
}

fn one() -> Vec<String> {
    vec!["공지".into()]
}

#[cfg(windows)]
#[tokio::test]
async fn job_parent_fixture() {
    let Some(marker) = std::env::var_os("RHYTHM_JOB_TEST_MARKER") else {
        return;
    };
    let directory = std::path::PathBuf::from(std::env::var_os("RHYTHM_JOB_TEST_DIR").unwrap());
    let mut worker = Worker::embedding(&directory.join("llama-server.exe"));
    worker
        .embed(&directory.join("model.gguf"), &["공지".into()])
        .await
        .unwrap();
    let pid = worker.process_id().expect("protected test server started");
    let marker = std::path::PathBuf::from(marker);
    let temporary = marker.with_extension("tmp");
    std::fs::write(&temporary, pid.to_string()).unwrap();
    std::fs::rename(temporary, marker).unwrap();
    // Keep the job handle and server alive until the outer test kills this parent.
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        std::hint::black_box(&worker);
    }
}

#[cfg(windows)]
#[test]
fn killing_parent_terminates_protected_server() {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::process::{Child as StdChild, Command as StdCommand, Stdio as StdStdio};
    use std::time::Instant;
    use windows::Win32::{
        Foundation::{HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    struct ParentGuard(StdChild);
    impl Drop for ParentGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let directory = tempfile::tempdir().unwrap();
    test_worker::fake_engine(directory.path(), "ok");
    // The fixture embeds a single input.
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    let marker = directory.path().join("server-pid");
    let parent = StdCommand::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "intelligence::tests::job_parent_fixture",
            "--nocapture",
        ])
        .env("RHYTHM_JOB_TEST_MARKER", &marker)
        .env("RHYTHM_JOB_TEST_DIR", directory.path())
        .stdin(StdStdio::null())
        .stdout(StdStdio::null())
        .stderr(StdStdio::null())
        .spawn()
        .unwrap();
    let mut parent = ParentGuard(parent);
    let started = Instant::now();
    while !marker.exists() {
        assert!(
            parent.0.try_wait().unwrap().is_none(),
            "parent fixture exited before protecting the server"
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "parent fixture did not start"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid: u32 = std::fs::read_to_string(&marker).unwrap().parse().unwrap();
    // SAFETY: OpenProcess returns an owned, non-inherited handle to this test's child.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.unwrap();
    // SAFETY: ownership of the returned handle transfers to OwnedHandle.
    let process = unsafe { OwnedHandle::from_raw_handle(process.0) };
    // SAFETY: process is a live owned process handle and timeouts are bounded.
    assert_eq!(
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) },
        WAIT_TIMEOUT
    );
    parent.0.kill().unwrap();
    parent.0.wait().unwrap();
    // The server serves forever; only the job can end it.
    assert_eq!(
        unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 10_000) },
        WAIT_OBJECT_0
    );
}

#[tokio::test]
async fn missing_engine_fails_without_crashing() {
    let directory = tempfile::tempdir().unwrap();
    let mut worker = Worker::embedding(&directory.path().join("missing-llama-server"));
    let model = directory.path().join("model.gguf");
    std::fs::write(&model, b"GGUF").unwrap();
    assert!(worker.embed(&model, &one()).await.is_err());
    assert!(worker.process_id().is_none());
    assert_eq!(worker.status().state, "failed");
    worker.shutdown().await;
}

#[tokio::test]
async fn non_gguf_or_missing_models_are_rejected_before_launch() {
    let (directory, mut worker, _) = fake("ok");
    let text = directory.path().join("model.txt");
    std::fs::write(&text, b"GGUF").unwrap();
    for path in [text, directory.path().join("missing.gguf")] {
        assert!(worker.embed(&path, &one()).await.is_err());
        assert!(worker.process_id().is_none());
    }
}

#[tokio::test]
async fn requests_reuse_the_process_and_shutdown_reaps_it() {
    let (directory, mut worker, model) = fake("ok");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    worker.embed(&model, &one()).await.unwrap();
    let status = worker.status();
    assert_eq!(status.state, "ready");
    assert_eq!(status.model.as_deref(), model.to_str());
    assert!(status.detail.unwrap().contains("실제 불러온 백엔드: CPU"));
    let pid = worker.process_id().unwrap();
    worker.embed(&model, &one()).await.unwrap();
    assert_eq!(worker.process_id(), Some(pid));
    worker.shutdown().await;
    assert!(worker.process_id().is_none());
    assert!(worker.status().model.is_none());
}

#[tokio::test]
async fn invalid_inputs_fail_before_starting_a_process() {
    let (_directory, mut worker, model) = fake("ok");
    for inputs in [
        Vec::new(),
        vec![" ".to_string()],
        vec!["가".repeat(3 * 1024)],
        vec!["공지".to_string(); MAX_EMBED_BATCH + 1],
    ] {
        assert!(worker.embed(&model, &inputs).await.is_err());
    }
    assert!(worker.process_id().is_none());
}

#[tokio::test]
async fn failed_loads_and_malformed_responses_reap_the_process() {
    for mode in ["exit", "bad-json", "crash-on-embed"] {
        let (directory, mut worker, model) = fake(mode);
        timeout(Duration::from_secs(30), worker.embed(&model, &one()))
            .await
            .unwrap()
            .unwrap_err();
        assert!(worker.process_id().is_none(), "mode: {mode}");
        assert_eq!(worker.status().state, "failed", "mode: {mode}");
        // A later request starts a fresh process without restarting the app.
        std::fs::write(directory.path().join("mode"), "ok").unwrap();
        std::fs::write(directory.path().join("embed-one"), b"").unwrap();
        worker.embed(&model, &one()).await.unwrap();
        worker.shutdown().await;
    }
}

#[tokio::test]
async fn cancelled_load_or_request_is_reaped_before_reuse() {
    for control in ["load-delay", "embed-delay"] {
        let (directory, mut worker, model) = fake("ok");
        std::fs::write(directory.path().join(control), b"").unwrap();
        std::fs::write(directory.path().join("embed-one"), b"").unwrap();
        let inputs = one();
        tokio::select! {
            result = worker.embed(&model, &inputs) => panic!("finished before cancellation: {result:?}"),
            _ = async {
                while !directory.path().join("entered").exists() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            } => (),
        }
        worker.shutdown().await;
        assert!(worker.process_id().is_none(), "{control}");
        // The delay applies once; a fresh process serves the next request.
        assert_eq!(worker.embed(&model, &one()).await.unwrap().len(), 1);
        worker.shutdown().await;
    }
}

#[tokio::test]
async fn unexpected_exit_is_observed_and_the_next_request_restarts() {
    let (directory, mut worker, model) = fake("ok");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    worker.embed(&model, &one()).await.unwrap();
    worker.server.as_mut().unwrap().kill_for_test().await;
    assert_eq!(worker.status().state, "failed");
    assert!(worker.process_id().is_none());
    assert_eq!(worker.embed(&model, &one()).await.unwrap().len(), 1);
    worker.shutdown().await;
    assert!(worker.process_id().is_none());
}

/// An interrupt during the CPU retry after a failed GPU load ends that
/// load too, reaps it and is not reported as an engine failure.
#[tokio::test]
async fn an_interrupt_ends_the_cpu_fallback_load() {
    let directory = tempfile::tempdir().unwrap();
    let (executable, model) = test_worker::fake_engine(directory.path(), "gpu-fails");
    // The GPU launch exits before the delay; the CPU launch hangs in it.
    std::fs::write(directory.path().join("load-delay"), b"").unwrap();
    let launch = |backend| Launch {
        executable: executable.clone(),
        backend,
        context: 4096,
        pooling: "last".into(),
    };
    let mut worker = Worker::with_launches(
        Some(launch("metal")),
        launch("cpu"),
        &directory.path().join("run"),
    );
    let notify = tokio::sync::Notify::new();
    let interrupt = notify.notified();
    tokio::pin!(interrupt);
    let inputs = one();
    let (result, ()) = tokio::join!(
        timeout(
            Duration::from_secs(10),
            worker.embed_until(&model, &inputs, &mut interrupt)
        ),
        async {
            while !directory.path().join("entered").exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            notify.notify_waiters();
        }
    );
    let error = result
        .expect("the interrupt did not end the CPU load")
        .unwrap_err();
    assert_eq!(error, INTERRUPTED);
    assert!(!worker.active_gpu, "the GPU load had failed first");
    assert!(worker.process_id().is_none());
    #[cfg(unix)]
    assert!(test_worker::reaped(directory.path()));
    assert_ne!(worker.status().state, "failed");
}

// macOS ships one Metal-capable build, reported as the build even when it
// runs on CPU.
#[cfg(not(windows))]
#[tokio::test]
async fn failed_metal_load_retries_on_cpu_and_reports_both_backends() {
    let directory = tempfile::tempdir().unwrap();
    let (executable, model) = test_worker::fake_engine(directory.path(), "gpu-fails");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    let launch = |backend| Launch {
        executable: executable.clone(),
        backend,
        context: 4096,
        pooling: "last".into(),
    };
    let mut worker = Worker::with_launches(
        Some(launch("metal")),
        launch("cpu"),
        &directory.path().join("run"),
    );
    worker.embed(&model, &one()).await.unwrap();
    let detail = worker.status().detail.unwrap();
    assert!(detail.contains("빌드 백엔드: Metal"), "{detail}");
    assert!(detail.contains("실제 불러온 백엔드: CPU"), "{detail}");
    assert!(detail.contains("CPU 전환"), "{detail}");
    worker.shutdown().await;

    std::fs::write(directory.path().join("mode"), "ok").unwrap();
    let mut worker = Worker::with_launches(
        Some(launch("metal")),
        launch("cpu"),
        &directory.path().join("run"),
    );
    worker.embed(&model, &one()).await.unwrap();
    let detail = worker.status().detail.unwrap();
    assert!(detail.contains("실제 불러온 백엔드: Metal"), "{detail}");
    worker.shutdown().await;
}

#[cfg(unix)]
#[tokio::test]
async fn socket_lives_in_a_private_directory() {
    use std::os::unix::fs::PermissionsExt;
    let (directory, mut worker, model) = fake("ok");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    worker.embed(&model, &one()).await.unwrap();
    let mode = std::fs::metadata(&worker.runtime)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    assert!(worker.runtime.join("llama.sock").exists());
    worker.shutdown().await;
    assert!(!worker.runtime.join("llama.sock").exists());
}

#[tokio::test]
async fn loopback_requires_the_per_launch_key_and_removes_it_after_start() {
    let directory = tempfile::tempdir().unwrap();
    let (executable, model) = test_worker::fake_engine(directory.path(), "ok");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    // Beyond the Unix socket path limit, the server must use loopback.
    let runtime = directory.path().join("run").join("r".repeat(120));
    let cpu = Launch {
        executable,
        backend: "cpu",
        context: 4096,
        pooling: "last".into(),
    };
    let mut worker = Worker::with_launches(None, cpu, &runtime);
    assert_eq!(worker.embed(&model, &one()).await.unwrap().len(), 1);
    assert!(!runtime.join("llama.key").exists());
    assert!(!runtime.join("llama.sock").exists());
    worker.shutdown().await;
}

#[tokio::test]
async fn real_server_lifecycle_without_model_weights() {
    let Some(llama) = staged_llama() else {
        eprintln!(
            "SKIPPED real llama-server lifecycle: run `node scripts/stage-llama.mjs` first"
        );
        return;
    };
    let directory = tempfile::tempdir().unwrap();
    let mut worker = Worker::configured(&llama, &directory.path().join("run"), "last");
    // An invalid model makes the real server exit; it must be reaped.
    let bogus = directory.path().join("bogus.gguf");
    std::fs::write(&bogus, b"not a model").unwrap();
    assert!(
        timeout(Duration::from_secs(60), worker.embed(&bogus, &one()))
            .await
            .unwrap()
            .is_err()
    );
    assert!(worker.process_id().is_none());
    assert_eq!(worker.status().state, "failed");
    worker.shutdown().await;
}

#[tokio::test]
async fn embedding_requests_use_the_embeddings_endpoint_and_normalize() {
    let (directory, mut worker, model) = fake("ok");
    let vectors = worker
        .embed(&model, &["첫 공지".into(), "둘째 공지".into()])
        .await
        .unwrap();
    assert_eq!(vectors.len(), 2);
    assert_eq!(vectors[0].len(), 2);
    assert!((vectors[0][0] - 0.6).abs() < 1e-6);
    assert!((vectors[0][1] - 0.8).abs() < 1e-6);
    assert!((vectors[1][1] - 1.0).abs() < 1e-6);
    let requests = std::fs::read_to_string(directory.path().join("requests")).unwrap();
    assert!(requests.contains("embedding"), "{requests}");
    worker.shutdown().await;
}

#[test]
fn embedding_responses_reject_malformed_vectors() {
    let valid =
        json!({"data":[{"index":0,"embedding":[3.0,4.0]},{"index":1,"embedding":[0.0,5.0]}]});
    let vectors = parse_embeddings(&valid, 2).unwrap();
    assert!((vectors[0][0] - 0.6).abs() < 1e-6);
    assert!((vectors[1][1] - 1.0).abs() < 1e-6);
    for invalid in [
        json!({"data":[]}),
        json!({"data":[{"index":0,"embedding":[1.0,0.0]}]}),
        json!({"data":[{"index":1,"embedding":[1.0,0.0]},{"index":1,"embedding":[1.0,0.0]}]}),
        json!({"data":[{"index":0,"embedding":[]},{"index":1,"embedding":[1.0]}]}),
        json!({"data":[{"index":0,"embedding":[0.0,0.0]},{"index":1,"embedding":[1.0,0.0]}]}),
        json!({"data":[{"index":0,"embedding":["x"]},{"index":1,"embedding":[1.0]}]}),
    ] {
        assert!(parse_embeddings(&invalid, 2).is_err(), "{invalid}");
    }
}
