use super::*;

fn preferences() -> AiPreferences {
    AiPreferences {
        model_directory: None,
        embedding_model_id: Some("embed".into()),
        classification_enabled: true,
    }
}

fn embedding_model() -> AiModel {
    AiModel {
        id: "embed".into(),
        catalog_id: None,
        name: "embedding fixture".into(),
        ownership: "external".into(),
        kind: "embedding".into(),
        path: "embed.gguf".into(),
        storage_directory: None,
        sha256: Some("c".repeat(64)),
        expected_sha256: None,
        expected_bytes: None,
        bytes: 1,
        source_revision: None,
        source_filename: None,
        status: "installed".into(),
        downloaded_bytes: 0,
        resume_etag: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

#[test]
fn classification_and_search_need_the_switch_and_an_installed_embedding_model() {
    let (model, identity) = select_model(&preferences(), Some(embedding_model())).unwrap();
    assert_eq!(model.id, "embed");
    assert_eq!(identity, "c".repeat(64));
    let mut disabled = preferences();
    disabled.classification_enabled = false;
    assert!(select_model(&disabled, Some(embedding_model())).is_none());
    assert!(select_model(&preferences(), None).is_none());
    let mut wrong_kind = embedding_model();
    wrong_kind.kind = "generation".into();
    assert!(select_model(&preferences(), Some(wrong_kind)).is_none());
    let mut downloading = embedding_model();
    downloading.status = "downloading".into();
    assert!(select_model(&preferences(), Some(downloading)).is_none());
}

fn fake_controller() -> (tempfile::TempDir, Controller, AiModel) {
    let directory = tempfile::tempdir().unwrap();
    let (executable, path) = super::super::test_worker::fake_engine(directory.path(), "ok");
    std::fs::write(directory.path().join("embed-one"), b"").unwrap();
    let controller = Controller::with_worker(Worker::embedding(&executable));
    let mut model = embedding_model();
    model.path = path.to_string_lossy().into_owned();
    (directory, controller, model)
}

#[tokio::test]
async fn query_vector_uses_the_search_instruction_and_reuses_the_last_query() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    // File integrity has its own tests; the fake GGUF cannot pass it.
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let vector = controller
        .embed_query(directory.path(), &model, &identity, "  생활비   지원 ")
        .await
        .unwrap();
    assert!((vector[0] - 0.6).abs() < 1e-6 && (vector[1] - 0.8).abs() < 1e-6);
    let bodies = std::fs::read_to_string(directory.path().join("embedding-bodies")).unwrap();
    assert!(bodies.contains("Given a web search query"), "{bodies}");
    assert!(bodies.contains("Query: 생활비 지원"), "{bodies}");
    // Paging repeats the query: no second request.
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "생활비 지원")
        .await
        .is_some());
    let requests = || {
        std::fs::read_to_string(directory.path().join("requests"))
            .unwrap()
            .lines()
            .filter(|line| *line == "embedding")
            .count()
    };
    assert_eq!(requests(), 1);
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_some());
    assert_eq!(requests(), 2);
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "   ")
        .await
        .is_none());
    controller.shutdown().await;
}

fn store_article(external_id: &str) -> crate::archive::model::ArticleInput {
    crate::archive::model::ArticleInput {
        external_id: external_id.into(),
        canonical_url: format!("https://eclass.sogang.ac.kr/{external_id}"),
        title: "공지".into(),
        author: None,
        category: None,
        published_at: "2026-03-01".into(),
        modified_at: None,
        original: "본문".into(),
        unsupported_body: false,
        body_html: "<p>본문</p>".into(),
        body_text: "본문".into(),
        resources: vec![],
        etag: None,
        last_modified: None,
    }
}

/// A store with one Cybercampus notice and `model` selected and installed.
fn store_with_notice(model: &AiModel) -> (tempfile::TempDir, Mutex<Store>) {
    let (data, store) = crate::storage::temp_store();
    store.catalog(&crate::archive::definitions()).unwrap();
    store.set_enabled(crate::extensions::AI, true).unwrap();
    store
        .upsert_article("cybercampus", &store_article("1"), true)
        .unwrap();
    let mut installed = model.clone();
    installed.bytes = 1;
    installed.downloaded_bytes = 1;
    store.ai_upsert_model(&installed).unwrap();
    let mut preferences = store.ai_preferences().unwrap();
    preferences.embedding_model_id = Some(installed.id.clone());
    preferences.classification_enabled = true;
    store.ai_save_preferences(&preferences).unwrap();
    (data, Mutex::new(store))
}

