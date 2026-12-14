use super::models::managed_model_matches;
use super::*;

pub(super) fn database(path: &Path, document_count: u64, resource: Option<(&str, &[u8])>) {
    let connection = rusqlite::Connection::open(path).unwrap();
    connection.execute_batch("CREATE TABLE documents(id INTEGER PRIMARY KEY); CREATE TABLE resources(local_path TEXT,bytes INTEGER,sha256 TEXT,status TEXT); PRAGMA user_version=6;").unwrap();
    for id in 1..=document_count {
        connection
            .execute("INSERT INTO documents(id) VALUES(?1)", [id as i64])
            .unwrap();
    }
    if let Some((name, bytes)) = resource {
        connection
            .execute(
                "INSERT INTO resources VALUES(?1,?2,?3,'downloaded')",
                rusqlite::params![
                    name,
                    bytes.len() as i64,
                    crate::sha256_hex(Sha256::digest(bytes))
                ],
            )
            .unwrap();
    }
}
pub(super) fn journal_preview(resources: u64) -> BackupPreview {
    BackupPreview {
        format_version: 1,
        created_at: "test".into(),
        database_schema: 6,
        documents: 0,
        resources,
        resource_bytes: 0,
        includes_model_weights: false,
    }
}
#[test]
fn cancellation_and_restore_commit_are_mutually_exclusive() {
    let cancelled = BackupCancellation(AtomicU8::new(CANCELLABLE));
    assert!(cancelled.request());
    assert!(cancelled.check().is_err());
    assert!(cancelled.begin_commit().is_err());
    let committing = BackupCancellation(AtomicU8::new(CANCELLABLE));
    committing.begin_commit().unwrap();
    assert!(!committing.request());
    assert!(committing.check().is_ok());
}
#[test]
fn backup_publish_never_replaces_a_concurrently_created_destination() {
    let directory = tempfile::tempdir().unwrap();
    let temporary = directory.path().join("complete.tmp");
    let destination = directory.path().join("user-file.rhythm-backup");
    fs::write(&temporary, b"completed backup").unwrap();
    fs::write(&destination, b"preexisting user data").unwrap();
    assert!(publish_without_replace(&temporary, &destination).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"preexisting user data");
    assert_eq!(fs::read(&temporary).unwrap(), b"completed backup");
}
#[cfg(unix)]
#[test]
fn a_backup_is_copied_into_place_where_the_volume_cannot_link() {
    let directory = tempfile::tempdir().unwrap();
    let temporary = directory.path().join("complete.tmp");
    let destination = directory.path().join("backup.rhythm-backup");
    fs::write(&temporary, b"completed backup").unwrap();
    copy_without_replace(&temporary, &destination).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"completed backup");
    // Never over a file that is already there, and that file stays whole.
    fs::write(&temporary, b"another backup").unwrap();
    assert!(copy_without_replace(&temporary, &destination).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"completed backup");
    // A copy that cannot finish leaves nothing behind.
    let unfinished = directory.path().join("unfinished.rhythm-backup");
    assert!(copy_without_replace(&directory.path().join("missing.tmp"), &unfinished).is_err());
    assert!(!unfinished.exists());
}

#[test]
fn a_staged_database_may_not_name_a_file_outside_resources_on_any_row() {
    let root = tempfile::tempdir().unwrap();
    let db = root.path().join("rhythm.sqlite3");
    database(&db, 0, None);
    fs::create_dir(root.path().join("resources")).unwrap();
    let connection = rusqlite::Connection::open(&db).unwrap();
    // The last-good path of a file that is no longer there is fine.
    connection
        .execute(
            "INSERT INTO resources VALUES('resources/gone.pdf',NULL,NULL,'failed')",
            [],
        )
        .unwrap();
    validate_staged_database(root.path(), 6, 0, 0).unwrap();
    for unsafe_path in [
        "../outside",
        "/etc/hosts",
        "resources/../../outside",
        "rhythm.sqlite3",
    ] {
        connection.execute("DELETE FROM resources", []).unwrap();
        connection
            .execute(
                "INSERT INTO resources VALUES(?1,NULL,NULL,'pending')",
                [unsafe_path],
            )
            .unwrap();
        assert!(
            validate_staged_database(root.path(), 6, 0, 0).is_err(),
            "{unsafe_path}"
        );
    }
}

