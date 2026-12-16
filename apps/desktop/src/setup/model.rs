//! The setup flow's steps and what it decides without drawing: which steps
//! show, the AI model tile, the summary rows and the import offer.

use crate::{archive::count, sidebar};
use rhythm_core::{
    archive::model::SourceInfo,
    extensions::{self, ExtensionInfo},
    intelligence::models::CatalogEntry,
    storage::{intelligence::AiModel, proactive::ProactiveSettings},
};
use std::time::Duration;

/// One setup step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepId {
    Start,
    Extensions,
    Boards,
    Cybercampus,
    Interests,
    Ai,
    Background,
    Notifications,
    Done,
}

pub(super) struct Step {
    pub(super) id: StepId,
    pub(super) label: &'static str,
    pub(super) title: &'static str,
    pub(super) line: &'static str,
    extension: Option<&'static str>,
}

const fn step(
    id: StepId,
    label: &'static str,
    title: &'static str,
    line: &'static str,
    extension: Option<&'static str>,
) -> Step {
    Step {
        id,
        label,
        title,
        line,
        extension,
    }
}

/// The core steps frame the steps each chosen extension contributes, in
/// this order.
pub(super) const ALL_STEPS: [Step; 9] = [
    step(StepId::Start, "시작", "Rhythm에 오신 것을 환영합니다", "계정이나 클라우드 없이 학교 소식과 일정을 이 기기에 모읍니다. 여기서 고른 설정은 나중에 설정에서 바꿀 수 있습니다.", None),
    step(StepId::Extensions, "기능", "사용할 기능 고르기", "켠 기능만 메뉴와 오늘 화면에 나타납니다. 처음에는 모두 꺼져 있으며, 설정 → 확장 기능에서 바꿀 수 있습니다.", None),
    step(StepId::Boards, "게시판", "받아 볼 게시판", "학교 게시판 공지는 30분마다 받습니다. 구독한 게시판의 공지는 추천과 알림에 쓰입니다.", Some(extensions::NOTICES)),
    step(StepId::Cybercampus, "사이버캠퍼스", "사이버캠퍼스 연결", "본인 강좌의 공지와 과제·마감을 가져옵니다. 로그인 정보는 운영체제 보안 저장소에만 저장합니다.", Some(extensions::CYBERCAMPUS)),
    step(StepId::Interests, "관심사", "관심사", "추천 순위에만 쓰이며 이 기기에만 저장됩니다. 비워 두어도 됩니다.", Some("recommendations")),
    step(StepId::Ai, "AI 분류", "AI 분류", "학교 공지를 주제별로 나누고 비슷한 공지를 묶습니다. 작은 분류 모델을 설치하면 사이버캠퍼스 공지도 나누고, 뜻으로 찾는 검색도 쓸 수 있습니다. 설치하지 않아도 읽기, 검색, 추천은 모두 쓸 수 있습니다.", Some("ai")),
    step(StepId::Background, "백그라운드", "백그라운드 실행", "처음에는 모두 꺼져 있습니다. 켜도 Rhythm이 실행 중이고 기기가 깨어 있을 때만 동작합니다.", Some(extensions::PROACTIVE)),
    step(StepId::Notifications, "알림", "알림", "새 공지를 운영체제 알림으로 받습니다. 처음에는 꺼져 있습니다.", Some(extensions::PROACTIVE)),
    step(StepId::Done, "완료", "준비가 끝났습니다", "지금까지 고른 설정입니다. 설정 → 일반에서 초기 설정을 다시 열 수 있습니다.", None),
];

pub(super) const AI_FOOTNOTE: &str = "설치는 누를 때만 시작합니다. 앱을 닫아도 다음 실행에서 이어받습니다. 나중에 설정 → AI 분류에서 설치해도 됩니다.";
pub(super) const AI_LOADING: &str = "모델 정보를 불러오는 중입니다…";
const NO_EXTENSIONS: &str = "오늘만 표시합니다. 설정 → 확장 기능에서 켤 수 있습니다.";
pub(super) const IMPORT_HINT: &str = "본인 강좌의 공지와 과제·마감을 지금 가져옵니다. 학교 게시판 공지는 30분마다 자동으로 받습니다.";

/// How often the AI step reads the model state, as the AI pane does.
pub(super) const AI_POLL: Duration = Duration::from_secs(1);

/// The steps for the enabled extensions (`contributed(allSteps, enabled)`).
pub(super) fn steps(enabled: &[&str]) -> Vec<&'static Step> {
    ALL_STEPS
        .iter()
        .filter(|step| step.extension.is_none_or(|id| enabled.contains(&id)))
        .collect()
}

/// The current step's place, by id; the first step when it is gone
/// (`Math.max(0, findIndex)`).
pub(super) fn position(steps: &[&Step], current: StepId) -> usize {
    steps
        .iter()
        .position(|step| step.id == current)
        .unwrap_or(0)
}

/// The side the next step slides in from: back (-1) or forward (1).
pub(super) fn direction(from: usize, to: usize) -> f32 {
    if to < from {
        -1.
    } else {
        1.
    }
}

/// Whether a snapshot opens the setup flow: the window's first one, for a
/// profile that has not finished or skipped it (`showSetup =
/// !onboarding_completed` in `load`). Later snapshots never open it, so a
/// save answered after 시작하기 cannot bring it back; a rerun opens it with
/// the flag set, and nothing here writes the flag back.
pub(crate) fn opens(onboarding_completed: bool, first: bool) -> bool {
    first && !onboarding_completed
}