#[tokio::test]
async fn an_early_return_does_not_leave_the_state_classifying() {
    let (directory, controller, model) = fake_controller();
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    // A pass already in flight holds the batch lock.
    let _busy = controller.batch.try_lock().unwrap();
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert_eq!(controller.status().state, "idle");
}

#[tokio::test]
async fn query_vector_never_starts_a_paused_or_failed_engine() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    let controller = Arc::new(controller);
    {
        let _pause = controller.quiesce().await;
        assert!(controller
            .embed_query(directory.path(), &model, &identity, "장학")
            .await
            .is_none());
    }
    // The fake GGUF fails verification: no request, and the model is marked failed.
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_none());
    assert!(controller.is_failed(&identity));
    assert!(!directory.path().join("requests").exists());
    controller.shutdown().await;
}

#[tokio::test]
async fn pause_released_for_exit_lets_shutdown_finish_and_stays_paused() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    let controller = Arc::new(controller);
    controller.quiesce().await.release_for_exit();
    tokio::time::timeout(Duration::from_secs(5), controller.shutdown())
        .await
        .expect("shutdown must not wait for a pause held until exit");
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_none());
    assert!(!controller.is_failed(&identity));
}

#[tokio::test]
async fn a_pause_dropped_during_shutdown_does_not_reopen_the_engine() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let controller = Arc::new(controller);
    // A command (a model removal, the classification switch) holds a pause
    // when exit begins; shutdown waits for it, then the guard drops.
    let pause = controller.quiesce().await;
    let exiting = tokio::spawn({
        let controller = controller.clone();
        async move { controller.shutdown().await }
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(pause);
    tokio::time::timeout(Duration::from_secs(5), exiting)
        .await
        .expect("shutdown finishes once the pause is dropped")
        .unwrap();
    // A search arriving before the process ends must not start a server.
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_none());
    assert!(!engine_loaded(&controller).await);
    assert!(!directory.path().join("requests").exists());
}

/// Authored prototypes would need a multi-vector reply the fake cannot
/// give; seed two so a pass reaches the batch request.
async fn seed_prototypes(controller: &Controller, identity: &str) {
    *controller.prototypes.lock().await =
        Some(vec![("학사", vec![0.6, 0.8]), ("장학", vec![0.8, 0.6])]);
    *controller.prototypes_sha.lock().unwrap() = Some(identity.to_owned());
}

fn set_mode(directory: &Path, mode: &str) {
    std::fs::write(directory.join("mode"), mode).unwrap();
}

fn embedding_requests(directory: &Path) -> usize {
    std::fs::read_to_string(directory.join("requests"))
        .map(|text| text.lines().filter(|line| *line == "embedding").count())
        .unwrap_or(0)
}

fn pause_of(controller: &Controller) -> Duration {
    let backoff = controller.backoff.lock().unwrap();
    backoff.as_ref().unwrap().until - Instant::now()
}

/// Ends the pause as if it had elapsed, without sleeping.
fn end_pause(controller: &Controller) {
    controller.backoff.lock().unwrap().as_mut().unwrap().until = Instant::now();
}

#[test]
fn consecutive_embedding_failures_pause_one_five_then_fifteen_minutes() {
    let (_directory, controller, _model) = fake_controller();
    let now = Instant::now();
    let mut pauses = Vec::new();
    for _ in 0..5 {
        controller.embed_failed("m", "err", now);
        let until = controller.backoff.lock().unwrap().as_ref().unwrap().until;
        pauses.push(until - now);
    }
    let minutes = |value: u64| Duration::from_secs(value * 60);
    assert_eq!(
        pauses,
        [
            minutes(1),
            minutes(5),
            minutes(15),
            minutes(15),
            minutes(15)
        ]
    );
    assert!(controller.backing_off("m", now + minutes(14)));
    assert!(!controller.backing_off("m", now + minutes(15)));
    // Another model identity starts over, and a success resets the count.
    controller.embed_failed("other", "err", now);
    assert_eq!(
        controller
            .backoff
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .failures,
        1
    );
    controller.clear_backoff();
    controller.embed_failed("other", "err", now);
    assert_eq!(
        controller
            .backoff
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .failures,
        1
    );
}

