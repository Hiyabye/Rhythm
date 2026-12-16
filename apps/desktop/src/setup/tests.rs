// Not `super::*`, which brings GPUI's `test` attribute.
use super::model::{
    direction, model_state, offers_import, opens, position, setup_model, steps, summary_rows, tile,
    Requests, StepId, SummaryRow, Tile, TileBody, ALL_STEPS,
};
use rhythm_core::{
    archive::model::{SourceDefinition, SourceInfo, SourceStatus},
    extensions::ExtensionInfo,
    intelligence::models::catalog,
    storage::{intelligence::AiModel, proactive::ProactiveSettings},
};

fn ids(enabled: &[&str]) -> Vec<StepId> {
    steps(enabled).iter().map(|step| step.id).collect()
}

#[test]
fn the_steps_follow_the_enabled_extensions() {
    use StepId::*;
    assert_eq!(ids(&[]), [Start, Extensions, Done]);
    assert_eq!(ids(&["sogang_notices"]), [Start, Extensions, Boards, Done]);
    assert_eq!(
        ids(&["proactive", "cybercampus"]),
        [
            Start,
            Extensions,
            Cybercampus,
            Background,
            Notifications,
            Done
        ]
    );
    assert_eq!(
        ids(&["search", "saved", "week", "calendar", "studium", "meals"]),
        [Start, Extensions, Done]
    );
    let all = [
        "sogang_notices",
        "cybercampus",
        "recommendations",
        "ai",
        "proactive",
    ];
    assert_eq!(
        ids(&all),
        [
            Start,
            Extensions,
            Boards,
            Cybercampus,
            Interests,
            Ai,
            Background,
            Notifications,
            Done
        ]
    );
}

#[test]
fn the_current_step_is_kept_by_id() {
    // On 기능, turning extensions on or off keeps the place.
    let before = steps(&[]);
    assert_eq!(position(&before, StepId::Extensions), 1);
    let after = steps(&["sogang_notices", "ai"]);
    assert_eq!(position(&after, StepId::Extensions), 1);
    // A later step moves with the steps before it.
    assert_eq!(position(&after, StepId::Done), 4);
    assert_eq!(position(&steps(&[]), StepId::Done), 2);
    // A step whose extension went off falls back to the first.
    assert_eq!(position(&steps(&[]), StepId::Ai), 0);
    assert_eq!(position(&steps(&["proactive"]), StepId::Boards), 0);
}

#[test]
fn a_step_slides_in_from_the_side_moved_towards() {
    assert_eq!(direction(2, 3), 1.);
    assert_eq!(direction(3, 2), -1.);
    assert_eq!(direction(0, 0), 1.);
}

#[test]
fn each_step_has_its_label_title_and_line() {
    let expected = [
        (StepId::Start, "시작", "Rhythm에 오신 것을 환영합니다", "계정이나 클라우드 없이 학교 소식과 일정을 이 기기에 모읍니다. 여기서 고른 설정은 나중에 설정에서 바꿀 수 있습니다."),
        (StepId::Extensions, "기능", "사용할 기능 고르기", "켠 기능만 메뉴와 오늘 화면에 나타납니다. 처음에는 모두 꺼져 있으며, 설정 → 확장 기능에서 바꿀 수 있습니다."),
        (StepId::Boards, "게시판", "받아 볼 게시판", "학교 게시판 공지는 30분마다 받습니다. 구독한 게시판의 공지는 추천과 알림에 쓰입니다."),
        (StepId::Cybercampus, "사이버캠퍼스", "사이버캠퍼스 연결", "본인 강좌의 공지와 과제·마감을 가져옵니다. 로그인 정보는 운영체제 보안 저장소에만 저장합니다."),
        (StepId::Interests, "관심사", "관심사", "추천 순위에만 쓰이며 이 기기에만 저장됩니다. 비워 두어도 됩니다."),
        (StepId::Ai, "AI 분류", "AI 분류", "학교 공지를 주제별로 나누고 비슷한 공지를 묶습니다. 작은 분류 모델을 설치하면 사이버캠퍼스 공지도 나누고, 뜻으로 찾는 검색도 쓸 수 있습니다. 설치하지 않아도 읽기, 검색, 추천은 모두 쓸 수 있습니다."),
        (StepId::Background, "백그라운드", "백그라운드 실행", "처음에는 모두 꺼져 있습니다. 켜도 Rhythm이 실행 중이고 기기가 깨어 있을 때만 동작합니다."),
        (StepId::Notifications, "알림", "알림", "새 공지를 운영체제 알림으로 받습니다. 처음에는 꺼져 있습니다."),
        (StepId::Done, "완료", "준비가 끝났습니다", "지금까지 고른 설정입니다. 설정 → 일반에서 초기 설정을 다시 열 수 있습니다."),
    ];
    assert_eq!(ALL_STEPS.len(), expected.len());
    for (step, (id, label, title, line)) in ALL_STEPS.iter().zip(expected) {
        assert_eq!(
            (step.id, step.label, step.title, step.line),
            (id, label, title, line)
        );
    }
}

