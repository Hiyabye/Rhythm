//! Opt-in audit screenshots (#742): every page, settings pane, setup step
//! and the states a person can meet, rendered by the real GPUI window over
//! synthetic profiles, for read-only UX audits. The README screenshots stay
//! with `screenshots`; this reuses its headless setup and profile.
//!
//! Each capture is `<NN>-<area>-<state>.png`, numbered by its place in
//! [`ORDER`] (app order), whatever profile it comes from. A capture whose
//! state never appears is skipped with a message, leaving its number free,
//! and the test fails at the end listing every skipped capture.

use super::{
    banners::restored_profile,
    mail::{naver, ADDRESS, REPORT},
    pages::seed_week,
    screenshots::{headless, seed_with, try_wait, ResetScreenshotTime, DAY, SCHOLARSHIP},
    studium::{common, detail, script, source_clock, COMMON, LOYOLA},
    *,
};
use crate::studium::{MiniReadPause, MiniView};
use gpui_kit::{
    point, px, size, Bounds, Entity, HeadlessAppContext, Pixels, Size, WindowBounds, WindowOptions,
};
use jiff::{
    tz::{Offset, TimeZone},
    ToSpan as _,
};
use rhythm_core::{
    app::TestCall, mail::fake::Login, storage::calendar::TodoInput, studium::model::RoomStatus,
};

/// Every capture, in app order; a capture's number is its place here.
const ORDER: &[&str] = &[
    // A populated profile with every extension on, 1280×800.
    "today",
    "inbox-all",
    "inbox-board",
    "search-empty-query",
    "search-results",
    "saved",
    "opportunities",
    "trash",
    "tasks",
    "mail-list",
    "mail-message",
    "calendar-month",
    "calendar-day-selected",
    "studium-result",
    "studium-seat-map",
    "studium-mini",
    "meals",
    "reader-long-table-attachments",
    "reader-found-dates",
    // Every settings pane, at 1280×800 and in a 1280×2400 window.
    "settings-extensions",
    "settings-extensions-tall",
    "settings-general",
    "settings-general-tall",
    "settings-boards",
    "settings-boards-tall",
    "settings-cybercampus",
    "settings-cybercampus-tall",
    "settings-mail",
    "settings-mail-tall",
    "settings-personalization",
    "settings-personalization-tall",
    "settings-ai",
    "settings-ai-tall",
    "settings-notifications",
    "settings-notifications-tall",
    "settings-agent",
    "settings-agent-tall",
    "settings-data",
    "settings-data-tall",
    // A fresh profile: each setup step, then each page empty.
    "setup-step-1",
    "setup-step-2",
    "setup-step-3",
    "setup-step-4",
    "setup-step-5",
    "setup-step-6",
    "setup-step-7",
    "setup-step-8",
    "setup-step-9",
    "empty-today",
    "empty-inbox",
    "empty-search",
    "empty-saved",
    "empty-opportunities",
    "empty-tasks",
    "empty-mail",
    "empty-calendar",
    "empty-studium",
    "empty-meals",
    // States.
    "state-hover-preview",
    "banner-update-available",
    "banner-restore-finished",
    "banner-shell-error",
    "banner-today-context-error",
    "state-inbox-list-error",
    "state-studium-mini-loading",
    // Variants.
    "dark-today",
    "dark-inbox",
    "dark-reader",
    "dark-settings-general",
    "narrow-today",
    "narrow-inbox",
    "narrow-reader",
    "narrow-calendar",
];

const WIDE: Size<Pixels> = Size {
    width: px(1280.),
    height: px(800.),
};
const TALL: Size<Pixels> = Size {
    width: px(1280.),
    height: px(2400.),
};
const NARROW: Size<Pixels> = Size {
    width: px(640.),
    height: px(800.),
};

const LONG: &str = "2026학년도 2학기 졸업프로젝트 최종 발표회 및 결과물 제출 안내";
const GUIDE: &str = "졸업프로젝트_발표회_안내.pdf";
const FORM: &str = "결과물_제출_양식.hwp";
const ACADEMIC_BOARD: &str = "sogang-academic";
/// The day of the saved scholarship notice's deadline (`seed_with` writes it
/// five days after `DAY`), which also holds the todo. The calendar shows
/// Cybercampus deadlines only while they are open by the system clock, so
/// the seeded tasks, due in October 2026, never appear there; a saved
/// notice's dates always do.
const DEADLINE_DAY: jiff::civil::Date = jiff::civil::date(2026, 10, 6);
const TODO: &str = "졸업프로젝트 팀 회의";

const PANES: [(Pane, &str); 10] = [
    (Pane::Extensions, "extensions"),
    (Pane::General, "general"),
    (Pane::Boards, "boards"),
    (Pane::Cybercampus, "cybercampus"),
    (Pane::Mail, "mail"),
    (Pane::Personalization, "personalization"),
    (Pane::Ai, "ai"),
    (Pane::Notifications, "notifications"),
    (Pane::Agent, "agent"),
    (Pane::Data, "data"),
];

