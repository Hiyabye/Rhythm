//! The reader's counterparts of `archiveError`, `archiveSize` and
//! `resourceStatus` in `src/lib/archive-format.ts`.

/// Core's message when it is Korean; storage failures and anything else
/// become a plain Korean sentence.
pub(crate) fn archive_error(reason: &str) -> String {
    let lower = reason.to_lowercase();
    let has = |parts: &[&str]| parts.iter().any(|part| lower.contains(part));
    if has(&["database or disk is full", "no space left on device"]) {
        return "저장 공간이 부족합니다. 공간을 확보한 뒤 다시 시도해 주세요.".into();
    }
    if has(&[
        "readonly database",
        "read-only file system",
        "permission denied",
    ]) {
        return "저장 위치에 파일을 쓸 수 없습니다. 폴더 권한을 확인한 뒤 다시 시도해 주세요."
            .into();
    }
    if has(&["database is locked", "database is busy"]) {
        return "저장소가 다른 작업을 처리하고 있습니다. 잠시 후 다시 시도해 주세요.".into();
    }
    if reason.chars().any(|c| ('가'..='힣').contains(&c)) {
        reason.into()
    } else {
        "작업을 완료하지 못했습니다. 다시 시도해 주세요.".into()
    }
}

pub(crate) fn archive_size(bytes: Option<u64>) -> String {
    match bytes {
        None => "크기 알 수 없음".into(),
        Some(bytes) if bytes < 1024 => format!("{bytes} B"),
        Some(bytes) if bytes < 1024 * 1024 => format!("{:.1} KB", bytes as f64 / 1024.),
        Some(bytes) => format!("{:.1} MB", bytes as f64 / 1024. / 1024.),
    }
}

pub(crate) fn resource_status(status: &str) -> &'static str {
    match status {
        "downloaded" => "로컬 저장됨",
        "pending" => "다운로드 대기",
        "failed" => "다운로드 실패",
        "too_large" => "용량 제한 초과",
        "unsupported" => "다운로드 미지원",
        _ => "확인 필요",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_read_as_in_the_webview() {
        // The cases of `tests/ui/format.spec.ts`.
        assert!(archive_error("database or disk is full").contains("저장 공간이 부족"));
        assert!(archive_error("attempt to write a readonly database").contains("폴더 권한"));
        assert!(archive_error("database is locked").contains("잠시 후"));
        assert_eq!(
            archive_error("unknown SQLite exception"),
            "작업을 완료하지 못했습니다. 다시 시도해 주세요."
        );
        assert_eq!(
            archive_error("공개 자료를 찾지 못했습니다."),
            "공개 자료를 찾지 못했습니다."
        );
        assert!(archive_error("No space left on device (os error 28)").contains("저장 공간"));
    }

    #[test]
    fn sizes_and_states() {
        assert_eq!(archive_size(None), "크기 알 수 없음");
        assert_eq!(archive_size(Some(512)), "512 B");
        assert_eq!(archive_size(Some(1536)), "1.5 KB");
        assert_eq!(archive_size(Some(5 * 1024 * 1024)), "5.0 MB");
        assert_eq!(resource_status("downloaded"), "로컬 저장됨");
        assert_eq!(resource_status("too_large"), "용량 제한 초과");
        assert_eq!(resource_status("other"), "확인 필요");
    }
}