#[test]
fn journal_directory_sync_failure_keeps_recovery_journal_and_stage() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join(STAGING);
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("marker"), b"verified staging").unwrap();
    let result = write_journal_with_sync(
        root.path(),
        &format!("{PREVIOUS_PREFIX}test"),
        false,
        &journal_preview(0),
        |_| Err("simulated directory sync failure".into()),
    );
    assert!(result.is_err());
    assert!(root.path().join(JOURNAL).is_file());
    assert_eq!(fs::read(stage.join("marker")).unwrap(), b"verified staging");
    assert!(!root.path().join(".rhythm-restore-journal.tmp").exists());
}

#[test]
fn cancellation_before_create_or_restore_commit_leaves_no_published_files() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("snapshot.db");
    let resources = directory.path().join("resources");
    fs::create_dir(&resources).unwrap();
    database(&db, 0, None);
    let archive = directory.path().join("cancelled.rhythm-backup");
    let cancelled = BackupCancellation(AtomicU8::new(CANCEL_REQUESTED));
    assert_eq!(
        create_cancellable(&archive, &db, &resources, "test".into(), 6, 0, &cancelled).unwrap_err(),
        CANCELLED
    );
    assert!(!archive.exists());

    let valid_archive = directory.path().join("valid.rhythm-backup");
    create(&valid_archive, &db, &resources, "test".into(), 6, 0).unwrap();
    let staging = directory.path().join("cancelled-stage");
    assert_eq!(
        extract_verified_cancellable(&valid_archive, &staging, &cancelled).unwrap_err(),
        CANCELLED
    );
    assert!(!staging.exists());
    assert!(!directory.path().join(JOURNAL).exists());
}

/// A cancel that arrives while a staged resource is hashed is reported as a
/// cancel, not as a missing resource. The resource is a FIFO whose writer
/// requests the cancel only after the hash has opened it, so the row check
/// before the hash has passed by then.
#[cfg(unix)]
#[test]
fn a_cancel_while_a_staged_resource_is_hashed_reports_cancelled() {
    let staging = tempfile::tempdir().unwrap();
    database(
        &staging.path().join("rhythm.sqlite3"),
        0,
        Some(("resources/a.bin", b"payload")),
    );
    fs::create_dir(staging.path().join("resources")).unwrap();
    let fifo = staging.path().join("resources/a.bin");
    assert!(std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let cancellation = std::sync::Arc::new(BackupCancellation(AtomicU8::new(CANCELLABLE)));
    let writer = {
        let cancellation = cancellation.clone();
        // Not joined: if validation never opened the FIFO this thread stays
        // blocked in `open` and the assertion below reports the failure.
        std::thread::spawn(move || {
            let mut file = fs::OpenOptions::new().write(true).open(fifo).unwrap();
            assert!(cancellation.request());
            let _ = file.write_all(b"payload");
        })
    };
    assert_eq!(
        validate_staged_database_cancellable(staging.path(), 6, 0, 1, Some(&cancellation))
            .unwrap_err(),
        CANCELLED
    );
    writer.join().unwrap();
}

#[test]
fn a_cancel_while_a_kept_model_is_hashed_reports_cancelled() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("model.gguf"), b"weights").unwrap();
    let hash = crate::sha256_hex(Sha256::digest(b"weights"));
    let check = |cancellation: &BackupCancellation| {
        managed_model_matches(
            root.path(),
            "models/model.gguf",
            Some(&hash),
            Some(b"weights".len() as i64),
            cancellation,
        )
    };
    assert_eq!(
        check(&BackupCancellation(AtomicU8::new(CANCELLABLE))),
        Ok(true)
    );
    assert_eq!(
        check(&BackupCancellation(AtomicU8::new(CANCEL_REQUESTED))).unwrap_err(),
        CANCELLED
    );
}
#[test]
fn archive_round_trip_verifies_manifest_and_hashes() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("snapshot.db");
    let resources = directory.path().join("resources");
    fs::create_dir(&resources).unwrap();
    database(&db, 1, Some(("resources/image.png", b"resource bytes")));
    fs::write(resources.join("image.png"), b"resource bytes").unwrap();
    let archive = directory.path().join("one.rhythm-backup");
    create(
        &archive,
        &db,
        &resources,
        "2026-10-31T00:00:00Z".into(),
        6,
        1,
    )
    .unwrap();
    let preview = inspect(&archive).unwrap();
    assert_eq!(preview.format_version, FORMAT_VERSION);
    assert_eq!(preview.database_schema, 6);
    assert_eq!(preview.documents, 1);
    assert_eq!(preview.resources, 1);
    assert_eq!(preview.resource_bytes, b"resource bytes".len() as u64);
    assert!(!preview.includes_model_weights);
    let output = directory.path().join("restored");
    extract_verified(&archive, &output).unwrap();
    validate_staged_database(&output, 6, 1, 1).unwrap();
    assert_eq!(
        fs::read(output.join("resources/image.png")).unwrap(),
        b"resource bytes"
    );
}

