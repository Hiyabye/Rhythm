//! Opt-in README screenshots using the real GPUI window and a synthetic profile.

use super::*;
use gpui_apple::AppleTextSystem;
use gpui_kit::{font, platform, HeadlessAppContext, PlatformTextSystem};
use jiff::{
    civil::Date,
    tz::{Offset, TimeZone},
    ToSpan as _,
};
use rhythm_core::storage::{
    cybercampus::{CourseInput, TaskInput},
    personalization::PersonalInterestInput,
};
use std::path::Path;

// Core ranking freshness and due_today use the real clock. The fixture
// dates are more than 30 days old, so those results stay stable.
pub(super) const DAY: Date = jiff::civil::date(2026, 10, 1);
pub(super) const SCHOLARSHIP: &str = "2026학년도 2학기 교내 장학금 신청 안내";
const HACKATHON: &str = "교내 AI 해커톤 참가팀 모집";
const TASK: &str = "연결 리스트 구현 과제";
const SUBMITTED: &str = "이진 트리 실습";

// Source, title, board category, body, and feed classification.
const NOTICES: [(&str, &str, &str, &str, &str); 6] = [
    (
        "sogang-academic",
        SCHOLARSHIP,
        "장학",
        "장학금 신청 기간과 제출 서류를 안내합니다. 장학 신청서를 제출하세요.",
        "장학",
    ),
    (
        "sogang-academic",
        "졸업 요건 사전 점검 신청 안내",
        "학사",
        "졸업 예정자는 졸업 요건 사전 점검을 신청하세요.",
        "학사",
    ),
    (
        "computing-career",
        "소프트웨어융합대학 현장실습 참여 학생 모집",
        "취업",
        "현장 실습 참여 학생을 모집합니다.",
        "인턴·채용",
    ),
    (
        "sogang-academic",
        "2026학년도 겨울 계절학기 수강신청 일정",
        "학사",
        "계절학기 수강신청 일정을 안내합니다.",
        "수업",
    ),
    (
        "computing-updates",
        HACKATHON,
        "행사",
        "해커톤 참가팀을 모집합니다. 장학 혜택이 있습니다.",
        "공모전·대회",
    ),
    (
        "eng-general",
        "학생증 재발급 및 모바일 학생증 이용 안내",
        "일반",
        "학생증 재발급 절차를 안내합니다.",
        "생활·시설",
    ),
];

#[test]
#[ignore = "opt-in screenshot generator requires macOS Metal"]
fn generate() {
    let Some(output) = std::env::var_os("RHYTHM_GPUI_SCREENSHOTS").filter(|out| !out.is_empty())
    else {
        eprintln!("GPUI screenshot generator skipped. Set RHYTHM_GPUI_SCREENSHOTS=1 to enable it.");
        return;
    };
    let now = Offset::UTC.to_timestamp(DAY.at(3, 0, 0, 0)).unwrap();
    assert_eq!(
        TimeZone::system().to_offset(now).seconds(),
        9 * 3600,
        "GPUI screenshots require Asia/Seoul. Run with TZ=Asia/Seoul."
    );
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = if output == "1" {
        root.join("target/gpui-screenshots")
    } else {
        root.join(output)
    };
    std::fs::create_dir_all(&output).expect("the screenshot output directory");
    let _reset_clock = ResetScreenshotTime;
    crate::clock::SCREENSHOT_TIME.set(Some(now));
    let (profile, backend, commands) = test_profile(
        &Start {
            extensions: &[
                extensions::NOTICES,
                extensions::CYBERCAMPUS,
                extensions::SEARCH,
                extensions::SAVED,
                extensions::RECOMMENDATIONS,
                extensions::WEEK,
                extensions::CALENDAR,
                extensions::AI,
            ],
            ..Start::default()
        },
        true,
    );

    with_store(backend.app.store_for_test(), seed).expect("the synthetic profile is seeded");

    let mut cx = headless(&backend, commands);

    let today = open(&mut cx, Page::Today);
    wait(&mut cx, today, "today's picks and week", |window| {
        window.try_find("picks-heading").is_some()
            && window.try_find("week-heading").is_some()
            && window.try_find("week-loading").is_none()
    });
    save(&mut cx, today, &output, "today");

    let inbox = open(&mut cx, Page::Inbox);
    wait(&mut cx, inbox, "six inbox notices", |window| {
        rows(window).len() == 6
    });
    save(&mut cx, inbox, &output, "inbox");

    let search = open(&mut cx, Page::Search);
    wait(&mut cx, search, "the initial search list", |window| {
        rows(window).len() == 6
    });
    cx.update_window(search, |_, window, cx| {
        click(window, "받은 공지 검색", cx);
        window.input("장학", cx);
        window.press("enter", cx);
        window.blur(cx);
    })
    .unwrap();
    wait(&mut cx, search, "two scholarship matches", |window| {
        row_titles(window) == [SCHOLARSHIP, HACKATHON]
    });
    save(&mut cx, search, &output, "explore");

    let deadlines = open(&mut cx, Page::Tasks);
    wait(
        &mut cx,
        deadlines,
        "the upcoming tasks and task history",
        |window| window.try_find("task-history").is_some(),
    );
    cx.update_window(deadlines, |_, window, cx| {
        window.click("task-history", cx);
        window.pointer_move(
            gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
            None,
            cx,
        );
    })
    .unwrap();
    wait(&mut cx, deadlines, "the expanded task history", |window| {
        window.find("task-history").expanded() == Some(true)
    });
    save(&mut cx, deadlines, &output, "deadlines");

    // Opening the reader marks the notice read in the shared fixture.
    cx.update_window(inbox, |_, window, cx| {
        let notice = row(window, SCHOLARSHIP);
        click_on(window, &notice, cx);
        window.pointer_move(
            gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
            None,
            cx,
        );
    })
    .unwrap();
    wait(
        &mut cx,
        inbox,
        "the cached reader body and date",
        |window| {
            window
                .try_find("reader-title")
                .is_some_and(|heading| heading.label() == Some(SCHOLARSHIP))
                && window.try_find_by_label("읽지 않음으로 표시").is_some()
                && window.try_find("공지 속 날짜").is_some()
        },
    );
    wait(&mut cx, inbox, "the updated unread count", |window| {
        entry(window, "받은 소식")
            .description()
            .is_some_and(|description| description.ends_with("읽지 않은 공지 3개"))
    });
    save(&mut cx, inbox, &output, "reader");

    drop(cx);
    backend.runtime.block_on(backend.app.shutdown());
    drop(backend);
    drop(profile);
}

