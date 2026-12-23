//! Failure paths and list edge cases of the list pages and the reader
//! (#356). Failures come from core's test seam
//! (`App::fail_for_test`), which also counts the calls a screen made.

use super::*;
use rhythm_core::{app::TestCall, archive::model::ArchiveQuery};

const NOTICES: [&str; 3] = [
    "2027학년도 1학기 수강신청 안내",
    "겨울 계절학기 등록 안내",
    "중앙도서관 휴관 안내",
];

fn inbox<'a>(notices: &'a [&'a str]) -> Start<'a> {
    Start {
        page: Page::Inbox,
        extensions: &[extensions::NOTICES],
        notices,
        ..Start::default()
    }
}

/// Opens the row titled `title` with a click and waits for the reader.
async fn open_row(harness: &Harness, cx: &mut TestAppContext, title: &str) {
    harness
        .until(cx, |window, _| {
            row_titles(window).iter().any(|t| t == title)
        })
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, title);
        click_on(window, &target, cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("reader-title")
                .is_some_and(|heading| heading.label() == Some(title))
        })
        .await;
}

fn label_of(window: &mut Window, id: &'static str) -> Option<String> {
    window
        .try_find(id)
        .and_then(|node| node.label().map(str::to_owned))
}

#[gpui_kit::test]
async fn a_failed_read_mark_keeps_the_notice_open_and_says_why(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, inbox(&NOTICES)).await;
    let refused = "읽음 상태를 저장하지 못했습니다.";
    harness
        .app
        .fail_for_test(TestCall::ArchiveState, Some(refused));
    open_row(&harness, cx, NOTICES[0]).await;
    harness
        .until(cx, |window, _| window.try_find("reader-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        let alert = window.find("reader-error");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(alert.label(), Some(refused));
        // The notice stays on screen with its body and stays unread.
        assert_eq!(
            label_of(window, "reader-title").as_deref(),
            Some(NOTICES[0])
        );
        assert!(window
            .try_find_by_label("공지 본문 · 넓은 표는 좌우로 이동할 수 있습니다")
            .is_some());
        let mark = window.find_by_label("읽음으로 표시");
        assert_eq!(mark.role(), Some(Role::Button));
        assert_eq!(
            mark.selected(),
            None,
            "an action button has no pressed state"
        );
        assert_eq!(
            mark.checked(),
            None,
            "an action button has no pressed state"
        );
    });
    assert_eq!(harness.app.calls_for_test(TestCall::ArchiveState), 1);
    harness.finish(cx).await;
}

/// A notice whose latest revision has no supported body, after one that had
/// text.
fn seed_unsupported(store: &Store, board: &str) -> Result<(), String> {
    let mut first = notice(0, NOTICES[0]);
    first.body_html = "<p>보관된 한국어 본문입니다.</p>".into();
    first.body_text = "보관된 한국어 본문입니다.".into();
    store.upsert_article(board, &first, false)?;
    let latest = ArticleInput {
        original: "{\"body\":\"<iframe src=\\\"https://www.sogang.ac.kr/frame\\\"></iframe>\"}"
            .into(),
        unsupported_body: true,
        body_html: String::new(),
        body_text: String::new(),
        ..first
    };
    store.upsert_article(board, &latest, false).map(drop)
}

