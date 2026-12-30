//! Hover previews (#589): the card a link pointing elsewhere shows after a
//! delay, by keyboard focus or the pointer, read from local data only.

use super::*;
use crate::preview::{CLOSE_DELAY, OPEN_DELAY};
use gpui_kit::{point, px};
use jiff::ToSpan as _;
use rhythm_core::storage::cybercampus::{CourseInput, TaskInput};

const NOTICE: &str = "장학금 신청 안내";
const COURSE: &str = "자료구조실습";
const TASK: &str = "실습 과제 2";

fn today() -> jiff::civil::Date {
    crate::clock::local_now().date()
}

fn written_day(day: jiff::civil::Date) -> String {
    format!("{}년 {}월 {}일", day.year(), day.month(), day.day())
}

/// Pins the window clock to noon of the current local day on this test thread,
/// so deadlines later today are open whenever the test runs.
struct PinnedClock;

impl PinnedClock {
    fn noon_today() -> Self {
        let now = jiff::Timestamp::now();
        let zone = jiff::tz::TimeZone::system();
        let day = now.to_zoned_datetime(zone.clone()).date();
        let target = day
            .at(12, 0, 0, 0)
            .to_zoned_datetime(zone)
            .expect("noon is a valid local time");
        crate::clock::TEST_SHIFT.set(target.timestamp() - now);
        Self
    }
}

impl Drop for PinnedClock {
    fn drop(&mut self) {
        crate::clock::TEST_SHIFT.set(jiff::SignedDuration::ZERO);
    }
}

/// An unread notice published today whose deadline is today at 18:00.
fn seed_notice(store: &Store, board: &str) -> Result<(), String> {
    store_notice(store, board).map(drop)
}

/// [`seed_notice`], returning the notice's ID.
fn store_notice(store: &Store, board: &str) -> Result<i64, String> {
    let day = today();
    let body = format!("신청 마감: {} 18:00까지", written_day(day));
    let mut article = notice(1, NOTICE);
    article.published_at = day.to_string();
    article.body_text = body.clone();
    article.body_html = format!("<p>{body}</p>");
    let (id, _) = store.upsert_article(board, &article, false)?;
    // Saved, so its date shows on the calendar.
    store.set_document_state(id, Some(false), Some(true))?;
    Ok(id)
}

fn seed_task(store: &Store, _: &str) -> Result<(), String> {
    store.subscribe("cybercampus", true)?;
    store.cybercampus_set_courses(
        &[CourseInput {
            key: "A1".into(),
            name: COURSE.into(),
            year: today().year().into(),
            term: "2".into(),
            assistant: false,
        }],
        true,
    )?;
    store.cybercampus_replace_tasks(
        "A1",
        &[TaskInput {
            category: "report".into(),
            item_id: "1".into(),
            label: "과제".into(),
            title: TASK.into(),
            due_at: Some(format!("{}T23:59", today())),
            pending: true,
            ..TaskInput::default()
        }],
    )
}

fn preview(window: &mut Window) -> Option<ElementSnapshot> {
    let mut cards = window.find_all("hover-preview");
    assert!(cards.len() <= 1, "one preview at a time");
    cards.pop()
}

/// Tabs until the button named `label` has focus, in the active window
/// (keyboard focus opens a preview only there, as the sidebar's focus
/// tooltip).
fn tab_to(harness: &Harness, cx: &mut TestAppContext, label: &str) {
    tab_until(harness, cx, label, |window| {
        window.try_find_by_label(label).is_some_and(focused)
    });
}

/// [`tab_to`], with focus found by `reached`; `what` names the target.
fn tab_until(
    harness: &Harness,
    cx: &mut TestAppContext,
    what: &str,
    mut reached: impl FnMut(&mut Window) -> bool,
) {
    harness.read(cx, |window, _| window.activate_window());
    cx.run_until_parked();
    for _ in 0..150 {
        if harness.read(cx, |window, _| reached(window)) {
            return;
        }
        harness.press(cx, "tab");
    }
    panic!("Tab never reached {what}");
}

/// The notice card's opening by keyboard: its label starts with the
/// notice's title. Escape then closes it.
async fn notice_card_by_keyboard(harness: &Harness, cx: &mut TestAppContext) {
    let card = until_preview(harness, cx).await;
    assert_eq!(card.role(), Some(Role::Tooltip));
    let label = card.label().unwrap();
    assert!(label.starts_with(&format!("{NOTICE}, ")), "{label}");
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(harness, cx), "Escape closes the card");
}

