use super::*;

const FIXTURE: &[u8] = include_bytes!("../fixtures/academic-calendar.ics");

fn find<'a>(events: &'a [Event], title: &str, start: &str) -> &'a Event {
    events
        .iter()
        .find(|e| e.title == title && e.start_day == start)
        .unwrap_or_else(|| panic!("no {title} on {start}"))
}

#[test]
fn parses_the_published_academic_calendar() {
    let parsed = parse(FIXTURE).unwrap();
    assert_eq!(parsed.events.len(), 65);
    assert_eq!(parsed.skipped, 0);
    // One day: DTSTART 20251221, DTEND 20251222 (exclusive).
    let mass = find(&parsed.events, "종강미사(오전 11시)", "2025-12-21");
    assert_eq!(mass.end_day, "2025-12-21");
    assert!(mass.uid.starts_with("040000008200E00074C5B7101A82E008"));
    // An exclusive end in the next year and in the next month.
    let grades = find(&parsed.events, "학기말성적 확인", "2025-12-30");
    assert_eq!(grades.end_day, "2026-01-02");
    let scholarship = find(&parsed.events, "2026학년도 1학기 장학금 신청", "2025-11-01");
    assert_eq!(scholarship.end_day, "2025-11-30");
    // Escaped commas, and a trailing space in the source title.
    find(&parsed.events, "겨울방학 시작,계절수업 개강", "2025-12-22");
    let leave = find(&parsed.events, "2026학년도 2학기 휴복학 신청", "2026-07-23");
    assert_eq!(leave.end_day, "2026-08-07");
    assert!(parsed
        .events
        .windows(2)
        .all(|pair| pair[0].start_day <= pair[1].start_day));
}

/// A calendar with `events` and the expected name, CRLF-terminated.
fn calendar(events: &[&str]) -> Vec<u8> {
    let mut text =
        String::from("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nX-WR-CALNAME:서강대학교 학사일정\r\n");
    for event in events {
        text.push_str("BEGIN:VEVENT\r\n");
        text.push_str(&event.replace('\n', "\r\n"));
        text.push_str("\r\nEND:VEVENT\r\n");
    }
    text.push_str("END:VCALENDAR\r\n");
    text.into_bytes()
}

fn filler(count: usize) -> Vec<String> {
    (0..count)
        .map(|n| {
            format!(
                "UID:filler-{n}\nSUMMARY:행사 {n}\nDTSTART;VALUE=DATE:202603{:02}\nDTEND;VALUE=DATE:202603{:02}",
                n + 1,
                n + 2
            )
        })
        .collect()
}

fn with_filler(extra: &[&str]) -> Vec<u8> {
    let filler = filler(MIN_EVENTS);
    let mut all: Vec<&str> = filler.iter().map(String::as_str).collect();
    all.extend_from_slice(extra);
    calendar(&all)
}

#[test]
fn unfolds_lines_and_reads_times() {
    let parsed = parse(&with_filler(&[
        // A folded UID and SUMMARY, a nested alarm, an escaped newline.
        "UID:long-\n id\nSUMMARY:성적\n  입력\\n마감\nDTSTART;VALUE=DATE:20260630\nBEGIN:VALARM\nDTSTART;VALUE=DATE:20200101\nEND:VALARM",
        // A UTC time after 15:00 is the next Seoul day; a local time keeps its day.
        "UID:utc\nSUMMARY:야간\nDTSTART:20261231T160000Z\nDTEND:20261231T170000Z",
        "UID:local\nSUMMARY:오전\nDTSTART;TZID=Korea Standard Time:20260302T100000\nDTEND;TZID=Korea Standard Time:20260302T110000",
    ]))
    .unwrap();
    let folded = parsed.events.iter().find(|e| e.uid == "long-id").unwrap();
    assert_eq!(folded.title, "성적 입력 마감");
    assert_eq!(
        (folded.start_day.as_str(), folded.end_day.as_str()),
        ("2026-06-30", "2026-06-30")
    );
    let utc = parsed.events.iter().find(|e| e.uid == "utc").unwrap();
    assert_eq!(
        (utc.start_day.as_str(), utc.end_day.as_str()),
        ("2027-01-01", "2027-01-01")
    );
    let local = parsed.events.iter().find(|e| e.uid == "local").unwrap();
    assert_eq!(local.start_day, "2026-03-02");
}

