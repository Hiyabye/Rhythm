//! Downloading, verifying and recording notice attachments and images.
use super::*;

pub(super) const BUDGET_REACHED: &str =
    "이번 실행의 첨부 자료 한도(256 MB)에 도달했습니다. 남은 자료는 다음에 이어서 내려받습니다.";
/// The message for a school host that refuses its robots.txt (HTTP 401/403,
/// #651), or `None` for any other failure. The refusal is respected: no file
/// is requested from that host.
pub(in crate::archive) fn robots_refused(error: &network::FetchError) -> Option<String> {
    let status = error.status.filter(|_| error.access_denied())?;
    Some(format!(
        "학교 서버가 수집 정책(robots.txt) 확인을 거부해 이 파일을 내려받지 않았습니다. (HTTP {status}) 학교 원문에서 확인해 주세요."
    ))
}
/// The robots.txt policy of another image host, loaded once per job. A failed
/// load is cached too, so one unreachable host costs one request per job.
pub(super) async fn image_policy<T: Transport>(
    transport: &T,
    cache: &RobotsCache,
    url: &Url,
    cancel: &AtomicBool,
) -> Result<Arc<Robots>, String> {
    let origin = url.origin().ascii_serialization();
    if let Some(cached) = cache.lock().ok().and_then(|c| c.get(&origin).cloned()) {
        return cached;
    }
    let loaded = match Robots::load(transport, url, cancel, network::Access::EmbeddedImage).await {
        Ok(policy) => Ok(Arc::new(policy)),
        // Cancellation must not be remembered as the host's policy.
        Err(error) if cancel.load(Ordering::Acquire) => return Err(error.into()),
        Err(error) => Err(error.into()),
    };
    if let Ok(mut cache) = cache.lock() {
        cache.insert(origin, loaded.clone());
    }
    loaded
}
#[derive(Debug)]
pub enum DownloadOutcome {
    Downloaded,
    Failed(String),
}
impl DownloadOutcome {
    pub fn into_result(self) -> Result<(), String> {
        match self {
            Self::Downloaded => Ok(()),
            Self::Failed(error) => Err(error),
        }
    }
}
pub(super) fn raster(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}
#[allow(clippy::too_many_arguments)] // One download shares the job's policies and budget.
pub(super) async fn download_resource<T: Transport>(
    store: &SharedStore,
    root: &Path,
    transport: &T,
    cancel: &AtomicBool,
    policy: &Robots,
    image_robots: &RobotsCache,
    resource: &ResourceRecord,
    total: &AtomicU64,
) -> Result<DownloadOutcome, String> {
    ensure_active(cancel)?;
    // Set when the remaining job budget, not the per-file cap, bounds this
    // download. A size failure then says nothing about the file itself.
    let mut budget_bound = false;
    let school = Url::parse(&resource.url)
        .is_ok_and(|url| url.origin().ascii_serialization() == policy.origin);
    let outcome: Result<(), String> = async {
        let url = Url::parse(&resource.url).map_err(|_| "첨부 자료 주소를 해석하지 못했습니다.")?;
        let access = if resource.kind == "image" {
            network::Access::EmbeddedImage
        } else {
            network::Access::Source
        };
        network::validate(&url, access)?;
        // The name alone decides this, so the file is never requested.
        if resource.kind != "image" && !supported_attachment(&resource.filename) {
            return Err(UNSUPPORTED_ATTACHMENT.into());
        }
        let limit = resource_limit(resource, total.load(Ordering::Acquire), &mut budget_bound)?;
        let other;
        let policy = if url.origin().ascii_serialization() == policy.origin {
            policy
        } else {
            other = image_policy(transport, image_robots, &url, cancel).await?;
            &*other
        };
        match fetch(transport, &url, None, limit, cancel, policy, access).await? {
            network::Fetch::Body { bytes, mime, .. } => {
                install_resource(store, root, cancel, resource, bytes, mime, limit, total).await
            }
            _ => Err("서버가 올바르지 않은 '변경 없음' 응답을 보냈습니다.".into()),
        }
    }
    .await;
    match outcome {
        Ok(()) => Ok(DownloadOutcome::Downloaded),
        // The board's own server refuses further requests too, so the sync
        // stops and the file stays as it was for a later run.
        Err(error) if school && error == network::RATE_LIMITED => Err(error),
        Err(error) => record_failure(store, root, cancel, resource, error, budget_bound).await,
    }
}
pub(crate) const UNSUPPORTED_ATTACHMENT: &str =
    "자동 다운로드를 지원하지 않는 첨부 파일 형식입니다.";