/// Lets `ms` pass on the test clock without waiting for anything.
fn wait(harness: &Harness, cx: &mut TestAppContext, ms: u64) {
    harness.read(cx, |_, _| ());
    cx.executor().advance_clock(Duration::from_millis(ms));
    cx.run_until_parked();
}

async fn until_preview(harness: &Harness, cx: &mut TestAppContext) -> ElementSnapshot {
    harness
        .until(cx, |window, _| {
            preview(window).is_some_and(|card| card.visible())
        })
        .await;
    harness.read(cx, |window, _| preview(window).unwrap())
}

fn no_preview(harness: &Harness, cx: &mut TestAppContext) -> bool {
    harness.read(cx, |window, _| preview(window).is_none())
}

#[gpui_kit::test]
async fn keyboard_focus_previews_a_calendar_notice_without_opening_or_reading_it(
    cx: &mut TestAppContext,
) {
    let _clock = PinnedClock::noon_today();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR, extensions::NOTICES],
            seed: Some(&seed_notice),
            ..Start::default()
        },
    )
    .await;
    let entry = format!("마감 오후 6:00 {NOTICE}");
    harness.until(cx, |window, _| shown(window, &entry)).await;
    harness.settle_motion(cx);
    tab_to(&harness, cx, &entry);

    wait(&harness, cx, OPEN_DELAY.as_millis() as u64 - 100);
    assert!(no_preview(&harness, cx), "the card waits for the delay");
    let card = until_preview(&harness, cx).await;
    assert_eq!(card.role(), Some(Role::Tooltip));
    let label = card.label().unwrap();
    assert!(label.starts_with(&format!("{NOTICE}, ")), "{label}");
    assert!(label.contains(&written_day(today())), "{label}");
    assert!(label.contains("오늘 마감 오후 6:00"), "{label}");
    assert!(card
        .description()
        .is_some_and(|excerpt| excerpt.contains("신청 마감")));

    // Blur closes it; coming back opens it again after the delay.
    harness.press(cx, "tab");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "blur closes the card");
    harness.press(cx, "shift-tab");
    assert!(harness.read(cx, |window, _| focused(window.find_by_label(&entry))));
    until_preview(&harness, cx).await;

    // Escape closes it and leaves focus where it was, and it stays closed.
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "Escape closes the card");
    wait(&harness, cx, 1000);
    harness.read(cx, |window, _| {
        assert!(preview(window).is_none(), "Escape keeps it closed");
        assert!(focused(window.find_by_label(&entry)));
        assert_eq!(title(window).as_deref(), Some("캘린더"));
        assert!(window.try_find("reader-title").is_none());
    });

    let read = harness.core(async |app| {
        let page = app.archive().query(Default::default()).await?;
        let id = page
            .items
            .iter()
            .find(|item| item.title == NOTICE)
            .unwrap()
            .id;
        app.archive().document(id, None).await
    });
    assert!(
        !read.item.is_read,
        "a preview does not mark the notice read"
    );
    harness.finish(cx).await;
}

/// The calendar on today with one task due tonight, and its entry's name.
async fn calendar_task(cx: &mut TestAppContext) -> (Harness, String, PinnedClock) {
    let clock = PinnedClock::noon_today();
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR, extensions::CYBERCAMPUS],
            seed: Some(&seed_task),
            ..Start::default()
        },
    )
    .await;
    let entry = format!("마감 오후 11:59 {TASK}");
    harness.until(cx, |window, _| shown(window, &entry)).await;
    harness.settle_motion(cx);
    (harness, entry, clock)
}

/// A point over no control, for moving the pointer away.
fn away() -> gpui_kit::Point<gpui_kit::Pixels> {
    point(px(1100.), px(780.))
}

