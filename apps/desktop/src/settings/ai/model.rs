//! AI's texts and the decisions it shows without drawing: model states and
//! lines, removal wording and the folder line.

use crate::reader::archive_size;
use rhythm_core::{
    intelligence::{classification, models::CatalogEntry},
    storage::intelligence::AiModel,
};
use std::time::Duration;

pub(super) const LOADING: &str = "모델 정보를 불러오는 중입니다…";
pub(super) const NO_MODEL: &str = "분류 모델을 제공하지 않는 빌드입니다.";
pub(super) const CLASSIFICATION_HINT: &str = "학교 게시판 공지는 모델 없이도 분류됩니다. 모델을 설치하면 사이버캠퍼스 공지도 분류하고, 검색에서 뜻이 비슷한 공지도 찾습니다.";
pub(super) const AUTO_HINT: &str = "1분 넘게 할 일이 없으면 모델이 메모리에서 내려갑니다.";
pub(super) const FOLDER_HINT: &str = "새로 설치하는 모델에만 적용됩니다. 이미 설치한 모델은 옮기지 않고, 중단한 내려받기는 원래 폴더에서 이어받습니다.";
pub(super) const RETIRED_DETAIL: &str = "더 이상 쓰지 않는 모델입니다. 공간을 비우려면 삭제하세요.";
pub(super) const KEEP_FILES_NOTE: &str =
    "폴더에 접근할 수 없으면 파일은 두고 목록에서만 제거하세요.";

pub(super) const INSTALL_STARTED: &str = "분류 모델을 내려받기 시작했습니다.";
pub(super) const DOWNLOAD_CANCELLED: &str = "내려받기를 중단했습니다. 나중에 이어받을 수 있습니다.";
pub(super) const FOLDER_CHANGED: &str = "설치 폴더를 바꿨습니다. 기존 모델은 옮기지 않습니다.";
pub(super) const FOLDER_RESET: &str = "설치 폴더를 기본 위치로 되돌렸습니다.";
pub(super) const CLASSIFICATION_RETRIED: &str = "분류를 다시 준비했습니다.";

pub(super) const POLL: Duration = Duration::from_secs(1);

/// A model's status; an unknown status shows as it is.
pub(super) fn model_status(status: &str) -> &str {
    match status {
        "pending" => "내려받기 대기",
        "downloading" => "내려받는 중",
        "verifying" => "파일 확인 중",
        "installed" => "설치됨",
        "failed" => "설치 실패",
        "cancelled" => "중단됨 · 이어받기 가능",
        "missing" => "파일 확인 필요",
        other => other,
    }
}

/// The classification job's state; an unknown state shows as it is.
pub(super) fn classification_label(state: &str) -> &str {
    match state {
        "idle" => "대기 중",
        "classifying" => "공지를 분류하는 중",
        "waiting" => "분류할 공지를 기다리는 중",
        "disabled" => "꺼짐",
        "failed" => "분류 모델을 확인하지 못했습니다",
        other => other,
    }
}

/// The offered classification model.
pub(super) fn embedding_entry(catalog: &[CatalogEntry]) -> Option<&CatalogEntry> {
    catalog.iter().find(|entry| entry.kind == "embedding")
}

/// The installed or installing classification model:
/// the chosen one, else any embedding model.
pub(super) fn embedding_model<'a>(
    models: &'a [AiModel],
    preferred: Option<&str>,
) -> Option<&'a AiModel> {
    let embedding = |model: &&AiModel| model.kind == "embedding";
    models
        .iter()
        .filter(embedding)
        .find(|model| Some(model.id.as_str()) == preferred)
        .or_else(|| models.iter().find(embedding))
}

/// Summary models are no longer offered (#226); installed copies stay until
/// the user removes them.
pub(super) fn retired_models(models: &[AiModel]) -> Vec<&AiModel> {
    models
        .iter()
        .filter(|model| model.kind != "embedding")
        .collect()
}

/// The model row's state line.
pub(super) fn status_detail(
    model: Option<&AiModel>,
    classification_enabled: bool,
    classification: &classification::Status,
) -> String {
    match model {
        Some(model) if model.status == "installed" => {
            if classification_enabled {
                classification_label(classification.state)
            } else {
                "꺼짐"
            }
        }
        Some(model) => model_status(&model.status),
        None => "설치하지 않음",
    }
    .to_owned()
}

/// What the model row shows under its state line.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Variant {
    Installed,
    Downloading,
    Verifying,
    /// 분류 모델 설치, or 다시 설치 over an existing model row.
    Offer {
        reinstall: bool,
        /// A stopped download that can continue where it left off.
        resume: bool,
    },
    Nothing,
}