#[test]
fn a_fold_may_split_a_korean_character() {
    let mut bytes = with_filler(&["UID:split\nSUMMARY:기말고사\nDTSTART;VALUE=DATE:20260615"]);
    // RFC 5545 folds at 75 octets, which can fall inside a UTF-8 sequence:
    // split `말` (EB A7 90) after its first byte.
    let at = bytes
        .windows("말".len())
        .position(|w| w == "말".as_bytes())
        .unwrap()
        + 1;
    bytes.splice(at..at, *b"\r\n ");
    let parsed = parse(&bytes).unwrap();
    let split = parsed.events.iter().find(|e| e.uid == "split").unwrap();
    assert_eq!(split.title, "기말고사");
}

#[test]
fn skips_events_it_cannot_represent() {
    let parsed = parse(&with_filler(&[
        "UID:weekly\nSUMMARY:매주\nDTSTART;VALUE=DATE:20260302\nRRULE:FREQ=WEEKLY",
        "UID:cancelled\nSUMMARY:취소\nDTSTART;VALUE=DATE:20260302\nSTATUS:CANCELLED",
        "UID:no-title\nDTSTART;VALUE=DATE:20260302",
        "UID:bad-date\nSUMMARY:날짜\nDTSTART;VALUE=DATE:20260230",
        "UID:backwards\nSUMMARY:역순\nDTSTART;VALUE=DATE:20260310\nDTEND;VALUE=DATE:20260301",
        "UID:too-long\nSUMMARY:긴 기간\nDTSTART;VALUE=DATE:20260101\nDTEND;VALUE=DATE:20270201",
        "SUMMARY:UID 없음\nDTSTART;VALUE=DATE:20260302",
    ]))
    .unwrap();
    assert_eq!(parsed.events.len(), MIN_EVENTS);
    assert_eq!(parsed.skipped, 7);
}

#[test]
fn refuses_the_wrong_or_a_broken_calendar() {
    let filler = filler(MIN_EVENTS);
    let events: Vec<&str> = filler.iter().map(String::as_str).collect();
    let renamed = String::from_utf8(calendar(&events))
        .unwrap()
        .replace("서강대학교 학사일정", "다른 일정");
    assert!(parse(renamed.as_bytes()).is_err());
    assert!(parse(&calendar(&events[..MIN_EVENTS - 1])).is_err());
    let mut repeated = events.clone();
    repeated.push(events[0]);
    assert!(parse(&calendar(&repeated)).is_err());
    let truncated = String::from_utf8(calendar(&events)).unwrap();
    let truncated = &truncated[..truncated.rfind("END:VEVENT").unwrap()];
    assert!(parse(truncated.as_bytes()).is_err());
    // Cut between two events, with enough whole events left.
    let mut more = events.clone();
    more.push("UID:one-more\nSUMMARY:하나 더\nDTSTART;VALUE=DATE:20260401");
    let between = String::from_utf8(calendar(&more)).unwrap();
    let between = &between[..between.rfind("BEGIN:VEVENT").unwrap()];
    assert!(parse(between.as_bytes()).is_err());
    assert!(parse(b"<html>login</html>").is_err());
    assert!(parse(&vec![b' '; MAX_BYTES + 1]).is_err());
}

#[test]
fn only_the_calendar_and_its_robots_are_reachable() {
    for allowed in [
        ACADEMIC_CALENDAR_URL,
        "https://outlook.office365.com/robots.txt",
    ] {
        assert!(
            validate_url(&Url::parse(allowed).unwrap()).is_ok(),
            "{allowed}"
        );
    }
    for blocked in [
        "https://outlook.office365.com/mail/",
        "https://outlook.office365.com/owa/calendar/other/calendar.ics",
        &format!("{ACADEMIC_CALENDAR_URL}?x=1"),
        &ACADEMIC_CALENDAR_URL.replace("https://", "http://"),
        &ACADEMIC_CALENDAR_URL.replace("office365.com/", "office365.com:8443/"),
    ] {
        assert!(
            validate_url(&Url::parse(blocked).unwrap()).is_err(),
            "{blocked}"
        );
    }
}

