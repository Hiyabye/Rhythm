//! Hover previews (#589): the card a link pointing elsewhere shows after a
//! delay, by keyboard focus or the pointer, read from local data only.

use super::*;
use crate::preview::{CLOSE_DELAY, OPEN_DELAY};
use gpui_kit::{point, px};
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
    store.cybercampus_set_courses(&[CourseInput {
        key: "A1".into(),
        name: COURSE.into(),
        year: today().year().into(),
        term: "2".into(),
    }])?;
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
    assert!(
        label.contains(&format!("마감 {} 오후 6:00", written_day(today()))),
        "{label}"
    );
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
async fn calendar_task(cx: &mut TestAppContext) -> (Harness, String) {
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
    (harness, entry)
}

/// A point over no control, for moving the pointer away.
fn away() -> gpui_kit::Point<gpui_kit::Pixels> {
    point(px(1100.), px(780.))
}

#[gpui_kit::test]
async fn a_calendar_task_previews_its_course_deadline_and_state(cx: &mut TestAppContext) {
    let (harness, entry) = calendar_task(cx).await;
    let weekday = ["일", "월", "화", "수", "목", "금", "토"]
        [today().weekday().to_sunday_zero_offset() as usize];
    let due = format!(
        "마감 {}월 {}일 ({weekday}) 오후 11:59",
        today().month(),
        today().day()
    );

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
        Some(format!("과제 {TASK}, {COURSE} · {due} · 미완료").as_str())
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
    let (harness, entry) = calendar_task(cx).await;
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
async fn a_week_pane_notice_previews_it(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::WEEK, extensions::NOTICES],
            seed: Some(&seed_notice),
            ..Start::default()
        },
    )
    .await;
    // The notice published today, not its deadline's entry (also there).
    let entry = |window: &mut Window| {
        window
            .within("week-pane")
            .find_all_by_role(Role::Button)
            .into_iter()
            .find(|button| button.label() == Some(NOTICE))
    };
    harness.until(cx, |window, _| entry(window).is_some()).await;
    harness.settle_motion(cx);
    tab_until(&harness, cx, NOTICE, |window| {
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
