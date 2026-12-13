use super::*;

/// Brings `part` to exactly `total` bytes: reuses a complete partial file,
/// resumes a strong-validator prefix, or restarts. The caller verifies and
/// renames the finished file.
async fn download_part(
    store: &Arc<Mutex<Store>>,
    record: &mut AiModel,
    total: u64,
    url: &Url,
    part: &Path,
    cancel: &CancelToken,
    transport: &impl Transport,
) -> Result<(), String> {
    let actual = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
    if actual == total {
        return Ok(());
    }
    let offset = if actual < total && record.resume_etag.as_deref().is_some_and(strong_etag) {
        actual
    } else {
        0
    };
    require_space(
        available_space(part.parent().ok_or("모델 저장 폴더가 없습니다.")?)?,
        total - offset,
    )?;
    record.status = "downloading".into();
    record.downloaded_bytes = offset;
    record.error = None;
    with_store(store, |s| s.ai_upsert_model(record))?;
    let mut response = tokio::select! {r=transport.response(url,total,offset,record.resume_etag.as_deref(),cancel.flag())=>r?,_=crate::job::cancelled(cancel.flag(),CANCEL_POLL)=>return check_cancel(cancel.flag())};
    let append = match validate_response(&response, offset, total, record.resume_etag.as_deref()) {
        Ok(append) => append,
        Err(error) => {
            if response.status == 206 || response.status == 416 {
                // A changed validator/range cannot be retried as the same prefix.
                tokio::fs::remove_file(part)
                    .await
                    .map_err(|_| "잘못된 이어받기 파일을 정리하지 못했습니다.")?;
                record.downloaded_bytes = 0;
                record.resume_etag = None;
            }
            return Err(error);
        }
    };
    let mut received = if append { offset } else { 0 };
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(!append)
        .append(append)
        .open(part)
        .await
        .map_err(|_| "임시 모델 파일을 열지 못했습니다.")?;
    record.resume_etag = response.etag.take();
    record.downloaded_bytes = received;
    with_store(store, |s| s.ai_upsert_model(record))?;
    let start = Instant::now();
    let mut progress = Instant::now();
    loop {
        let next = tokio::select! {
            r = tokio::time::timeout(Duration::from_secs(45), response.body.chunk()) => r.unwrap_or_else(|_| Err("모델 다운로드 응답 시간이 초과되었습니다.".into())),
            _ = crate::job::cancelled(cancel.flag(), CANCEL_POLL) => Err("모델 설치를 취소했습니다. 다시 선택하면 이어받습니다.".into()),
        };
        let chunk = match next {
            Ok(chunk) if !cancel.is_cancelled() => chunk,
            outcome => {
                // Tokio writes may still be buffered when a network error arrives.
                file.flush()
                    .await
                    .map_err(|_| "임시 모델 저장에 실패했습니다.")?;
                return Err(outcome
                    .err()
                    .unwrap_or_else(|| "모델 설치를 취소했습니다.".into()));
            }
        };
        let Some(chunk) = chunk else { break };
        if start.elapsed() > Duration::from_secs(2 * 60 * 60)
            || chunk.len() as u64 > total.saturating_sub(received)
        {
            return Err("모델 다운로드가 크기 또는 시간 제한을 넘었습니다.".into());
        }
        file.write_all(&chunk)
            .await
            .map_err(|_| "모델 파일을 저장하지 못했습니다. 저장 공간과 권한을 확인해 주세요.")?;
        received += chunk.len() as u64;
        record.downloaded_bytes = received;
        if progress.elapsed() >= Duration::from_millis(350) {
            with_store(store, |s| s.ai_upsert_model(record))?;
            progress = Instant::now();
        }
    }
    file.flush()
        .await
        .map_err(|_| "모델 파일 저장을 마무리하지 못했습니다.")?;
    file.sync_all()
        .await
        .map_err(|_| "모델 파일을 저장하지 못했습니다.")?;
    drop(file);
    if received != total {
        return Err("모델 파일을 끝까지 받지 못했습니다. 다시 선택하면 이어받습니다.".into());
    }
    Ok(())
}