#[test]
#[ignore = "opt-in audit screenshot generator requires macOS Metal"]
fn generate() {
    let Some(output) =
        std::env::var_os("RHYTHM_GPUI_AUDIT_SCREENSHOTS").filter(|out| !out.is_empty())
    else {
        eprintln!(
            "GPUI audit screenshots skipped. Set RHYTHM_GPUI_AUDIT_SCREENSHOTS to an output \
             directory (or 1 for target/gpui-audit-screenshots) to enable them."
        );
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
        root.join("target/gpui-audit-screenshots")
    } else {
        root.join(output)
    };
    std::fs::create_dir_all(&output).expect("the screenshot output directory");
    let mut shots = Shots {
        output,
        skipped: Vec::new(),
    };
    let _reset_clock = ResetScreenshotTime;

    // The fixed clock keeps the README profile's dates and ranking stable.
    crate::clock::SCREENSHOT_TIME.set(Some(now));
    populated(&mut shots);
    // Mail, seats and the menu come from core's real clock (a seat result
    // older than its limit is stale, the menu week is the current one), so
    // the window reads the same clock.
    crate::clock::SCREENSHOT_TIME.set(None);
    live(&mut shots);
    crate::clock::SCREENSHOT_TIME.set(Some(now));
    setup(&mut shots);
    empty(&mut shots);
    restore(&mut shots);
    // `cli` writes its launcher into the tests' own folder.
    let _ = std::fs::remove_dir_all(crate::cli::path_command::test_folder());

    assert!(
        shots.skipped.is_empty(),
        "{} audit captures were skipped:\n{}",
        shots.skipped.len(),
        shots.skipped.join("\n")
    );
}

/// Where captures go, and those that could not be made.
struct Shots {
    output: PathBuf,
    skipped: Vec<String>,
}

impl Shots {
    fn file(&self, name: &str) -> String {
        let index = ORDER
            .iter()
            .position(|entry| *entry == name)
            .unwrap_or_else(|| panic!("{name} is not listed in ORDER"));
        format!("{:02}-{name}.png", index + 1)
    }

    fn skip(&mut self, name: &str, why: &str) {
        let file = self.file(name);
        eprintln!("audit screenshot {file} skipped: {why}");
        self.skipped.push(format!("{file}: {why}"));
    }
}

fn all_extensions() -> Vec<&'static str> {
    extensions::BUILT_IN
        .iter()
        .map(|extension| extension.id)
        .collect()
}

/// One profile under its own headless app. The sidebar check runs before
/// every main-window capture, so the sidebar's counts have loaded.
struct Session {
    cx: HeadlessAppContext,
    backend: Backend,
    profile: Profile,
    sidebar: fn(&mut Window) -> bool,
}

impl Session {
    fn new(profile: Profile, backend: Backend, commands: shell::Commands) -> Self {
        let cx = headless(&backend, commands);
        Self {
            cx,
            backend,
            profile,
            sidebar: |_| true,
        }
    }

    fn core<T>(&self, call: impl AsyncFnOnce(&rhythm_core::app::App) -> Result<T, String>) -> T {
        self.backend
            .runtime
            .block_on(call(&self.backend.app))
            .expect("the core call succeeds")
    }

    /// Opens a main window on `page` at `size`, one device pixel per
    /// logical pixel.
    fn open(&mut self, page: Page, at: Size<Pixels>) -> (AnyWindowHandle, Entity<MainWindow>) {
        let opening = self.cx.update(|cx| window::open_for_screenshot(page, cx));
        self.cx.run_until_parked();
        let (handle, view) = ready(opening).expect("the screenshot window opens");
        self.resize(handle, at);
        (handle, view)
    }

    /// 받은 소식 scoped to one board, as its sidebar entry opens it, once
    /// the unscoped list has loaded.
    fn open_board(&mut self, board: &str) -> AnyWindowHandle {
        let (handle, view) = self.open(Page::Inbox, WIDE);
        self.until(handle, |window| rows(window).len() >= 6);
        self.cx.update(|cx| {
            view.update(cx, |view, cx| {
                view.navigate(Page::Inbox, board.into(), String::new(), cx)
            })
        });
        handle
    }

    /// The test platform applies a size through its resize callback, which
    /// a scale change runs with the window's current bounds.
    fn resize(&mut self, handle: AnyWindowHandle, at: Size<Pixels>) {
        self.cx
            .update_window(handle, |_, window, _| window.resize(at))
            .unwrap();
        self.cx.simulate_window_scale_factor_change(handle, 1.);
    }

    fn close(&mut self, handle: AnyWindowHandle) {
        let _ = self
            .cx
            .update_window(handle, |_, window, _| window.remove_window());
        self.cx.run_until_parked();
    }