#[test]
fn rejects_an_archive_whose_entry_data_is_corrupt() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("snapshot.db");
    let resources = directory.path().join("resources");
    fs::create_dir(&resources).unwrap();
    database(&db, 0, None);
    let archive = directory.path().join("backup.zip");
    create(&archive, &db, &resources, "now".into(), 6, 0).unwrap();
    // Flip a byte inside the database entry's compressed data, so the ZIP
    // directory and the manifest stay readable and only the entry's content
    // check can catch it.
    let mut bytes = fs::read(&archive).unwrap();
    assert_eq!(&bytes[..4], b"PK\x03\x04");
    let name = u16::from_le_bytes([bytes[26], bytes[27]]) as usize;
    let extra = u16::from_le_bytes([bytes[28], bytes[29]]) as usize;
    assert_eq!(&bytes[30..30 + name], b"rhythm.sqlite3");
    bytes[30 + name + extra + 4] ^= 0xff;
    fs::write(&archive, bytes).unwrap();
    let mut zip = ZipArchive::new(File::open(&archive).unwrap()).unwrap();
    read_manifest(&mut zip).unwrap();
    let stage = directory.path().join("stage");
    let error = extract_verified(&archive, &stage).unwrap_err();
    assert!(
        error.contains("압축을 풀거나 읽지 못했습니다") || error.contains("무결성 확인 실패"),
        "{error}"
    );
    assert!(!stage.exists());
    assert!(inspect(&archive).is_err());
}
#[test]
fn portable_path_check_rejects_windows_aliases_and_reserved_names() {
    for name in [
        "resources/../outside",
        "resources/.. /outside",
        "resources/item./x",
        "resources/item /x",
        "resources/CON",
        "resources/nul.txt",
        "resources/COM1.bin",
        "resources/LPT9",
        "resources/CON .txt",
        "resources/COM¹",
        "resources/COM².txt",
        "resources/COM³.bin",
        "resources/LPT¹",
        "resources/LPT².txt",
        "resources/com¹.log",
        "resources/LPT³.bin",
    ] {
        assert!(!valid_path(name), "accepted unsafe archive name: {name}");
    }
    assert!(valid_path("resources/a/b.png"));
}
#[test]
fn restore_space_check_rejects_insufficient_or_overflowing_capacity() {
    const RESERVE: u64 = 1024 * 1024 * 1024;
    assert!(require_restore_space(RESERVE + 10, 10).is_ok());
    assert!(require_restore_space(RESERVE + 9, 10).is_err());
    assert!(require_restore_space(u64::MAX, u64::MAX).is_err());
}
#[test]
#[cfg(any(unix, windows))]
fn empty_profile_archive_previews_and_restores_without_resource_directory() {
    let workspace = tempfile::tempdir().unwrap();
    let data = workspace.path().join("source");
    fs::create_dir(&data).unwrap();
    fs::create_dir(data.join("resources")).unwrap();
    let database_path = data.join("rhythm.sqlite3");
    database(&database_path, 0, None);
    let archive = workspace.path().join("empty.rhythm-backup");
    create(
        &archive,
        &database_path,
        &data.join("resources"),
        "test".into(),
        6,
        0,
    )
    .unwrap();
    let archive_file = File::open(&archive).unwrap();
    assert_eq!(ZipArchive::new(archive_file).unwrap().len(), 2);
    let preview = inspect(&archive).unwrap();
    assert_eq!(preview.resources, 0);
    assert_eq!(preview.resource_bytes, 0);

    let target = tempfile::tempdir().unwrap();
    database(&target.path().join("rhythm.sqlite3"), 0, None);
    let stage = target.path().join(STAGING);
    let extracted = extract_verified(&archive, &stage).unwrap();
    assert_eq!(extracted.resources, 0);
    fs::create_dir(stage.join("resources")).unwrap();
    validate_staged_database(&stage, 6, 0, 0).unwrap();
    let previous = format!("{PREVIOUS_PREFIX}fresh");
    write_journal(target.path(), &previous, false, &preview).unwrap();
    recover_pending_restore(target.path()).unwrap();
    validate_staged_database(target.path(), 6, 0, 0).unwrap();
    assert!(target.path().join("resources").is_dir());
    assert_eq!(
        fs::read_dir(target.path().join("resources"))
            .unwrap()
            .count(),
        0
    );
    assert!(target
        .path()
        .join(format!("{previous}/rhythm.sqlite3"))
        .is_file());
}