#[test]
fn setup_opens_from_the_first_snapshot_until_finished() {
    assert!(opens(false, true));
    assert!(!opens(true, true));
    // A later snapshot, such as a save's that started before 시작하기,
    // never opens it again.
    assert!(!opens(false, false));
    assert!(!opens(true, false));
}

#[test]
fn model_states_read_as_in_the_summary() {
    let cases = [
        ("pending", "내려받는 중"),
        ("downloading", "내려받는 중"),
        ("verifying", "파일 확인 중"),
        ("installed", "설치함"),
        ("failed", "설치 실패"),
        ("cancelled", "중단됨"),
        ("missing", "파일 확인 필요"),
        ("odd", "odd"),
    ];
    for (status, label) in cases {
        assert_eq!(model_state(status), label, "{status}");
    }
}

fn model(status: &str, catalog_id: Option<&str>) -> AiModel {
    AiModel {
        id: "m".into(),
        catalog_id: catalog_id.map(Into::into),
        name: "모델".into(),
        ownership: "managed".into(),
        kind: "embedding".into(),
        path: "models/m.gguf".into(),
        storage_directory: None,
        sha256: None,
        expected_sha256: None,
        expected_bytes: Some(100),
        bytes: 0,
        source_revision: None,
        source_filename: None,
        status: status.into(),
        downloaded_bytes: 40,
        resume_etag: None,
        error: None,
        created_at: String::new(),
        updated_at: String::new(),
    }
}

#[test]
fn the_tile_follows_the_model_status() {
    let shown = |status: Option<&str>| tile(status.map(|s| model(s, None)).as_ref());
    assert_eq!(
        shown(None),
        Tile {
            installed: false,
            body: TileBody::Nothing,
            install: Some("설치")
        }
    );
    assert_eq!(
        shown(Some("installed")),
        Tile {
            installed: true,
            body: TileBody::Nothing,
            install: None
        }
    );
    for status in ["pending", "downloading"] {
        assert_eq!(
            shown(Some(status)),
            Tile {
                installed: false,
                body: TileBody::Progress,
                install: None
            },
            "{status}"
        );
    }
    assert_eq!(
        shown(Some("verifying")),
        Tile {
            installed: false,
            body: TileBody::Verifying,
            install: None
        }
    );
    for status in ["failed", "cancelled", "missing"] {
        assert_eq!(
            shown(Some(status)),
            Tile {
                installed: false,
                body: TileBody::Nothing,
                install: Some("이어받기")
            },
            "{status}"
        );
    }
    assert_eq!(
        shown(Some("odd")),
        Tile {
            installed: false,
            body: TileBody::Nothing,
            install: None
        }
    );
}

#[test]
fn the_tile_model_is_the_one_installed_from_the_entry() {
    let entries = catalog();
    let entry = entries
        .iter()
        .find(|entry| entry.kind == "embedding")
        .expect("the catalog offers an embedding entry");
    let other = [model("installed", Some("something-else"))];
    let (found, row) = setup_model(&entries, &other);
    assert_eq!(
        found.map(|found| found.id.as_str()),
        Some(entry.id.as_str())
    );
    assert!(row.is_none());
    let own = [model("downloading", Some(&entry.id))];
    assert_eq!(
        setup_model(&entries, &own).1.map(|row| row.status.as_str()),
        Some("downloading")
    );
    let (none, unmatched) = setup_model(&[], &own);
    assert!(none.is_none() && unmatched.is_none());
}