    fn act(&mut self, handle: AnyWindowHandle, act: impl FnOnce(&mut Window, &mut App)) {
        self.cx
            .update_window(handle, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx);
            })
            .unwrap();
    }

    /// Moves the pointer off every control, so no hover highlight shows.
    fn park_pointer(&mut self, handle: AnyWindowHandle) {
        self.act(handle, |window, cx| {
            window.pointer_move(point(px(0.), px(0.)), None, cx)
        });
    }

    fn until(&mut self, handle: AnyWindowHandle, ready: impl FnMut(&mut Window) -> bool) -> bool {
        try_wait(&mut self.cx, handle, ready)
    }

    /// Lets core answers and timers of `ms` arrive without waiting for a
    /// state: for pages with no marker that says they are done.
    fn pause(&mut self, ms: u64) {
        for _ in 0..ms / 10 {
            self.cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(10));
            self.cx.advance_clock(Duration::from_millis(10));
        }
        self.cx.run_until_parked();
    }

    /// Captures a main window once `ready` and the sidebar hold.
    fn shot(
        &mut self,
        shots: &mut Shots,
        handle: AnyWindowHandle,
        name: &str,
        mut ready: impl FnMut(&mut Window) -> bool,
    ) -> bool {
        let sidebar = self.sidebar;
        self.capture(shots, handle, name, |window| {
            ready(window) && sidebar(window)
        })
    }

    /// Captures any window once `ready` holds; records a skip otherwise.
    fn capture(
        &mut self,
        shots: &mut Shots,
        handle: AnyWindowHandle,
        name: &str,
        ready: impl FnMut(&mut Window) -> bool,
    ) -> bool {
        if !self.until(handle, ready) {
            shots.skip(name, &format!("its state did not appear within {WAIT:?}"));
            return false;
        }
        // Core reads a page started alongside its marker, then entrances.
        self.pause(300);
        self.cx.advance_clock(Duration::from_millis(500));
        self.cx.run_until_parked();
        self.cx
            .update_window(handle, |_, window, cx| window.render_frame(cx))
            .unwrap();
        let image = match self.cx.capture_screenshot(handle) {
            Ok(image) => image,
            Err(error) => {
                shots.skip(name, &format!("Metal capture failed: {error:#}"));
                return false;
            }
        };
        let (width, height) = image.dimensions();
        let background = image.get_pixel(width - 1, height - 1);
        // A blank frame (nothing drawn) has no pixel far from the corner's.
        let contrasting = image
            .pixels()
            .filter(|pixel| {
                pixel.0[..3]
                    .iter()
                    .zip(&background.0[..3])
                    .any(|(channel, background)| channel.abs_diff(*background) >= 32)
            })
            .count();
        if contrasting < 1_000 {
            shots.skip(
                name,
                &format!("the frame is blank ({contrasting} contrasting pixels)"),
            );
            return false;
        }
        image
            .save(shots.output.join(shots.file(name)))
            .expect("the screenshot is written");
        true
    }

    /// Stops core as the app does at quit, then removes the profile.
    fn finish(self) {
        let Self {
            cx,
            backend,
            profile,
            ..
        } = self;
        drop(cx);
        backend.runtime.block_on(backend.app.shutdown());
        drop(backend);
        drop(profile);
    }
}

/// A page has drawn its title and no list or week is still loading.
fn page_ready(window: &mut Window) -> bool {
    title(window).is_some()
        && window.try_find("list-loading").is_none()
        && window.try_find("week-loading").is_none()
}

/// [`page_ready`] on `page` itself, not 오늘 after a redirect.
fn on_page(page: Page) -> impl FnMut(&mut Window) -> bool {
    move |window| page_ready(window) && title(window).as_deref() == Some(crate::nav::heading(page))
}

fn today_ready(window: &mut Window) -> bool {
    window.try_find("picks-heading").is_some()
        && window.try_find("week-heading").is_some()
        && window.try_find("week-loading").is_none()
}

fn reader_open(window: &mut Window, heading: &str) -> bool {
    window
        .try_find("reader-title")
        .is_some_and(|node| node.label() == Some(heading))
}

fn pane_ready(window: &mut Window) -> bool {
    window.try_find("settings-pane-title").is_some()
}

/// Clicks the notice row titled `heading` in the open list.
fn open_row(window: &mut Window, heading: &str, cx: &mut App) {
    let target = row(window, heading);
    click_on(window, &target, cx);
    window.pointer_move(point(px(0.), px(0.)), None, cx);
}

// --- The populated profile -------------------------------------------------

fn populated(shots: &mut Shots) {
    let extensions = all_extensions();
    let (profile, backend, commands) = test_profile(
        &Start {
            extensions: &extensions,
            updater: Some("9.9.9"),
            ..Start::default()
        },
        true,
    );
    let data = profile.0.join("data");
    with_store(backend.app.store_for_test(), |store| {
        seed_populated(store, &data)
    })
    .expect("the populated profile is seeded");
    let mut session = Session::new(profile, backend, commands);
    session.sidebar = |window| {
        window
            .within("sidebar")
            .try_find_by_label("과제·마감")
            .is_some_and(|entry| {
                entry
                    .description()
                    .is_some_and(|description| description.ends_with("남은 과제 4개"))
            })
    };

    pages(&mut session, shots);
    for (pane, name) in PANES {
        if pane == Pane::Mail {
            // Captured over the profile with an account (`live`).
            continue;
        }
        settings_pane(&mut session, shots, pane, name);
    }
    variants(&mut session, shots);
    failures(&mut session, shots);
    update_banner(&mut session, shots);
    session.finish();
}

