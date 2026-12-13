use super::*;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The synthetic evaluation notices shared with the embedding evaluation
/// (`crates/core/src/intelligence/evaluation.json`); published 2026-01-01 like that harness.
#[derive(Deserialize)]
struct AiCase {
    id: String,
    text: String,
    deadline: Option<String>,
    #[serde(default)]
    additional_deadlines: Vec<String>,
    #[serde(default)]
    repeat_text: String,
    #[serde(default)]
    repeat_count: usize,
    #[serde(default)]
    suffix: String,
}

/// Held-out notices in common Sogang formats, written before the rules.
#[derive(Deserialize)]
struct Case {
    id: String,
    published_at: String,
    text: String,
    deadlines: Vec<String>,
    others: Vec<String>,
    labels: BTreeMap<String, String>,
    /// Multi-day dates: first day to last day.
    #[serde(default)]
    spans: BTreeMap<String, String>,
    /// Days that must not be found, neither as a day nor as a last day.
    #[serde(default)]
    absent: Vec<String>,
}

struct Outcome {
    id: String,
    missing: Vec<String>,
    extra: Vec<String>,
    other_missing: Vec<String>,
    label_wrong: Vec<String>,
}

impl Outcome {
    fn deadlines_exact(&self) -> bool {
        self.missing.is_empty() && self.extra.is_empty()
    }
}

fn days(found: &[Found], kind: Kind) -> Vec<String> {
    found
        .iter()
        .filter(|item| item.kind == kind)
        .map(|item| item.day.clone())
        .collect()
}

fn compare(id: &str, found: &[Found], deadlines: &[String]) -> Outcome {
    let got = days(found, Kind::Deadline);
    Outcome {
        id: id.into(),
        missing: deadlines
            .iter()
            .filter(|d| !got.contains(d))
            .cloned()
            .collect(),
        extra: got
            .iter()
            .filter(|d| !deadlines.contains(d))
            .cloned()
            .collect(),
        other_missing: vec![],
        label_wrong: vec![],
    }
}

fn report(name: &str, outcomes: &[Outcome]) {
    let exact = outcomes.iter().filter(|o| o.deadlines_exact()).count();
    println!("{name}: {exact}/{} exact deadline sets", outcomes.len());
    for outcome in outcomes {
        if !outcome.deadlines_exact()
            || !outcome.other_missing.is_empty()
            || !outcome.label_wrong.is_empty()
        {
            println!(
                "  {}: missing {:?} extra {:?} other dates missing {:?} labels {:?}",
                outcome.id,
                outcome.missing,
                outcome.extra,
                outcome.other_missing,
                outcome.label_wrong
            );
        }
    }
}

#[test]
fn synthetic_ai_evaluation_deadlines() {
    let cases: Vec<AiCase> = serde_json::from_str(include_str!(
        "../../../core/src/intelligence/evaluation.json"
    ))
    .unwrap();
    let started = std::time::Instant::now();
    let mut characters = 0;
    let outcomes: Vec<Outcome> = cases
        .iter()
        .map(|case| {
            let body = format!(
                "{}{}{}",
                case.text,
                case.repeat_text.repeat(case.repeat_count),
                case.suffix
            );
            characters += body.chars().count();
            let found = extract(&body, "2026-01-01");
            // The LLM fixture expects no date because the body states no year; the
            // extractor uses the notice's publication year, as the app has one.
            let expected: Vec<String> = if case.id == "yearless_deadline" {
                vec!["2026-04-30".into()]
            } else {
                case.deadline
                    .iter()
                    .chain(&case.additional_deadlines)
                    .cloned()
                    .collect()
            };
            compare(&case.id, &found, &expected)
        })
        .collect();
    println!(
        "{} notices, {characters} characters in {:?}",
        cases.len(),
        started.elapsed()
    );
    report("shared evaluation notices", &outcomes);
    assert!(outcomes.iter().all(Outcome::deadlines_exact));
}