#[gpui_kit::test]
async fn an_unsupported_body_is_explained_and_earlier_text_stays_in_the_history(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            seed: Some(&seed_unsupported),
            ..inbox(&[])
        },
    )
    .await;
    open_row(&harness, cx, NOTICES[0]).await;
    harness.read(cx, |window, _| {
        // The body's note is a status line, as `role="status"` was.
        let note = window.find("reader-unsupported");
        assert_eq!(note.role(), Some(Role::Status));
        assert_eq!(
            note.label(),
            Some("이 공지의 본문은 앱에서 보여 줄 수 없습니다.")
        );
        // No body region or embedded frame: only the way to the original.
        assert_eq!(
            window.find_by_label("학교 원문 열기").role(),
            Some(Role::Link)
        );
        assert!(window.try_find("reader-summary").is_none());
        assert!(shown(window, "수정 기록"), "both versions are kept");
    });
    // The earlier version keeps its text.
    let id = harness
        .core(async |app| Ok(app.archive().query(ArchiveQuery::default()).await?.items[0].id));
    let detail = harness.core(async |app| app.archive().document(id, None).await);
    assert_eq!(detail.revisions.len(), 2);
    let earlier = detail.revisions[1].id;
    let earlier = harness.core(async |app| app.archive().document(id, Some(earlier)).await);
    assert_eq!(earlier.body_text, "보관된 한국어 본문입니다.");
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_first_list_read_is_not_an_empty_archive_and_retries(cx: &mut TestAppContext) {
    let refused = "공지 목록을 불러오지 못했습니다.";
    // Fail before the window's first read.
    let (profile, backend, commands) = test_profile(&inbox(&NOTICES), true);
    backend
        .app
        .fail_for_test(TestCall::ArchiveQuery, Some(refused));
    let harness = Harness::open_unloaded(cx, Page::Inbox, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
        .until(cx, |window, _| window.try_find("list-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        let alert = window.find("list-error");
        assert_eq!(alert.role(), Some(Role::Alert));
        assert_eq!(alert.label(), Some(refused));
        assert!(rows(window).is_empty());
        assert!(
            window.try_find("empty-title").is_none(),
            "not an empty archive"
        );
        assert!(window.try_find("list-loading").is_none());
        // Nothing was read, so there is no count, not a 0.
        assert_eq!(heading(window).as_deref(), Some("받은 공지"));
        // The failure takes the empty state's place, with its retry.
        let title = window.find("load-error-title");
        assert_eq!(title.role(), Some(Role::Heading));
        assert_eq!(title.label(), Some("공지를 불러오지 못했습니다"));
        assert_eq!(window.find("list-retry").label(), Some("다시 시도"));
    });
    let failed = harness.app.calls_for_test(TestCall::ArchiveQuery);
    harness.app.fail_for_test(TestCall::ArchiveQuery, None);
    harness.read(cx, |window, cx| click(window, "다시 시도", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("list-error").is_none());
        assert!(window.try_find("load-error-title").is_none());
        assert_eq!(heading(window).as_deref(), Some("받은 공지 3"));
    });
    assert!(harness.app.calls_for_test(TestCall::ArchiveQuery) > failed);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn only_a_failed_page_read_takes_the_empty_states_place(cx: &mut TestAppContext) {
    let refused = "공지 목록을 불러오지 못했습니다.";
    let summary = "공지 개수를 확인하지 못했습니다.";
    let (profile, backend, commands) = test_profile(&inbox(&NOTICES), true);
    backend
        .app
        .fail_for_test(TestCall::ArchiveQuery, Some(refused));
    let harness = Harness::open_unloaded(cx, Page::Inbox, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
        .until(cx, |window, _| {
            window.try_find("load-error-title").is_some()
        })
        .await;
    // The retry's page read waits at the gate while the filters' context
    // read fails: that error is no failed page read, and it shows at once.
    let (open, gate) = tokio::sync::watch::channel(false);
    cx.update(|cx| cx.set_global(crate::archive::ListReadGate(gate)));
    harness.app.archive().fail_reads_for_test(true, false);
    harness.read(cx, |window, cx| click(window, "다시 시도", cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("list-error")
                .is_some_and(|alert| alert.label() == Some(summary))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("load-error-title").is_none());
        assert_eq!(heading(window).as_deref(), Some("받은 공지"));
    });
    // The held page read fails too, and takes the empty state's place.
    harness.app.archive().fail_reads_for_test(false, false);
    cx.update(|cx| cx.remove_global::<crate::archive::ListReadGate>());
    open.send(true).expect("the held read still waits");
    harness
        .until(cx, |window, _| {
            window.try_find("load-error-title").is_some()
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("list-error").label(), Some(refused));
    });
    harness.app.fail_for_test(TestCall::ArchiveQuery, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_failed_reread_keeps_the_rows_and_their_count(cx: &mut TestAppContext) {
    let refused = "공지 목록을 불러오지 못했습니다.";
    let harness = Harness::open(cx, inbox(&NOTICES)).await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    harness
        .app
        .fail_for_test(TestCall::ArchiveQuery, Some(refused));
    harness.read(cx, |window, cx| window.click("unread-only", cx));
    harness
        .until(cx, |window, _| window.try_find("list-error").is_some())
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find("list-error").label(), Some(refused));
        assert_eq!(row_titles(window), NOTICES);
        assert_eq!(heading(window).as_deref(), Some("받은 공지 3"));
        assert_eq!(window.find("mark-all-read").disabled(), Some(true));
        assert!(window.try_find("load-error-title").is_none());
    });
    harness.app.fail_for_test(TestCall::ArchiveQuery, None);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn saving_admits_one_write_at_a_time_and_announces_it(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, inbox(&NOTICES)).await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    let save = format!("{} 보관함에 저장", NOTICES[0]);
    harness.read(cx, |window, cx| {
        // Both clicks land before the write's answer comes back.
        click(window, &save, cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label(&save).disabled(), Some(true));
        click(window, &save, cx);
    });
    let saved = format!("{} 저장 해제", NOTICES[0]);
    harness.until(cx, |window, _| enabled(window, &saved)).await;
    harness.read(cx, |window, _| {
        assert_eq!(
            label_of(window, "list-feedback").as_deref(),
            Some("보관함에 저장했습니다.")
        );
        // Named for its action, so it exposes no pressed state.
        assert_eq!(window.find_by_label(&saved).selected(), None);
    });
    assert_eq!(harness.app.calls_for_test(TestCall::ArchiveState), 1);
    harness.finish(cx).await;
}