/// The README profile plus a long notice with a table and attachments, two
/// trashed notices, another saved one and a todo.
fn seed_populated(store: &Store, data: &Path) -> Result<(), String> {
    let article = |index: usize, title: &str, days_before: i64, html: &str, text: &str| {
        let mut entry = notice(index, title);
        entry.published_at = (DAY - days_before.days()).to_string();
        entry.body_html = html.into();
        entry.body_text = text.into();
        entry.original = serde_json::json!({ "body": text }).to_string();
        entry
    };
    let long_text = [
        "2026학년도 2학기 졸업프로젝트 최종 발표회 일정과 결과물 제출 방법을 안내합니다.",
        "1. 발표 일정",
        "예선 발표: 2026년 10월 20일 14:00, AS관 302호",
        "본선 발표: 2026년 10월 27일 14:00, 정하상관 J117",
        "결과 발표: 2026년 11월 3일, 학과 홈페이지",
        "2. 제출 서류",
        "최종 보고서(PDF), 발표 자료, 시연 영상 링크",
        "결과물 제출 마감: 2026년 10월 16일 23:59",
        "3. 유의 사항",
        "팀별 발표 시간은 질의응답을 포함하여 15분입니다. 발표 순서는 제출 순서와 관계없이 학과에서 정하여 따로 안내합니다.",
        "제출한 결과물은 학과 졸업 요건 심사에 쓰이며, 기한이 지난 제출은 받지 않습니다. 첨부한 양식을 꼭 사용해 주세요.",
        "문의: 컴퓨터공학과 사무실(AS관 301호)",
    ]
    .join("\n");
    let long_html = concat!(
        "<p>2026학년도 2학기 졸업프로젝트 최종 발표회 일정과 결과물 제출 방법을 안내합니다.</p>",
        "<h3>1. 발표 일정</h3>",
        "<table><thead><tr><th>구분</th><th>일시</th><th>장소</th></tr></thead><tbody>",
        "<tr><td>예선 발표</td><td>2026년 10월 20일 14:00</td><td>AS관 302호</td></tr>",
        "<tr><td>본선 발표</td><td>2026년 10월 27일 14:00</td><td>정하상관 J117</td></tr>",
        "<tr><td>결과 발표</td><td>2026년 11월 3일</td><td>학과 홈페이지</td></tr>",
        "</tbody></table>",
        "<h3>2. 제출 서류</h3>",
        "<ul><li>최종 보고서(PDF)</li><li>발표 자료</li><li>시연 영상 링크</li></ul>",
        "<p><strong>결과물 제출 마감: 2026년 10월 16일 23:59</strong></p>",
        "<h3>3. 유의 사항</h3>",
        "<p>팀별 발표 시간은 질의응답을 포함하여 15분입니다. 발표 순서는 제출 순서와 관계없이 학과에서 정하여 따로 안내합니다.</p>",
        "<p>제출한 결과물은 학과 졸업 요건 심사에 쓰이며, 기한이 지난 제출은 받지 않습니다. 첨부한 양식을 꼭 사용해 주세요.</p>",
        "<p>문의: 컴퓨터공학과 사무실(AS관 301호)</p>",
    );
    let plain = |text: &str| format!("<p>{text}</p>");
    let trashed_one = "2025학년도 동계 방학 기숙사 입사 안내";
    let trashed_two = "학생식당 메뉴 변경 안내";
    let contest = "SW중심대학 공모전 결과 발표";
    let mut long = article(6, LONG, 1, long_html, &long_text);
    long.category = Some("학사".into());
    let ids = seed_with(
        store,
        vec![
            ("computing-academic", long, "학사"),
            (
                "eng-general",
                article(
                    7,
                    trashed_one,
                    40,
                    &plain("기숙사 입사 신청 방법을 안내합니다."),
                    "기숙사 입사 신청 방법을 안내합니다.",
                ),
                "생활·시설",
            ),
            (
                "eng-general",
                article(
                    8,
                    trashed_two,
                    45,
                    &plain("학생식당 메뉴가 바뀝니다."),
                    "학생식당 메뉴가 바뀝니다.",
                ),
                "생활·시설",
            ),
            (
                "computing-updates",
                article(
                    9,
                    contest,
                    3,
                    &plain("SW중심대학 공모전 수상팀을 발표합니다."),
                    "SW중심대학 공모전 수상팀을 발표합니다.",
                ),
                "공모전·대회",
            ),
        ],
    )?;
    let [long_id, trashed_one, trashed_two, contest] = ids[..] else {
        return Err("four extra notices".into());
    };

    let revision = store.document(long_id, None)?.revision_id;
    let guide = store.add_resource_for_test(
        long_id,
        revision,
        "https://www.sogang.ac.kr/files/guide.pdf",
        GUIDE,
        "attachment",
    )?;
    let path = "resources/aa/guide.pdf";
    std::fs::create_dir_all(data.join("resources/aa")).map_err(|error| error.to_string())?;
    std::fs::write(data.join(path), b"abc").map_err(|error| error.to_string())?;
    store.resource_result(
        guide,
        "downloaded",
        Some("application/pdf"),
        Some(3),
        Some(path),
        // SHA-256 of "abc".
        Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        None,
    )?;
    let form = store.add_resource_for_test(
        long_id,
        revision,
        "https://www.sogang.ac.kr/files/form.hwp",
        FORM,
        "attachment",
    )?;
    store.resource_result(
        form,
        "failed",
        None,
        None,
        None,
        None,
        Some("학교 사이트가 응답하지 않았습니다."),
    )?;

    store.set_document_state(contest, Some(true), Some(true))?;
    store.trash_documents(&[trashed_one, trashed_two])?;
    store
        .calendar_create_todo(&TodoInput {
            title: TODO.into(),
            day: DEADLINE_DAY.to_string(),
            time: Some("19:00".into()),
            memo: "발표 자료 초안 검토".into(),
            ..TodoInput::default()
        })
        .map(drop)
}