pub(super) fn variant(model: Option<&AiModel>, entry: Option<&CatalogEntry>) -> Variant {
    match model.map(|model| model.status.as_str()) {
        Some("installed") => Variant::Installed,
        Some("pending" | "downloading") => Variant::Downloading,
        Some("verifying") => Variant::Verifying,
        _ if entry.is_some() => Variant::Offer {
            reinstall: model.is_some(),
            resume: model.is_some_and(|model| model.status == "cancelled"),
        },
        _ => Variant::Nothing,
    }
}

/// An installed model's size and where it came from.
pub(super) fn installed_line(model: &AiModel, entry: Option<&CatalogEntry>) -> String {
    let bytes = match model.bytes {
        0 => entry.map_or(0, |entry| entry.bytes),
        bytes => bytes,
    };
    let origin = entry.map_or("목록에서 내려간 모델".to_owned(), |entry| {
        format!("{} · {}", entry.repository, entry.license)
    });
    format!("모델 {} · {origin}", archive_size(Some(bytes)))
}

pub(super) fn offer_line(entry: &CatalogEntry) -> String {
    format!(
        "내려받기 {} · 메모리 약 {}",
        archive_size(Some(entry.bytes)),
        archive_size(Some(entry.memory_bytes))
    )
}

/// The download size shown beside the not-installed state.
pub(super) fn download_size_line(entry: &CatalogEntry) -> String {
    format!("내려받기 {}", archive_size(Some(entry.bytes)))
}

/// A model row's ⓘ: the model's name, where it comes from, its license and
/// its size or download and memory needs.
pub(super) fn model_hint(model: Option<&AiModel>, entry: Option<&CatalogEntry>) -> String {
    let name = model
        .map(|model| model.name.clone())
        .or_else(|| entry.map(|entry| entry.name.clone()))
        .unwrap_or_default();
    let mut parts = vec![name];
    match (model, entry) {
        (Some(model), entry) => parts.push(installed_line(model, entry)),
        (None, Some(entry)) => {
            parts.push(entry.repository.clone());
            parts.push(entry.license.clone());
            parts.push(offer_line(entry));
        }
        (None, None) => {}
    }
    parts.join(" · ")
}

pub(super) fn download_line(model: &AiModel) -> String {
    format!(
        "{} / {}",
        archive_size(Some(model.downloaded_bytes)),
        archive_size(Some(model.expected_bytes.unwrap_or(0)))
    )
}

fn external(model: &AiModel) -> bool {
    model.ownership == "external"
}

/// Only a managed model can leave its files behind.
pub(super) fn managed(model: &AiModel) -> bool {
    model.ownership == "managed"
}

/// A retired model's ownership and size, and its state unless installed.
pub(super) fn retired_detail(model: &AiModel) -> String {
    let owner = if external(model) {
        "외부 파일"
    } else {
        "Rhythm이 관리하는 파일"
    };
    let bytes = match model.bytes {
        0 => model.downloaded_bytes,
        bytes => bytes,
    };
    let mut line = format!("{owner} · {}", archive_size(Some(bytes)));
    if model.status != "installed" {
        line.push_str(" · ");
        line.push_str(model_status(&model.status));
    }
    line
}

pub(super) fn retired_remove_label(model: &AiModel) -> &'static str {
    if external(model) {
        "참조 해제"
    } else {
        "모델 삭제"
    }
}

/// The remove confirmation's question.
pub(super) fn remove_message(model: &AiModel) -> &'static str {
    match (model.kind == "embedding", external(model)) {
        (true, true) => "분류 모델 연결만 해제합니다. 원본 파일과 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
        (true, false) => "분류 모델 파일을 삭제할까요? 공지는 남고, 이 모델의 분류 결과는 지워집니다.",
        (false, true) => "연결만 해제합니다. 원본 파일은 지우지 않습니다.",
        (false, false) => "모델 파일을 삭제할까요? 공지는 남습니다.",
    }
}

pub(super) fn remove_label(model: &AiModel) -> &'static str {
    if external(model) {
        "확인하고 참조 해제"
    } else {
        "확인하고 삭제"
    }
}

pub(super) fn remove_success(model: &AiModel, keep_files: bool) -> &'static str {
    if keep_files {
        "파일을 남기고 모델을 목록에서 제거했습니다."
    } else if external(model) {
        "모델 참조를 해제했습니다."
    } else {
        "모델을 삭제했습니다."
    }
}

pub(super) fn classification_saved(enabled: bool) -> &'static str {
    if enabled {
        "새 공지 자동 분류를 켰습니다."
    } else {
        "새 공지 자동 분류를 껐습니다. 기존 분류는 남습니다."
    }
}

pub(super) fn folder_label(custom: bool) -> &'static str {
    if custom {
        "선택한 위치"
    } else {
        "기본 위치"
    }
}

pub(super) fn space_line(available: Option<u64>) -> String {
    format!(
        "남은 공간 {}",
        available.map_or("확인하지 못함".to_owned(), |bytes| archive_size(
            Some(bytes)
        ))
    )
}