/// Replaces the search field's text with `query` and submits it.
fn search(harness: &Harness, cx: &mut TestAppContext, query: &str) {
    harness.read(cx, |window, cx| {
        click(window, "받은 공지 검색", cx);
        window.press("secondary-a", cx);
        window.press("backspace", cx);
        window.input(query, cx);
        window.press("enter", cx);
    });
}

fn heading(window: &mut Window) -> Option<String> {
    list_heading(window).and_then(|heading| heading.label().map(str::to_owned))
}

#[gpui_kit::test]
async fn relevance_search_without_an_embedding_model_is_text_only(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH, extensions::AI],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    search(&harness, cx, "수강신청");
    harness
        .until(cx, |window, _| {
            heading(window).as_deref() == Some("검색 결과 1")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), [NOTICES[0]]);
        let about = row(window, NOTICES[0])
            .description()
            .unwrap_or_default()
            .to_owned();
        assert!(!about.contains("뜻이 비슷한"), "{about}");
        assert!(!window.find_all_by_role(Role::Label).iter().any(|note| note
            .value()
            .is_some_and(|text| text.contains("뜻이 비슷한"))));
    });
    // 관련도순 is the search page's default and asks for the ranked read.
    assert_eq!(harness.app.calls_for_test(TestCall::ArchiveRankedQuery), 1);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_obsolete_search_cannot_replace_a_newer_one(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Search,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &NOTICES,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES)
        .await;
    // The first search waits at the gate; the newer one does not.
    let (open, gate) = tokio::sync::watch::channel(false);
    let answers = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    cx.update(|cx| {
        cx.set_global(crate::archive::ListReadGate(gate));
        cx.set_global(crate::archive::ListReadAnswers(answers.clone()));
    });
    search(&harness, cx, "없는검색어");
    harness
        .until(cx, |window, _| window.try_find("list-loading").is_some())
        .await;
    cx.update(|cx| cx.remove_global::<crate::archive::ListReadGate>());
    search(&harness, cx, "안내");
    // The heading follows the submitted query at once; the rows wait for
    // the answer, which the counter reports.
    let load = std::sync::atomic::Ordering::SeqCst;
    settle(
        cx,
        "the newer search's answer never reached the list",
        |_| answers.load(load) == 1,
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(heading(window).as_deref(), Some("검색 결과 3"));
        assert_eq!(row_titles(window), NOTICES);
    });
    let handled = answers.load(load);
    open.send(true).expect("the held search still waits");
    // The held search runs now, and the list drops its answer.
    settle(
        cx,
        "the obsolete search's answer never reached the list",
        |_| answers.load(load) > handled,
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(heading(window).as_deref(), Some("검색 결과 3"));
        assert_eq!(row_titles(window), NOTICES);
        assert!(window.try_find("empty-title").is_none());
    });
    harness.finish(cx).await;
}

