//! Restore's model reconciliation: a managed model stays only when its local
//! weights match the restored size and SHA-256; custom-folder models become
//! references that are never deleted.
use super::*;

pub(super) fn reconcile_model_inventory(
    staging: &Path,
    model_root: &Path,
    cancellation: &BackupCancellation,
) -> Result<(), String> {
    let database = staging.join("rhythm.sqlite3");
    let connection = rusqlite::Connection::open(&database)
        .map_err(|_| "백업 데이터베이스를 열지 못했습니다.")?;
    let has_inventory: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ai_models')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "백업 모델 목록을 확인하지 못했습니다.")?;
    if !has_inventory {
        return Ok(());
    }
    let has_custom_directories: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_models') WHERE name='storage_directory')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "백업 모델 폴더 정보를 확인하지 못했습니다.")?;
    let has_embedding_model: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_preferences') WHERE name='embedding_model_id')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "백업 분류 모델 정보를 확인하지 못했습니다.")?;
    // Backups before schema 33 still select a (now retired) generation model.
    let has_generation_selection: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_preferences') WHERE name='active_model_id')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "백업 모델 선택 정보를 확인하지 못했습니다.")?;
    let has_projectors: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='ai_projectors')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| "백업 이미지 인식 모듈 목록을 확인하지 못했습니다.")?;
    let transaction = connection
        .unchecked_transaction()
        .map_err(|_| "백업 모델 상태를 갱신하지 못했습니다.")?;
    if has_custom_directories {
        // A backup must never grant permission to delete or resume writing to
        // an arbitrary directory outside this installation's model folder.
        // Keep the old path only as a hint for the user.
        transaction
            .execute("UPDATE ai_preferences SET model_directory=NULL", [])
            .map_err(|_| "백업의 외부 모델 폴더 권한을 초기화하지 못했습니다.")?;
        if has_generation_selection {
            transaction
                .execute(
                    "UPDATE ai_preferences SET active_model_id=NULL WHERE active_model_id IN (
                         SELECT id FROM ai_models WHERE ownership='managed' AND storage_directory IS NOT NULL
                     )",
                    [],
                )
                .map_err(|_| "백업의 외부 모델 폴더 권한을 초기화하지 못했습니다.")?;
        }
        if has_embedding_model {
            transaction
                .execute(
                    "UPDATE ai_preferences SET embedding_model_id=NULL WHERE embedding_model_id IN (
                         SELECT id FROM ai_models WHERE ownership='managed' AND storage_directory IS NOT NULL
                     )",
                    [],
                )
                .map_err(|_| "백업의 분류 모델 선택을 초기화하지 못했습니다.")?;
        }
        let custom_models = transaction
            .prepare("SELECT id,path,storage_directory FROM ai_models WHERE ownership='managed' AND storage_directory IS NOT NULL")
            .map_err(|_| "백업의 외부 모델 목록을 읽지 못했습니다.")?
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))
            .map_err(|_| "백업의 외부 모델 목록을 읽지 못했습니다.")?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "백업의 외부 모델 목록을 읽지 못했습니다.")?;
        for (id, path, directory) in custom_models {
            check_cancellation(Some(cancellation))?;
            let absolute = restored_custom_model_path(&directory, &path);
            let already_external: bool = match absolute.as_deref() {
                Some(path) => transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM ai_models WHERE ownership='external' AND path=?1 AND id<>?2)",
                    rusqlite::params![path, id],
                    |row| row.get(0),
                ).map_err(|_| "백업의 중복 모델 등록을 확인하지 못했습니다.")?,
                None => false,
            };
            if already_external {
                // A managed file may also have been explicitly registered as
                // external. Keep that existing reference and remove only the
                // duplicate inventory row.
                transaction
                    .execute("DELETE FROM ai_models WHERE id=?1", [&id])
                    .map_err(|_| "백업의 중복 모델 등록을 정리하지 못했습니다.")?;
                continue;
            }
            let error = if absolute.is_some() {
                "다른 저장 폴더의 모델은 복원 후 다시 설치해 주세요. 원본 파일은 변경하지 않았습니다."
            } else {
                "백업의 모델 경로를 확인하지 못했습니다. 모델을 다시 설치해 주세요. 원본 파일은 변경하지 않았습니다."
            };
            transaction
                .execute(
                    "UPDATE ai_models SET ownership='external',status='missing',path=?2,
                    downloaded_bytes=0,resume_etag=NULL,error=?3 WHERE id=?1",
                    rusqlite::params![id, absolute.unwrap_or(path), error],
                )
                .map_err(|_| "백업의 외부 모델 폴더 권한을 초기화하지 못했습니다.")?;
        }
        transaction
            .execute("UPDATE ai_models SET storage_directory=NULL", [])
            .map_err(|_| "백업의 외부 모델 폴더 권한을 초기화하지 못했습니다.")?;
    }
    let mut query = transaction
        .prepare("SELECT id,path,sha256,bytes FROM ai_models WHERE ownership='managed' AND status='installed'")
        .map_err(|_| "백업 모델 목록을 확인하지 못했습니다.")?;
    let rows = query
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<i64>>(3)?,
            ))
        })
        .map_err(|_| "백업 모델 목록을 확인하지 못했습니다.")?;
    let mut missing = Vec::new();
    for row in rows {
        check_cancellation(Some(cancellation))?;
        let (id, relative, expected_hash, expected_bytes) =
            row.map_err(|_| "백업 모델 목록을 읽지 못했습니다.")?;
        if !managed_model_matches(
            model_root,
            &relative,
            expected_hash.as_deref(),
            expected_bytes,
            cancellation,
        )? {
            missing.push(id);
        }
    }
    drop(query);
    for id in missing {
        transaction.execute("UPDATE ai_models SET status='missing',error='해당 모델 파일이 없거나 무결성 확인에 실패했습니다. 다시 설치해 주세요.' WHERE id=?1", [&id])
            .map_err(|_| "백업 모델 상태를 갱신하지 못했습니다.")?;
        if has_generation_selection {
            transaction
                .execute(
                    "UPDATE ai_preferences SET active_model_id=NULL WHERE active_model_id=?1",
                    [&id],
                )
                .map_err(|_| "백업에서 사용할 모델을 정리하지 못했습니다.")?;
        }
        if has_embedding_model {
            transaction
                .execute(
                    "UPDATE ai_preferences SET embedding_model_id=NULL WHERE embedding_model_id=?1",
                    [&id],
                )
                .map_err(|_| "백업에서 사용할 분류 모델을 정리하지 못했습니다.")?;
        }
    }
    if has_projectors {
        // Projector bytes are excluded from backups like model weights. Only a
        // projector whose file is still present with the recorded identity, and
        // whose model is still installed here, may stay "installed".
        let mut orphaned = Vec::new();
        // Older backups have no custom-directory column; their managed models
        // are always in the default folder.
        let unreachable_models = if has_custom_directories {
            "SELECT id FROM ai_models WHERE status<>'installed' OR ownership<>'managed' OR storage_directory IS NOT NULL"
        } else {
            "SELECT id FROM ai_models WHERE status<>'installed' OR ownership<>'managed'"
        };
        transaction
            .execute(
                &format!(
                    "UPDATE ai_projectors SET status='missing',downloaded_bytes=0,resume_etag=NULL,
                     error='복원한 백업의 모델을 다시 설치해야 이미지 인식 모듈을 쓸 수 있습니다.'
                     WHERE status<>'missing' AND model_id IN ({unreachable_models})"
                ),
                [],
            )
            .map_err(|_| "백업 이미지 인식 모듈 상태를 갱신하지 못했습니다.")?;
        let mut query = transaction
            .prepare("SELECT model_id,path,sha256,expected_bytes FROM ai_projectors WHERE status='installed'")
            .map_err(|_| "백업 이미지 인식 모듈 목록을 읽지 못했습니다.")?;
        let rows = query
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                ))
            })
            .map_err(|_| "백업 이미지 인식 모듈 목록을 읽지 못했습니다.")?;
        for row in rows {
            check_cancellation(Some(cancellation))?;
            let (id, relative, hash, bytes) =
                row.map_err(|_| "백업 이미지 인식 모듈 목록을 읽지 못했습니다.")?;
            if !managed_model_matches(model_root, &relative, hash.as_deref(), bytes, cancellation)?
            {
                orphaned.push(id);
            }
        }
        drop(query);
        for id in orphaned {
            transaction
                .execute(
                    "UPDATE ai_projectors SET status='missing',downloaded_bytes=0,resume_etag=NULL,
                     error='복원한 백업에는 이미지 인식 모듈 파일이 없습니다. 다시 설치해 주세요.' WHERE model_id=?1",
                    [&id],
                )
                .map_err(|_| "백업 이미지 인식 모듈 상태를 갱신하지 못했습니다.")?;
        }
    }
    transaction
        .commit()
        .map_err(|_| "백업 모델 상태를 저장하지 못했습니다.")?;
    Ok(())
}