#[gpui_kit::test]
async fn a_calendar_task_previews_its_course_deadline_and_state(cx: &mut TestAppContext) {
    let (harness, entry, _clock) = calendar_task(cx).await;
    let due = "오늘 마감 오후 11:59".to_owned();

    // The pointer opens it after the delay; the card stays open while the
    // pointer moves into it and closes once the pointer has left both for
    // the close delay.
    harness.read(cx, |window, cx| {
        let row = window.find_by_label(&entry).bounds().center();
        window.pointer_move(row, None, cx);
    });
    let card = until_preview(&harness, cx).await;
    harness.read(cx, |window, cx| {
        window.pointer_move(card.bounds().center(), None, cx)
    });
    wait(&harness, cx, CLOSE_DELAY.as_millis() as u64 + 200);
    assert!(
        harness.read(cx, |window, _| preview(window).is_some()),
        "the card stays open under the pointer"
    );
    harness.read(cx, |window, cx| window.pointer_move(away(), None, cx));
    wait(&harness, cx, CLOSE_DELAY.as_millis() as u64 - 100);
    assert!(
        harness.read(cx, |window, _| preview(window).is_some()),
        "the card waits for the close delay"
    );
    harness.settle_motion(cx);
    assert!(
        no_preview(&harness, cx),
        "the card closes after the pointer left"
    );

    // Keyboard focus opens it too, with the same accessible text.
    tab_to(&harness, cx, &entry);
    let card = until_preview(&harness, cx).await;
    assert_eq!(card.role(), Some(Role::Tooltip));
    assert_eq!(
        card.label(),
        Some(format!("과제 {TASK}, {COURSE} · {due} · 제출 전").as_str())
    );
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "Escape closes the card");

    assert_eq!(
        harness.read(cx, |window, _| title(window)).as_deref(),
        Some("캘린더")
    );
    harness.finish(cx).await;
}

/// A card the pointer enters while it fades out cannot be held: once it is
/// gone, the next card still closes when the pointer leaves.
#[gpui_kit::test]
async fn a_card_entered_while_it_fades_out_does_not_hold_the_next_one(cx: &mut TestAppContext) {
    let (harness, entry, _clock) = calendar_task(cx).await;
    let row = harness.read(cx, |window, _| {
        window.find_by_label(&entry).bounds().center()
    });
    harness.read(cx, |window, cx| window.pointer_move(row, None, cx));
    let card = until_preview(&harness, cx).await.bounds().center();

    harness.read(cx, |window, cx| window.pointer_move(away(), None, cx));
    wait(&harness, cx, CLOSE_DELAY.as_millis() as u64 + 20);
    assert!(
        harness.read(cx, |window, _| preview(window).is_some()),
        "the card is still fading out"
    );
    harness.read(cx, |window, cx| window.pointer_move(card, None, cx));
    wait(&harness, cx, 10);
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "a fading card does not come back");
    harness.read(cx, |window, cx| window.pointer_move(away(), None, cx));
    wait(&harness, cx, 50);

    harness.read(cx, |window, cx| window.pointer_move(row, None, cx));
    until_preview(&harness, cx).await;
    harness.read(cx, |window, cx| window.pointer_move(away(), None, cx));
    wait(&harness, cx, CLOSE_DELAY.as_millis() as u64 + 200);
    harness.settle_motion(cx);
    assert!(
        no_preview(&harness, cx),
        "the card closes once the pointer left"
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_todo_s_original_link_previews_its_notice(cx: &mut TestAppContext) {
    const TODO: &str = "장학금 서류 내기";
    let seed = |store: &Store, board: &str| {
        let id = store_notice(store, board)?;
        store
            .calendar_create_todo(&rhythm_core::storage::calendar::TodoInput {
                title: TODO.into(),
                day: today().to_string(),
                document_id: Some(id),
                ..Default::default()
            })
            .map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Calendar,
            extensions: &[extensions::CALENDAR, extensions::NOTICES],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    let link = format!("{TODO} 원문 보기");
    harness.until(cx, |window, _| shown(window, &link)).await;
    harness.settle_motion(cx);
    tab_to(&harness, cx, &link);
    notice_card_by_keyboard(&harness, cx).await;
    assert_eq!(
        harness.read(cx, |window, _| title(window)).as_deref(),
        Some("캘린더")
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_today_deadline_previews_its_notice(cx: &mut TestAppContext) {
    let _clock = PinnedClock::noon_today();
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            seed: Some(&seed_notice),
            ..Start::default()
        },
    )
    .await;
    let entry = |window: &mut Window| {
        window
            .within("page")
            .find_all_by_role(Role::Button)
            .into_iter()
            .find(|button| {
                button
                    .label()
                    .is_some_and(|label| label.starts_with("마감") && label.ends_with(NOTICE))
            })
    };
    harness.until(cx, |window, _| entry(window).is_some()).await;
    harness.settle_motion(cx);
    let label = harness.read(cx, |window, _| {
        entry(window).unwrap().label().unwrap().to_owned()
    });
    tab_until(&harness, cx, &label, |window| {
        entry(window).is_some_and(focused)
    });
    notice_card_by_keyboard(&harness, cx).await;
    assert_eq!(
        harness.read(cx, |window, _| title(window)).as_deref(),
        Some("오늘")
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_notification_history_row_previews_its_notice(cx: &mut TestAppContext) {
    use super::settings_failures::{notifications, seed_history};
    use rhythm_core::notification::permission::Authorization;

    let harness = notifications(
        cx,
        Authorization::Unavailable,
        &[NOTICE],
        Some(&seed_history),
    )
    .await;
    let open = format!("{NOTICE} 공지 열기");
    harness.until(cx, |window, _| shown(window, &open)).await;
    harness.settle_motion(cx);
    tab_to(&harness, cx, &open);
    // The row lies below the window: keyboard focus scrolls it into view
    // in the next frames, which the headless platform leaves to the test.
    for _ in 0..3 {
        harness.read(cx, |window, cx| window.simulate_next_frame(cx));
    }
    notice_card_by_keyboard(&harness, cx).await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label(&open)));
        assert!(window.try_find("reader-title").is_none());
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn archive_list_rows_show_no_preview(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &[NOTICE],
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICE])
        .await;
    harness.settle_motion(cx);
    let label = harness.read(cx, |window, _| {
        row(window, NOTICE).label().unwrap().to_owned()
    });
    tab_to(&harness, cx, &label);
    harness.read(cx, |window, cx| {
        let at = row(window, NOTICE).bounds().center();
        window.pointer_move(at, None, cx);
    });
    wait(&harness, cx, 2 * OPEN_DELAY.as_millis() as u64);
    assert!(no_preview(&harness, cx));
    harness.finish(cx).await;
}

const BOARD_NOTICES: [&str; 4] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
    "학위수여식 안내",
];