pub(super) struct ResetScreenshotTime;

impl Drop for ResetScreenshotTime {
    fn drop(&mut self) {
        crate::clock::SCREENSHOT_TIME.set(None);
    }
}

/// A headless GPUI app over `backend` with the bundled fonts, the light
/// theme and reduced motion, as `main.rs` sets the UI up.
pub(super) fn headless(backend: &Backend, commands: shell::Commands) -> HeadlessAppContext {
    let text = Arc::new(AppleTextSystem::new());
    let mut cx = HeadlessAppContext::with_platform(
        text.clone(),
        Arc::new(gpui_kit::assets::Assets),
        platform::current_headless_renderer,
    );
    cx.allow_parking();
    cx.update(|cx| {
        init_ui(
            Backend {
                app: backend.app.clone(),
                runtime: backend.runtime.clone(),
            },
            commands,
            cx,
        );
        cx.set_reduce_motion(true);
    });
    let faces = [400, 500, 600, 700]
        .map(|weight| (fonts::FAMILY, weight))
        .into_iter()
        .chain([(fonts::DISPLAY_FAMILY, 700)]);
    for (family, weight) in faces {
        let mut face = font(family);
        face.weight = fonts::weight(weight);
        let id = text
            .font_id(&face)
            .unwrap_or_else(|_| panic!("a bundled {family} {weight} face"));
        assert!(
            text.glyph_for_char(id, '장').is_some(),
            "{family} {weight} has Hangul glyphs"
        );
    }
    cx
}

fn open(cx: &mut HeadlessAppContext, page: Page) -> AnyWindowHandle {
    let opening = cx.update(|cx| window::open_for_screenshot(page, cx));
    cx.run_until_parked();
    let (handle, _) = super::ready(opening).expect("the screenshot window opens");
    // The reference uses one device pixel per logical pixel.
    cx.simulate_window_scale_factor_change(handle, 1.);
    handle
}

fn wait(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    description: &str,
    ready: impl FnMut(&mut Window) -> bool,
) {
    assert!(try_wait(cx, handle, ready), "waiting for {description}");
}

/// Whether `ready` held on a fresh frame within `WAIT`.
pub(super) fn try_wait(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    mut ready: impl FnMut(&mut Window) -> bool,
) -> bool {
    let limit = Instant::now() + WAIT;
    loop {
        cx.run_until_parked();
        let done = cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                ready(window)
            })
            .unwrap();
        if done {
            return true;
        }
        if Instant::now() >= limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
        cx.advance_clock(Duration::from_millis(10));
    }
}

