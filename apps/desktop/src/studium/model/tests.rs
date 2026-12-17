use super::*;
use rhythm_core::studium::model::{AutomaticStatus, Preferences};

const SOURCE: &str = "2026-01-02T12:05:03Z";

fn now() -> Timestamp {
    SOURCE.parse().unwrap()
}

fn data(numbers: Option<Vec<u32>>, remaining: u32) -> SeatData {
    SeatData {
        total: 30,
        used: 30 - remaining,
        remaining,
        source_time: SOURCE.into(),
        seat_numbers: numbers,
        source_url: String::new(),
        layout: None,
        layout_error: None,
    }
}

fn room(status: RoomStatus, result: Option<SeatData>) -> RoomState {
    RoomState {
        room_id: "5".into(),
        status,
        result,
        error: None,
        checked_at: None,
    }
}

fn snapshot() -> Snapshot {
    Snapshot {
        rooms: Vec::new(),
        preferences: Preferences {
            room_ids: vec!["5".into(), "19".into()],
            view_room: "5".into(),
        },
        job_id: None,
        running: false,
        results: vec![room(RoomStatus::NotChecked, None)],
        automatic: AutomaticStatus {
            active: false,
            interval_minutes: 5,
            next_check_at: None,
            error: None,
        },
        favorites: [("5".into(), vec![2]), ("19".into(), vec![19])].into(),
        alert_rules: [(
            "19".into(),
            AlertRule {
                enabled: true,
                kind: "remaining".into(),
                minimum: 4,
                version: 1,
            },
        )]
        .into(),
        alert_error: None,
    }
}

#[test]
fn favorites_allow_commas_and_whitespace_and_sort_seat_numbers() {
    assert_eq!(parse_favorites("  30, ,02\t1 ", 30), Ok(vec![1, 2, 30]));
    assert_eq!(parse_favorites(" \u{feff}\t", 30), Ok(vec![]));
    assert_eq!(
        parse_favorites("1 01", 30),
        Err("같은 좌석 번호는 한 번만 입력해 주세요.".into())
    );
    for invalid in [
        "0",
        "31",
        "-1",
        "1.5",
        "２",
        "99999999999999999",
        ",1",
        "1,",
    ] {
        assert_eq!(
            parse_favorites(invalid, 30),
            Err("1부터 30 사이의 좌석 번호를 쉼표나 공백으로 구분해 입력해 주세요.".into())
        );
    }
    assert!(!favorites_dirty(&parse_favorites("30, 1", 30), &[1, 30]));
    assert!(favorites_dirty(&parse_favorites("", 30), &[1, 30]));
    assert!(favorites_dirty(&parse_favorites("31", 30), &[1, 30]));
}

#[test]
fn target_and_interval_drafts_validate_against_the_saved_snapshot() {
    let value = snapshot();
    let mut drafts = Drafts::default();
    drafts.apply(
        None,
        &value,
        Reset {
            targets: true,
            ..Reset::default()
        },
    );
    assert!(!drafts.targets_dirty(&value));
    drafts.targets.reverse();
    assert!(!drafts.targets_dirty(&value));
    drafts.targets[0] = "1".into();
    assert!(drafts.targets_dirty(&value));
    drafts.targets.clear();
    assert!(drafts.targets_dirty(&value));
    assert!(drafts.targets.is_empty());
    assert!(!drafts.interval_dirty(&value));
    for invalid in ["", "1", "61", "2.5", "Infinity"] {
        drafts.interval = invalid.into();
        assert!(drafts.interval_dirty(&value));
        assert_eq!(drafts.interval_value(), None);
    }
    for (valid, minutes) in [("2", 2), ("60", 60), ("5.0", 5), ("1e1", 10)] {
        drafts.interval = valid.into();
        assert_eq!(drafts.interval_value(), Some(minutes));
        assert_eq!(drafts.interval_dirty(&value), minutes != 5);
    }
}