/// Reconstructs a registration hint without opening any path from the backup.
/// Missing drives and files are deliberately allowed; deletion authority is not.
pub(super) fn restored_custom_model_path(directory: &str, relative: &str) -> Option<String> {
    use std::path::Component;
    let directory_path = Path::new(directory);
    if directory.len() > 4096
        || directory.contains('\0')
        || !directory_path.is_absolute()
        || directory_path
            .components()
            .any(|part| matches!(part, Component::ParentDir))
    {
        return None;
    }
    let relative = Path::new(relative);
    if relative.components().count() != 2
        || relative.parent() != Some(Path::new("models"))
        || relative
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return None;
    }
    let name = relative.file_name()?.to_str()?;
    let hash = name.strip_suffix(".gguf")?;
    if hash.len() != 64
        || !hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return None;
    }
    Some(directory_path.join(name).to_string_lossy().into_owned())
}

pub(super) fn managed_model_matches(
    model_root: &Path,
    relative: &str,
    expected_hash: Option<&str>,
    expected_bytes: Option<i64>,
    cancellation: &BackupCancellation,
) -> Result<bool, String> {
    let Some(name) = relative.strip_prefix("models/") else {
        return Ok(false);
    };
    if !valid_model_filename(name)
        || !expected_hash.is_some_and(|hash| {
            hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
        || !expected_bytes.is_some_and(|bytes| bytes >= 0)
    {
        return Ok(false);
    }
    let root_metadata = match fs::symlink_metadata(model_root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("로컬 모델 파일 목록을 확인하지 못했습니다.".into()),
    };
    if !root_metadata.is_dir() || unsafe_link(&root_metadata) {
        return Ok(false);
    }
    let path = model_root.join(name);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(_) => return Err("로컬 모델 파일을 확인하지 못했습니다.".into()),
    };
    if !metadata.is_file()
        || unsafe_link(&metadata)
        || metadata.len() != expected_bytes.unwrap_or_default() as u64
    {
        return Ok(false);
    }
    let (bytes, hash) = hash_file(&path, Some(cancellation)).map_err(|error| {
        if error == CANCELLED {
            error
        } else {
            "로컬 모델 파일의 무결성을 확인하지 못했습니다.".to_owned()
        }
    })?;
    Ok(bytes == expected_bytes.unwrap_or_default() as u64
        && expected_hash.is_some_and(|expected| hash.eq_ignore_ascii_case(expected)))
}

fn valid_model_filename(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains(':')
        && !name.contains('\0')
        && !name.ends_with('.')
        && !name.ends_with(' ')
        && name
            .chars()
            .all(|c| !c.is_control() && !"<>\"|?*".contains(c))
}
