//! The pane's Korean texts: notes, counts, job and health lines, and the
//! feedback a change leaves in the save notice.

use super::tree::{own, GroupNode};
use rhythm_core::archive::model::{
    FeedBoardHealth, SourceInfo, SourceStatus, SyncMode, SyncStatus,
};

pub(super) const COLLECT_HINT: &str = "구독한 강좌의 공지와 과제·마감을 가져옵니다. 중단해도 받은 자료는 남고, 다시 누르면 이어서 가져옵니다. 자료 모두 내려받기는 남은 첨부 파일과 이미지를 한 번에 256 MB까지 받습니다.";
pub(super) const LOADING: &str = "게시판 목록을 불러오는 중입니다…";
pub(super) const FILTER_LABEL: &str = "게시판 찾기";
pub(super) const FILTER_EMPTY: &str = "찾는 게시판이 없습니다.";
pub(super) const CANCELLED: &str = "중단을 요청했습니다. 저장한 공지는 남습니다.";
pub(super) const UNSUPPORTED_NOTE: &str = "아직 지원하지 않아 구독할 수 없는 게시판입니다.";
pub(super) const NOT_RECEIVED: &str = "아직 받지 않음";
pub(super) const SKIPPED_NOTE: &str = "원문을 읽지 못해 건너뛴 공지입니다.";
pub(super) const ARCHIVED_SKIP: &str = "전에 받은 내용은 읽을 수 있습니다.";
pub(super) const FEED_ALERT: &str = "서버가 계속 가져오지 못하는 게시판";
pub(super) const COLLECT_ALERT: &str = "최근 받기 오류";
/// The Cybercampus pane's TA course setting.
pub(super) const TA_TITLE: &str = "조교 강좌";
pub(super) const TA_SWITCH: &str = "조교 강좌 공지 받기";
pub(super) const TA_DETAIL: &str = "내가 조교로 배정된 강좌의 공지를 받아옵니다. 켜면 사이드바의 수강 강좌 아래에 표시하고, 끄면 가져오지 않고 숨깁니다.";
pub(super) const TA_HINT: &str = "조교 강좌의 공지만 받으며 과제와 마감은 가져오지 않습니다. 이미 받은 공지는 꺼도 보관되고 검색됩니다.";
pub(super) const TA_ON: &str = "조교 강좌를 함께 받습니다.";
pub(super) const TA_OFF: &str = "조교 강좌를 숨겼습니다.";

/// A group card's count.
pub(super) fn group_count(node: &GroupNode) -> String {
    if node.group.enabled {
        format!("구독 {}/{}", node.on(), node.total.len())
    } else {
        format!("꺼짐 · {}개", node.total.len())
    }
}

/// A category chip's name for screen readers.
pub(super) fn category_label(node: &GroupNode) -> String {
    format!(
        "{}, 구독 {}/{}",
        node.group.name,
        node.on(),
        node.total.len()
    )
}

pub(super) fn mode_label(mode: SyncMode) -> &'static str {
    match mode {
        SyncMode::Refresh => "다시 받을 준비 중",
        SyncMode::Incremental => "새 소식 확인 중",
        SyncMode::Resource => "첨부 자료 내려받는 중",
        SyncMode::Skipped => "가져오지 못한 공지 다시 확인 중",
        SyncMode::Resources => "첨부 자료 모두 내려받는 중",
    }
}

/// The collect bar's line while a job runs.
pub(super) fn running_label(status: &SyncStatus, sources: &[&SourceInfo]) -> String {
    let boards: Vec<_> = status
        .active
        .iter()
        .filter(|board| {
            sources
                .iter()
                .any(|source| source.definition.id == board.source_id)
        })
        .collect();
    if boards.len() > 1 {
        return format!("게시판 {}개를 동시에 가져오는 중", boards.len());
    }
    let board = boards.first();
    let mode = mode_label(
        board
            .map(|board| board.mode)
            .or(status.mode)
            .unwrap_or(SyncMode::Incremental),
    );
    let source = board.and_then(|board| {
        sources
            .iter()
            .find(|source| source.definition.id == board.source_id)
    });
    let mut parts = vec![mode.to_owned()];
    parts.extend(source.map(|source| source.definition.name.clone()));
    parts.extend(
        board
            .filter(|board| board.page > 0)
            .map(|board| format!("{}쪽", board.page)),
    );
    parts.join(" · ")
}

/// A feed board's health.
pub(super) fn feed_label(feed: &FeedBoardHealth) -> String {
    let health = if feed.failing {
        format!("서버가 연속 {}회 가져오지 못함", feed.consecutive_failures)
    } else if feed.consecutive_failures > 0 {
        format!("정상 · 최근 {}회 실패", feed.consecutive_failures)
    } else {
        "정상".to_owned()
    };
    let history = if feed.history_complete {
        "공개된 이전 공지 모두 받음"
    } else {
        "서버가 이전 공지를 모으는 중"
    };
    format!("{health} · {history}")
}

/// How far a collected board's history reaches.
pub(super) fn history_label(source: &SourceInfo) -> String {
    if source.history_complete {
        "공개된 이전 공지 모두 가져옴".to_owned()
    } else if source.last_attempt.is_none() {
        "아직 받지 않음".to_owned()
    } else {
        format!("이전 공지 {}쪽부터 이어받기", source.next_page)
    }
}

/// A board's sync state.
pub(super) fn source_status(status: SourceStatus) -> &'static str {
    match status {
        SourceStatus::Idle => "대기",
        SourceStatus::Running => "가져오는 중",
        SourceStatus::Completed => "완료",
        SourceStatus::Failed => "오류",
        SourceStatus::Cancelled => "취소됨",
        SourceStatus::Interrupted => "중단됨 · 이어받기 가능",
        SourceStatus::Limited => "일부 가져옴 · 이어받기 가능",
    }
}

/// The warning a board carries: a collected board's last error, or the
/// feed server failing on a public one.
pub(super) fn alert(source: &SourceInfo) -> Option<&'static str> {
    if own(source) {
        source
            .last_error
            .as_deref()
            .is_some_and(|error| !error.is_empty())
            .then_some(COLLECT_ALERT)
    } else {
        source
            .feed
            .as_ref()
            .is_some_and(|feed| feed.failing)
            .then_some(FEED_ALERT)
    }
}

/// A subscription change's feedback; `running` is whether a job runs.
pub(super) fn subscribe_feedback(source: &SourceInfo, subscribed: bool, running: bool) -> String {
    let name = &source.definition.name;
    match (own(source), subscribed, running) {
        (false, true, _) => format!("{name} 구독을 시작했습니다."),
        (false, false, _) => {
            format!("{name} 구독을 해제했습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다.")
        }
        (true, false, _) => format!("{name} 구독을 해제했습니다. 받은 공지는 남습니다."),
        (true, true, true) => {
            format!(
                "{name} 구독을 시작했습니다. 진행 중인 작업이 끝난 뒤 지금 받기를 누르면 가져옵니다."
            )
        }
        (true, true, false) => {
            format!("{name} 구독을 시작했습니다. 지금 받기를 누르면 가져옵니다.")
        }
    }
}

/// A group switch's feedback; only public boards have groups.
pub(super) fn group_feedback(name: &str, on: bool) -> String {
    if on {
        format!("{name} 그룹을 켰습니다. 전에 고른 게시판을 다시 구독합니다.")
    } else {
        format!("{name} 그룹을 껐습니다. 받은 공지는 남지만 추천과 알림에서 빠집니다.")
    }
}