fn pages(session: &mut Session, shots: &mut Shots) {
    let (today, _) = session.open(Page::Today, WIDE);
    session.shot(shots, today, "today", today_ready);
    session.close(today);

    let (inbox, _) = session.open(Page::Inbox, WIDE);
    session.shot(shots, inbox, "inbox-all", |window| rows(window).len() >= 6);
    session.close(inbox);

    // The academic board holds three of the notices.
    let board = session.open_board(ACADEMIC_BOARD);
    session.shot(shots, board, "inbox-board", |window| {
        page_ready(window) && rows(window).len() == 3
    });
    session.close(board);

    let (search, _) = session.open(Page::Search, WIDE);
    if session.shot(shots, search, "search-empty-query", |window| {
        rows(window).len() >= 6
    }) {
        session.act(search, |window, cx| {
            click(window, "보관된 공지 검색", cx);
            window.input("장학", cx);
            window.press("enter", cx);
            window.blur(cx);
        });
        session.shot(shots, search, "search-results", |window| {
            let titles = row_titles(window);
            titles.len() < 6 && titles.iter().any(|title| title == SCHOLARSHIP)
        });
    } else {
        shots.skip("search-results", "the search page did not load");
    }
    session.close(search);

    for (page, name) in [
        (Page::Bookmark, "saved"),
        (Page::Opportunities, "opportunities"),
    ] {
        let (handle, _) = session.open(page, WIDE);
        let mut on_page = on_page(page);
        session.shot(shots, handle, name, |window| {
            on_page(window) && !rows(window).is_empty()
        });
        session.close(handle);
    }

    let (trash, _) = session.open(Page::Trash, WIDE);
    session.shot(shots, trash, "trash", on_page(Page::Trash));
    session.close(trash);

    let (tasks, _) = session.open(Page::Tasks, WIDE);
    session.shot(shots, tasks, "tasks", |window| {
        window.try_find("task-history").is_some()
    });
    session.close(tasks);

    calendar(
        session,
        shots,
        WIDE,
        "calendar-month",
        Some("calendar-day-selected"),
    );

    // The long notice is alone on its board's scope.
    let long = session.open_board("computing-academic");
    if session.until(long, |window| {
        row_titles(window).iter().any(|title| title == LONG)
    }) {
        session.act(long, |window, cx| open_row(window, LONG, cx));
        session.shot(shots, long, "reader-long-table-attachments", |window| {
            reader_open(window, LONG)
                && window
                    .find_all_by_role(Role::ListItem)
                    .iter()
                    .any(|item| item.label().is_some_and(|label| label.starts_with(GUIDE)))
        });
    } else {
        shots.skip(
            "reader-long-table-attachments",
            "the long notice was not listed",
        );
    }
    session.close(long);

    reader(session, shots, WIDE, "reader-found-dates", true);
}

/// The calendar on the fixed day, then (with `selected`) the next day,
/// which holds a task and a todo, and the hover card of its task.
fn calendar(
    session: &mut Session,
    shots: &mut Shots,
    at: Size<Pixels>,
    month: &str,
    selected: Option<&str>,
) {
    let (calendar, _) = session.open(Page::Calendar, at);
    let shown_month = if show_fixed_month(session, calendar) {
        let day = DAY.to_string();
        session.act(calendar, |window, cx| window.click(day.clone(), cx));
        session.park_pointer(calendar);
        session.shot(shots, calendar, month, |window| {
            window
                .try_find(day.clone())
                .is_some_and(|cell| cell.selected() == Some(true))
        })
    } else {
        shots.skip(month, "the calendar did not reach October 2026");
        false
    };
    if let Some(selected) = selected {
        if shown_month {
            let day = DEADLINE_DAY.to_string();
            session.act(calendar, |window, cx| window.click(day, cx));
            session.park_pointer(calendar);
            if session.shot(shots, calendar, selected, |window| {
                deadline_row(window).is_some() && todo_shown(window)
            }) {
                hover_preview(session, shots, calendar);
            } else {
                shots.skip("state-hover-preview", "the selected day did not show");
            }
        } else {
            shots.skip(selected, "the calendar did not load");
            shots.skip("state-hover-preview", "the calendar did not load");
        }
    }
    session.close(calendar);
}