/// A 2×2 PNG and its SHA-256, stored as a verified local file.
const PNG: [u8; 74] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02, 0x08, 0x02, 0x00, 0x00, 0x00, 0xfd, 0xd4, 0x9a,
    0x73, 0x00, 0x00, 0x00, 0x11, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x00,
    0x44, 0x0c, 0x60, 0xf2, 0x3f, 0x00, 0x1b, 0xf2, 0x03, 0xfd, 0xf3, 0xe7, 0x4b, 0xb1, 0x00, 0x00,
    0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];
const PNG_SHA256: &str = "4eabe16d76633f4b6e1b1a12954ad8799afdf5a598ed0a5f749e7cfaf5b3dd5d";
const IMAGE_URL: &str = "https://www.sogang.ac.kr/web/file/editor/test.png";
const IMAGE_RETRY: &str = "본문.png 다시 내려받기";

/// Stores notice 0 with `body` and one attachment-role resource for
/// `IMAGE_URL` (as archives from v0.2.0 hold inline images), saved under
/// the profile with `bytes`, or failed when `bytes` is `None`.
fn seed_image(
    store: &Store,
    board: &str,
    root: &Path,
    body: &str,
    bytes: Option<&[u8]>,
    saved: bool,
) -> Result<(), String> {
    let mut article = notice(0, NOTICES[0]);
    article.body_html = body.into();
    article.body_text = "한국어 본문".into();
    store.upsert_article(board, &article, false)?;
    let id = store
        .document_id(board, "ui-test-0")?
        .ok_or("the seeded notice")?;
    let revision = store.document(id, None)?.revision_id;
    let resource =
        store.add_resource_for_test(id, revision, IMAGE_URL, "본문.png", "attachment")?;
    match bytes {
        Some(bytes) => {
            let path = "resources/4e/test.png";
            std::fs::create_dir_all(root.join("resources/4e")).map_err(|e| e.to_string())?;
            std::fs::write(root.join(path), bytes).map_err(|e| e.to_string())?;
            store.resource_result(
                resource,
                "downloaded",
                Some("image/png"),
                Some(PNG.len() as u64),
                Some(path),
                Some(PNG_SHA256),
                None,
            )?;
        }
        None => store.resource_result(
            resource,
            "failed",
            None,
            None,
            None,
            None,
            Some("자료를 내려받지 못했습니다."),
        )?,
    }
    if saved {
        store.set_document_state(id, None, Some(true))?;
    }
    Ok(())
}

/// Opens the profile with notice 0 seeded by `seed_image` (the profile's
/// data directory is known only once it exists).
async fn open_with_image(
    cx: &mut TestAppContext,
    extensions: &'static [&'static str],
    page: Page,
    body: &'static str,
    bytes: Option<&'static [u8]>,
    saved: bool,
) -> Harness {
    // A seed, even an empty one, subscribes the first public board.
    let start = Start {
        page,
        extensions,
        seed: Some(&|_, _| Ok(())),
        ..Start::default()
    };
    let (profile, backend, commands) = test_profile(&start, true);
    let root = profile.0.join("data");
    let board = backend
        .runtime
        .block_on(backend.app.archive().sources())
        .expect("the sources")
        .into_iter()
        .find(|source| source.subscribed)
        .expect("a subscribed board")
        .definition
        .id;
    with_store(backend.app.store_for_test(), |store| {
        seed_image(store, &board, &root, body, bytes, saved)
    })
    .expect("the notice with its image");
    let harness = Harness::open_unloaded(cx, page, profile, backend, commands);
    harness.wait_for_snapshot(cx).await;
    harness
}