#[tokio::test]
async fn a_failed_embedding_request_is_retried_after_the_pause_and_search_follows() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    // The fake GGUF cannot pass file integrity, which has its own tests.
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    seed_prototypes(&controller, &identity).await;
    set_mode(directory.path(), "crash-on-embed");

    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert_eq!(controller.status().state, "failed");
    assert!(!controller.is_failed(&identity), "no permanent latch");
    let first = pause_of(&controller);
    assert!(first > Duration::from_secs(50) && first <= Duration::from_secs(60));
    let requests = embedding_requests(directory.path());
    assert!(requests > 0);

    // During the pause neither the loop nor search touches the engine.
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_none());
    assert_eq!(embedding_requests(directory.path()), requests);

    // The engine recovers; after the pause classification resumes by itself.
    set_mode(directory.path(), "ok");
    end_pause(&controller);
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert!(controller.backoff.lock().unwrap().is_none());
    assert!(controller.status().processed > 0);
    assert_ne!(controller.status().state, "failed");
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_some());
    controller.shutdown().await;
}

#[tokio::test]
async fn a_batch_answered_after_the_extension_was_turned_off_is_not_stored() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    seed_prototypes(&controller, &identity).await;
    // The engine holds its answer until the extension is off.
    std::fs::write(directory.path().join("hold"), b"").unwrap();
    let turn_off = async {
        while embedding_requests(directory.path()) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        store
            .lock()
            .unwrap()
            .set_enabled(crate::extensions::AI, false)
            .unwrap();
        std::fs::remove_file(directory.path().join("hold")).unwrap();
    };
    tokio::join!(
        controller.advance(&store, &models, directory.path(), &shutdown),
        turn_off
    );
    assert_eq!(controller.status().processed, 0);
    {
        let store = store.lock().unwrap();
        store.set_enabled(crate::extensions::AI, true).unwrap();
        let waiting = store
            .ai_embedding_candidates(&identity, config_hash(), BATCH)
            .unwrap();
        assert_eq!(waiting.len(), 1, "nothing was stored for the notice");
    }
    controller.shutdown().await;
}