fn save(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, output: &Path, name: &str) {
    wait(cx, handle, "the loaded sidebar", |window| {
        window
            .within("sidebar")
            .try_find_by_label("과제·마감")
            .is_some_and(|entry| {
                entry
                    .description()
                    .is_some_and(|description| description.ends_with("남은 과제 4개"))
            })
    });
    // The readiness check rendered a frame to start entrances. Finish their
    // reduced-motion fades on GPUI's clock before rendering the capture frame.
    cx.advance_clock(Duration::from_millis(500));
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.render_frame(cx))
        .unwrap();
    let image = cx
        .capture_screenshot(handle)
        .expect("Metal renders the headless window");
    assert_eq!(image.dimensions(), (1280, 800));
    let (width, height) = image.dimensions();
    let background = image.get_pixel(width - 1, height - 1);
    let content_left = u32::from(theme::spacing::SIDEBAR) + 16;
    // Skip the header and window edges. Require 1,000 pixels at least 32 RGB
    // levels from the background in one channel to ignore faint paint noise.
    let content_pixels = image
        .enumerate_pixels()
        .filter(|&(x, y, pixel)| {
            (content_left..width - 16).contains(&x)
                && (100..height - 16).contains(&y)
                && pixel.0[..3]
                    .iter()
                    .zip(&background.0[..3])
                    .any(|(channel, background)| channel.abs_diff(*background) >= 32)
        })
        .count();
    assert!(
        content_pixels >= 1_000,
        "{name} screenshot has empty page content ({content_pixels} contrasting pixels)"
    );
    image
        .save(output.join(format!("{name}.png")))
        .expect("the screenshot is written");
}

fn seed(store: &Store) -> Result<(), String> {
    seed_with(store, Vec::new()).map(drop)
}

/// The README profile with `extra` notices stored in the same feed snapshot
/// (a later snapshot would replace it); returns the IDs of `extra`.
pub(super) fn seed_with(
    store: &Store,
    extra: Vec<(&str, ArticleInput, &str)>,
) -> Result<Vec<i64>, String> {
    for group in ["sogang", "sogang-eng", "sogang-computing"] {
        store.set_source_group(group, true)?;
    }
    for board in [
        "sogang-academic",
        "eng-general",
        "computing-academic",
        "computing-graduate",
        "computing-updates",
        "computing-career",
    ] {
        store.subscribe(board, true)?;
    }
    store.subscribe("cybercampus", true)?;
    let mut notices = NOTICES
        .into_iter()
        .enumerate()
        .map(|(index, (source, title, category, body, label))| {
            let mut entry = notice(index, title);
            let body = if index == 0 {
                format!("{body}\n신청 마감: {} 18:00", DAY + 5.days())
            } else {
                body.to_string()
            };
            entry.published_at = (DAY - (index as i64).days()).to_string();
            entry.category = Some(category.into());
            entry.body_html = body.lines().map(|line| format!("<p>{line}</p>")).collect();
            entry.original = serde_json::json!({"body": body}).to_string();
            entry.body_text = body;
            (source, entry, label)
        })
        .collect::<Vec<_>>();
    notices.extend(extra);
    let mut ids = store.cached_feed_notices_for_test(&notices)?;
    let extra = ids.split_off(NOTICES.len());
    assert!(store
        .notice_dates(ids[0])?
        .iter()
        .any(|date| date.kind == "deadline"));
    for (index, id) in ids.into_iter().enumerate() {
        store.set_document_state(id, Some(index > 3), Some(index == 0))?;
    }
    store.personalization_save_interest(&PersonalInterestInput {
        id: None,
        name: "장학금".into(),
        aliases: vec!["장학".into()],
        priority: 3,
        polarity: "positive".into(),
    })?;

    let courses = [
        ("A1", "자료구조"),
        ("B2", "운영체제"),
        ("C3", "선형대수학"),
        ("D4", "데이터베이스"),
    ]
    .map(|(key, name)| CourseInput {
        key: key.into(),
        name: name.into(),
        year: 2026,
        term: "2".into(),
        assistant: false,
    });
    store.cybercampus_set_courses(&courses, true)?;
    let due = |day: Date, hour| format!("{day}T{hour:02}:59");
    let assignment = |id: &str, title: &str, offset: i64, hour| TaskInput {
        category: "report".into(),
        item_id: id.into(),
        label: "과제".into(),
        title: title.into(),
        week: Some(9),
        due_at: Some(due(DAY + offset.days(), hour)),
        status: Some("미제출".into()),
        ..TaskInput::default()
    };
    store.cybercampus_replace_tasks(
        "A1",
        &[
            assignment("1", TASK, 1, 23),
            TaskInput {
                due_at: Some(due(DAY - 2.days(), 23)),
                status: Some("제출 완료".into()),
                submitted_at: Some(due(DAY - 3.days(), 14)),
                ..assignment("5", SUBMITTED, 0, 0)
            },
        ],
    )?;
    store.cybercampus_replace_tasks("B2", &[assignment("2", "프로세스 스케줄링 보고서", 3, 18)])?;
    store.cybercampus_replace_tasks(
        "C3",
        &[TaskInput {
            category: "quiz".into(),
            label: "퀴즈".into(),
            status: None,
            pending: true,
            ..assignment("3", "5주차 온라인 퀴즈", 5, 12)
        }],
    )?;
    store.cybercampus_replace_tasks("D4", &[assignment("4", "ER 다이어그램 설계", 8, 23)])?;
    Ok(extra)
}