#[gpui_kit::test]
async fn a_legacy_inline_image_is_read_once_for_every_place_it_shows(cx: &mut TestAppContext) {
    const BODY: &str = "<p>한국어 본문</p>\
        <img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/test.png\" alt=\"첫 이미지\">\
        <img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/test.png\" alt=\"반복 이미지\">\
        <img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/test.png\" alt=\"\">";
    let harness = open_with_image(
        cx,
        &[extensions::NOTICES],
        Page::Inbox,
        BODY,
        Some(&PNG),
        false,
    )
    .await;
    open_row(&harness, cx, NOTICES[0]).await;
    harness
        .until(cx, |window, _| shown(window, "첫 이미지"))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("첫 이미지").role(), Some(Role::Image));
        assert_eq!(
            window.find_by_label("반복 이미지").role(),
            Some(Role::Image)
        );
        // The third has an empty alt: decorative, so neither named nor an image.
        let images = window.find_all_by_role(Role::Image);
        assert_eq!(images.len(), 2, "{images:?}");
        assert!(window.try_find("reader-local-status").is_none());
    });
    assert_eq!(harness.app.calls_for_test(TestCall::ArchiveLocalImage), 1);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn closing_the_reader_stops_its_image_reads(cx: &mut TestAppContext) {
    const SECOND: &str = "https://www.sogang.ac.kr/web/file/editor/second.png";
    const BODY: &str = "<p>한국어 본문</p>\
        <img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/test.png\" alt=\"첫 이미지\">\
        <img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/second.png\" alt=\"둘째 이미지\">";
    let harness = open_with_image(
        cx,
        &[extensions::NOTICES],
        Page::Inbox,
        BODY,
        Some(&PNG),
        false,
    )
    .await;
    // The second image: another downloaded resource on the same file.
    let id = harness
        .core(async |app| Ok(app.archive().query(ArchiveQuery::default()).await?.items[0].id));
    with_store(harness.app.store_for_test(), |store| {
        let revision = store.document(id, None)?.revision_id;
        let resource =
            store.add_resource_for_test(id, revision, SECOND, "둘째.png", "attachment")?;
        store.resource_result(
            resource,
            "downloaded",
            Some("image/png"),
            Some(PNG.len() as u64),
            Some("resources/4e/test.png"),
            Some(PNG_SHA256),
            None,
        )?;
        Ok(())
    })
    .expect("the second image");
    // One image read may start; the next waits for the test.
    let permits = Arc::new(tokio::sync::Semaphore::new(1));
    let loads_done = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    cx.update(|cx| {
        cx.set_global(crate::reader::ImageReadGate {
            permits: permits.clone(),
            loads_done: loads_done.clone(),
        })
    });
    harness
        .until(cx, |window, _| {
            row_titles(window).iter().any(|t| t == NOTICES[0])
        })
        .await;
    harness.read(cx, |window, cx| {
        let target = row(window, NOTICES[0]);
        click_on(window, &target, cx);
    });
    let app = harness.app.clone();
    harness
        .until(cx, |window, _| {
            window.try_find("reader-loading").is_some()
                && app.calls_for_test(TestCall::ArchiveLocalImage) == 1
        })
        .await;
    // The harness must hold core's last reference when it finishes.
    drop(app);
    harness.press(cx, "escape");
    harness
        .until(cx, |window, _| window.try_find("reader-loading").is_none())
        .await;
    // The load may go on now, but nobody will see its images.
    permits.add_permits(2);
    harness
        .until(cx, |_, _| {
            loads_done.load(std::sync::atomic::Ordering::Relaxed) == 1
        })
        .await;
    assert_eq!(harness.app.calls_for_test(TestCall::ArchiveLocalImage), 1);
    cx.update(|cx| cx.remove_global::<crate::reader::ImageReadGate>());
    harness.finish(cx).await;
}

/// Waits until `done` holds, moving GPUI's clock a second at a time for the
/// reader's resource-job poll.
async fn ticking(
    harness: &Harness,
    cx: &mut TestAppContext,
    mut done: impl FnMut(&mut Window, &mut App) -> bool,
) {
    let window = harness.window;
    settle(cx, "the resource job did not end", |cx| {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            done(window, cx)
        })
        .expect("the main window is open")
    })
    .await;
}