#[test]
fn search_and_alert_rules_require_valid_seat_numbers_or_thresholds() {
    assert_eq!(Search::parse("  ", 30), Search::Empty);
    assert_eq!(Search::parse(" 030 ", 30), Search::Number(30));
    for invalid in ["0", "31", "+2", "3.0", "1e1", "2 3", "３"] {
        assert_eq!(Search::parse(invalid, 30), Search::Invalid);
    }
    let mut alert = AlertDraft::default();
    assert!(!alert.dirty(None));
    for invalid in ["", "0", "31", "2.5"] {
        alert.minimum = invalid.into();
        assert!(alert.dirty(None));
        assert!(alert.input(30, &[]).is_none());
    }
    alert.minimum = "30".into();
    assert_eq!(alert.input(30, &[]).unwrap().minimum, 30);
    alert.kind = AlertKind::Preferred;
    alert.minimum.clear();
    assert!(alert.dirty(None));
    assert_eq!(alert.input(30, &[]).unwrap().minimum, 1);
    alert.enabled = true;
    assert!(alert.input(30, &[]).is_none());
    assert_eq!(
        alert.input(30, &[1]).unwrap(),
        AlertRuleInput {
            enabled: true,
            kind: "preferred".into(),
            minimum: 1
        }
    );
}

#[test]
fn drafts_only_reset_for_the_matching_save_room_change_or_reload() {
    let mut value = snapshot();
    let first = Reset {
        targets: true,
        interval: true,
        ..Reset::default()
    };
    let mut drafts = Drafts::default();
    drafts.apply(None, &value, first);
    assert_eq!(drafts.favorites, "2");
    drafts.targets.pop();
    drafts.interval = "20".into();
    drafts.interval_editing = true;
    drafts.favorites = "3".into();
    drafts.favorites_editing = true;
    drafts.search = "7".into();
    drafts.alert.enabled = true;
    drafts.alert.editing = true;

    value.automatic.interval_minutes = 6;
    value.favorites.insert("5".into(), vec![8]);
    drafts.apply(Some("5"), &value, Reset::default());
    assert_eq!(drafts.targets, ["5"]);
    assert_eq!(drafts.interval, "20");
    assert_eq!(drafts.favorites, "3");
    assert_eq!(drafts.search, "7");
    assert!(drafts.alert.enabled);

    drafts.apply(
        Some("5"),
        &value,
        Reset {
            favorites: true,
            ..Reset::default()
        },
    );
    assert_eq!(drafts.favorites, "8");
    assert!(!drafts.favorites_editing);
    assert_eq!(drafts.search, "7");
    assert!(drafts.alert.editing);
    assert_eq!(drafts.interval, "20");

    value.preferences.view_room = "19".into();
    drafts.apply(Some("5"), &value, Reset::default());
    assert_eq!(drafts.targets, ["5"]);
    assert_eq!(drafts.interval, "20");
    assert_eq!(drafts.favorites, "19");
    assert_eq!(drafts.search, "");
    assert!(!drafts.alert.editing);
    assert!(drafts.alert.enabled);
    assert_eq!(drafts.alert.minimum, "4");

    drafts.favorites = "21".into();
    drafts.favorites_editing = true;
    drafts.search = "21".into();
    drafts.alert.enabled = false;
    drafts.alert.editing = true;
    drafts.apply(
        Some("19"),
        &value,
        Reset {
            favorites: true,
            alert: true,
            search: true,
            ..first
        },
    );
    assert_eq!(drafts.targets, ["5", "19"]);
    assert_eq!(drafts.interval, "6");
    assert!(!drafts.interval_editing);
    assert_eq!(drafts.favorites, "19");
    assert_eq!(drafts.search, "");
    assert!(drafts.alert.enabled);
}