/// The calendar opens on the real current month (it reads the system
/// clock, not the screenshot clock), so it is paged to the fixture's month
/// with its 이전 달 and 다음 달 buttons.
fn show_fixed_month(session: &mut Session, handle: AnyWindowHandle) -> bool {
    let wanted = format!("{}년 {}월", DAY.year(), DAY.month());
    let heading = |window: &mut Window| {
        window
            .try_find("calendar-month-heading")
            .and_then(|node| node.label().map(str::to_owned))
    };
    for _ in 0..36 {
        let mut shown = None;
        if !session.until(handle, |window| {
            shown = heading(window);
            shown.is_some()
        }) {
            return false;
        }
        let shown = shown.expect("the month heading");
        if shown == wanted {
            return true;
        }
        let month = |label: &str| {
            let (year, month) = label.strip_suffix('월')?.split_once("년 ")?;
            Some((year.parse::<i16>().ok()?, month.parse::<i8>().ok()?))
        };
        let Some(current) = month(&shown) else {
            return false;
        };
        let button = if current > (DAY.year(), DAY.month()) {
            "이전 달"
        } else {
            "다음 달"
        };
        session.act(handle, |window, cx| click(window, button, cx));
        session.park_pointer(handle);
        if !session.until(handle, |window| {
            heading(window).is_some_and(|label| label != shown)
        }) {
            return false;
        }
    }
    false
}

/// The todo's row in the day panel, named with its time first.
fn todo_shown(window: &mut Window) -> bool {
    window
        .find_all_by_role(Role::ListItem)
        .iter()
        .any(|row| row.label().is_some_and(|label| label.ends_with(TODO)))
}

/// The day panel's row of the saved scholarship notice's deadline,
/// labelled with its mark.
fn deadline_row(window: &mut Window) -> Option<ElementSnapshot> {
    let suffix = format!(" {SCHOLARSHIP}");
    window
        .within("page")
        .find_all_by_role(Role::Button)
        .into_iter()
        .find(|row| row.label().is_some_and(|label| label.ends_with(&suffix)))
}

fn hover_preview(session: &mut Session, shots: &mut Shots, handle: AnyWindowHandle) {
    session.act(handle, |window, cx| {
        if let Some(row) = deadline_row(window) {
            window.pointer_move(row.bounds().center(), None, cx);
        }
    });
    session.capture(shots, handle, "state-hover-preview", |window| {
        window
            .find_all("hover-preview")
            .first()
            .is_some_and(|card| card.visible())
    });
}

/// 받은 소식's dated scholarship notice in the reader (opening it marks it
/// read).
fn reader(session: &mut Session, shots: &mut Shots, at: Size<Pixels>, name: &str, dates: bool) {
    let (inbox, _) = session.open(Page::Inbox, at);
    if session.until(inbox, |window| {
        row_titles(window).iter().any(|title| title == SCHOLARSHIP)
    }) {
        session.act(inbox, |window, cx| open_row(window, SCHOLARSHIP, cx));
        session.shot(shots, inbox, name, |window| {
            reader_open(window, SCHOLARSHIP)
                && (!dates || window.try_find("공지 속 날짜").is_some())
        });
    } else {
        shots.skip(name, "the scholarship notice was not listed");
    }
    session.close(inbox);
}

/// A settings pane at the window's size, then in a tall window.
fn settings_pane(session: &mut Session, shots: &mut Shots, pane: Pane, name: &str) {
    for (at, file) in [
        (WIDE, format!("settings-{name}")),
        (TALL, format!("settings-{name}-tall")),
    ] {
        let (handle, _) = session.open(Page::Settings(pane), at);
        session.shot(shots, handle, &file, pane_ready);
        session.close(handle);
    }
}

fn variants(session: &mut Session, shots: &mut Shots) {
    session.cx.update(|cx| theme::set("dark".into(), cx));
    let (today, _) = session.open(Page::Today, WIDE);
    session.shot(shots, today, "dark-today", today_ready);
    session.close(today);
    let (inbox, _) = session.open(Page::Inbox, WIDE);
    session.shot(shots, inbox, "dark-inbox", |window| rows(window).len() >= 6);
    session.close(inbox);
    reader(session, shots, WIDE, "dark-reader", false);
    let (general, _) = session.open(Page::Settings(Pane::General), WIDE);
    session.shot(shots, general, "dark-settings-general", pane_ready);
    session.close(general);
    session.cx.update(|cx| theme::set("light".into(), cx));

    let (today, _) = session.open(Page::Today, NARROW);
    session.shot(shots, today, "narrow-today", today_ready);
    session.close(today);
    let (inbox, _) = session.open(Page::Inbox, NARROW);
    session.shot(shots, inbox, "narrow-inbox", |window| {
        rows(window).len() >= 6
    });
    session.close(inbox);
    reader(session, shots, NARROW, "narrow-reader", false);
    calendar(session, shots, NARROW, "narrow-calendar", None);
}