#[gpui_kit::test]
async fn a_corrupt_image_stays_listed_offers_repair_and_reports_a_failed_retry(
    cx: &mut TestAppContext,
) {
    const BODY: &str =
        "<img data-resource-url=\"https://www.sogang.ac.kr/web/file/editor/test.png\">";
    let mut corrupt = PNG;
    corrupt[40] ^= 0xff;
    let corrupt: &'static [u8] = Box::leak(Box::new(corrupt));
    let harness = open_with_image(
        cx,
        &[extensions::NOTICES],
        Page::Inbox,
        BODY,
        Some(corrupt),
        false,
    )
    .await;
    open_row(&harness, cx, NOTICES[0]).await;
    let damaged = "저장된 자료가 손상되었습니다. 다시 내려받아 주세요.";
    harness
        .until(cx, |window, _| {
            window
                .find_all_by_role(Role::ListItem)
                .iter()
                .any(|row| row.label().is_some_and(|label| label.ends_with(damaged)))
        })
        .await;
    harness.read(cx, |window, cx| {
        // The image keeps its place as a named placeholder.
        assert!(shown(window, "이미지를 표시할 수 없습니다 · 본문.png"));
        assert!(window.try_find("reader-local-status").is_none());
        assert!(shown(window, "파일 다시 확인"));
        assert!(enabled(window, IMAGE_RETRY));
        click_in(window, "page", IMAGE_RETRY, cx);
    });
    // Archive requests stay offline here, so the repair fails.
    ticking(&harness, cx, |window, _| {
        window.try_find("reader-resource-result").is_some() && enabled(window, IMAGE_RETRY)
    })
    .await;
    harness.read(cx, |window, _| {
        let feedback = window.find("reader-resource-result");
        assert_eq!(feedback.role(), Some(Role::Status));
        // The job's own failure, not a claim that the file is back.
        assert_eq!(
            feedback.label(),
            Some("테스트에서는 네트워크를 쓰지 않습니다.")
        );
        let rows: Vec<String> = window
            .find_all_by_role(Role::ListItem)
            .iter()
            .filter_map(|row| row.label().map(str::to_owned))
            .collect();
        assert!(
            rows.iter()
                .any(|row| row.starts_with("본문.png, 파일 확인 필요") && row.ends_with(damaged)),
            "{rows:?}"
        );
        assert!(enabled(window, IMAGE_RETRY));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn turning_notices_off_keeps_saved_notices_and_disables_file_retries(
    cx: &mut TestAppContext,
) {
    let harness = open_with_image(
        cx,
        &[extensions::NOTICES, extensions::SAVED],
        Page::Settings(Pane::Extensions),
        "<p>보관된 한국어 본문</p>",
        None,
        true,
    )
    .await;
    let toggle = "서강대학교 공지 사용 설정";
    harness.until(cx, |window, _| enabled(window, toggle)).await;
    harness.read(cx, |window, cx| click_in(window, "page", toggle, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(toggle).checked() == Some(false)
                && window
                    .within("sidebar")
                    .try_find_by_label("받은 소식")
                    .is_none()
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "보관함", cx));
    open_row(&harness, cx, NOTICES[0]).await;
    harness
        .until(cx, |window, _| shown(window, IMAGE_RETRY))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(IMAGE_RETRY).disabled(), Some(true));
        assert!(window
            .try_find_by_label("공지 본문 · 넓은 표는 좌우로 이동할 수 있습니다")
            .is_some());
    });
    harness.finish(cx).await;
}

/// Stores `title` in a supported public board nobody subscribed to.
fn seed_unsubscribed(store: &Store, board: &str, title: &str) -> Result<(), String> {
    let other = store
        .sources()?
        .into_iter()
        .find(|source| {
            source.definition.supported
                && !source.subscribed
                && source.definition.id != board
                && source.definition.family != "cybercampus"
        })
        .ok_or("an unsubscribed public board")?
        .definition
        .id;
    store
        .upsert_article(&other, &notice(9, title), false)
        .map(drop)
}

#[gpui_kit::test]
async fn feed_pages_list_subscribed_boards_while_search_covers_the_archive(
    cx: &mut TestAppContext,
) {
    const ELSEWHERE: &str = "구독하지 않은 게시판 공지";
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Inbox,
            extensions: &[extensions::NOTICES, extensions::SEARCH],
            notices: &NOTICES[..2],
            seed: Some(&|store, board| seed_unsubscribed(store, board, ELSEWHERE)),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, open_search);
    harness
        .until(cx, |window, _| row_titles(window).len() == 3)
        .await;
    harness.read(cx, |window, _| {
        assert!(row_titles(window).iter().any(|title| title == ELSEWHERE));
    });
    harness.read(cx, |window, cx| open_page(window, "받은 소식", cx));
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.finish(cx).await;
}