#[test]
fn held_out_sogang_formats() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../fixtures/dates/notices.json")).unwrap();
    let outcomes: Vec<Outcome> = cases
        .iter()
        .map(|case| {
            let found = extract(&case.text, &case.published_at);
            let mut outcome = compare(&case.id, &found, &case.deadlines);
            let dated: Vec<&String> = found.iter().map(|item| &item.day).collect();
            outcome.other_missing = case
                .others
                .iter()
                .filter(|day| !dated.contains(day))
                .cloned()
                .collect();
            outcome.other_missing.extend(
                case.spans
                    .iter()
                    .filter(|(start, end)| {
                        !found
                            .iter()
                            .any(|item| &item.day == *start && item.end_day.as_ref() == Some(*end))
                    })
                    .map(|(start, end)| format!("{start}~{end}")),
            );
            outcome.other_missing.extend(
                case.absent
                    .iter()
                    .filter(|day| {
                        found
                            .iter()
                            .any(|item| &item.day == *day || item.end_day.as_ref() == Some(*day))
                    })
                    .map(|day| format!("{day} found")),
            );
            outcome.label_wrong = case
                .labels
                .iter()
                .filter(|(day, term)| {
                    !found
                        .iter()
                        .any(|item| &item.day == *day && item.label.contains(term.as_str()))
                })
                .map(|(day, term)| format!("{day} lacks {term}"))
                .collect();
            outcome
        })
        .collect();
    report("Held-out set", &outcomes);
    assert!(outcomes
        .iter()
        .all(|o| o.deadlines_exact() && o.other_missing.is_empty() && o.label_wrong.is_empty()));
}

#[test]
fn times_and_weekdays() {
    let found = extract(
        "신청 마감은 2026년 4월 30일(목) 오후 5시 30분입니다.",
        "2026-01-01",
    );
    assert_eq!(
        found,
        vec![Found {
            day: "2026-04-30".into(),
            time: Some("17:30".into()),
            end_day: None,
            end_time: None,
            label: "신청 마감".into(),
            kind: Kind::Deadline,
        }]
    );
    // 2026-04-30 is a Thursday; the mistyped weekday does not drop the date.
    assert_eq!(
        days(
            &extract("신청 마감은 2026년 4월 30일(금)입니다.", "2026-01-01"),
            Kind::Deadline
        ),
        ["2026-04-30"]
    );
    // `16. (화)` continues the date; it is not a numbered item.
    assert_eq!(
        days(
            &extract("4. 지원 기간: 2026. 6. 16. (화) 14시까지", "2026-06-01"),
            Kind::Deadline
        ),
        ["2026-06-16"]
    );
    // A yearless date without a publication date has no year to resolve.
    assert!(extract("신청 마감은 4월 30일입니다.", "").is_empty());
}

#[test]
fn bare_slash_dates_dotted_range_ends_and_extension_labels() {
    // `마감`/`기한` before a bare `M/D` marks it as a date; a bare fraction is not one.
    assert_eq!(
        days(&extract("신청 마감 11/20", "2026-11-01"), Kind::Deadline),
        ["2026-11-20"]
    );
    assert_eq!(
        days(&extract("제출 기한: 11/20", "2026-11-01"), Kind::Deadline),
        ["2026-11-20"]
    );
    assert!(extract("배점 1/2 반영", "2026-11-01").is_empty());
    // A dotted day-only end with a weekday keeps the start's month; an event
    // range is one multi-day date.
    let found = extract("행사 일정: 11. 20.(금)~22.(일)", "2026-11-01");
    assert_eq!(days(&found, Kind::Start), Vec::<String>::new());
    assert_eq!(days(&found, Kind::Date), ["2026-11-20"]);
    assert_eq!(found[0].end_day.as_deref(), Some("2026-11-22"));
    let found = extract("접수 마감 11. 20. → 연장 11. 27.", "2026-11-01");
    assert_eq!(days(&found, Kind::Deadline), ["2026-11-27"]);
    assert_eq!(found.last().unwrap().label, "연장");
}