#[test]
fn automatic_and_cycle_status_follow_separate_session_and_job_states() {
    let mut value = snapshot();
    let format = ClockFormat::TwentyFour;
    assert_eq!(
        automatic_status(&value, format),
        "자동 확인이 꺼져 있습니다."
    );
    assert_eq!(
        cycle_status(&value, ""),
        "지금 확인을 누르면 저장한 열람실을 한 번 확인합니다."
    );
    value.automatic.error = Some("실패".into());
    assert_eq!(
        automatic_status(&value, format),
        "자동 확인이 중단되었습니다."
    );
    value.automatic.active = true;
    assert_eq!(
        automatic_status(&value, format),
        "자동 확인을 준비하고 있습니다."
    );
    value.automatic.next_check_at = Some(SOURCE.into());
    assert_eq!(
        automatic_status(&value, format),
        "다음 자동 확인: 2026/1/2 21:05:03"
    );
    assert_eq!(
        automatic_status(&value, ClockFormat::Twelve),
        "다음 자동 확인: 2026/1/2 오후 9:05:03"
    );
    value.running = true;
    assert_eq!(
        automatic_status(&value, format),
        "자동 확인이 켜져 있습니다. 진행 중인 확인이 끝나면 5분 뒤에 다음 확인을 시작합니다."
    );
    assert_eq!(
        cycle_status(&value, "저장했습니다."),
        "선택한 열람실을 확인하고 있습니다."
    );
    value.running = false;
    value.results.extend(
        [
            RoomStatus::CountOnly,
            RoomStatus::Cancelled,
            RoomStatus::Failed,
            RoomStatus::Ready,
            RoomStatus::Ready,
        ]
        .map(|status| room(status, None)),
    );
    assert_eq!(cycle_status(&value, "저장했습니다."), "저장했습니다.");
    assert_eq!(cycle_status(&value, ""), "열람실 확인이 끝났습니다. 수와 번호 확인 2곳, 수만 확인 1곳, 확인 실패 1곳, 확인 취소 1곳, 아직 확인하지 않음 1곳.");
}

#[test]
fn room_state_labels_keep_zero_unknown_and_failure_distinct() {
    assert_eq!(studium_state_label(None), "아직 확인하지 않음");
    for (status, data, expected) in [
        (RoomStatus::NotChecked, None, "아직 확인하지 않음"),
        (RoomStatus::Loading, None, "확인 중"),
        (
            RoomStatus::Ready,
            Some(data(Some(vec![1]), 1)),
            "빈 좌석 1석",
        ),
        (
            RoomStatus::Ready,
            Some(data(Some(vec![]), 0)),
            "빈 좌석 없음",
        ),
        (RoomStatus::Ready, None, "빈 좌석 —석"),
        (
            RoomStatus::CountOnly,
            Some(data(None, 0)),
            "빈 좌석 0석 · 번호 확인 안 됨",
        ),
        (RoomStatus::CountOnly, None, "빈 좌석 —석 · 번호 확인 안 됨"),
        (RoomStatus::Failed, None, "확인 실패"),
        (RoomStatus::Cancelled, None, "확인 취소됨"),
    ] {
        assert_eq!(studium_state_label(Some(&room(status, data))), expected);
    }
}

#[test]
fn notification_policy_checks_extension_settings_and_then_os_permission() {
    use Authorization::*;
    assert_eq!(
        notification_policy_status(false, Some(true), Authorized),
        "알림·백그라운드 확장 기능이 꺼져 있어 좌석 알림을 보내지 않습니다."
    );
    assert_eq!(
        notification_policy_status(true, None, Authorized),
        "전체 알림 설정을 확인하지 못했습니다."
    );
    assert_eq!(
        notification_policy_status(true, Some(false), Authorized),
        "전체 운영체제 알림이 꺼져 있어 좌석 알림을 보내지 않습니다."
    );
    for (authorization, expected) in [
        (Authorized, "운영체제 알림 권한이 허용되어 있습니다."),
        (Provisional, "운영체제 알림 권한이 허용되어 있습니다."),
        (Ephemeral, "운영체제 알림 권한이 허용되어 있습니다."),
        (Denied, "운영체제 알림 권한이 거부되어 있습니다. 알림 설정에서 허용해 주세요."),
        (NotDetermined, "운영체제 알림 권한을 아직 허용하지 않았습니다. 알림 설정에서 직접 권한을 확인해 주세요."),
        (Unavailable, "이 환경에서는 운영체제 알림을 사용할 수 없습니다."),
        (Unknown, "운영체제 알림 권한을 확인할 수 없습니다."),
    ] {
        assert_eq!(notification_policy_status(true, Some(true), authorization), expected);
    }
}