fn failures(session: &mut Session, shots: &mut Shots) {
    // A list whose read fails says so in place of its rows.
    session.backend.app.fail_for_test(
        TestCall::ArchiveQuery,
        Some("로컬 검색을 완료하지 못했습니다."),
    );
    let (inbox, _) = session.open(Page::Inbox, WIDE);
    session.capture(shots, inbox, "state-inbox-list-error", |window| {
        window.try_find("list-error").is_some()
    });
    session.close(inbox);
    session
        .backend
        .app
        .fail_for_test(TestCall::ArchiveQuery, None);

    // Maintenance (a backup, restore or update) refuses the first snapshot.
    let maintenance = session.core(async |app| app.exclusive_maintenance().await);
    let (today, _) = session.open(Page::Today, WIDE);
    session.capture(shots, today, "banner-shell-error", |window| {
        window.try_find("shell-error").is_some()
    });
    session.close(today);
    drop(maintenance);

    // Then the status poll of a loaded 오늘.
    let (today, _) = session.open(Page::Today, WIDE);
    if session.until(today, today_ready) {
        let maintenance = session.core(async |app| app.exclusive_maintenance().await);
        session.capture(shots, today, "banner-today-context-error", |window| {
            window.try_find("today-context-error").is_some()
        });
        drop(maintenance);
    } else {
        shots.skip("banner-today-context-error", "오늘 did not load");
    }
    session.close(today);
}

/// Last, as the announcement outlives the window: the signed fixture
/// manifest offers 9.9.9.
fn update_banner(session: &mut Session, shots: &mut Shots) {
    let info = session.core(async |app| app.updater().check().await);
    session.cx.run_until_parked();
    let Some(info) = info else {
        shots.skip(
            "banner-update-available",
            "the fixture manifest offered no update",
        );
        return;
    };
    session
        .cx
        .update(|cx| window::set_update_announcement(Some(info), cx));
    let (today, _) = session.open(Page::Today, WIDE);
    session.shot(shots, today, "banner-update-available", |window| {
        window.try_find("update-banner").is_some()
    });
    session.close(today);
    session
        .cx
        .update(|cx| window::set_update_announcement(None, cx));
}

// --- Mail, seats and the menu ----------------------------------------------

fn live(shots: &mut Shots) {
    let extensions = all_extensions();
    let time = source_clock();
    let (network, _) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[12, 13, 40, 84], &time)), None),
    ]);
    let (connector, _) = naver(Login::Accept).connector();
    let seed = |store: &Store, board: &str| {
        seed_week(store, board)?;
        store
            .studium_save_preferences(&["5".to_owned()], "5")
            .map(drop)
    };
    let (profile, backend, commands) = test_profile(
        &Start {
            extensions: &extensions,
            network: Some(network.with_mail(connector)),
            seed: Some(&seed),
            ..Start::default()
        },
        true,
    );
    let mut session = Session::new(profile, backend, commands);
    session.core(async |app| app.mail().add_account("naver", ADDRESS, "app-pw").await);
    session.core(async |app| app.mail().sync(None).await);
    session.core(async |app| app.studium().start().await);
    let limit = Instant::now() + WAIT;
    let checked = loop {
        let snapshot = session.core(async |app| app.studium().snapshot().await);
        if !snapshot.running {
            break snapshot
                .results
                .first()
                .is_some_and(|result| result.status == RoomStatus::Ready);
        }
        if Instant::now() >= limit {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let (mail, _) = session.open(Page::Mail, WIDE);
    if session.shot(shots, mail, "mail-list", |window| {
        row_titles(window).len() == 4
    }) {
        session.act(mail, |window, cx| open_row(window, REPORT, cx));
        session.shot(shots, mail, "mail-message", |window| {
            window.try_find("mail-subject").is_some()
        });
    } else {
        shots.skip("mail-message", "the mail list did not load");
    }
    session.close(mail);
    settings_pane(&mut session, shots, Pane::Mail, "mail");

    if checked {
        let (studium, _) = session.open(Page::Studium, WIDE);
        session.shot(shots, studium, "studium-result", |window| {
            enabled(window, "좌석 배치도 열기")
        });
        session.close(studium);
        // Tall enough to show the map below the page's controls.
        let (studium, _) = session.open(
            Page::Studium,
            Size {
                width: px(1280.),
                height: px(2000.),
            },
        );
        if session.until(studium, |window| enabled(window, "좌석 배치도 열기")) {
            session.act(studium, |window, cx| {
                click_in(window, "page", "좌석 배치도 열기", cx)
            });
            session.park_pointer(studium);
            session.shot(shots, studium, "studium-seat-map", |window| {
                window
                    .try_find("studium-map-viewport")
                    .is_some_and(|viewport| viewport.visible())
            });
        } else {
            shots.skip("studium-seat-map", "the seat result did not show");
        }
        session.close(studium);
    } else {
        for name in ["studium-result", "studium-seat-map"] {
            shots.skip(name, "the scripted seat check did not finish ready");
        }
    }

    let mini = open_mini(&mut session);
    session.capture(shots, mini, "studium-mini", |window| {
        enabled(window, "지금 확인") && window.try_find("mini-current-state").is_some()
    });
    session.close(mini);
    // A mini window whose first read is held shows its loading state.
    let (captured, _captured) = tokio::sync::oneshot::channel();
    let (release, held) = tokio::sync::oneshot::channel();
    session.cx.update(|cx| {
        cx.set_global(MiniReadPause {
            captured,
            release: held,
        })
    });
    let mini = open_mini(&mut session);
    session.pause(200);
    session.capture(shots, mini, "state-studium-mini-loading", |_| true);
    drop(release);
    session.close(mini);

    let (meals, _) = session.open(Page::Meals, WIDE);
    session.shot(shots, meals, "meals", |window| {
        window.try_find("meal-days").is_some()
    });
    session.close(meals);
    session.finish();
}

fn open_mini(session: &mut Session) -> AnyWindowHandle {
    let opening = session.cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds {
                    origin: Default::default(),
                    size: size(px(360.), px(480.)),
                })),
                focus: false,
                show: false,
                ..Default::default()
            },
            cx,
            |window, cx| cx.new(|cx| MiniView::new(window, cx)),
        )
    });
    session.cx.run_until_parked();
    let (handle, _) = ready(opening).expect("the mini window opens");
    session.cx.simulate_window_scale_factor_change(handle, 1.);
    handle
}