/// A model's state in the 공지 분류 summary; an unknown status shows as it is.
pub(super) fn model_state(status: &str) -> &str {
    match status {
        "pending" | "downloading" => "내려받는 중",
        "verifying" => "파일 확인 중",
        "installed" => "설치함",
        "failed" => "설치 실패",
        "cancelled" => "중단됨",
        "missing" => "파일 확인 필요",
        other => other,
    }
}

/// The offered classification model and its row: the row is the one
/// installed from that entry.
pub(super) fn setup_model<'a>(
    catalog: &'a [CatalogEntry],
    models: &'a [AiModel],
) -> (Option<&'a CatalogEntry>, Option<&'a AiModel>) {
    let entry = catalog.iter().find(|entry| entry.kind == "embedding");
    let model = entry.and_then(|entry| {
        models
            .iter()
            .find(|model| model.catalog_id.as_deref() == Some(entry.id.as_str()))
    });
    (entry, model)
}

/// What the model tile shows under its heading.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum TileBody {
    Progress,
    Verifying,
    Nothing,
}

/// The model tile: the 설치됨 check, its body and the install button's label.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Tile {
    pub(super) installed: bool,
    pub(super) body: TileBody,
    pub(super) install: Option<&'static str>,
}

pub(super) fn tile(model: Option<&AiModel>) -> Tile {
    let status = model.map(|model| model.status.as_str());
    Tile {
        installed: status == Some("installed"),
        body: match status {
            Some("downloading" | "pending") => TileBody::Progress,
            Some("verifying") => TileBody::Verifying,
            _ => TileBody::Nothing,
        },
        install: match status {
            None => Some("설치"),
            Some("failed" | "cancelled" | "missing") => Some("이어받기"),
            Some(_) => None,
        },
    }
}

/// The AI step's request order: a read answered after a later one is
/// dropped, so a slow answer never replaces a newer snapshot.
#[derive(Default)]
pub(super) struct Requests {
    issued: u64,
    applied: u64,
}

impl Requests {
    pub(super) fn issue(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    /// Whether the answer to `request` may be shown, which makes it the
    /// newest shown.
    pub(super) fn accept(&mut self, request: u64) -> bool {
        if request < self.applied {
            return false;
        }
        self.applied = request;
        true
    }

    /// Whether a failed `request` may still report its error.
    pub(super) fn current(&self, request: u64) -> bool {
        request >= self.applied
    }

    /// A change's own snapshot is newer than every read still running: it
    /// takes a number of its own, past all of theirs.
    pub(super) fn supersede(&mut self) {
        self.issued += 1;
        self.applied = self.issued;
    }
}

/// One row of the 완료 summary.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct SummaryRow {
    pub(super) label: &'static str,
    pub(super) detail: Option<String>,
    pub(super) value: String,
}

fn on_off(on: bool) -> &'static str {
    if on {
        "켜짐"
    } else {
        "꺼짐"
    }
}

/// The 완료 summary's rows (without 사이버캠퍼스 가져오기, see
/// [`offers_import`]). `model` is the classification model's status from
/// the AI step's last read, `proactive` the settings read when the step
/// opened.
pub(super) fn summary_rows(
    extensions: &[ExtensionInfo],
    sources: &[SourceInfo],
    model: Option<&str>,
    proactive: Option<&ProactiveSettings>,
) -> Vec<SummaryRow> {
    let chosen: Vec<&str> = extensions
        .iter()
        .filter(|extension| extension.enabled)
        .map(|extension| extension.display_name)
        .collect();
    let on = |id: &str| {
        extensions
            .iter()
            .any(|extension| extension.id == id && extension.enabled)
    };
    let mut rows = vec![SummaryRow {
        label: "켠 기능",
        detail: Some(if chosen.is_empty() {
            NO_EXTENSIONS.to_owned()
        } else {
            chosen.join(", ")
        }),
        value: format!("{}개", count(chosen.len() as u64)),
    }];
    if on(extensions::NOTICES) || on(extensions::CYBERCAMPUS) {
        rows.push(SummaryRow {
            label: "구독한 게시판",
            detail: None,
            value: format!("{}개", count(sidebar::boards(sources).count() as u64)),
        });
    }
    if on("ai") {
        rows.push(SummaryRow {
            label: "공지 분류",
            detail: None,
            value: model.map_or("나중에 설정", model_state).to_owned(),
        });
    }
    if on(extensions::PROACTIVE) {
        let value = |pick: fn(&ProactiveSettings) -> bool| {
            proactive.map_or("—", |settings| on_off(pick(settings)))
        };
        rows.push(SummaryRow {
            label: "자동 동기화",
            detail: None,
            value: value(|settings| settings.scheduler_enabled).to_owned(),
        });
        rows.push(SummaryRow {
            label: "알림",
            detail: None,
            value: value(|settings| settings.notifications_enabled).to_owned(),
        });
    }
    rows
}

/// Whether 완료 offers 사이버캠퍼스 가져오기: Cybercampus is on and
/// subscribed. Public boards arrive through the feed; only Cybercampus is
/// collected here.
pub(super) fn offers_import(extensions: &[ExtensionInfo], sources: &[SourceInfo]) -> bool {
    extensions
        .iter()
        .any(|extension| extension.id == extensions::CYBERCAMPUS && extension.enabled)
        && sidebar::boards(sources).any(sidebar::is_cybercampus)
}