#[test]
fn favorite_availability_requires_a_verified_number_list_and_labels_old_results() {
    let numbers = data(Some(vec![1, 2, 30]), 3);
    let count_only = data(None, 3);
    assert_eq!(
        favorite_availability(&[], None, now()),
        "선호 좌석을 저장하면 확인된 빈 번호를 ★로 강조합니다."
    );
    for status in [RoomStatus::Failed, RoomStatus::NotChecked] {
        let state = room(status, None);
        assert_eq!(
            favorite_availability(&[2], state.result.as_ref(), now()),
            "이번 확인에서 선호 좌석의 빈자리 여부를 알지 못했습니다."
        );
    }
    assert_eq!(
        favorite_availability(&[2], Some(&count_only), now()),
        "번호를 확인하지 못해 선호 좌석의 빈자리 여부를 알 수 없습니다."
    );
    assert_eq!(
        favorite_availability(&[2, 3, 30], Some(&numbers), now()),
        "이번 확인에서 빈 선호 좌석: 2, 30번"
    );
    assert_eq!(
        favorite_availability(&[3], Some(&numbers), now()),
        "이번 확인에서 빈 선호 좌석이 없습니다."
    );
    let later = now() + jiff::SignedDuration::from_secs(301);
    assert_eq!(
        favorite_availability(&[2], Some(&numbers), later),
        "이전 확인 기준 빈 선호 좌석: 2번. 현재 빈자리 여부는 확인되지 않았습니다."
    );
    assert_eq!(
        favorite_availability(&[3], Some(&numbers), later),
        "이전 확인 기준 빈 선호 좌석: 없음. 현재 빈자리 여부는 확인되지 않았습니다."
    );
}

#[test]
fn seat_number_line_marks_favorites_and_only_counts_verified_searches() {
    let numbers = data(Some(vec![1, 2, 30]), 3);
    for (search, expected, matches) in [
        (Search::Empty, "1, ★ 2, ★ 30번", None),
        (Search::Number(2), "★ 2번", Some(1)),
        (
            Search::Number(3),
            "검색한 번호가 빈 좌석 목록에 없습니다.",
            Some(0),
        ),
        (Search::Invalid, "검색 번호를 확인해 주세요.", None),
    ] {
        assert_eq!(
            seat_number_line(&numbers, &[2, 30], search),
            (expected.into(), matches)
        );
    }
    assert_eq!(
        seat_number_line(&data(None, 3), &[2], Search::Number(2)),
        ("확인할 수 없음 · 빈 좌석 수만 확인됨".into(), None)
    );
    assert_eq!(
        seat_number_line(&data(Some(vec![]), 0), &[2], Search::Number(2)),
        ("빈 좌석 없음".into(), Some(0))
    );
}

#[test]
fn source_age_bounds_are_inclusive_and_use_milliseconds() {
    use jiff::SignedDuration;
    assert!(!stale(SOURCE, now() + SignedDuration::from_millis(300_000)));
    assert!(stale(SOURCE, now() + SignedDuration::from_millis(300_001)));
    assert!(!stale(SOURCE, now() - SignedDuration::from_millis(60_000)));
    assert!(stale(SOURCE, now() - SignedDuration::from_millis(60_001)));
    assert!(stale("잘못된 시각", now()));
    assert_eq!(seoul_time(None, ClockFormat::Twelve), "확인할 수 없음");
}