/// Runs the window's two-second poll a few times.
async fn poll_a_while(harness: &Harness, cx: &mut TestAppContext) {
    for _ in 0..3 {
        cx.executor().advance_clock(Duration::from_secs(3));
        let answered = Instant::now() + Duration::from_millis(50);
        settle(cx, "", |_| Instant::now() > answered).await;
    }
    harness.read(cx, |_, _| ());
}

#[gpui_kit::test]
async fn the_feed_is_polled_only_while_the_notice_extension_is_on(cx: &mut TestAppContext) {
    let harness = Harness::open(cx, Start::default()).await;
    poll_a_while(&harness, cx).await;
    assert_eq!(harness.app.calls_for_test(TestCall::FeedStatus), 0);
    harness.read(cx, |window, _| {
        assert!(window.try_find("feed-banner").is_none());
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::NOTICES, true)
            .await
    });
    harness.reload(cx);
    poll_a_while(&harness, cx).await;
    assert!(harness.app.calls_for_test(TestCall::FeedStatus) > 0);
    harness.finish(cx).await;
}

/// Three notices in 학사, 장학 and 행사; the first two go to 휴지통.
fn seed_trash_categories(store: &Store, board: &str) -> Result<(), String> {
    let mut ids = Vec::new();
    for (index, title) in NOTICES.iter().enumerate() {
        let mut article = notice(index, title);
        match index {
            1 => article.category = Some("장학".into()),
            2 => article.category = Some("행사".into()),
            _ => {}
        }
        store.upsert_article(board, &article, false)?;
        ids.push(
            store
                .document_id(board, &article.external_id)?
                .ok_or("a seeded notice")?,
        );
    }
    store.trash_documents(&ids[..2])
}

#[gpui_kit::test]
async fn emptying_a_filtered_trash_names_everything_it_removes(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Trash,
            extensions: &[extensions::NOTICES],
            seed: Some(&seed_trash_categories),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| row_titles(window) == NOTICES[..2])
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", "말머리", cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label("말머리").expanded() == Some(true)
        })
        .await;
    // The 분류 select lists the categories of the notices in 휴지통 (장학,
    // 학사), not 행사 of the notice outside it; the first narrows the list to
    // one of the two.
    harness.press(cx, "down");
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| row_titles(window) == [NOTICES[1]])
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("말머리").value(), Some("장학"));
    });
    harness.read(cx, |window, cx| click(window, "휴지통 비우기", cx));
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(
            window.find("confirm-title").label(),
            Some("휴지통의 공지 2개를 영구 삭제할까요?")
        );
        // One announcement says the question, then what is lost.
        assert_eq!(
            window.find("confirm-announcement").value(),
            Some(
                "휴지통의 공지 2개를 영구 삭제할까요? 본문, 첨부 자료, AI 분류 결과가 이 기기에서 지워집니다. 학교 사이트에 남아 있어도 다시 받지 않습니다."
            )
        );
        window.click("cancel", cx);
    });
    harness.until_dialog_closed(cx).await;
    harness.read(cx, |window, _| {
        assert_eq!(row_titles(window), [NOTICES[1]]);
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn stored_attachment_needs_no_source_off_recovery_note(cx: &mut TestAppContext) {
    let harness = open_with_image(
        cx,
        &[extensions::NOTICES, extensions::SAVED],
        Page::Settings(Pane::Extensions),
        "<p>보관된 한국어 본문</p>",
        Some(&PNG),
        true,
    )
    .await;
    let toggle = "서강대학교 공지 사용 설정";
    harness.until(cx, |window, _| enabled(window, toggle)).await;
    harness.read(cx, |window, cx| click_in(window, "page", toggle, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(toggle).checked() == Some(false)
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "보관함", cx));
    open_row(&harness, cx, NOTICES[0]).await;
    harness
        .until(cx, |window, _| shown(window, "저장 폴더에서 보기"))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.find_all_by_role(Role::ListItem).iter().any(|row| row
            .label()
            .is_some_and(|label| label.starts_with("본문.png, "))));
        assert!(!shown(window, IMAGE_RETRY));
        assert!(window
            .try_find(
                "자료를 추가로 받으려면 설정 → 확장 기능에서 이 공지를 받는 기능을 켜 주세요."
            )
            .is_none());
    });
    harness.finish(cx).await;
}