/// "{title} {date}": how a board card lists the notice published `index`
/// days before 2026-11-20 (`super::notice`).
fn listed(index: usize) -> String {
    let day = jiff::civil::date(2026, 11, 20) - jiff::Span::new().days(index as i64);
    format!("{} {}", BOARD_NOTICES[index], written_day(day))
}

/// The board every seeded notice is on: its own name, and the label its
/// links show.
fn board_name(harness: &Harness) -> (String, String) {
    harness.core(async |app| {
        let item = app
            .archive()
            .query(Default::default())
            .await?
            .items
            .remove(0);
        let board = app
            .archive()
            .sources()
            .await?
            .into_iter()
            .find(|source| source.definition.id == item.source_id)
            .ok_or("the notices' board")?;
        Ok((board.definition.name, item.source_name))
    })
}

/// Every seeded notice is still unread.
fn all_unread(harness: &Harness) -> bool {
    harness.core(async |app| {
        let page = app.archive().query(Default::default()).await?;
        Ok(page.items.iter().all(|item| !item.is_read))
    })
}

#[gpui_kit::test]
async fn the_reader_board_link_previews_its_board(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &BOARD_NOTICES,
            ..Start::default()
        },
    )
    .await;
    let (board, _) = board_name(&harness);
    harness
        .until(cx, |window, _| row_titles(window) == BOARD_NOTICES)
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        let target = row(window, BOARD_NOTICES[3]);
        click_on(window, &target, cx);
    });
    // Opening marks the notice read; the card counts what is left.
    harness
        .until(cx, |window, _| shown(window, "읽지 않음으로 표시"))
        .await;
    harness.settle_motion(cx);
    tab_until(&harness, cx, "the reader's board link", |window| {
        window.try_find("reader-source").is_some_and(focused)
    });

    let card = until_preview(&harness, cx).await;
    assert_eq!(card.role(), Some(Role::Tooltip));
    let label = card.label().unwrap().to_owned();
    assert!(label.starts_with(&format!("{board}, ")), "{label}");
    assert!(label.contains(" · 읽지 않은 공지 3개 · "), "{label}");
    assert!(
        label.ends_with(&format!(" · {} · {} · {}", listed(0), listed(1), listed(2))),
        "the latest three, newest first: {label}"
    );
    harness.read(cx, |window, _| {
        for index in 0..3_usize {
            let title = window.find(("preview-entry-title", index)).bounds();
            let when = window.find(("preview-entry-when", index)).bounds();
            assert!(
                when.left() >= title.right() && when.top() < title.bottom(),
                "notice {index}'s date stays beside its title"
            );
        }
    });

    // Escape closes the card, not the reader.
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "Escape closes the card");
    harness.read(cx, |window, _| {
        assert!(focused(window.find("reader-source")));
        assert_eq!(window.find("reader-title").label(), Some(BOARD_NOTICES[3]));
    });
    // With no card open, Escape passes on and closes the reader.
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    harness.read(cx, |window, _| {
        assert!(
            window.try_find("reader-title").is_none(),
            "the reader closed"
        );
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_inbox_row_s_board_link_previews_its_board_but_the_row_does_not(
    cx: &mut TestAppContext,
) {
    // The newest notice is in 휴지통, which the board page leaves out.
    let seed = |store: &Store, board: &str| {
        let (id, _) = store.upsert_article(board, &notice(0, BOARD_NOTICES[0]), false)?;
        store.trash_documents(&[id]).map(drop)
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES],
            notices: &BOARD_NOTICES,
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    let (board, source) = board_name(&harness);
    harness
        .until(cx, |window, _| row_titles(window) == BOARD_NOTICES[1..])
        .await;
    harness.settle_motion(cx);
    let page = harness.read(cx, |window, _| title(window));

    // The row's own title area shows no card.
    harness.read(cx, |window, cx| {
        let origin = row(window, BOARD_NOTICES[1]).bounds().origin;
        window.pointer_move(origin + point(px(60.), px(18.)), None, cx);
    });
    wait(&harness, cx, 2 * OPEN_DELAY.as_millis() as u64);
    assert!(no_preview(&harness, cx), "the row shows no card");

    // Its board link does, by the pointer and by keyboard focus.
    let link = |window: &mut Window| {
        window
            .within("page")
            .find_all_by_label(&source)
            .into_iter()
            .find(|link| link.role() == Some(Role::Link))
            .unwrap()
    };
    harness.read(cx, |window, cx| {
        let at = link(window).bounds().center();
        window.pointer_move(at, None, cx);
    });
    let card = until_preview(&harness, cx).await;
    let label = card.label().unwrap().to_owned();
    assert!(label.starts_with(&format!("{board}, ")), "{label}");
    assert!(label.contains(" · 읽지 않은 공지 3개 · "), "{label}");
    assert!(
        label.ends_with(&format!(" · {} · {} · {}", listed(1), listed(2), listed(3))),
        "the latest three outside 휴지통: {label}"
    );
    harness.read(cx, |window, cx| window.pointer_move(away(), None, cx));
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx));

    tab_until(&harness, cx, "the row's board link", |window| {
        focused(link(window))
    });
    until_preview(&harness, cx).await;
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "Escape closes the card");
    harness.read(cx, |window, _| {
        assert!(focused(link(window)));
        assert!(window.try_find("reader-title").is_none());
        assert_eq!(title(window), page);
    });
    assert!(all_unread(&harness), "a preview marks nothing read");
    harness.finish(cx).await;
}