#[test]
fn a_map_click_adds_or_removes_a_seat_in_the_favorite_draft() {
    assert_eq!(toggle_favorite("", 7, 30).as_deref(), Some("7"));
    assert_eq!(toggle_favorite("30 2", 7, 30).as_deref(), Some("2, 7, 30"));
    assert_eq!(toggle_favorite("2, 7, 30", 7, 30).as_deref(), Some("2, 30"));
    assert_eq!(toggle_favorite("7", 7, 30).as_deref(), Some(""));
    // A draft that does not parse is left for its own error message.
    assert_eq!(toggle_favorite("2, 2", 7, 30), None);
    assert_eq!(toggle_favorite("abc", 7, 30), None);
}

#[test]
fn seoul_times_show_the_korean_date_and_seconds() {
    for (value, twelve, twenty_four) in [
        (
            "2026-11-09T15:00:00Z",
            "2026/11/10 오전 12:00:00",
            "2026/11/10 00:00:00",
        ),
        (
            "2026-12-31T05:07:09.5+02:00",
            "2026/12/31 오후 12:07:09",
            "2026/12/31 12:07:09",
        ),
    ] {
        assert_eq!(seoul_time(Some(value), ClockFormat::Twelve), twelve);
        assert_eq!(
            seoul_time(Some(value), ClockFormat::TwentyFour),
            twenty_four
        );
    }
    assert_eq!(
        seoul_time(Some("어제"), ClockFormat::Twelve),
        "확인할 수 없음"
    );
}

#[test]
fn freshness_reads_the_source_age_and_marks_old_or_ahead_times() {
    use jiff::SignedDuration;
    let after = |millis: i64| freshness(SOURCE, now() + SignedDuration::from_millis(millis));
    assert_eq!(after(0), "방금 전 기준");
    assert_eq!(after(59_999), "방금 전 기준");
    // Up to a minute ahead is the server's clock drift, read as now.
    assert_eq!(after(-60_000), "방금 전 기준");
    assert_eq!(after(-60_001), "PC 시계와 맞지 않는 정보");
    assert_eq!(after(60_000), "1분 전 기준");
    assert_eq!(after(120_000), "2분 전 기준");
    // Stale past five minutes, as `stale` says.
    assert_eq!(after(300_000), "5분 전 기준");
    assert_eq!(after(300_001), "오래된 정보 · 5분 전 기준");
    assert_eq!(after(14 * 60_000), "오래된 정보 · 14분 전 기준");
    assert_eq!(after(3 * 3_600_000 + 1), "오래된 정보 · 3시간 전 기준");
    assert_eq!(after(2 * 86_400_000), "오래된 정보 · 2일 전 기준");
    assert_eq!(
        freshness("어제", now()),
        "오래된 정보 · 기준 시각 확인 안 됨"
    );
}

#[test]
fn the_absolute_source_time_is_korean_time_in_the_clock_setting() {
    for (value, twelve, twenty_four) in [
        (
            "2026-11-09T15:00:00Z",
            "11. 10. 오전 12:00:00 한국시간",
            "11. 10. 00:00:00 한국시간",
        ),
        (
            "2026-01-02T12:05:03Z",
            "1. 2. 오후 9:05:03 한국시간",
            "1. 2. 21:05:03 한국시간",
        ),
    ] {
        assert_eq!(seoul_clock(Some(value), ClockFormat::Twelve), twelve);
        assert_eq!(
            seoul_clock(Some(value), ClockFormat::TwentyFour),
            twenty_four
        );
    }
    assert_eq!(seoul_clock(None, ClockFormat::Twelve), "확인할 수 없음");
    assert_eq!(
        seoul_clock(Some("어제"), ClockFormat::Twelve),
        "확인할 수 없음"
    );
}