#[test]
fn a_slow_ai_answer_never_replaces_a_newer_one() {
    let mut requests = Requests::default();
    let first = requests.issue();
    let second = requests.issue();
    assert!(requests.accept(second));
    // The first answer arrives late: dropped, and so is its error.
    assert!(!requests.accept(first));
    assert!(!requests.current(first));
    // A later read still lands, and the same one again too.
    let third = requests.issue();
    assert!(requests.current(third));
    assert!(requests.accept(third));
    assert!(requests.accept(third));
    // An install's own snapshot outdates every read still running.
    let running = requests.issue();
    requests.supersede();
    assert!(!requests.accept(running));
    assert!(!requests.current(running));
    assert!(!requests.accept(third));
    // The next poll after it lands again.
    let next = requests.issue();
    assert!(requests.accept(next));
}

fn extension(id: &'static str, name: &'static str, enabled: bool) -> ExtensionInfo {
    ExtensionInfo {
        id,
        display_name: name,
        description: "",
        available: true,
        enabled,
    }
}

fn source(id: &str, family: &str, subscribed: bool) -> SourceInfo {
    SourceInfo {
        definition: SourceDefinition {
            id: id.into(),
            name: id.into(),
            organization: "서강대학교".into(),
            description: String::new(),
            url: String::new(),
            family: family.into(),
            supported: true,
            group: None,
        },
        subscribed,
        selected: subscribed,
        last_attempt: None,
        last_success: None,
        last_error: None,
        next_page: 0,
        history_complete: true,
        status: SourceStatus::Idle,
        discovered: 0,
        archived: 0,
        failed: 0,
        skipped_count: 0,
        skipped: Vec::new(),
        extension: None,
        unread: 0,
        feed: None,
    }
}

fn row(label: &'static str, detail: Option<&str>, value: &str) -> SummaryRow {
    SummaryRow {
        label,
        detail: detail.map(Into::into),
        value: value.into(),
    }
}

#[test]
fn the_summary_with_nothing_on_says_so() {
    let extensions = [extension("search", "검색", false)];
    assert_eq!(
        summary_rows(&extensions, &[], None, None),
        [row(
            "켠 기능",
            Some("오늘만 표시합니다. 설정 → 확장 기능에서 켤 수 있습니다."),
            "0개"
        )]
    );
}

#[test]
fn the_summary_rows_follow_the_extensions() {
    let extensions = [
        extension("sogang_notices", "학교 공지", true),
        extension("cybercampus", "사이버캠퍼스", false),
        extension("ai", "AI 분류", true),
        extension("proactive", "알림·백그라운드", true),
    ];
    let sources = [
        source("main-notice", "main", true),
        source("main-events", "main", false),
        source("cybercampus", "cybercampus", true),
    ];
    let settings = ProactiveSettings {
        scheduler_enabled: true,
        notifications_enabled: false,
        ..ProactiveSettings::default()
    };
    assert_eq!(
        summary_rows(&extensions, &sources, Some("downloading"), Some(&settings)),
        [
            row(
                "켠 기능",
                Some("학교 공지, AI 분류, 알림·백그라운드"),
                "3개"
            ),
            row("구독한 게시판", None, "2개"),
            row("공지 분류", None, "내려받는 중"),
            row("자동 동기화", None, "켜짐"),
            row("알림", None, "꺼짐"),
        ]
    );
    // Before the reads: no model yet, and dashes for proactive.
    assert_eq!(
        summary_rows(&extensions, &[], None, None),
        [
            row(
                "켠 기능",
                Some("학교 공지, AI 분류, 알림·백그라운드"),
                "3개"
            ),
            row("구독한 게시판", None, "0개"),
            row("공지 분류", None, "나중에 설정"),
            row("자동 동기화", None, "—"),
            row("알림", None, "—"),
        ]
    );
    // Cybercampus alone still counts the subscribed boards.
    let cybercampus = [extension("cybercampus", "사이버캠퍼스", true)];
    assert_eq!(
        summary_rows(&cybercampus, &sources, None, None),
        [
            row("켠 기능", Some("사이버캠퍼스"), "1개"),
            row("구독한 게시판", None, "2개"),
        ]
    );
}

#[test]
fn import_needs_cybercampus_on_and_subscribed() {
    let on = [extension("cybercampus", "사이버캠퍼스", true)];
    let off = [extension("cybercampus", "사이버캠퍼스", false)];
    let subscribed = [source("cybercampus", "cybercampus", true)];
    let unsubscribed = [source("cybercampus", "cybercampus", false)];
    let board = [source("main-notice", "main", true)];
    assert!(offers_import(&on, &subscribed));
    assert!(!offers_import(&off, &subscribed));
    assert!(!offers_import(&on, &unsubscribed));
    assert!(!offers_import(&on, &board));
}