/// Opt-in, read-only run over a copied archive. Point `RHYTHM_DATES_EVAL_DB` at
/// a copy (never the live profile) and `RHYTHM_DATES_EVAL_REPORT` at the JSON
/// output. Nothing here is ground truth; judge the report by reading notices.
#[test]
#[ignore]
fn archived_dates_evaluation() {
    use rusqlite::{Connection, OpenFlags};
    let path = std::env::var("RHYTHM_DATES_EVAL_DB").expect("RHYTHM_DATES_EVAL_DB");
    let report = std::env::var("RHYTHM_DATES_EVAL_REPORT").expect("RHYTHM_DATES_EVAL_REPORT");
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut statement = db
        .prepare(
            "SELECT d.id,d.source_id,d.title,d.published_at,d.body_text
             FROM documents d WHERE d.id NOT IN (SELECT document_id FROM trashed_documents)",
        )
        .unwrap();
    let rows: Vec<(i64, String, String, String, String)> = statement
        .query_map([], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let started = std::time::Instant::now();
    let mut entries = Vec::new();
    let (mut with_deadline, mut with_any) = (0, 0);
    for (id, source, title, published, body) in &rows {
        let found = extract(&format!("{title}\n{body}"), published);
        with_deadline += usize::from(found.iter().any(|f| f.kind == Kind::Deadline));
        with_any += usize::from(!found.is_empty());
        entries.push(serde_json::json!({
            "id": id, "source": source, "title": title, "published": published,
            "found": found.iter().map(|f| serde_json::json!({"day": f.day, "time": f.time, "end": f.end_day, "label": f.label, "kind": format!("{:?}", f.kind)})).collect::<Vec<_>>(),
        }));
    }
    let summary = serde_json::json!({
        "notices": rows.len(), "elapsed_ms": started.elapsed().as_millis(),
        "with_deadline": with_deadline, "with_any_date": with_any,
    });
    println!("{summary}");
    std::fs::write(
        report,
        serde_json::to_vec_pretty(&serde_json::json!({"summary": summary, "entries": entries}))
            .unwrap(),
    )
    .unwrap();
}

fn all_days(text: &str, published: &str) -> Vec<String> {
    extract(text, published)
        .into_iter()
        .map(|found| found.day)
        .collect()
}

#[test]
fn a_length_of_days_is_not_a_range_end() {
    // `3일 이내` would otherwise be February 3 of the next year, as a deadline.
    for text in [
        "합격자는 2월 10일부터 3일 이내 등록금을 납부해야 합니다.",
        "합격자는 2월 10일부터 3일 동안 등록금을 납부해야 합니다.",
        "합격자는 2월 10일부터 3일간 등록금을 납부해야 합니다.",
    ] {
        assert_eq!(all_days(text, "2026-02-01"), ["2026-02-10"], "{text}");
    }
    // The start is the 1st, so only the word after `3일` says it is a length.
    for after in [
        "3일간",
        "3일 이내",
        "3일이내",
        "3일 동안",
        "3일 안에",
        "3일 내에",
        "3일 내",
        "3일 후",
    ] {
        let text = format!("합격자는 2월 1일부터 {after} 등록금을 납부해야 합니다.");
        assert_eq!(all_days(&text, "2026-01-20"), ["2026-02-01"], "{text}");
    }
    // A word that only begins like one of them does not make a length.
    let found = extract("신청: 2월 1일부터 3일 내용 확인 후 접수", "2026-01-20");
    assert_eq!(days(&found, Kind::Deadline), ["2026-02-03"]);
    // A day-only end before the start's day is in the next month.
    let found = extract("행사 기간: 9월 28일 ~ 5일", "2026-09-01");
    assert_eq!(days(&found, Kind::Date), ["2026-09-28"]);
    assert_eq!(found[0].end_day.as_deref(), Some("2026-10-05"));
    // An end written before its start keeps only the start.
    assert_eq!(
        all_days("행사 기간: 2026. 9. 5. ~ 2026. 9. 1.", "2026-09-01"),
        ["2026-09-05"]
    );
    // A real day-only end still closes the range.
    let found = extract("신청: 9월 1일 ~ 7일", "2026-08-20");
    assert_eq!(days(&found, Kind::Start), ["2026-09-01"]);
    assert_eq!(days(&found, Kind::Deadline), ["2026-09-07"]);
}

#[test]
fn a_metadata_word_hides_a_date_only_as_its_label() {
    let found = extract("신입생 등록일: 2026. 2. 20.(금) ~ 2. 24.(화)", "2026-02-01");
    assert_eq!(days(&found, Kind::Start), ["2026-02-20"]);
    assert_eq!(days(&found, Kind::Deadline), ["2026-02-24"]);
    // The text after each date keeps the sign-off rule out of these cases.
    for text in [
        "작성일 2026-09-01 아래 내용을 확인하시고 기한 안에 처리해 주시기 바랍니다.",
        "작성자 관리자 | 등록일 2026-09-01 아래 내용을 확인하시고 처리해 주시기 바랍니다.",
        "등록일 : 2026.09.01 아래 내용을 확인하시고 기한 안에 처리해 주시기 바랍니다.",
        "조회 12 · 최종수정일자: 2026-09-01 아래 내용을 확인하시고 처리해 주시기 바랍니다.",
        "등록일자: 2026.09.01 아래 내용을 확인하시고 기한 안에 처리해 주시기 바랍니다.",
        "작성일시: 2026.09.01 아래 내용을 확인하시고 기한 안에 처리해 주시기 바랍니다.",
        "수정일시 2026.09.01 아래 내용을 확인하시고 기한 안에 처리해 주시기 바랍니다.",
        // With other words in its field, 등록일 is metadata on the publication day.
        "관리자 등록일 2026.09.01 조회 15 아래 내용을 확인하시고 처리해 주시기 바랍니다.",
    ] {
        assert!(extract(text, "2026-09-01").is_empty(), "{text}");
    }
}

#[test]
fn only_a_time_of_day_is_a_time() {
    let time = |text: &str| {
        let found = extract(text, "2026-11-01");
        assert_eq!(found.len(), 1, "{text}");
        found[0].time.clone()
    };
    assert_eq!(time("특강 일시: 11월 12일 3시간 동안 진행"), None);
    assert_eq!(time("특강 일시: 11월 12일 24:30"), None);
    assert_eq!(time("특강 일시: 11월 12일 24:00").as_deref(), Some("24:00"));
    assert_eq!(
        time("특강 일시: 11월 12일 오전 12시").as_deref(),
        Some("00:00")
    );
    assert_eq!(
        time("특강 일시: 11월 12일 오후 12시").as_deref(),
        Some("12:00")
    );
    assert_eq!(time("특강 일시: 11월 12일 3시").as_deref(), Some("03:00"));
    assert_eq!(time("특강 일시: 11월 12일 10시 30분간 진행"), None);
    assert_eq!(
        time("특강 일시: 11월 12일 10시 30분").as_deref(),
        Some("10:30")
    );
}

#[test]
fn a_day_only_range_end_may_be_in_the_next_month() {
    // Across a year: the end rolls into January of the next year.
    let found = extract("신청기간 12월 28일 ~ 3일까지", "2026-12-01");
    assert_eq!(days(&found, Kind::Start), ["2026-12-28"]);
    assert_eq!(days(&found, Kind::Deadline), ["2027-01-03"]);
    let found = extract("신청기간: 2026. 1. 30. - 2일", "2026-01-10");
    assert_eq!(days(&found, Kind::Start), ["2026-01-30"]);
    assert_eq!(days(&found, Kind::Deadline), ["2026-02-02"]);
    // Unchanged: a listing is no range, `부터 3일` may be a count of days, the
    // start's own day is no end, and a day the next month lacks is no end.
    for (text, published) in [
        ("면접: 9월 28일, 3일, 5일 중 하루", "2026-09-01"),
        (
            "합격자는 2월 10일부터 3일 등록금을 납부해야 합니다.",
            "2026-02-01",
        ),
        ("행사 기간: 9월 5일 ~ 5일 진행", "2026-09-01"),
        ("행사 기간: 1월 31일 ~ 30일 진행", "2026-01-10"),
    ] {
        let found = extract(text, published);
        assert_eq!(found.len(), 1, "{text}");
        assert_eq!(found[0].end_day, None, "{text}");
        assert_ne!(found[0].kind, Kind::Start, "{text}");
    }
}

#[test]
fn a_range_starting_on_the_publication_day_is_an_event() {
    let text = "신입생 등록일 2026.09.01 ~ 09.05 아래 내용을 확인하시기 바랍니다.";
    let found = extract(text, "2026-09-01");
    assert_eq!(days(&found, Kind::Start), ["2026-09-01"]);
    assert_eq!(days(&found, Kind::Deadline), ["2026-09-05"]);
    assert_eq!(found, extract(text, "2026-08-20"));
    // A single date there is still the page's own date.
    assert!(extract(
        "신입생 등록일 2026.09.01 아래 내용을 확인하시기 바랍니다.",
        "2026-09-01"
    )
    .is_empty());
}

#[test]
fn a_particle_is_stripped_only_from_a_longer_word() {
    let label = |before: &str| {
        let found = extract(&format!("{before} 2026.09.10 진행"), "2026-09-01");
        assert_eq!(found.len(), 1, "{before}");
        found[0].label.clone()
    };
    for (before, expected) in [
        ("서류 평가", "서류 평가"),
        ("평가", "평가"),
        ("참가", "참가"),
        ("추가", "추가"),
        ("접수가", "접수"),
        ("마감일이", "마감일"),
        ("평가가", "평가"),
        ("행사에는", "행사"),
    ] {
        assert_eq!(label(before), expected, "{before}");
    }
}

#[test]
fn a_next_month_end_on_a_missing_day_leaves_a_single_date() {
    for (text, published, day) in [
        ("신청기간 1월 31일 ~ 29일", "2027-01-10", "2027-01-31"),
        ("신청기간 2027. 1. 30. ~ 29일", "2027-01-10", "2027-01-30"),
    ] {
        let found = extract(text, published);
        assert_eq!(days(&found, Kind::Date), [day], "{text}");
        assert_eq!(found.len(), 1, "{text}");
        assert_eq!(found[0].end_day, None, "{text}");
    }
    // February 29 exists in a leap year.
    let found = extract("신청기간 2028. 1. 30. ~ 29일", "2028-01-10");
    assert_eq!(days(&found, Kind::Start), ["2028-01-30"]);
    assert_eq!(days(&found, Kind::Deadline), ["2028-02-29"]);
}

#[test]
fn a_dotted_day_end_with_a_weekday_may_be_in_the_next_month() {
    let found = extract("신청 9. 28.(월) ~ 2.(금)", "2026-09-01");
    assert_eq!(days(&found, Kind::Start), ["2026-09-28"]);
    assert_eq!(days(&found, Kind::Deadline), ["2026-10-02"]);
}

#[test]
fn a_count_of_days_is_not_a_range_end() {
    for (text, start) in [
        ("행사 9월 28일 ~ 2일차 진행", "2026-09-28"),
        ("일정 9월 28일 - 1일차 개강", "2026-09-28"),
        ("면접 9월 28일 ~ 3일 전 통보", "2026-09-28"),
        ("행사 9월 1일 ~ 2일차 진행", "2026-09-01"),
        ("면접 9월 1일 ~ 3일 전 통보", "2026-09-01"),
        ("면접 9월 1일 ~ 3일 전까지 통보", "2026-09-01"),
        ("면접 9월 28일 ~ 3일 후에 발표", "2026-09-28"),
        ("면접 9월 1일 ~ 3일 후에 발표", "2026-09-01"),
        ("면접 9월 28일 ~ 3일 후까지 발표", "2026-09-28"),
        ("면접 9월 1일 ~ 3일 뒤에 발표", "2026-09-01"),
        ("면접 9월 28일 ~ 3일 뒤까지 발표", "2026-09-28"),
        ("면접 9월 1일 ~ 3일 이후 발표", "2026-09-01"),
    ] {
        let found = extract(text, "2026-08-20");
        assert_eq!(all_days(text, "2026-08-20"), [start], "{text}");
        assert_eq!(found[0].end_day, None, "{text}");
    }
}

#[test]
fn a_compound_word_keeps_its_last_syllable() {
    let label = |before: &str| {
        let found = extract(&format!("{before} 2026.09.10 진행"), "2026-09-01");
        assert_eq!(found.len(), 1, "{before}");
        found[0].label.clone()
    };
    for (before, expected) in [
        ("서류평가", "서류평가"),
        ("면접평가", "면접평가"),
        ("강의평가", "강의평가"),
        ("하계휴가", "하계휴가"),
        ("커리어데이", "커리어데이"),
        ("서류평가가", "서류평가"),
        ("행사 날에는", "행사 날에는"),
    ] {
        assert_eq!(label(before), expected, "{before}");
    }
}

#[test]
fn weekdays_of_another_year_drop_the_year_less_dates() {
    // A 2021 notice the board re-dated to 2026: 8.11 was a Wednesday and 11.30
    // a Tuesday in 2021, not in 2026.
    let old = "가. 사 업 명: 2021년 교·강사 연수 나. 신청기간 8. 11.(수) ~ 11. 30.(화)";
    assert!(extract(old, "2026-09-16").is_empty(), "{old}");
    // A written year keeps its date even then.
    let written = "연수 2021. 8. 11.(수) ~ 2021. 11. 30.(화) 신청기간 9. 15.(월) ~ 9. 22.(월)";
    let kept = extract(written, "2026-09-16");
    assert_eq!(all_days(written, "2026-09-16"), ["2021-08-11"], "{kept:?}");
    assert_eq!(kept[0].end_day.as_deref(), Some("2021-11-30"), "{kept:?}");
    // One disagreeing weekday is a typo, and one agreeing weekday is enough.
    assert_eq!(all_days("마감 9. 15.(월)", "2026-09-01"), ["2026-09-15"]);
    let mixed = "신청 9. 15.(화) ~ 9. 22.(월)";
    assert_eq!(all_days(mixed, "2026-09-01"), ["2026-09-15", "2026-09-22"]);
}

#[test]
fn an_eligibility_phrase_is_not_an_application() {
    // `지원 자격` says who may apply; the dates after it are the event's.
    let text = "✏️ 지원 자격 만 19~34세 청년 누구나 온라인 교육 자율 수강 가능한 분 \
                11월 28일~29일 해커톤 일정에 참여 가능한 분";
    let found = extract(text, "2026-09-29");
    assert_eq!(
        days(&found, Kind::Deadline),
        Vec::<String>::new(),
        "{found:?}"
    );
    assert_eq!(found[0].end_day.as_deref(), Some("2026-11-29"), "{found:?}");
    // An application word outside the phrase still makes a deadline.
    let apply = "지원 자격 확인 후 신청 11월 28일~29일";
    assert_eq!(
        days(&extract(apply, "2026-09-29"), Kind::Deadline),
        ["2026-11-29"]
    );
}

#[test]
fn weekdays_count_from_sunday_and_days_from_1970() {
    // Expected values from GNU `date -u` (`+%w`, seconds / 86400).
    for (date, weekday, day) in [
        ((1900, 1, 1), 1, -25_567),
        ((1970, 1, 1), 4, 0),
        ((2026, 12, 13), 0, 20_800),
        ((2200, 12, 31), 3, 84_370),
    ] {
        assert_eq!(weekday_of(date), weekday, "{date:?}");
        assert_eq!(day_number(date), day, "{date:?}");
    }
}