const COURSE_DONE: &str = "운영체제";
const LATE_TASK: &str = "실습 과제 0";

/// Course A1 ([`COURSE`]) with one unread and one read notice, two open
/// tasks, one open only until its late deadline and a submitted one; course B2 ([`COURSE_DONE`]) with only a
/// submitted task.
fn seed_courses(store: &Store, _: &str) -> Result<(), String> {
    let course = |key: &str, name: &str| CourseInput {
        key: key.into(),
        name: name.into(),
        year: today().year().into(),
        term: "2".into(),
        assistant: false,
    };
    let task = |id: &str, title: &str, due: jiff::civil::Date, submitted: bool| TaskInput {
        category: "report".into(),
        item_id: id.into(),
        label: "과제".into(),
        title: title.into(),
        due_at: Some(format!("{due}T23:59")),
        submitted_at: submitted.then(|| format!("{}T10:00", today())),
        pending: !submitted,
        ..TaskInput::default()
    };
    store.subscribe("cybercampus", true)?;
    store.cybercampus_set_courses(&[course("A1", COURSE), course("B2", COURSE_DONE)], true)?;
    for index in 0..2 {
        let mut article = notice(10 + index, &format!("{COURSE} 공지 {index}"));
        article.category = Some(COURSE.into());
        let (id, _) = store.upsert_article("cybercampus", &article, false)?;
        if index == 1 {
            store.set_document_state(id, Some(true), None)?;
        }
    }
    store.cybercampus_replace_tasks(
        "A1",
        &[
            task("2", "실습 과제 3", today() + 2.days(), false),
            task("1", TASK, today() + 1.days(), false),
            task("0", "실습 과제 1", today() + 3.days(), true),
            // Due yesterday, open through tomorrow's late deadline.
            TaskInput {
                late_due_at: Some(format!("{}T23:59", today() + 1.days())),
                pending: false,
                ..task("3", LATE_TASK, today() - 1.days(), false)
            },
        ],
    )?;
    store.cybercampus_replace_tasks("B2", &[task("9", "기말 보고서", today() + 1.days(), true)])
}