#[cfg(any(unix, windows))]
#[test]
fn complete_restore_preserves_previous_data_models_and_reconciles_missing_weights() {
    let workspace = tempfile::tempdir().unwrap();
    let source_db = workspace.path().join("snapshot.db");
    let source_resources = workspace.path().join("resources");
    fs::create_dir(&source_resources).unwrap();
    database(&source_db, 1, Some(("resources/new.bin", b"new resource")));
    let source_connection = rusqlite::Connection::open(&source_db).unwrap();
    source_connection.execute_batch("CREATE TABLE ai_models(id TEXT,path TEXT,ownership TEXT,status TEXT,error TEXT,sha256 TEXT,bytes INTEGER); CREATE TABLE ai_preferences(active_model_id TEXT);").unwrap();
    let present_bytes = b"leave existing weights untouched";
    let absent_bytes = b"missing managed weights";
    source_connection.execute("INSERT INTO ai_models VALUES('managed','models/managed.gguf','managed','installed',NULL,?1,?2)", rusqlite::params![crate::sha256_hex(Sha256::digest(present_bytes)), present_bytes.len() as i64]).unwrap();
    source_connection.execute("INSERT INTO ai_models VALUES('missing','models/missing.gguf','managed','installed',NULL,?1,?2)", rusqlite::params![crate::sha256_hex(Sha256::digest(absent_bytes)), absent_bytes.len() as i64]).unwrap();
    source_connection.execute("INSERT INTO ai_models VALUES('external','/outside/model.gguf','external','installed',NULL,?1,?2)", rusqlite::params![crate::sha256_hex(Sha256::digest(absent_bytes)), absent_bytes.len() as i64]).unwrap();
    source_connection.execute_batch("CREATE TABLE ai_projectors(model_id TEXT PRIMARY KEY,path TEXT,sha256 TEXT,expected_sha256 TEXT,expected_bytes INTEGER,bytes INTEGER,status TEXT,downloaded_bytes INTEGER,resume_etag TEXT,error TEXT);").unwrap();
    let present_projector = b"leave existing projector untouched";
    source_connection.execute("INSERT INTO ai_projectors VALUES('managed','models/present-projector.gguf',?1,?1,?2,?2,'installed',?2,NULL,NULL)", rusqlite::params![crate::sha256_hex(Sha256::digest(present_projector)), present_projector.len() as i64]).unwrap();
    source_connection.execute("INSERT INTO ai_projectors VALUES('missing','models/missing-projector.gguf',?1,?1,?2,?2,'installed',?2,NULL,NULL)", rusqlite::params![crate::sha256_hex(Sha256::digest(absent_bytes)), absent_bytes.len() as i64]).unwrap();
    source_connection.execute("INSERT INTO ai_projectors VALUES('external','models/external-projector.gguf',?1,?1,?2,?2,'installed',?2,NULL,NULL)", rusqlite::params![crate::sha256_hex(Sha256::digest(absent_bytes)), absent_bytes.len() as i64]).unwrap();
    source_connection
        .execute("INSERT INTO ai_preferences VALUES('managed')", [])
        .unwrap();
    drop(source_connection);
    fs::write(source_resources.join("new.bin"), b"new resource").unwrap();
    let archive = workspace.path().join("backup.rhythm-backup");
    create(&archive, &source_db, &source_resources, "test".into(), 6, 1).unwrap();

    let root = tempfile::tempdir().unwrap();
    let prior_db = root.path().join("rhythm.sqlite3");
    database(&prior_db, 0, None);
    fs::create_dir(root.path().join("resources")).unwrap();
    fs::write(root.path().join("resources/old.bin"), b"old resource").unwrap();
    fs::create_dir(root.path().join("models")).unwrap();
    fs::write(
        root.path().join("models/managed.gguf"),
        b"leave existing weights untouched",
    )
    .unwrap();
    fs::write(
        root.path().join("models/unlisted.gguf"),
        b"preserve orphaned weights",
    )
    .unwrap();
    fs::write(
        root.path().join("models/present-projector.gguf"),
        b"leave existing projector untouched",
    )
    .unwrap();
    let previous_name = format!("{PREVIOUS_PREFIX}complete");
    let stage = root.path().join(STAGING);
    let preview = extract_verified(&archive, &stage).unwrap();
    let cancellation = BackupCancellation(AtomicU8::new(CANCELLABLE));
    reconcile_model_inventory(&stage, &root.path().join("models"), &cancellation).unwrap();
    validate_staged_database(
        &stage,
        preview.database_schema,
        preview.documents,
        preview.resources,
    )
    .unwrap();
    write_journal(root.path(), &previous_name, true, &preview).unwrap();

    recover_pending_restore(root.path()).unwrap();
    validate_staged_database(root.path(), 6, 1, 1).unwrap();
    let restored = rusqlite::Connection::open(root.path().join("rhythm.sqlite3")).unwrap();
    assert_eq!(
        restored
            .query_row(
                "SELECT status FROM ai_models WHERE id='managed'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "installed"
    );
    assert_eq!(
        restored
            .query_row(
                "SELECT status FROM ai_models WHERE id='missing'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "missing"
    );
    assert_eq!(
        restored
            .query_row("SELECT active_model_id FROM ai_preferences", [], |row| {
                row.get::<_, Option<String>>(0)
            })
            .unwrap(),
        Some("managed".into())
    );
    for (model, expected) in [
        ("managed", "installed"),
        ("missing", "missing"),
        ("external", "missing"),
    ] {
        assert_eq!(
            restored
                .query_row(
                    "SELECT status FROM ai_projectors WHERE model_id=?1",
                    [model],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            expected,
            "projector state for {model}"
        );
    }
    assert_eq!(
        restored
            .query_row(
                "SELECT status FROM ai_models WHERE id='external'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
        "installed"
    );
    assert_eq!(
        fs::read(root.path().join("resources/new.bin")).unwrap(),
        b"new resource"
    );
    assert_eq!(
        fs::read(
            root.path()
                .join(format!("{previous_name}/resources/old.bin"))
        )
        .unwrap(),
        b"old resource"
    );
    let previous_db =
        rusqlite::Connection::open(root.path().join(format!("{previous_name}/rhythm.sqlite3")))
            .unwrap();
    assert_eq!(
        previous_db
            .query_row("SELECT COUNT(*) FROM documents", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        fs::read(root.path().join("models/managed.gguf")).unwrap(),
        b"leave existing weights untouched"
    );
    assert_eq!(
        fs::read(root.path().join("models/unlisted.gguf")).unwrap(),
        b"preserve orphaned weights"
    );
}

#[cfg(unix)]
#[test]
fn backup_refuses_resource_symlinks() {
    use std::os::unix::fs::symlink;
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("snapshot.db");
    let resources = directory.path().join("resources");
    fs::create_dir(&resources).unwrap();
    let target = directory.path().join("outside.png");
    fs::write(&target, b"resource bytes").unwrap();
    database(&db, 0, Some(("resources/linked.png", b"resource bytes")));
    symlink(&target, resources.join("linked.png")).unwrap();
    let archive = directory.path().join("backup.zip");
    assert_eq!(
        create(&archive, &db, &resources, "now".into(), 6, 0).unwrap_err(),
        "첨부 자료 경로에 안전하지 않은 링크가 있습니다: resources/linked.png"
    );
    assert!(!archive.exists());
}

#[test]
fn a_missing_resource_file_is_named_when_it_blocks_a_backup() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("snapshot.db");
    let resources = directory.path().join("resources");
    fs::create_dir(&resources).unwrap();
    database(&db, 0, Some(("resources/ab/gone.png", b"resource bytes")));
    let archive = directory.path().join("backup.zip");
    assert_eq!(
        create(&archive, &db, &resources, "now".into(), 6, 0).unwrap_err(),
        "데이터베이스가 참조하는 첨부 자료가 없습니다: resources/ab/gone.png"
    );
    // A file whose bytes changed is named too.
    fs::create_dir(resources.join("ab")).unwrap();
    fs::write(resources.join("ab/gone.png"), b"other bytes").unwrap();
    assert_eq!(
        create(&archive, &db, &resources, "now".into(), 6, 0).unwrap_err(),
        "보관된 첨부 자료가 데이터베이스와 일치하지 않습니다: resources/ab/gone.png"
    );
    assert!(!archive.exists());
}

#[cfg(any(unix, windows))]
#[test]
fn restore_recovery_finishes_after_each_old_data_rename() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join(STAGING);
    let previous_name = format!("{PREVIOUS_PREFIX}test");
    let previous = root.path().join(&previous_name);
    fs::create_dir_all(&previous).unwrap();
    fs::create_dir(&stage).unwrap();
    fs::create_dir(root.path().join("resources")).unwrap();
    fs::write(previous.join("rhythm.sqlite3"), b"previous db").unwrap();
    fs::write(root.path().join("resources/old.bin"), b"previous resource").unwrap();
    fs::create_dir(stage.join("resources")).unwrap();
    database(
        &stage.join("rhythm.sqlite3"),
        0,
        Some(("resources/new.bin", b"restored resource")),
    );
    fs::write(stage.join("resources/new.bin"), b"restored resource").unwrap();
    write_journal(root.path(), &previous_name, true, &journal_preview(1)).unwrap();

    recover_pending_restore(root.path()).unwrap();
    let restored = rusqlite::Connection::open(root.path().join("rhythm.sqlite3")).unwrap();
    assert_eq!(
        restored
            .query_row("SELECT COUNT(*) FROM documents", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        fs::read(root.path().join("resources/new.bin")).unwrap(),
        b"restored resource"
    );
    assert_eq!(
        fs::read(previous.join("rhythm.sqlite3")).unwrap(),
        b"previous db"
    );
    assert_eq!(
        fs::read(previous.join("resources/old.bin")).unwrap(),
        b"previous resource"
    );
    assert!(!root.path().join(JOURNAL).exists());
}

#[cfg(unix)]
#[test]
fn restore_recovery_is_idempotent_after_install_before_journal_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join(STAGING);
    let previous_name = format!("{PREVIOUS_PREFIX}test");
    let previous = root.path().join(&previous_name);
    fs::create_dir_all(previous.join("resources")).unwrap();
    fs::create_dir(&stage).unwrap();
    fs::write(previous.join("rhythm.sqlite3"), b"old").unwrap();
    fs::create_dir(root.path().join("resources")).unwrap();
    database(
        &root.path().join("rhythm.sqlite3"),
        0,
        Some(("resources/new.bin", b"new")),
    );
    fs::write(root.path().join("resources/new.bin"), b"new").unwrap();
    write_journal(root.path(), &previous_name, true, &journal_preview(1)).unwrap();

    recover_pending_restore(root.path()).unwrap();
    recover_pending_restore(root.path()).unwrap();
    let restored = rusqlite::Connection::open(root.path().join("rhythm.sqlite3")).unwrap();
    assert_eq!(
        restored
            .query_row("SELECT COUNT(*) FROM resources", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert_eq!(fs::read(previous.join("rhythm.sqlite3")).unwrap(), b"old");
}
#[cfg(windows)]
#[test]
fn windows_restore_with_missing_prepared_database_is_refused_without_changing_live_data() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("rhythm.sqlite3"), b"existing database").unwrap();
    fs::create_dir(root.path().join(STAGING)).unwrap();
    write_journal(
        root.path(),
        &format!("{PREVIOUS_PREFIX}windows-test"),
        false,
        &journal_preview(0),
    )
    .unwrap();

    assert!(recover_pending_restore(root.path()).is_err());
    assert_eq!(
        fs::read(root.path().join("rhythm.sqlite3")).unwrap(),
        b"existing database"
    );
    assert!(root.path().join(JOURNAL).exists());
    assert!(root.path().join(STAGING).is_dir());
}

/// On Windows the unjournaled-staging cleanup must not run for a restore that
/// has its journal: the next launch needs that staging.
#[test]
fn a_second_restore_leaves_the_staging_of_a_journaled_one() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join(STAGING);
    fs::create_dir(&stage).unwrap();
    fs::write(stage.join("prepared"), b"staged").unwrap();
    fs::write(root.path().join(JOURNAL), b"{}").unwrap();
    let cancellation = BackupCancellation(AtomicU8::new(CANCELLABLE));
    assert!(stage_restore(
        root.path(),
        &root.path().join("absent.rhythm-backup"),
        &cancellation
    )
    .is_err());
    assert_eq!(fs::read(stage.join("prepared")).unwrap(), b"staged");
    assert!(root.path().join(JOURNAL).exists());
}

#[cfg(windows)]
#[test]
fn windows_unjournaled_staging_is_removed_unless_an_earlier_restore_is_unfinished() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join(STAGING);
    let temporary_journal = root.path().join(".rhythm-restore-journal.tmp");
    let interrupted = || {
        fs::create_dir(&stage).unwrap();
        fs::write(stage.join("unverified"), b"staged").unwrap();
        fs::write(&temporary_journal, b"partial").unwrap();
    };
    fs::write(root.path().join("rhythm.sqlite3"), b"original").unwrap();

    // A restore stopped before its journal installed nothing: the next
    // launch clears it and opens the profile as it was.
    interrupted();
    assert_eq!(recover_pending_restore(root.path()).unwrap(), None);
    assert!(!stage.exists() && !temporary_journal.exists());
    assert_eq!(
        fs::read(root.path().join("rhythm.sqlite3")).unwrap(),
        b"original"
    );

    // A previous-data folder without its completion marker means an earlier
    // restore may be half applied: nothing is removed.
    interrupted();
    fs::create_dir(root.path().join(format!("{PREVIOUS_PREFIX}unfinished"))).unwrap();
    assert!(recover_pending_restore(root.path()).is_err());
    assert_eq!(fs::read(stage.join("unverified")).unwrap(), b"staged");
    assert!(temporary_journal.exists());
    assert_eq!(
        fs::read(root.path().join("rhythm.sqlite3")).unwrap(),
        b"original"
    );
}

#[test]
fn restored_activation_tokens_are_cleared_in_staging_only() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join("stage");
    fs::create_dir(&stage).unwrap();
    let db = stage.join("rhythm.sqlite3");
    database(&db, 0, None);
    let connection = rusqlite::Connection::open(&db).unwrap();
    connection.execute_batch("CREATE TABLE notification_activation_tokens(token TEXT); INSERT INTO notification_activation_tokens VALUES('old');").unwrap();
    drop(connection);
    clear_restored_activation_tokens(&stage).unwrap();
    let connection = rusqlite::Connection::open(&db).unwrap();
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM notification_activation_tokens",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn restored_seat_tokens_are_cleared_without_resetting_latches_or_rate_accounting() {
    let root = tempfile::tempdir().unwrap();
    let stage = root.path().join("stage");
    fs::create_dir(&stage).unwrap();
    let live = root.path().join("rhythm.sqlite3");
    let store = crate::storage::Store::open(&live).unwrap();
    let connection = rusqlite::Connection::open(&live).unwrap();
    connection.execute_batch(
        "UPDATE studium_alert_rules SET armed=0 WHERE room_id='5';
         INSERT INTO studium_alert_attempts(attempted_at) VALUES(strftime('%Y-%m-%dT%H:%M:%fZ','now'));
         INSERT INTO studium_alert_tokens(token_hash,room_id,rule_version,expires_at,created_at)
         VALUES(printf('%064d',1),'5',1,strftime('%Y-%m-%dT%H:%M:%fZ','now','+30 minutes'),strftime('%Y-%m-%dT%H:%M:%fZ','now'));",
    ).unwrap();
    drop(connection);
    store.backup_to(&stage.join("rhythm.sqlite3")).unwrap();
    drop(store);
    clear_restored_activation_tokens(&stage).unwrap();
    for (path, expected_tokens) in [(live, 1), (stage.join("rhythm.sqlite3"), 0)] {
        let connection = rusqlite::Connection::open(path).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM studium_alert_tokens", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            expected_tokens
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT armed FROM studium_alert_rules WHERE room_id='5'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM studium_alert_attempts", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
}

#[cfg(windows)]
#[test]
fn windows_restore_refuses_prepared_database_tampering() {
    let root = tempfile::tempdir().unwrap();
    database(&root.path().join("rhythm.sqlite3"), 0, None);
    let before = fs::read(root.path().join("rhythm.sqlite3")).unwrap();
    let stage = root.path().join(STAGING);
    fs::create_dir(&stage).unwrap();
    database(&stage.join("rhythm.sqlite3"), 1, None);
    let mut preview = journal_preview(0);
    preview.documents = 1;
    write_journal(
        root.path(),
        &format!("{PREVIOUS_PREFIX}tamper"),
        false,
        &preview,
    )
    .unwrap();
    fs::write(stage.join("rhythm.sqlite3"), b"tampered").unwrap();
    assert!(recover_pending_restore(root.path()).is_err());
    assert_eq!(
        fs::read(root.path().join("rhythm.sqlite3")).unwrap(),
        before
    );
    assert!(root.path().join(JOURNAL).exists());
    assert!(stage.join("rhythm.sqlite3").exists());
}

#[cfg(windows)]
#[test]
fn windows_restore_fault_child() {
    let Some(root) = std::env::var_os("RHYTHM_RESTORE_TEST_ROOT") else {
        return;
    };
    recover_pending_restore(Path::new(&root)).unwrap();
}

#[cfg(windows)]
#[test]
fn windows_restore_recovers_after_process_abort_at_each_transition() {
    for point in [
        "old-db",
        "new-db",
        "old-resources",
        "new-resources",
        "verified",
        "marked",
        "stage-removed",
    ] {
        let root = tempfile::tempdir().unwrap();
        database(&root.path().join("rhythm.sqlite3"), 0, None);
        fs::create_dir(root.path().join("resources")).unwrap();
        fs::write(root.path().join("resources/old.bin"), b"previous").unwrap();
        let stage = root.path().join(STAGING);
        fs::create_dir(&stage).unwrap();
        fs::create_dir(stage.join("resources")).unwrap();
        database(
            &stage.join("rhythm.sqlite3"),
            1,
            Some(("resources/new.bin", b"restored")),
        );
        fs::write(stage.join("resources/new.bin"), b"restored").unwrap();
        let mut preview = journal_preview(1);
        preview.documents = 1;
        let previous = format!("{PREVIOUS_PREFIX}fault-{point}");
        write_journal(root.path(), &previous, true, &preview).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("--exact")
            .arg("backup::tests::windows_restore_fault_child")
            .env("RHYTHM_RESTORE_TEST_ROOT", root.path())
            .env("RHYTHM_RESTORE_TEST_FAULT", point)
            .status()
            .unwrap();
        assert!(
            !status.success(),
            "fault point {point} did not abort the subprocess"
        );
        let outcome = recover_pending_restore(root.path()).unwrap().unwrap();
        assert_eq!((outcome.documents, outcome.resources), (1, 1), "{point}");
        assert_eq!(
            fs::read(root.path().join("resources/new.bin")).unwrap(),
            b"restored"
        );
        assert_eq!(
            fs::read(root.path().join(&previous).join("resources/old.bin")).unwrap(),
            b"previous"
        );
        validate_staged_database(root.path(), 6, 1, 1).unwrap();
        assert_eq!(recover_pending_restore(root.path()).unwrap(), None);
    }
}

#[test]
fn manifest_that_inflates_past_its_declared_size_is_rejected() {
    use std::io::{Cursor, Write};

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    zip.start_file(MANIFEST, options).unwrap();
    let chunk = vec![b' '; 1024 * 1024];
    for _ in 0..(MAX_MANIFEST / chunk.len() as u64 + 2) {
        zip.write_all(&chunk).unwrap();
    }
    zip.start_file("database.sqlite3", options).unwrap();
    let mut bytes = zip.finish().unwrap().into_inner();
    // Lie about the uncompressed size in the local and central headers.
    let patch = |bytes: &mut Vec<u8>, signature: [u8; 4], offset: usize| {
        let mut found = 0;
        for at in 0..bytes.len() - 4 {
            if bytes[at..at + 4] == signature {
                bytes[at + offset..at + offset + 4].copy_from_slice(&100u32.to_le_bytes());
                found += 1;
            }
        }
        found
    };
    assert!(patch(&mut bytes, [0x50, 0x4b, 0x01, 0x02], 24) >= 1);
    patch(&mut bytes, [0x50, 0x4b, 0x03, 0x04], 22);
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.by_name(MANIFEST).unwrap().size(), 100);
    // The zip reader itself already stops at the lying declared size, so this
    // guards the outcome; the explicit `take` is defense in depth.
    assert!(read_manifest(&mut archive).is_err());
}

#[test]
fn stripping_mail_from_a_profile_that_never_used_it_writes_nothing() {
    let workspace = tempfile::tempdir().unwrap();
    let store = crate::storage::Store::open(&workspace.path().join("live.sqlite3")).unwrap();
    let snapshot = workspace.path().join("snapshot.sqlite3");
    store.backup_to(&snapshot).unwrap();
    let pages = |path: &Path| {
        let connection = rusqlite::Connection::open(path).unwrap();
        let count = |pragma: &str| -> i64 {
            connection
                .query_row(&format!("PRAGMA {pragma}"), [], |row| row.get(0))
                .unwrap()
        };
        (count("page_count"), count("freelist_count"))
    };
    let before = (fs::read(&snapshot).unwrap(), pages(&snapshot));
    strip_mail(&snapshot).unwrap();
    let after = (fs::read(&snapshot).unwrap(), pages(&snapshot));
    // No VACUUM and no rewrite: the same pages and bytes, apart from the
    // 100-byte file header, whose change counters the empty transaction
    // moves.
    assert_eq!(before.1, after.1);
    assert_eq!(before.0.len(), after.0.len());
    assert_eq!(before.0[100..], after.0[100..]);
}