pub(super) async fn install(
    store: &Arc<Mutex<Store>>,
    root: &Path,
    entry: &CatalogEntry,
    model: &mut AiModel,
    cancel: &CancelToken,
    transport: &impl Transport,
) -> Result<(), String> {
    check_cancel(cancel.flag())?;
    let full = super::super::model_storage::managed_path(
        root,
        &model.path,
        model.storage_directory.as_deref(),
        true,
    )?;
    if full.exists() {
        // A chosen folder may be shared with another profile or hold a file the
        // user registered as external. Adopting it as managed would let model
        // removal delete bytes Rhythm never wrote, so only adopt there when this
        // inventory already received every byte (a crash after the final rename).
        if model.storage_directory.is_some() && model.downloaded_bytes != entry.bytes {
            return Err("선택한 폴더에 같은 모델 파일이 이미 있어 설치하지 않았습니다. 기존 파일을 옮기거나 다른 폴더를 선택해 주세요.".into());
        }
        let file = full.clone();
        let expected = entry.clone();
        let cancelled = cancel.clone();
        let verified = tokio::task::spawn_blocking(move || {
            verify_file(
                &file,
                Some((&expected.sha256, expected.bytes)),
                cancelled.flag(),
            )
        })
        .await
        .map_err(|_| "모델 검증 작업이 중단되었습니다.")?;
        check_cancel(cancel.flag())?;
        match verified {
            Ok(_) => return mark_installed(store, entry, model),
            // Only Rhythm writes the default `models/` folder, so a final file
            // there that fails verification is its own damaged download:
            // replace it. A chosen folder's file is never deleted.
            Err(_) if model.storage_directory.is_none() => {
                tokio::fs::remove_file(&full)
                    .await
                    .map_err(|_| "손상된 모델 파일을 정리하지 못했습니다.")?;
                model.downloaded_bytes = 0;
                model.resume_etag = None;
            }
            Err(error) => return Err(error),
        }
    }
    let part = full.with_extension("part");
    let url = download_url(entry)?;
    download_part(store, model, entry.bytes, &url, &part, cancel, transport).await?;
    finalize(store, entry, model, cancel, &part, &full).await
}
pub(super) async fn finalize(
    store: &Arc<Mutex<Store>>,
    entry: &CatalogEntry,
    model: &mut AiModel,
    cancel: &CancelToken,
    part: &Path,
    full: &Path,
) -> Result<(), String> {
    model.status = "verifying".into();
    with_store(store, |s| s.ai_upsert_model(model))?;
    let file = part.to_path_buf();
    let expected = entry.clone();
    let cancelled = cancel.clone();
    let checked = tokio::task::spawn_blocking(move || {
        verify_file(
            &file,
            Some((&expected.sha256, expected.bytes)),
            cancelled.flag(),
        )
    })
    .await
    .map_err(|_| "모델 무결성 검증이 중단되었습니다.")?;
    if let Err(error) = checked {
        if !cancel.is_cancelled() {
            // A failed full-file digest must not be reused as a supposedly safe prefix.
            tokio::fs::remove_file(part)
                .await
                .map_err(|_| "손상된 임시 모델을 정리하지 못했습니다.")?;
            model.downloaded_bytes = 0;
            model.resume_etag = None;
        }
        return Err(error);
    }
    check_cancel(cancel.flag())?;
    tokio::fs::rename(part, full)
        .await
        .map_err(|_| "검증한 모델 설치를 마무리하지 못했습니다.")?;
    mark_installed(store, entry, model)
}
/// Records verified weights at their final path as installed. An embedding
/// install, a fresh download or a kept file adopted again, is the explicit
/// opt-in that selects the model for classification.
fn mark_installed(
    store: &Arc<Mutex<Store>>,
    entry: &CatalogEntry,
    model: &mut AiModel,
) -> Result<(), String> {
    model.status = "installed".into();
    model.sha256 = Some(entry.sha256.clone());
    model.bytes = entry.bytes;
    model.downloaded_bytes = entry.bytes;
    model.error = None;
    with_store(store, |s| s.ai_upsert_model(model))?;
    if entry.kind == "embedding" {
        if let Err(error) = with_store(store, |s| {
            let mut preferences = s.ai_preferences()?;
            preferences.embedding_model_id = Some(model.id.clone());
            s.ai_save_preferences(&preferences)
        }) {
            eprintln!("Embedding model selection: {error}");
        }
    }
    Ok(())
}