/// "{M}월 {D}일 ({weekday}) 오후 11:59", the 과제·마감 page's wording.
fn at_night(day: jiff::civil::Date) -> String {
    let weekday =
        ["일", "월", "화", "수", "목", "금", "토"][day.weekday().to_sunday_zero_offset() as usize];
    format!("{}월 {}일 ({weekday}) 오후 11:59", day.month(), day.day())
}

/// The shared deadline wording for a task due at 23:59 on `day`.
fn deadline_on(day: jiff::civil::Date) -> String {
    let days = (day - today()).get_days();
    let date = if day.year() == today().year() {
        at_night(day)
    } else {
        let weekday = ["일", "월", "화", "수", "목", "금", "토"]
            [day.weekday().to_sunday_zero_offset() as usize];
        format!(
            "{}년 {}월 {}일 ({weekday}) 오후 11:59",
            day.year(),
            day.month(),
            day.day()
        )
    };
    format!("마감 {date} · D-{days}")
}

#[gpui_kit::test]
async fn a_task_s_course_link_previews_its_unread_notices_and_open_tasks(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Tasks,
            extensions: &[extensions::CYBERCAMPUS],
            seed: Some(&seed_courses),
            ..Start::default()
        },
    )
    .await;
    let course_link = |window: &mut Window, name: &str| {
        window
            .within("page")
            .find_all_by_label(name)
            .into_iter()
            .find(|link| link.role() == Some(Role::Link))
    };
    harness
        .until(cx, |window, _| course_link(window, COURSE).is_some())
        .await;
    harness.settle_motion(cx);
    tab_until(&harness, cx, "the course link", |window| {
        course_link(window, COURSE).is_some_and(focused)
    });
    let card = until_preview(&harness, cx).await;
    assert_eq!(card.role(), Some(Role::Tooltip));
    assert_eq!(
        card.label(),
        Some(
            format!(
                "{COURSE}, 사이버캠퍼스 · 읽지 않은 공지 1개 · 과제 {LATE_TASK} 지각 제출 {}까지 · 과제 {TASK} {} · 과제 실습 과제 3 {}",
                at_night(today() + 1.days()),
                deadline_on(today() + 1.days()),
                deadline_on(today() + 2.days())
            )
            .as_str()
        ),
        "the open tasks, soonest first, the late one by its late deadline; the submitted one is left out"
    );
    assert_eq!(card.description(), None);
    harness.read(cx, |window, _| {
        for index in 0..3_usize {
            let row = window.find(("preview-entry", index)).bounds();
            let title = window.find(("preview-entry-title", index)).bounds();
            let when = window.find(("preview-entry-when", index)).bounds();
            assert_eq!(
                title.size.width, row.size.width,
                "task {index}'s title takes the card's full width"
            );
            assert!(
                when.top() >= title.bottom(),
                "task {index}'s deadline sits under its title"
            );
        }
    });
    harness.press(cx, "escape");
    harness.settle_motion(cx);
    assert!(no_preview(&harness, cx), "Escape closes the card");

    // A course with nothing left to do says so.
    harness.read(cx, |window, cx| click(window, "지난 과제 2개", cx));
    harness
        .until(cx, |window, _| course_link(window, COURSE_DONE).is_some())
        .await;
    harness.settle_motion(cx);
    tab_until(&harness, cx, "the other course link", |window| {
        course_link(window, COURSE_DONE).is_some_and(focused)
    });
    let card = until_preview(&harness, cx).await;
    assert_eq!(
        card.label(),
        Some(format!("{COURSE_DONE}, 사이버캠퍼스 · 읽지 않은 공지 0개").as_str())
    );
    assert_eq!(card.description(), Some("남은 과제가 없습니다."));
    assert_eq!(
        harness.read(cx, |window, _| title(window)).as_deref(),
        Some("과제·마감")
    );
    harness.finish(cx).await;
}