// --- A fresh profile -------------------------------------------------------

/// Setup with every extension that adds a step already on, so each step
/// shows; 다음 walks through them.
fn setup(shots: &mut Shots) {
    let (profile, backend, commands) = test_profile(
        &Start {
            extensions: &[
                extensions::NOTICES,
                extensions::CYBERCAMPUS,
                extensions::RECOMMENDATIONS,
                extensions::AI,
                extensions::PROACTIVE,
            ],
            ..Start::default()
        },
        false,
    );
    let mut session = Session::new(profile, backend, commands);
    let (handle, _) = session.open(Page::Today, WIDE);
    let heading = |window: &mut Window| {
        window
            .try_find("setup-title")
            .and_then(|node| node.label().map(str::to_owned))
    };
    let mut step = 1;
    let mut previous = None::<String>;
    loop {
        let name = format!("setup-step-{step}");
        if !ORDER.contains(&name.as_str()) {
            shots.skipped.push(format!(
                "setup has more steps than ORDER lists ({})",
                previous.unwrap_or_default()
            ));
            break;
        }
        let before = previous.clone();
        if !session.capture(shots, handle, &name, |window| {
            heading(window).is_some_and(|label| Some(&label) != before.as_ref())
        }) {
            break;
        }
        let mut last = false;
        session.act(handle, |window, cx| {
            previous = heading(window);
            last = !shown(window, "다음");
            if !last {
                click_in(window, "setup-flow", "다음", cx);
                window.pointer_move(point(px(0.), px(0.)), None, cx);
            }
        });
        if last {
            break;
        }
        step += 1;
    }
    session.close(handle);
    session.finish();
}

/// Every extension on, no data: each page's empty state.
fn empty(shots: &mut Shots) {
    let extensions = all_extensions();
    let (profile, backend, commands) = test_profile(
        &Start {
            extensions: &extensions,
            ..Start::default()
        },
        true,
    );
    let mut session = Session::new(profile, backend, commands);
    for (page, name) in [
        (Page::Today, "empty-today"),
        (Page::Inbox, "empty-inbox"),
        (Page::Search, "empty-search"),
        (Page::Bookmark, "empty-saved"),
        (Page::Opportunities, "empty-opportunities"),
        (Page::Tasks, "empty-tasks"),
        (Page::Mail, "empty-mail"),
        (Page::Calendar, "empty-calendar"),
        (Page::Studium, "empty-studium"),
        (Page::Meals, "empty-meals"),
    ] {
        let (handle, _) = session.open(page, WIDE);
        session.shot(shots, handle, name, on_page(page));
        session.close(handle);
    }
    session.finish();
}

/// A restore staged by a separate process and finished at this launch.
fn restore(shots: &mut Shots) {
    let (profile, backend, commands) = restored_profile(false, true, &[extensions::NOTICES]);
    let mut session = Session::new(profile, backend, commands);
    let (today, _) = session.open(Page::Today, WIDE);
    session.shot(shots, today, "banner-restore-finished", |window| {
        window.try_find("restore-banner").is_some()
    });
    session.close(today);
    session.finish();
}