#[test]
fn a_timed_end_at_midnight_closes_the_day_before() {
    let parsed = parse(&with_filler(&[
        "UID:local\nSUMMARY:로컬\nDTSTART:20260301T090000\nDTEND:20260302T000000",
        // 15:00 UTC is 00:00 of the next Seoul day.
        "UID:utc\nSUMMARY:협정\nDTSTART:20260301T000000Z\nDTEND:20260301T150000Z",
        "UID:days\nSUMMARY:여러 날\nDTSTART;TZID=Korea Standard Time:20260301T090000\nDTEND;TZID=Korea Standard Time:20260304T000000",
        // A zero-length event at midnight keeps its day.
        "UID:zero\nSUMMARY:순간\nDTSTART:20260302T000000\nDTEND:20260302T000000",
        "UID:timed\nSUMMARY:시간\nDTSTART:20260301T090000\nDTEND:20260302T100000",
    ]))
    .unwrap();
    let span = |uid: &str| {
        let event = parsed.events.iter().find(|e| e.uid == uid).unwrap();
        (event.start_day.as_str(), event.end_day.as_str())
    };
    assert_eq!(span("local"), ("2026-03-01", "2026-03-01"));
    assert_eq!(span("utc"), ("2026-03-01", "2026-03-01"));
    assert_eq!(span("days"), ("2026-03-01", "2026-03-03"));
    assert_eq!(span("zero"), ("2026-03-02", "2026-03-02"));
    assert_eq!(span("timed"), ("2026-03-01", "2026-03-02"));
}

#[test]
fn a_utc_time_at_seoul_midnight_starts_that_day() {
    let parsed = parse(&with_filler(&[
        // 15:00 UTC is 00:00 of the next Seoul day, as a start and as an end.
        "UID:zero\nSUMMARY:순간\nDTSTART:20260301T150000Z\nDTEND:20260301T150000Z",
        "UID:start\nSUMMARY:자정\nDTSTART:20260301T150000Z\nDTEND:20260302T010000Z",
    ]))
    .unwrap();
    let span = |uid: &str| {
        let event = parsed.events.iter().find(|e| e.uid == uid).unwrap();
        (event.start_day.as_str(), event.end_day.as_str())
    };
    assert_eq!(span("zero"), ("2026-03-02", "2026-03-02"));
    assert_eq!(span("start"), ("2026-03-02", "2026-03-02"));
}

#[test]
fn days_stay_within_1900_to_2200_and_spans_under_a_year() {
    let date = |value: &str| day("DTSTART;VALUE=DATE", value).map(|(d, _)| d.to_string());
    assert_eq!(date("19000101").as_deref(), Some("1900-01-01"));
    assert_eq!(date("22001231").as_deref(), Some("2200-12-31"));
    assert_eq!(date("20240229").as_deref(), Some("2024-02-29"));
    for value in [
        "18991231", "22010101", "21000229", "20261301", "20260001", "20260100",
    ] {
        assert_eq!(date(value), None, "{value}");
    }
    // A UTC time after 15:00 moves to the next Seoul day, which must be in range too.
    let timed = |value: &str| day("DTSTART", value).map(|(d, m)| (d.to_string(), m));
    assert_eq!(
        timed("20241231T150000Z"),
        Some(("2025-01-01".to_owned(), true))
    );
    assert_eq!(
        timed("20240228T160000Z"),
        Some(("2024-02-29".to_owned(), false))
    );
    assert_eq!(timed("22001231T150000Z"), None);
    assert_eq!(
        timed("22001231T145959Z"),
        Some(("2200-12-31".to_owned(), false))
    );
    let before = |value: &str| {
        let (date, _) = day("DTSTART;VALUE=DATE", value).unwrap();
        previous_day(date).map(|d| d.to_string())
    };
    assert_eq!(before("19000101"), None);
    assert_eq!(before("20240301").as_deref(), Some("2024-02-29"));

    // 365 days after the start is the longest span; 366 is refused.
    let parsed = parse(&with_filler(&[
        "UID:longest\nSUMMARY:최장\nDTSTART;VALUE=DATE:20240101\nDTEND;VALUE=DATE:20250101",
        "UID:over\nSUMMARY:초과\nDTSTART;VALUE=DATE:20240101\nDTEND;VALUE=DATE:20250102",
        "UID:edge\nSUMMARY:경계\nDTSTART;VALUE=DATE:19000101\nDTEND;VALUE=DATE:19000101",
    ]))
    .unwrap();
    let longest = parsed.events.iter().find(|e| e.uid == "longest").unwrap();
    assert_eq!(
        (longest.start_day.as_str(), longest.end_day.as_str()),
        ("2024-01-01", "2024-12-31")
    );
    assert!(parsed.events.iter().all(|e| e.uid != "over"));
    // DTEND 1900-01-01 is exclusive, so its last day (1899-12-31) is out of range.
    assert!(parsed.events.iter().all(|e| e.uid != "edge"));
    assert_eq!(parsed.skipped, 2);
}