pub(crate) fn supported_attachment(filename: &str) -> bool {
    let lower = filename.to_ascii_lowercase();
    [
        ".pdf", ".hwp", ".hwpx", ".doc", ".docx", ".xls", ".xlsx", ".ppt", ".pptx", ".zip", ".txt",
        ".png", ".jpg", ".jpeg", ".gif", ".webp",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}
/// The byte limit of one download: the per-file cap or what is left of the
/// job budget, whichever is smaller.
pub(in crate::archive) fn resource_limit(
    resource: &ResourceRecord,
    total: u64,
    budget_bound: &mut bool,
) -> Result<usize, String> {
    let cap = if resource.kind == "image" {
        10 * 1024 * 1024
    } else {
        FILE_LIMIT
    };
    let remaining = IMPORT_RESOURCES.saturating_sub(total) as usize;
    *budget_bound = remaining < cap;
    if remaining == 0 {
        return Err(BUDGET_REACHED.into());
    }
    Ok(cap.min(remaining))
}
/// Validates received bytes and installs them at their generated hash path
/// before the reference is committed. Every transport shares this step.
#[allow(clippy::too_many_arguments)]
pub(in crate::archive) async fn install_resource(
    store: &SharedStore,
    root: &Path,
    cancel: &AtomicBool,
    resource: &ResourceRecord,
    bytes: Vec<u8>,
    mime: Option<String>,
    limit: usize,
    total: &AtomicU64,
) -> Result<(), String> {
    // Charge received bytes even when format validation or disk writes fail.
    // The transport independently caps the next response to remaining budget.
    // Boards on other hosts charge the same total concurrently, so only bytes
    // that still fit after this charge are installed.
    let charged = total.fetch_add(bytes.len() as u64, Ordering::AcqRel) + bytes.len() as u64;
    if bytes.len() > limit || charged > IMPORT_RESOURCES {
        return Err(BUDGET_REACHED.into());
    }
    let media = if resource.kind == "image" {
        Some(
            raster(&bytes)
                .ok_or("안전한 이미지 형식(PNG, JPEG, GIF, WebP)이 아니어서 보관하지 않았습니다.")?
                .to_string(),
        )
    } else {
        let mime = mime.filter(|m| {
            !matches!(
                m.as_str(),
                "text/html"
                    | "application/xhtml+xml"
                    | "application/javascript"
                    | "text/javascript"
                    | "image/svg+xml"
            )
        });
        if mime.is_none() || bytes.is_empty() {
            return Err("첨부 파일 대신 오류 페이지 또는 지원하지 않는 자료를 받았습니다.".into());
        }
        if !supported_attachment(&resource.filename) {
            return Err(UNSUPPORTED_ATTACHMENT.into());
        }
        if resource.filename.to_ascii_lowercase().ends_with(".pdf") && !bytes.starts_with(b"%PDF-")
        {
            return Err("PDF 파일 형식 검증에 실패했습니다.".into());
        }
        mime
    };
    ensure_active(cancel)?;
    let hash = crate::sha256_hex(Sha256::digest(&bytes));
    let extension = if resource.kind == "image" {
        match media.as_deref() {
            Some("image/png") => "png",
            Some("image/jpeg") => "jpg",
            Some("image/gif") => "gif",
            _ => "webp",
        }
    } else {
        resource.filename.rsplit('.').next().unwrap_or("bin")
    };
    let extension = extension.to_ascii_lowercase();
    let relative = format!("resources/{hash}.{extension}");
    tokio::fs::create_dir_all(root.join("resources"))
        .await
        .map_err(|_| "첨부 저장 폴더를 만들지 못했습니다. 저장 공간과 권한을 확인해 주세요.")?;
    // A notice opened while a sync downloads the same file installs it
    // concurrently, so each download writes its own partial file.
    let temporary = partial(root, &hash);
    let destination = root.join(&relative);
    let installed: Result<(), String> = async {
        crate::write_synced(&temporary, &bytes).await.map_err(|_| {
            "첨부 파일을 저장하지 못했습니다. 남은 저장 공간과 권한을 확인해 주세요."
        })?;
        // Generated hash paths never contain a remote filename. A completed file
        // is installed before its reference is committed to SQLite. A retry
        // must repair corrupt bytes, not discard its verified download.
        if holds(&destination, &hash).await {
            return Ok(());
        }
        // `rename` replaces a corrupt destination on every platform; on Windows
        // it fails while another process holds the destination open without
        // share-delete. A concurrent install of the same file may also win
        // between the check above and this rename. Either way the right bytes
        // at the destination are a success.
        if replace(&temporary, &destination).await.is_err() && !holds(&destination, &hash).await {
            return Err("첨부 파일 저장을 완료하지 못했습니다.".into());
        }
        sync_directory(&root.join("resources"))
            .await
            .map_err(|_| "첨부 파일 저장을 완료하지 못했습니다.".into())
    }
    .await;
    // A successful rename consumed the partial file; nothing else may leave it behind.
    let _ = tokio::fs::remove_file(&temporary).await;
    installed?;
    with_store(store, |s| {
        ensure_active(cancel)?;
        s.resource_result(
            resource.id,
            "downloaded",
            media.as_deref(),
            Some(bytes.len() as u64),
            Some(&relative),
            Some(&hash),
            None,
        )
    })?;
    // Another notice's permanent deletion may have judged this shared file
    // unused before the reference above was committed, and removes its files
    // after releasing the store lock. Put the verified bytes back if so.
    restore_if_missing(root, &relative, &bytes, hash.as_str()).await?;
    Ok(())
}
/// Writes `bytes` to `relative` when the file is gone, through its own partial
/// file like the install, so a file that appeared meanwhile is left alone.
async fn restore_if_missing(
    root: &Path,
    relative: &str,
    bytes: &[u8],
    hash: &str,
) -> Result<(), String> {
    let destination = root.join(relative);
    if tokio::fs::try_exists(&destination).await.unwrap_or(true) {
        return Ok(());
    }
    let temporary = partial(root, hash);
    let restored = async {
        crate::write_synced(&temporary, bytes).await?;
        tokio::fs::rename(&temporary, &destination).await?;
        sync_directory(&root.join("resources")).await
    }
    .await;
    if restored.is_err() {
        let _ = tokio::fs::remove_file(&temporary).await;
        // A concurrent install may have won the rename.
        if !holds(&destination, hash).await {
            return Err("첨부 파일 저장을 완료하지 못했습니다.".into());
        }
    }
    Ok(())
}
/// A partial-file path no other install or restore in this process uses, so
/// one never removes another's partial file.
fn partial(root: &Path, hash: &str) -> PathBuf {
    static PARTS: AtomicU64 = AtomicU64::new(0);
    root.join(format!(
        "resources/{hash}.{}.part",
        PARTS.fetch_add(1, Ordering::Relaxed)
    ))
}
/// Makes the renames into `resources/` durable. SQLite commits are synced
/// (WAL), so without this a power loss could keep the reference to a file
/// whose rename was lost, and every later backup would refuse the profile.
/// On Windows, as in the backup restore, only the files are flushed.
async fn sync_directory(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    tokio::fs::File::open(path).await?.sync_all().await?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}
/// Whether `destination` is a file holding exactly the bytes with this SHA-256.
async fn holds(destination: &Path, hash: &str) -> bool {
    match tokio::fs::metadata(destination).await {
        Ok(metadata) if metadata.is_file() && metadata.len() <= FILE_LIMIT as u64 => {}
        _ => return false,
    }
    tokio::fs::read(destination)
        .await
        .is_ok_and(|existing| crate::sha256_hex(Sha256::digest(&existing)) == hash)
}
async fn replace(temporary: &Path, destination: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(race) = INSTALL_RACE.take() {
        race(destination)?;
    }
    tokio::fs::rename(temporary, destination).await
}
/// Runs between an install's destination check and its rename, standing in
/// for a concurrent writer; an error stands in for a failed rename.
#[cfg(test)]
pub(super) type InstallRace = fn(&Path) -> std::io::Result<()>;
#[cfg(test)]
thread_local! {
    pub(super) static INSTALL_RACE: std::cell::Cell<Option<InstallRace>> =
        const { std::cell::Cell::new(None) };
}
/// Records a failed download without discarding a verified earlier copy.
pub(in crate::archive) async fn record_failure(
    store: &SharedStore,
    root: &Path,
    cancel: &AtomicBool,
    resource: &ResourceRecord,
    error: String,
    budget_bound: bool,
) -> Result<DownloadOutcome, String> {
    ensure_active(cancel)?;
    if budget_bound && (error == BUDGET_REACHED || error.contains("크기")) {
        // Leave the row as it was (normally pending) for a later run.
        return Ok(DownloadOutcome::Failed(BUDGET_REACHED.into()));
    }
    if resource.status == "downloaded" && local_resource(store, root, resource.id).await.is_ok() {
        return Ok(DownloadOutcome::Failed(format!(
            "다시 내려받지 못했습니다. 저장된 자료는 그대로입니다. {error}"
        )));
    }
    let status = if error.contains("크기") || error.contains("한도") {
        "too_large"
    } else if error.contains("지원") || error.contains("검증된") || error.contains("안전한 이미지")
    {
        "unsupported"
    } else {
        "failed"
    };
    with_store(store, |s| {
        s.resource_result(resource.id, status, None, None, None, None, Some(&error))
    })?;
    Ok(DownloadOutcome::Failed(error))
}
pub async fn local_resource(
    store: &SharedStore,
    root: &Path,
    id: i64,
) -> Result<(ResourceRecord, Vec<u8>), String> {
    let resource = with_store(store, |s| s.resource(id))?;
    if resource.status != "downloaded" {
        return Err("이 자료는 아직 로컬에 저장되지 않았습니다.".into());
    }
    let path = root.join(
        resource
            .local_path
            .as_ref()
            .ok_or("로컬 자료 경로가 없습니다.")?,
    );
    let canonical_root = tokio::fs::canonicalize(root.join("resources"))
        .await
        .map_err(|_| "첨부 저장 폴더를 찾지 못했습니다.")?;
    let canonical = tokio::fs::canonicalize(&path)
        .await
        .map_err(|_| "로컬 첨부 파일을 찾지 못했습니다. 다시 내려받아 주세요.")?;
    if !canonical.starts_with(canonical_root) {
        return Err("안전하지 않은 로컬 자료 경로입니다.".into());
    }
    let metadata = tokio::fs::metadata(&canonical)
        .await
        .map_err(|_| "로컬 첨부 파일을 확인하지 못했습니다.")?;
    if metadata.len() > FILE_LIMIT as u64 {
        return Err("로컬 첨부 파일의 크기가 허용 범위를 초과했습니다.".into());
    }
    let bytes = tokio::fs::read(&canonical)
        .await
        .map_err(|_| "로컬 첨부 파일을 읽지 못했습니다.")?;
    if Some(crate::sha256_hex(Sha256::digest(&bytes))) != resource.sha256 {
        return Err("저장된 자료가 손상되었습니다. 다시 내려받아 주세요.".into());
    }
    Ok((resource, bytes))
}
pub fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    raster(bytes)
}

#[cfg(test)]
mod restore_tests {
    use super::restore_if_missing;

    #[tokio::test]
    async fn a_file_removed_after_the_commit_is_put_back_and_a_present_one_is_kept() {
        let root = tempfile::tempdir().unwrap();
        tokio::fs::create_dir_all(root.path().join("resources"))
            .await
            .unwrap();
        let relative = "resources/abc.png";
        let destination = root.path().join(relative);

        restore_if_missing(root.path(), relative, b"verified", "abc")
            .await
            .unwrap();
        assert_eq!(tokio::fs::read(&destination).await.unwrap(), b"verified");

        // A file already there is not rewritten.
        tokio::fs::write(&destination, b"existing").await.unwrap();
        restore_if_missing(root.path(), relative, b"verified", "abc")
            .await
            .unwrap();
        assert_eq!(tokio::fs::read(&destination).await.unwrap(), b"existing");

        // No partial file is left behind.
        let mut entries = tokio::fs::read_dir(root.path().join("resources"))
            .await
            .unwrap();
        let mut names = Vec::new();
        while let Some(entry) = entries.next_entry().await.unwrap() {
            names.push(entry.file_name());
        }
        assert_eq!(names, ["abc.png"]);
    }
}