/// Waits until the fake server reaches its first load or request.
async fn entered(directory: &Path) {
    tokio::time::timeout(Duration::from_secs(20), async {
        while !directory.join("entered").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the fake server never received a load or request");
}

/// A halt while a batch or search waits in `local_engine` (the worker
/// lock here, the file check in production) must not start a server.
#[tokio::test]
async fn a_halt_before_the_load_starts_no_server() {
    for search in [false, true] {
        let (directory, controller, model) = fake_controller();
        let identity = model.sha256.clone().unwrap();
        *controller.verified.lock().unwrap() = Some(identity.clone());
        let (_data, store) = store_with_notice(&model);
        let models = models::Controller::new("Rhythm/test");
        let shutdown = AtomicBool::new(false);
        seed_prototypes(&controller, &identity).await;
        // On this single-threaded runtime the call runs past its halt
        // check until it waits for the worker lock held here.
        let held = controller.worker.lock().await;
        let halt = async {
            controller.halt();
            drop(held);
        };
        if search {
            let (answer, ()) = tokio::join!(
                controller.embed_query(directory.path(), &model, &identity, "장학"),
                halt
            );
            assert!(answer.is_none());
        } else {
            tokio::join!(
                controller.advance(&store, &models, directory.path(), &shutdown),
                halt
            );
        }
        // `Server::start` creates the runtime directory before it spawns.
        assert!(
            !controller.worker.lock().await.runtime.exists(),
            "a server start began after the halt (search: {search})"
        );
        assert!(!engine_loaded(&controller).await);
        controller.resume();
        controller.shutdown().await;
    }
}

/// Hashing the model file before first use takes seconds for a real
/// model; a halt (exit, maintenance, AI off) must end it at once and must
/// not mark the model failed. Unix only: the sparse test file would
/// allocate its full size on NTFS.
#[cfg(unix)]
#[tokio::test]
async fn a_halt_ends_the_model_file_check_without_failing_the_model() {
    let (directory, controller, mut model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    // A valid header, then sparse zeros: the full check reads every byte.
    let path = directory.path().join("large.gguf");
    let mut header = b"GGUF".to_vec();
    header.extend(3u32.to_le_bytes());
    header.extend(1u64.to_le_bytes());
    header.extend(1u64.to_le_bytes());
    header.extend(20u64.to_le_bytes());
    header.extend(b"general.architecture");
    header.extend(8u32.to_le_bytes());
    header.extend(5u64.to_le_bytes());
    header.extend(b"qwen3");
    std::fs::write(&path, header).unwrap();
    let size = 8 * 1024 * 1024 * 1024;
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(size)
        .unwrap();
    model.path = path.to_string_lossy().into_owned();
    model.bytes = size;
    let started = Instant::now();
    let halt = async {
        tokio::time::sleep(Duration::from_millis(300)).await;
        controller.halt();
    };
    let (answer, ()) = tokio::join!(
        controller.embed_query(directory.path(), &model, &identity, "장학"),
        halt
    );
    let elapsed = started.elapsed();
    assert!(answer.is_none());
    assert!(
        elapsed < Duration::from_secs(3),
        "the search ended after {elapsed:?}"
    );
    assert!(
        !controller.is_failed(&identity),
        "an interrupted check is no failure"
    );
    assert!(controller.verified.lock().unwrap().is_none());
    assert!(!controller.worker.lock().await.runtime.exists());
    controller.resume();
    controller.shutdown().await;
}

/// A model load or embedding request that hangs (the fake sleeps 60 s,
/// the real deadlines are 180 s and 120 s) must not hold up exit or
/// maintenance: both interrupt it, reap the process and store nothing.
#[tokio::test]
async fn shutdown_and_quiesce_interrupt_a_stuck_batch() {
    // Unseeded, the hang hits the first prototype chunk.
    for (control, seeded) in [
        ("load-delay", true),
        ("embed-delay", true),
        ("embed-delay", false),
    ] {
        for exiting in [false, true] {
            let case = format!("{control}, prototypes seeded: {seeded}, exiting: {exiting}");
            let (directory, controller, model) = fake_controller();
            let identity = model.sha256.clone().unwrap();
            *controller.verified.lock().unwrap() = Some(identity.clone());
            let (_data, store) = store_with_notice(&model);
            let models = models::Controller::new("Rhythm/test");
            let shutdown = AtomicBool::new(false);
            if seeded {
                seed_prototypes(&controller, &identity).await;
            }
            let controller = Arc::new(controller);
            std::fs::write(directory.path().join(control), b"").unwrap();
            let end = async {
                entered(directory.path()).await;
                if exiting {
                    tokio::time::timeout(Duration::from_secs(5), controller.shutdown())
                        .await
                        .unwrap_or_else(|_| panic!("shutdown waited for the batch: {case}"));
                    None
                } else {
                    Some(
                        tokio::time::timeout(Duration::from_secs(5), controller.quiesce())
                            .await
                            .unwrap_or_else(|_| panic!("quiesce waited for the batch: {case}")),
                    )
                }
            };
            let ((), pause) = tokio::join!(
                controller.advance(&store, &models, directory.path(), &shutdown),
                end
            );
            #[cfg(unix)]
            assert!(
                super::super::test_worker::reaped(directory.path()),
                "{case}"
            );
            assert!(!engine_loaded(&controller).await, "{case}");
            assert_eq!(controller.status().processed, 0, "{case}");
            assert_ne!(controller.status().state, "failed", "{case}");
            assert!(controller.backoff.lock().unwrap().is_none(), "{case}");
            let waiting = |store: &Mutex<Store>| {
                store
                    .lock()
                    .unwrap()
                    .ai_embedding_candidates(&identity, config_hash(), BATCH)
                    .unwrap()
                    .len()
            };
            assert_eq!(waiting(&store), 1, "nothing was stored: {case}");
            if !seeded {
                // The fake cannot answer a full prototype chunk, so stop here.
                assert!(controller.prototypes.lock().await.is_none(), "{case}");
                drop(pause);
                controller.shutdown().await;
                continue;
            }

            // After a pause the controller starts a fresh server; after
            // exit it stays closed.
            drop(pause);
            tokio::time::timeout(
                Duration::from_secs(20),
                controller.advance(&store, &models, directory.path(), &shutdown),
            )
            .await
            .unwrap_or_else(|_| panic!("the next batch hung: {case}"));
            if exiting {
                assert_eq!(waiting(&store), 1, "{case}");
                assert!(!engine_loaded(&controller).await, "{case}");
            } else {
                assert_eq!(controller.status().processed, 1, "{case}");
                assert_eq!(waiting(&store), 0, "{case}");
                controller.shutdown().await;
            }
        }
    }
}

/// Turning the extension off (the loop's `stop`) interrupts a stuck
/// batch too, and a later loop classifies with a fresh server.
#[tokio::test]
async fn a_stopped_loop_interrupts_a_stuck_batch() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    seed_prototypes(&controller, &identity).await;
    let (controller, store) = (Arc::new(controller), Arc::new(store));
    let shutdown = Arc::new(AtomicBool::new(false));
    let start = |stop: &Arc<AtomicBool>| {
        tokio::spawn(run(
            controller.clone(),
            store.clone(),
            models::Controller::new("Rhythm/test"),
            directory.path().to_owned(),
            shutdown.clone(),
            stop.clone(),
        ))
    };
    std::fs::write(directory.path().join("load-delay"), b"").unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let task = start(&stop);
    controller.wake();
    entered(directory.path()).await;
    stop.store(true, Ordering::Release);
    controller.wake();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the stop waited for the batch")
        .unwrap();
    #[cfg(unix)]
    assert!(super::super::test_worker::reaped(directory.path()));
    assert!(!engine_loaded(&controller).await);
    assert_eq!(controller.status().processed, 0);
    assert!(!controller.paused.load(Ordering::Acquire));

    let stop = Arc::new(AtomicBool::new(false));
    let task = start(&stop);
    tokio::time::timeout(Duration::from_secs(20), async {
        while controller.status().processed < 1 {
            controller.wake();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("a later loop never classified the notice");
    stop.store(true, Ordering::Release);
    controller.wake();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .unwrap()
        .unwrap();
    controller.shutdown().await;
}

#[tokio::test]
async fn shutdown_and_quiesce_interrupt_a_stuck_search() {
    for control in ["load-delay", "embed-delay"] {
        for exiting in [false, true] {
            let case = format!("{control}, exiting: {exiting}");
            let (directory, controller, model) = fake_controller();
            let identity = model.sha256.clone().unwrap();
            *controller.verified.lock().unwrap() = Some(identity.clone());
            let controller = Arc::new(controller);
            std::fs::write(directory.path().join(control), b"").unwrap();
            let end = async {
                entered(directory.path()).await;
                if exiting {
                    tokio::time::timeout(Duration::from_secs(5), controller.shutdown())
                        .await
                        .unwrap_or_else(|_| panic!("shutdown waited for the search: {case}"));
                    None
                } else {
                    Some(
                        tokio::time::timeout(Duration::from_secs(5), controller.quiesce())
                            .await
                            .unwrap_or_else(|_| panic!("quiesce waited for the search: {case}")),
                    )
                }
            };
            let (answer, pause) = tokio::join!(
                controller.embed_query(directory.path(), &model, &identity, "장학"),
                end
            );
            assert!(answer.is_none(), "{case}");
            #[cfg(unix)]
            assert!(
                super::super::test_worker::reaped(directory.path()),
                "{case}"
            );
            assert!(!engine_loaded(&controller).await, "{case}");
            assert!(controller.backoff.lock().unwrap().is_none(), "{case}");
            assert!(controller.last_query.lock().unwrap().is_none(), "{case}");
            drop(pause);
            let answer = tokio::time::timeout(
                Duration::from_secs(20),
                controller.embed_query(directory.path(), &model, &identity, "장학"),
            )
            .await
            .unwrap_or_else(|_| panic!("the next search hung: {case}"));
            assert_eq!(answer.is_some(), !exiting, "{case}");
            controller.shutdown().await;
        }
    }
}

async fn engine_loaded(controller: &Controller) -> bool {
    controller.worker.lock().await.status().model.is_some()
}

#[tokio::test]
async fn a_search_answered_after_the_extension_was_turned_off_unloads_the_engine() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    // The engine holds its answer until the extension is off.
    std::fs::write(directory.path().join("hold"), b"").unwrap();
    let turn_off = async {
        while embedding_requests(directory.path()) == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        store
            .lock()
            .unwrap()
            .set_enabled(crate::extensions::AI, false)
            .unwrap();
        std::fs::remove_file(directory.path().join("hold")).unwrap();
    };
    let (answer, ()) = tokio::join!(
        controller.query_vector(&store, &models, directory.path(), "장학"),
        turn_off
    );
    // No loop runs while the extension is off, so nothing else would
    // release the engine.
    assert!(answer.is_none());
    assert!(!engine_loaded(&controller).await);
    assert_eq!(controller.status().state, "disabled");

    // While it is on a search keeps the engine for the loop to unload.
    store
        .lock()
        .unwrap()
        .set_enabled(crate::extensions::AI, true)
        .unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let answer = controller
        .query_vector(&store, &models, directory.path(), "학사")
        .await;
    assert_eq!(answer.unwrap().0, identity);
    assert!(engine_loaded(&controller).await);
    controller.shutdown().await;
}

#[tokio::test]
async fn a_stopped_loop_releases_the_engine_and_a_later_loop_classifies_again() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    seed_prototypes(&controller, &identity).await;
    let (controller, store) = (Arc::new(controller), Arc::new(store));
    let shutdown = Arc::new(AtomicBool::new(false));
    let start = |stop: &Arc<AtomicBool>| {
        tokio::spawn(run(
            controller.clone(),
            store.clone(),
            models::Controller::new("Rhythm/test"),
            directory.path().to_owned(),
            shutdown.clone(),
            stop.clone(),
        ))
    };
    let classified = |count: u64| {
        let controller = controller.clone();
        async move {
            tokio::time::timeout(Duration::from_secs(20), async {
                while controller.status().processed < count {
                    controller.wake();
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the loop never classified the notice");
        }
    };

    let stop = Arc::new(AtomicBool::new(false));
    let task = start(&stop);
    classified(1).await;
    assert!(engine_loaded(&controller).await);
    stop.store(true, Ordering::Release);
    controller.wake();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the loop did not end on its stop")
        .unwrap();
    assert!(!engine_loaded(&controller).await);
    assert_eq!(controller.status().state, "disabled");
    // Stopped for its extension, not for exit: nothing stays paused.
    assert!(!controller.paused.load(Ordering::Acquire));

    // The fake GGUF cannot pass the integrity check a reload repeats.
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let mut second = store_article("2");
    second.title = "장학 공지".into();
    store
        .lock()
        .unwrap()
        .upsert_article("cybercampus", &second, true)
        .unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let task = start(&stop);
    classified(2).await;
    stop.store(true, Ordering::Release);
    controller.wake();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("the second loop did not end on its stop")
        .unwrap();
    assert!(!engine_loaded(&controller).await);
    controller.shutdown().await;
}

#[tokio::test]
async fn an_answered_search_ends_the_backoff_and_an_idle_pass_does_not() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    seed_prototypes(&controller, &identity).await;
    set_mode(directory.path(), "crash-on-embed");
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert!(controller.backoff.lock().unwrap().is_some());

    // A pass that finds every vector stored asks the engine nothing, so
    // it says nothing about the engine either.
    set_mode(directory.path(), "ok");
    end_pause(&controller);
    let (document_id, revision_id) = store
        .lock()
        .unwrap()
        .ai_embedding_candidates(&identity, config_hash(), BATCH)
        .unwrap()[0];
    let dimension = controller.prototypes.lock().await.as_ref().unwrap()[0]
        .1
        .len();
    let mut vector = vec![0.0; dimension];
    vector[0] = 1.0;
    store
        .lock()
        .unwrap()
        .ai_save_embedding(document_id, revision_id, &identity, &vector)
        .unwrap();
    let requests = embedding_requests(directory.path());
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert_eq!(embedding_requests(directory.path()), requests);
    assert!(controller.backoff.lock().unwrap().is_some());

    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_some());
    assert!(controller.backoff.lock().unwrap().is_none());
    controller.shutdown().await;
}

#[tokio::test]
async fn a_repeated_failure_lengthens_the_pause_and_invalidate_clears_it() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    let (_data, store) = store_with_notice(&model);
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    seed_prototypes(&controller, &identity).await;
    set_mode(directory.path(), "crash-on-embed");
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    end_pause(&controller);
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    let second = pause_of(&controller);
    assert!(second > Duration::from_secs(290) && second <= Duration::from_secs(300));
    assert!(controller.backing_off(&identity, Instant::now()));
    controller.invalidate();
    assert!(!controller.backing_off(&identity, Instant::now()));
    controller.shutdown().await;
}

#[tokio::test]
async fn an_integrity_failure_still_stops_until_invalidated() {
    let (directory, controller, model) = fake_controller();
    let (_data, store) = store_with_notice(&model);
    let identity = model.sha256.clone().unwrap();
    let models = models::Controller::new("Rhythm/test");
    let shutdown = AtomicBool::new(false);
    // No `verified` mark: the fake GGUF fails the SHA-256 check.
    controller
        .advance(&store, &models, directory.path(), &shutdown)
        .await;
    assert!(controller.is_failed(&identity));
    assert!(controller.backoff.lock().unwrap().is_none());
    controller.invalidate();
    assert!(!controller.is_failed(&identity));
    controller.shutdown().await;
}

#[tokio::test]
async fn a_stopped_model_keeps_its_failed_state_and_detail_when_the_worker_is_released() {
    for crash in [true, false] {
        let (directory, controller, model) = fake_controller();
        let identity = model.sha256.clone().unwrap();
        let (_data, store) = store_with_notice(&model);
        let models = models::Controller::new("Rhythm/test");
        let shutdown = AtomicBool::new(false);
        if crash {
            // A failed embedding request: paused, not latched.
            *controller.verified.lock().unwrap() = Some(identity.clone());
            seed_prototypes(&controller, &identity).await;
            set_mode(directory.path(), "crash-on-embed");
        }
        // Otherwise the fake GGUF fails integrity: stopped until invalidated.
        controller
            .advance(&store, &models, directory.path(), &shutdown)
            .await;
        let failed = controller.status();
        assert_eq!(failed.state, "failed");
        assert!(failed.detail.is_some());
        // The idle condition is met; the next pass must not wipe the failure.
        *controller.last_work.lock().unwrap() = None;
        controller
            .advance(&store, &models, directory.path(), &shutdown)
            .await;
        let after = controller.status();
        assert_eq!(after.state, "failed", "crash: {crash}");
        assert_eq!(after.detail, failed.detail, "crash: {crash}");
        assert!(controller.worker.lock().await.status().model.is_none());
        controller.shutdown().await;
    }
}

#[tokio::test]
async fn a_failed_search_embedding_starts_the_pause_so_the_next_search_skips_the_engine() {
    let (directory, controller, model) = fake_controller();
    let identity = model.sha256.clone().unwrap();
    *controller.verified.lock().unwrap() = Some(identity.clone());
    set_mode(directory.path(), "crash-on-embed");
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "장학")
        .await
        .is_none());
    let requests = embedding_requests(directory.path());
    assert!(requests > 0);
    assert!(controller.backing_off(&identity, Instant::now()));
    assert!(controller
        .embed_query(directory.path(), &model, &identity, "생활")
        .await
        .is_none());
    assert_eq!(embedding_requests(directory.path()), requests);
    controller.shutdown().await;
}
