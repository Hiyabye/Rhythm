//! Headless Studium flows over real core state and a scripted seat server.

use super::*;
use crate::studium::{mini, worker::Views, MiniReadPause, MiniView};
use gpui_kit::{px, size, Bounds, Entity, WindowBounds, WindowOptions};
use jiff::{SignedDuration, Timestamp};
use rhythm_core::{
    app::StudiumViews,
    archive::network::{Access, Fetch, FetchError},
    shell::Event,
    studium::{model::RoomStatus, rooms},
};
use std::{
    collections::VecDeque,
    sync::{atomic::AtomicBool, Mutex},
};
use tokio::sync::Semaphore;

pub(super) const COMMON: &str = "/SEAT/domian5.asp";
pub(super) const LOYOLA: &str = "/SEAT/roomview5.asp?room_no=5";
const K: &str = "/SEAT/roomview5.asp?room_no=6";
const PA: &str = "/SEAT/roomview5.asp?room_no=11";
const START: &str = "지금 확인";
const CANCEL: &str = "확인 취소";
fn automatic_on(window: &Window) -> bool {
    window
        .try_find("studium-automatic-switch")
        .is_some_and(|switch| switch.checked() == Some(true))
}

fn click_id(window: &mut Window, id: &'static str, cx: &mut App) {
    let target = window.find(id);
    click_on(window, &target, cx);
}

pub(super) struct Gate {
    entered: AtomicBool,
    release: Semaphore,
}

impl Gate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            entered: AtomicBool::new(false),
            release: Semaphore::new(0),
        })
    }

    fn entered(&self) -> bool {
        self.entered.load(Ordering::Relaxed)
    }

    fn release(&self) {
        self.release.add_permits(1);
    }
}

pub(super) type Reply = Result<String, FetchError>;
pub(super) type Step = (&'static str, Reply, Option<Arc<Gate>>);

pub(super) fn script(
    steps: impl IntoIterator<Item = Step>,
) -> (TestNetwork, Arc<Mutex<Vec<String>>>) {
    let steps = Arc::new(Mutex::new(steps.into_iter().collect::<VecDeque<_>>()));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let network = TestNetwork::new({
        let requests = requests.clone();
        move |request| {
            assert!(matches!(request.access, Access::Studium));
            let route = match request.url.query() {
                Some(query) => format!("{}?{query}", request.url.path()),
                None => request.url.path().to_owned(),
            };
            requests.lock().unwrap().push(route.clone());
            if route == "/robots.txt" {
                return Box::pin(async { Ok(body("User-agent: *\nAllow: /\n", "text/plain")) });
            }
            let step = steps.lock().unwrap().pop_front();
            Box::pin(async move {
                let Some((expected, reply, gate)) = step else {
                    panic!("unexpected seat request {route}");
                };
                assert_eq!(route, expected);
                if let Some(gate) = gate {
                    gate.entered.store(true, Ordering::Relaxed);
                    gate.release.acquire().await.unwrap().forget();
                }
                reply.map(|html| body(&html, "text/html"))
            })
        }
    });
    (network, requests)
}

fn body(html: &str, mime: &str) -> Fetch {
    Fetch::Body {
        bytes: html.as_bytes().to_vec(),
        etag: None,
        last_modified: None,
        mime: Some(mime.into()),
    }
}

pub(super) fn source_clock() -> String {
    source_clock_before(SignedDuration::ZERO)
}

/// The seat server's time line for `age` before now, in whole seconds.
fn source_clock_before(age: SignedDuration) -> String {
    crate::clock::KST
        .to_datetime(Timestamp::now() - age)
        .strftime("%Y-%m-%d %p %-I:%M:%S 현재")
        .to_string()
        .replace("AM", "오전")
        .replace("PM", "오후")
}

pub(super) fn common(time: &str) -> String {
    let rows = rooms::all()
        .into_iter()
        .map(|room| {
            format!(
                "<tr><td>1</td><td><a href=\"roomview5.asp?room_no={}\">{}</a></td><td>{}</td><td>{}</td><td>2</td></tr>",
                room.id,
                room.name,
                room.capacity,
                room.capacity - 2
            )
        })
        .collect::<String>();
    format!("<table><tr><td>{time}</td></tr><tr><th>순번</th><th>열람실명</th><th>전체 좌석수</th><th>사용 좌석수</th><th>잔여 좌석수</th></tr>{rows}</table>")
}

pub(super) fn detail(id: &str, empty: &[u32], time: &str) -> String {
    let room = rooms::get(id).unwrap();
    let seats = (1..=room.capacity)
        .map(|number| {
            let color = if empty.contains(&number) { "gray" } else { "red" };
            let (x, y) = (100 + ((number - 1) % 17) * 75, 100 + ((number - 1) / 17) * 90);
            format!("<div id=\"Layer{number}\" style=\"position:absolute;left:{x}px;top:{y}px\"><table><tr><td bgcolor=\"{color}\">{number}</td></tr></table></div>")
        })
        .collect::<String>();
    format!(
        "<table><tr><td>{}</td><td>총 좌석수 : {}</td><td>사용 좌석수 : {}</td><td>잔여 좌석수 : {}</td><td>{time}</td></tr></table><table><tr><td bgcolor=\"red\">사용중</td><td bgcolor=\"gray\">미사용</td></tr></table>{seats}",
        room.name,
        room.capacity,
        room.capacity as usize - empty.len(),
        empty.len()
    )
}

async fn open(cx: &mut TestAppContext, room_ids: &[&str], network: TestNetwork) -> Harness {
    let room_ids = room_ids
        .iter()
        .map(|id| (*id).to_owned())
        .collect::<Vec<_>>();
    let seed = |store: &Store, _: &str| {
        store.studium_save_preferences(&room_ids, &room_ids[0])?;
        Ok(())
    };
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Studium,
            extensions: &[extensions::STUDIUM],
            network: Some(network),
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness.until(cx, |window, _| enabled(window, START)).await;
    harness.read(cx, |window, _| window.activate_window());
    harness
}

fn display_views(harness: &Harness, cx: &mut TestAppContext) -> Arc<Views> {
    cx.update(|cx| {
        Views::new(
            harness.app.studium_view_parts(),
            harness.runtime.handle().clone(),
            cx,
        )
    })
}

fn start_display_worker(harness: &Harness, cx: &mut TestAppContext) -> Arc<Views> {
    let views = display_views(harness, cx);
    views.clone().start().expect("the display worker starts");
    views
}

fn stop_display_worker(harness: &Harness, cx: &mut TestAppContext, views: Arc<Views>) {
    harness.runtime.block_on(views.shutdown());
    drop(cx.update(|cx| cx.remove_global::<mini::Owner>()));
}

fn status(window: &Window, id: &'static str, label: &str) -> bool {
    window
        .try_find(id)
        .is_some_and(|node| node.role() == Some(Role::Status) && node.label() == Some(label))
}

fn tab_to(window: &mut Window, label: &str, cx: &mut App) {
    for _ in 0..40 {
        window.render_frame(cx);
        if focused(window.find_by_label(label)) {
            return;
        }
        window.press("tab", cx);
    }
    panic!("Tab did not reach {label}");
}

#[gpui_kit::test]
async fn automatic_start_checks_now_and_waits_across_navigation(cx: &mut TestAppContext) {
    let time = source_clock();
    let gate = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), Some(gate.clone())),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    let views = start_display_worker(&harness, cx);
    assert!(requests.lock().unwrap().is_empty());
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness
        .until(cx, |window, _| {
            gate.entered() && automatic_on(window) && enabled(window, CANCEL)
        })
        .await;
    gate.release();
    let waiting = |window: &mut Window, _: &mut App| {
        automatic_on(window)
            && window
                .try_find("studium-automatic-status")
                .is_some_and(|node| {
                    node.label()
                        .is_some_and(|label| label.starts_with("5분마다 · 다음 확인 "))
                })
    };
    harness.until(cx, waiting).await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness
        .until(cx, |window, _| title(window).as_deref() == Some("오늘"))
        .await;
    harness.read(cx, |window, cx| open_page(window, "열람실", cx));
    settle(
        cx,
        "the waiting label is shown after reopening Studium",
        |cx| harness.read(cx, waiting),
    )
    .await;
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness.until(cx, |window, _| !automatic_on(window)).await;
    let snapshot = harness.core(async |app| app.studium().snapshot().await);
    assert!(!snapshot.automatic.active);
    assert_eq!(snapshot.results[0].status, RoomStatus::Ready);
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);
    stop_display_worker(&harness, cx, views);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn automatic_adopts_manual_work_but_only_cancels_its_own_cycle(cx: &mut TestAppContext) {
    let time = source_clock();
    let manual = Gate::new();
    let automatic = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), Some(manual.clone())),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (COMMON, Ok(common(&time)), Some(automatic.clone())),
    ]);
    let harness = open(cx, &["5"], network).await;
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| manual.entered() && enabled(window, CANCEL))
        .await;
    let job = harness
        .core(async |app| app.studium().snapshot().await)
        .job_id;
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness.until(cx, |window, _| automatic_on(window)).await;
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness
        .until(cx, |window, _| {
            !automatic_on(window)
                && window.find("studium-automatic-switch").disabled() != Some(true)
        })
        .await;
    let after_pause = harness.core(async |app| app.studium().snapshot().await);
    assert!(after_pause.running);
    assert_eq!(after_pause.job_id, job);
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON]);
    manual.release();
    harness.until(cx, |window, _| enabled(window, START)).await;

    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness
        .until(cx, |window, _| automatic.entered() && automatic_on(window))
        .await;
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness
        .until(cx, |window, _| {
            enabled(window, START) && !automatic_on(window)
        })
        .await;
    let stopped = harness.core(async |app| app.studium().snapshot().await);
    assert!(!stopped.running);
    assert_eq!(stopped.results[0].status, RoomStatus::Cancelled);
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, "/robots.txt", COMMON]
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn server_refusal_leaves_automatic_off_on_reopen(cx: &mut TestAppContext) {
    let (network, requests) =
        script([(COMMON, Err(FetchError::http(429, "요청 제한".into())), None)]);
    let harness = open(cx, &["5"], network).await;
    let views = start_display_worker(&harness, cx);
    harness.read(cx, |window, cx| {
        click_id(window, "studium-automatic-switch", cx)
    });
    harness
        .until(cx, |window, _| {
            status(
                window,
                "studium-automatic-status",
                "자동 확인이 중단되었습니다.",
            ) && !automatic_on(window)
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.read(cx, |window, cx| open_page(window, "열람실", cx));
    harness
        .until(cx, |window, _| {
            status(
                window,
                "studium-automatic-status",
                "자동 확인이 중단되었습니다.",
            ) && !automatic_on(window)
        })
        .await;
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON]);
    assert!(
        !harness
            .core(async |app| app.studium().snapshot().await)
            .automatic
            .active
    );
    stop_display_worker(&harness, cx, views);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn keyboard_cancel_keeps_completed_rooms_and_returns_focus(cx: &mut TestAppContext) {
    let time = source_clock();
    let gate = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[], &time)), None),
        (K, Ok(detail("6", &[8], &time)), Some(gate.clone())),
    ]);
    let harness = open(cx, &["5", "6", "11"], network).await;
    harness.read(cx, |window, cx| tab_to(window, START, cx));
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| gate.entered() && enabled(window, CANCEL))
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label(CANCEL)))
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            enabled(window, START) && !shown(window, CANCEL)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label(START)))
    });
    let snapshot = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(
        snapshot
            .results
            .iter()
            .map(|row| row.status)
            .collect::<Vec<_>>(),
        [
            RoomStatus::Ready,
            RoomStatus::Cancelled,
            RoomStatus::Cancelled
        ]
    );
    assert_eq!(
        snapshot.results[0].result.as_ref().unwrap().seat_numbers,
        Some(vec![])
    );
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, K]
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn repeat_alerts_refresh_the_same_room_without_starting_a_lookup(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = open(cx, &["5", "6"], network).await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    const SEARCH: &str = "빈 좌석 번호 검색";
    harness.core(async |app| app.studium().set_view_room("6").await);
    cx.update(|cx| window::apply_event(Event::StudiumClicked("6".into()), cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("studium-room-title")
                .and_then(|title| title.label().map(str::to_owned))
                .is_some_and(|label| label == "K관 열람실")
        })
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", SEARCH, cx);
        window.input("84", cx);
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label(SEARCH).value() == Some("84")
        })
        .await;

    cx.update(|cx| window::apply_event(Event::StudiumClicked("6".into()), cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(SEARCH).value() == Some("")
        })
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label(SEARCH).value(),
            Some(""),
            "a repeated same-room alert clears the populated search"
        );
    });
    assert!(requests.lock().unwrap().is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn lookup_reports_zero_counts_and_failure_in_one_status(cx: &mut TestAppContext) {
    let time = source_clock();
    let gate = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), Some(gate.clone())),
        (LOYOLA, Ok(detail("5", &[], &time)), None),
        (K, Err("좌석 번호 확인 실패".into()), None),
        (PA, Err(FetchError::http(403, "접근 거절".into())), None),
    ]);
    let harness = open(cx, &["5", "6", "11"], network).await;
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| {
            gate.entered()
                && status(
                    window,
                    "studium-cycle-status",
                    "선택한 열람실을 확인하고 있습니다.",
                )
        })
        .await;
    gate.release();
    harness
        .until(cx, |window, _| {
            enabled(window, START)
                && status(
                    window,
                    "studium-cycle-status",
                    "열람실 확인이 끝났습니다. 수와 번호 확인 1곳, 수만 확인 1곳, 확인 실패 1곳.",
                )
        })
        .await;
    let snapshot = harness.core(async |app| app.studium().snapshot().await);
    assert_eq!(
        snapshot.results[0].result.as_ref().unwrap().seat_numbers,
        Some(vec![])
    );
    assert_eq!(snapshot.results[1].result.as_ref().unwrap().remaining, 2);
    assert_eq!(
        snapshot.results[1].result.as_ref().unwrap().seat_numbers,
        None
    );
    assert!(snapshot.results[2].result.is_none());
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, K, PA]
    );
    harness.finish(cx).await;
}

fn read_mini<R>(
    cx: &mut TestAppContext,
    handle: AnyWindowHandle,
    check: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        check(window, cx)
    })
    .expect("the mini window is open")
}

async fn open_owned_mini(harness: &Harness, cx: &mut TestAppContext) -> AnyWindowHandle {
    harness.read(cx, |window, cx| {
        click_in(window, "page", "미니 창 열기", cx)
    });
    let mut handle = None;
    settle(cx, "the mini window opened", |cx| {
        handle = cx.update(|cx| {
            cx.windows()
                .into_iter()
                .find(|window| *window != harness.window)
        });
        handle.is_some()
    })
    .await;
    handle.unwrap()
}

#[gpui_kit::test]
async fn a_mini_window_closed_before_it_is_built_cancels_its_open(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = open(cx, &["5"], network).await;
    let views = display_views(&harness, cx);
    let opening = cx.update(mini::open_and_close_before_build);
    cx.run_until_parked();
    assert_eq!(
        ready(opening),
        Err("미니 창 요청이 취소되었습니다.".to_string())
    );
    assert_eq!(cx.update(|cx| cx.windows()), [harness.window]);

    // Nothing of the cancelled open is left behind: the next open works.
    let mini = open_owned_mini(&harness, cx).await;
    cx.update(mini::close_current);
    settle(cx, "the mini was closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    assert!(requests.lock().unwrap().is_empty());
    stop_display_worker(&harness, cx, views);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn mini_keyboard_uses_the_shared_job_and_closing_leaves_it_running(cx: &mut TestAppContext) {
    let time = source_clock();
    let first = Gate::new();
    let second = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), Some(first.clone())),
        (COMMON, Ok(common(&time)), Some(second.clone())),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    display_views(&harness, cx);
    let mini = open_owned_mini(&harness, cx).await;
    settle(cx, "the mini window shows the lookup action", |cx| {
        read_mini(cx, mini, |window, _| enabled(window, START))
    })
    .await;
    assert!(requests.lock().unwrap().is_empty());

    read_mini(cx, mini, |window, cx| {
        window.activate_window();
        tab_to(window, START, cx);
        window.press("enter", cx);
    });
    settle(cx, "mini started the shared check", |cx| {
        read_mini(cx, mini, |window, _| {
            first.entered() && enabled(window, CANCEL)
        })
    })
    .await;
    read_mini(cx, mini, |window, cx| {
        assert!(focused(window.find_by_label(CANCEL)));
        window.press("enter", cx);
    });
    settle(cx, "mini cancelled the shared check", |cx| {
        read_mini(cx, mini, |window, _| {
            enabled(window, START) && !shown(window, CANCEL)
        })
    })
    .await;
    assert_eq!(
        harness
            .core(async |app| app.studium().snapshot().await)
            .results[0]
            .status,
        RoomStatus::Cancelled
    );
    read_mini(cx, mini, |window, cx| {
        assert!(focused(window.find_by_label(START)));
        window.press("enter", cx);
    });
    settle(cx, "mini started another check", |cx| {
        read_mini(cx, mini, |window, _| {
            second.entered() && enabled(window, CANCEL)
        })
    })
    .await;
    let job = harness
        .core(async |app| app.studium().snapshot().await)
        .job_id;
    // The window's own close button is the only way to close it.
    cx.update_window(mini, |_, window, cx| crate::window::close(window, cx))
        .unwrap();
    settle(cx, "the mini window closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    let after_close = harness.core(async |app| app.studium().snapshot().await);
    assert!(after_close.running);
    assert_eq!(after_close.job_id, job);
    second.release();
    settle(cx, "the shared check completed after mini closed", |_| {
        !harness
            .core(async |app| app.studium().snapshot().await)
            .running
    })
    .await;
    assert_eq!(
        harness
            .core(async |app| app.studium().snapshot().await)
            .results[0]
            .status,
        RoomStatus::Ready
    );
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, "/robots.txt", COMMON, LOYOLA]
    );
    drop(cx.update(|cx| cx.remove_global::<mini::Owner>()));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn starting_a_new_cycle_removes_the_old_map_and_restores_room_focus(cx: &mut TestAppContext) {
    let time = source_clock();
    let gate = Gate::new();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (COMMON, Ok(common(&time)), Some(gate.clone())),
    ]);
    let harness = open(cx, &["5"], network).await;
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| enabled(window, "좌석 배치도 열기"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "좌석 배치도 열기", cx)
    });
    harness.read(cx, |window, cx| {
        tab_to(window, "로욜라 인벤툼 II 좌석 배치도 · 방향키로 이동", cx)
    });
    harness.core(async |app| app.studium().save_favorites("5", &[42]).await);
    cx.update(window::refresh_studium);
    settle(cx, "the page reflected the saved favorites", |cx| {
        harness.read(cx, |window, _| {
            window
                .try_find("studium-map-viewport")
                .is_some_and(|viewport| viewport.focused() == Some(true))
        })
    })
    .await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find("studium-map-viewport")));
        assert_eq!(window.find("studium-map-toggle").expanded(), Some(true));
    });
    harness.core(async |app| app.studium().start().await);
    cx.update(window::refresh_studium);
    harness
        .until(cx, |window, _| gate.entered() && enabled(window, CANCEL))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("studium-map-viewport").is_none());
        assert!(focused(window.find("studium-room-title")));
    });
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, "/robots.txt", COMMON]
    );
    harness.finish(cx).await;
}

fn open_mini_view(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<MiniView>) {
    open_mini_view_with(cx, |_, _| {})
}

/// Opens only the mini view and runs `built` on it in the turn that built
/// it, before anything the view started can reach the UI.
fn open_mini_view_with(
    cx: &mut TestAppContext,
    built: impl FnOnce(&Entity<MiniView>, &mut App) + 'static,
) -> (AnyWindowHandle, Entity<MiniView>) {
    let opening = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(360.), px(480.)),
                    cx,
                ))),
                ..Default::default()
            },
            cx,
            |window, cx| {
                let view = cx.new(|cx| MiniView::new(window, cx));
                built(&view, cx);
                view
            },
        )
    });
    cx.run_until_parked();
    ready(opening).expect("the test mini window opens")
}

#[gpui_kit::test]
async fn mini_retries_a_failed_local_read_without_starting_a_check(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = Harness::open(
        cx,
        Start {
            network: Some(network),
            ..Start::default()
        },
    )
    .await;
    // Open only the view so the shell's normal extension guard cannot intercept
    // the snapshot failure. Core still handles every read and action.
    let (mini, _) = open_mini_view(cx);
    settle(
        cx,
        "mini offers a retry after core refused the read",
        |cx| read_mini(cx, mini, |window, _| enabled(window, crate::states::RETRY)),
    )
    .await;
    read_mini(cx, mini, |window, _| {
        assert!(!shown(window, START));
        assert!(window
            .find_all_by_role(Role::Alert)
            .iter()
            .any(|alert| alert
                .label()
                .is_some_and(|label| label.contains("확장 기능이 꺼져 있습니다."))));
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::STUDIUM, true)
            .await
    });
    read_mini(cx, mini, |window, cx| {
        click(window, crate::states::RETRY, cx)
    });
    settle(cx, "the retry loaded the current room", |cx| {
        read_mini(cx, mini, |window, _| {
            enabled(window, START) && status(window, "mini-current-state", "아직 확인하지 않음")
        })
    })
    .await;
    read_mini(cx, mini, |window, _| {
        assert!(!shown(window, crate::states::RETRY))
    });
    assert!(requests.lock().unwrap().is_empty());
    cx.update_window(mini, |_, window, _| window.remove_window())
        .unwrap();
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn mini_drains_the_display_workers_room_change_after_its_first_read(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = open(cx, &["5", "6"], network).await;
    let views = display_views(&harness, cx);
    let (captured, mut old_read) = tokio::sync::oneshot::channel();
    let (resume, release) = tokio::sync::oneshot::channel();
    cx.update(|cx| cx.set_global(MiniReadPause { captured, release }));
    let mini = open_owned_mini(&harness, cx).await;
    settle(
        cx,
        "mini captured its first snapshot before the room change",
        |_| old_read.try_recv().is_ok(),
    )
    .await;

    harness.core(async |app| app.studium().set_view_room("6").await);
    views.clone().start().expect("the display worker starts");
    // Both views get the same worker signal. Main showing room 6 proves it
    // was dispatched during the pause, before the mini can apply room 5.
    harness
        .until(cx, |window, _| {
            window
                .try_find("studium-room-title")
                .is_some_and(|node| node.label() == Some("K관 열람실"))
        })
        .await;
    read_mini(cx, mini, |window, _| {
        assert!(status(
            window,
            "mini-loading",
            "좌석 현황을 불러오는 중입니다…"
        ));
    });
    resume.send(()).unwrap();

    settle(
        cx,
        "the mini shows K관 after draining the queued worker refresh",
        |cx| {
            read_mini(cx, mini, |window, _| {
                window
                    .try_find("mini-room")
                    .is_some_and(|node| node.value() == Some("K관 열람실"))
            })
        },
    )
    .await;
    assert!(requests.lock().unwrap().is_empty());
    cx.update(mini::close_current);
    settle(cx, "the mini was closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    stop_display_worker(&harness, cx, views);
    harness.finish(cx).await;
}

#[cfg(any(target_os = "macos", windows))]
#[gpui_kit::test]
async fn mini_keeps_a_read_that_ends_while_always_on_top_changes(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = open(cx, &["5", "6"], network).await;
    display_views(&harness, cx);
    let mini = open_owned_mini(&harness, cx).await;
    settle(cx, "mini showed the first room", |cx| {
        read_mini(cx, mini, |window, _| {
            window
                .try_find("mini-room")
                .is_some_and(|node| node.value() == Some("로욜라 인벤툼 II"))
                && enabled(window, "항상 위에 표시")
        })
    })
    .await;

    let (captured, mut read) = tokio::sync::oneshot::channel();
    let (resume, release) = tokio::sync::oneshot::channel();
    cx.update(|cx| cx.set_global(MiniReadPause { captured, release }));
    harness.core(async |app| app.studium().set_view_room("6").await);
    cx.update(mini::refresh);
    settle(cx, "mini read the room change", |_| read.try_recv().is_ok()).await;
    // The checkbox only sets the window level; it must not void the read.
    read_mini(cx, mini, |window, cx| click(window, "항상 위에 표시", cx));
    settle(cx, "the always-on-top change ended", |cx| {
        read_mini(cx, mini, |window, _| enabled(window, "항상 위에 표시"))
    })
    .await;
    resume.send(()).unwrap();
    settle(cx, "mini shows the room the read brought", |cx| {
        read_mini(cx, mini, |window, _| {
            window
                .try_find("mini-room")
                .is_some_and(|node| node.value() == Some("K관 열람실"))
        })
    })
    .await;
    assert!(requests.lock().unwrap().is_empty());
    cx.update(mini::close_current);
    settle(cx, "the mini was closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    harness.finish(cx).await;
}

#[cfg(not(any(target_os = "macos", windows)))]
#[gpui_kit::test]
async fn mini_offers_no_always_on_top_without_a_window_level(cx: &mut TestAppContext) {
    let (network, requests) = script([]);
    let harness = open(cx, &["5"], network).await;
    display_views(&harness, cx);
    let mini = open_owned_mini(&harness, cx).await;
    settle(cx, "mini showed its room", |cx| {
        read_mini(cx, mini, |window, _| {
            window
                .try_find("mini-room")
                .is_some_and(|node| node.value() == Some("로욜라 인벤툼 II"))
        })
    })
    .await;
    read_mini(cx, mini, |window, _| {
        assert!(window.try_find_by_label("항상 위에 표시").is_none());
        assert!(window.try_find("mini-automatic-switch").is_some());
    });
    assert!(requests.lock().unwrap().is_empty());
    cx.update(mini::close_current);
    settle(cx, "the mini was closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn mini_keeps_a_clock_event_that_arrives_during_its_first_read(cx: &mut TestAppContext) {
    let time = source_clock();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    harness.core(async |app| app.studium().start().await);
    settle(cx, "the seed lookup completed", |_| {
        !harness
            .core(async |app| app.studium().snapshot().await)
            .running
    })
    .await;
    let stored = harness.core(async |app| app.studium().snapshot().await);
    let observed = crate::clock::KST.to_datetime(
        stored.results[0]
            .result
            .as_ref()
            .unwrap()
            .source_time
            .parse::<Timestamp>()
            .unwrap(),
    );
    let label = format!(
        "방금 전 기준 · 기준 시각 {} 한국시간",
        observed.strftime("%-m. %-d. %H:%M:%S")
    );
    let (mini, _) = open_mini_view_with(cx, |view, cx| {
        // The first read has started but cannot reach the UI during this turn.
        // Its saved format is still 12h when the newer clock event arrives.
        view.update(cx, |view, cx| {
            view.apply_event(&Event::ClockFormatChanged("24h".into()), cx);
        });
    });
    settle(cx, "the mini loaded the seat snapshot", |cx| {
        read_mini(cx, mini, |window, _| enabled(window, START))
    })
    .await;
    read_mini(cx, mini, |window, _| {
        let displayed = window.find("mini-freshness");
        assert_eq!(displayed.role(), Some(Role::Status));
        assert_eq!(displayed.label(), Some(label.as_str()));
    });
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);
    cx.update_window(mini, |_, window, _| window.remove_window())
        .unwrap();
    harness.finish(cx).await;
}

/// Opens 설정 › 열람실 on a seeded profile, with optional extra extensions.
async fn open_settings(
    cx: &mut TestAppContext,
    room_ids: &[&str],
    network: TestNetwork,
    extra: &[&str],
    notifications_enabled: bool,
) -> Harness {
    let room_ids = room_ids
        .iter()
        .map(|id| (*id).to_owned())
        .collect::<Vec<_>>();
    let seed = move |store: &Store, _: &str| {
        store.studium_save_preferences(&room_ids, &room_ids[0])?;
        if notifications_enabled {
            let mut settings = store.proactive_settings()?;
            settings.notifications_enabled = true;
            store.proactive_save_settings(&settings)?;
        }
        Ok(())
    };
    let mut extensions_on = vec![extensions::STUDIUM];
    extensions_on.extend_from_slice(extra);
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Studium),
            extensions: &extensions_on,
            network: Some(network),
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| {
            window.try_find("studium-alert-toggle").is_some()
        })
        .await;
    harness.read(cx, |window, _| window.activate_window());
    harness
}

#[gpui_kit::test]
async fn enabling_a_seat_alert_saves_at_once_without_notifications_or_a_lookup(
    cx: &mut TestAppContext,
) {
    const TOGGLE: &str = "이 열람실 좌석 알림 사용 설정";
    const POLICY: &str = "알림·백그라운드가 꺼져 있어 좌석 알림을 보내지 않습니다.";
    let (network, requests) = script([]);
    let harness = open_settings(cx, &["5"], network, &[], false).await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label(TOGGLE).checked(), Some(false));
        assert!(window.try_find("studium-alert-save").is_none());
        assert!(!shown(window, "알림 조건 선택"));
    });
    harness.read(cx, |window, cx| click_in(window, "page", TOGGLE, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(TOGGLE).checked() == Some(true)
                && enabled(window, "알림 조건 선택")
                && status(window, "studium-notification-policy", POLICY)
        })
        .await;
    let snapshot = harness.core(async |app| app.studium().snapshot().await);
    assert!(snapshot.alert_rules["5"].enabled);
    assert_eq!(snapshot.alert_rules["5"].minimum, 1);
    assert!(!snapshot.running && !snapshot.automatic.active);
    let foundation = harness.core(async |app| app.settings().snapshot().await);
    assert!(foundation
        .extensions
        .iter()
        .any(|extension| { extension.id == extensions::PROACTIVE && !extension.enabled }));
    assert!(requests.lock().unwrap().is_empty());
    harness.read(cx, |window, cx| {
        assert!(enabled(window, "확장 기능 설정 열기"));
        click_in(window, "page", "확장 기능 설정 열기", cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|title| title.label() == Some("확장 기능"))
        })
        .await;
    assert!(requests.lock().unwrap().is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_blocked_alert_opens_notification_settings_and_rereads_permission_on_activation(
    cx: &mut TestAppContext,
) {
    use rhythm_core::notification::permission::Authorization;
    let (network, requests) = script([]);
    let harness = open_settings(cx, &["5"], network, &[extensions::PROACTIVE], true).await;
    // Every OS notification switch is off, so enabling the alert shows
    // where to turn them on.
    harness
        .app
        .script_permission_for_test(Authorization::Denied);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "이 열람실 좌석 알림 사용 설정", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .find_by_label("이 열람실 좌석 알림 사용 설정")
                .checked()
                == Some(true)
                && status(
                    window,
                    "studium-notification-policy",
                    "운영체제 알림 권한이 거부되어 있습니다.",
                )
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(enabled(window, "알림 설정 열기"));
        click_in(window, "page", "알림 설정 열기", cx);
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|title| title.label() == Some("알림·백그라운드"))
        })
        .await;
    // Back on the Studium pane, an answered permission read on window
    // activation clears the blocking line without a refresh button.
    harness.read(cx, |window, cx| {
        let pane = window.within("page").find_by_label("열람실");
        assert_eq!(pane.role(), Some(Role::Button));
        click_on(window, &pane, cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("studium-alert-toggle").is_some()
        })
        .await;
    harness
        .app
        .script_permission_for_test(Authorization::Authorized);
    gpui_kit::VisualTestContext::from_window(harness.window, cx).deactivate_window();
    harness.read(cx, |window, _| window.activate_window());
    settle(cx, "the blocking line cleared after activation", |cx| {
        harness.read(cx, |window, _| {
            window.try_find("studium-notification-policy").is_none()
        })
    })
    .await;
    assert!(requests.lock().unwrap().is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn refused_idle_start_preserves_the_previous_number_list_and_can_retry(
    cx: &mut TestAppContext,
) {
    let time = source_clock();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| {
            enabled(window, START)
                && window
                    .try_find("studium-numbers")
                    .is_some_and(|node| node.value() == Some("빈 좌석 번호: 84번"))
        })
        .await;

    let gate = harness.app.studium_view_parts().gate;
    let maintenance = gate.close().expect("maintenance closes admission");
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    settle(
        cx,
        "the refused start shows its error and 지금 확인 is usable again",
        |cx| {
            harness.read(cx, |window, _| {
                enabled(window, START)
                    && window.try_find("studium-error").is_some_and(|node| {
                        node.role() == Some(Role::Alert)
                            && node
                                .label()
                                .is_some_and(|label| label.contains("백업, 복원 또는 업데이트"))
                    })
            })
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .try_find("studium-numbers")
                .and_then(|node| node.value().map(str::to_owned))
                .as_deref(),
            Some("빈 좌석 번호: 84번"),
            "a refused start preserves the previous numbered observation",
        );
    });
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);

    drop(maintenance);
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| {
            enabled(window, START)
                && window.try_find("studium-error").is_none()
                && window
                    .try_find("studium-numbers")
                    .is_some_and(|node| node.value() == Some("빈 좌석 번호: 빈 좌석 없음"))
        })
        .await;
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, "/robots.txt", COMMON, LOYOLA]
    );
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn source_time_turns_stale_on_the_page_clock_without_a_lookup(cx: &mut TestAppContext) {
    // The cutoff is five minutes. 296 seconds keeps the first result fresh
    // for a few seconds of real time; only the page's own clock can then
    // make it stale, since nothing reads or fetches again.
    let time = source_clock_before(SignedDuration::from_secs(296));
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| {
            enabled(window, START)
                && window
                    .try_find("studium-numbers")
                    .is_some_and(|node| node.value() == Some("빈 좌석 번호: 84번"))
        })
        .await;
    harness.read(cx, |window, _| {
        // One relative freshness line, the absolute time in its name.
        let freshness = window.find("studium-freshness");
        assert_eq!(freshness.role(), Some(Role::Status));
        assert!(freshness
            .label()
            .is_some_and(|label| label.starts_with("4분 전 기준 · 기준 시각 ")
                && label.ends_with(" 한국시간")));
    });
    let job = harness
        .core(async |app| app.studium().snapshot().await)
        .job_id;

    settle(
        cx,
        "the page clock marks the same source time as stale",
        |cx| {
            harness.read(cx, |window, _| {
                window
                    .find("studium-freshness")
                    .label()
                    .is_some_and(|label| label.starts_with("오래된 정보 · "))
            })
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window
                .try_find("studium-numbers")
                .and_then(|node| node.value().map(str::to_owned))
                .as_deref(),
            Some("빈 좌석 번호: 84번"),
            "the stale result keeps its numbers"
        );
        assert!(window
            .find("studium-freshness")
            .label()
            .is_some_and(|label| label.starts_with("오래된 정보 · 5분 전 기준 · ")));
    });
    let after = harness.core(async |app| app.studium().snapshot().await);
    assert!(!after.running);
    assert_eq!(after.job_id, job);
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn clicking_map_seats_saves_favorites_at_once_with_confirmation(cx: &mut TestAppContext) {
    let time = source_clock();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[1], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    // Tall enough to show the map below the page's controls; the page
    // column scrolls only on keys and the wheel.
    cx.simulate_window_resize(harness.window, size(px(1180.), px(2000.)));
    harness.read(cx, |window, cx| click_in(window, "page", START, cx));
    harness
        .until(cx, |window, _| enabled(window, "좌석 배치도 열기"))
        .await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "좌석 배치도 열기", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("studium-map-viewport")
                .is_some_and(|viewport| viewport.visible())
        })
        .await;
    // The map opens at a fit zoom. Take it to 50% and back to 100% so the
    // test's pixel positions match the canvas scale.
    for _ in 0..6 {
        let at_min = harness.read(cx, |window, _| {
            window.find("studium-map-zoom").label() == Some("배치도 확대 비율 50%")
        });
        if at_min {
            break;
        }
        harness.read(cx, |window, cx| {
            let zoom_out = window.find("studium-map-zoom-out");
            click_on(window, &zoom_out, cx);
        });
        settle(cx, "the map zoomed out one step", |cx| {
            harness.read(cx, |window, _| {
                window.find("studium-map-zoom-out").disabled() == Some(true)
                    || window.find("studium-map-zoom").label() != Some("배치도 확대 비율 100%")
            })
        })
        .await;
    }
    harness
        .until(cx, |window, _| {
            window.find("studium-map-zoom").label() == Some("배치도 확대 비율 50%")
        })
        .await;
    for expected in ["배치도 확대 비율 75%", "배치도 확대 비율 100%"] {
        harness.read(cx, |window, cx| {
            let zoom_in = window.find("studium-map-zoom-in");
            click_on(window, &zoom_in, cx);
        });
        harness
            .until(cx, |window, _| {
                window.find("studium-map-zoom").label() == Some(expected)
            })
            .await;
    }
    // Seat 1 sits in the canvas's 24 px padding corner (inside the 1 px
    // border), seat 2 75 px to its right; between them is no seat.
    let seat_1 = gpui_kit::point(px(25.), px(31.));
    let seat_2 = gpui_kit::point(px(100.), px(31.));
    let between = gpui_kit::point(px(62.), px(31.));
    for (at, numbers, message) in [
        (seat_1, &[1u32][..], "1번을 선호 좌석에 넣었습니다."),
        (seat_2, &[1, 2][..], "2번을 선호 좌석에 넣었습니다."),
        (seat_1, &[2][..], "1번을 선호 좌석에서 뺐습니다."),
    ] {
        harness.read(cx, |window, cx| {
            window.click_at("studium-map-viewport", at, cx)
        });
        harness
            .until(cx, |window, _| {
                window
                    .try_find("studium-favorite-notice")
                    .is_some_and(|notice| notice.label() == Some(message))
                    && harness
                        .core(async |app| app.studium().snapshot().await)
                        .favorites
                        .get("5")
                        .map(Vec::as_slice)
                        == Some(numbers)
            })
            .await;
    }
    // A click with no seat does not change the saved favorites.
    harness.read(cx, |window, cx| {
        window.click_at("studium-map-viewport", between, cx)
    });
    settle(cx, "the empty click saved nothing", |cx| {
        harness.read(cx, |window, _| {
            window
                .try_find("studium-favorite-notice")
                .is_some_and(|notice| notice.label() == Some("1번을 선호 좌석에서 뺐습니다."))
                && harness
                    .core(async |app| app.studium().snapshot().await)
                    .favorites
                    .get("5")
                    .map(Vec::as_slice)
                    == Some(&[2][..])
        })
    })
    .await;
    // Picking seats asks the school for nothing, and there is no save
    // button on the page: the click itself saved.
    harness.read(cx, |window, _| {
        assert!(window.try_find_by_label("선호 좌석 저장").is_none());
        assert!(window.try_find_by_label("선호 좌석 번호").is_none());
    });
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);
    harness.finish(cx).await;
}

/// Runs one check of rooms 5, 6 and 11 through core: a full result, a
/// count-only one and a failure. The server then answers one more check of
/// all three in full (an automatic session's first).
async fn check_three_rooms(cx: &mut TestAppContext) -> (Harness, Arc<Mutex<Vec<String>>>) {
    let time = source_clock();
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (K, Err("좌석 번호 확인 실패".into()), None),
        (PA, Err(FetchError::http(403, "접근 거절".into())), None),
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (K, Ok(detail("6", &[1, 2], &time)), None),
        (PA, Ok(detail("11", &[5, 6], &time)), None),
    ]);
    let harness = open(cx, &["5", "6", "11"], network).await;
    harness.core(async |app| app.studium().start().await);
    settle(cx, "the seed check completed", |_| {
        !harness
            .core(async |app| app.studium().snapshot().await)
            .running
    })
    .await;
    (harness, requests)
}

#[gpui_kit::test]
async fn mini_puts_the_count_then_the_check_then_the_other_rooms_within_its_default_size(
    cx: &mut TestAppContext,
) {
    let (harness, requests) = check_three_rooms(cx).await;
    display_views(&harness, cx);
    let mini = open_owned_mini(&harness, cx).await;
    settle(cx, "mini showed the checked rooms", |cx| {
        read_mini(cx, mini, |window, _| {
            enabled(window, START) && window.try_find("mini-remaining").is_some()
        })
    })
    .await;
    read_mini(cx, mini, |window, _| {
        let height = window.viewport_size().height;
        let count = window.find("mini-remaining");
        let freshness = window.find("mini-freshness");
        let start = window.find_by_label(START);
        let rows = [
            window.find("mini-room-row-6"),
            window.find("mini-room-row-11"),
        ];
        let automatic = window.find("mini-automatic-switch");
        assert_eq!(count.value(), Some("빈 좌석 1석 / 전체 102석"));
        assert_eq!(freshness.role(), Some(Role::Status));
        assert!(freshness
            .label()
            .is_some_and(|label| label.starts_with("방금 전 기준 · 기준 시각 ")));
        // The count first, then 지금 확인, then the other rooms, then the
        // footer, all inside the default 380×480 window.
        let top = |node: &ElementSnapshot| node.bounds().origin.y;
        assert!(top(&count) < top(&freshness) && top(&freshness) < top(&start));
        assert!(top(&start) < top(&rows[0]) && top(&rows[0]) < top(&rows[1]));
        assert!(top(&rows[1]) < top(&automatic));
        assert!(automatic.bounds().bottom() <= height, "the footer fits");
        // The selected room is not repeated; the others say what is known.
        assert_eq!(rows[0].role(), Some(Role::Button));
        assert!(rows[0].label().is_some_and(|label| label.starts_with(
            "K관 열람실 · 빈 좌석 2석 · 번호 확인 안 됨 · 방금 전 기준 · 기준 시각 "
        )));
        assert_eq!(rows[1].label(), Some("PA관 열람실 · 확인 실패"));
        assert!(window.try_find("mini-room-row-5").is_none());
        // Automatic checks are off: the footer has no status yet.
        assert!(window.try_find("mini-automatic").is_none());
        assert_ne!(rows[0].disabled(), Some(true));
        // No heading, room select, close button or duplicate status line.
        for gone in ["Studium 미니 창", "표시할 열람실", "미니 창 닫기"] {
            assert!(
                window
                    .try_find_by_label(gone)
                    .is_none_or(|node| node.role() == Some(Role::Main)),
                "{gone} is gone"
            );
        }
        assert!(window.try_find("mini-current-state").is_none());
    });

    // Choosing a row by keyboard shows that room above, starting no check,
    // and focus goes to the card instead of the row that takes its place.
    read_mini(cx, mini, |window, cx| {
        window.activate_window();
        for _ in 0..20 {
            window.render_frame(cx);
            if focused(window.find("mini-room-row-6")) {
                break;
            }
            window.press("tab", cx);
        }
        assert!(focused(window.find("mini-room-row-6")));
        window.press("enter", cx);
    });
    // The room shows at once, but the rows refuse presses until the room
    // change's core call has answered.
    settle(
        cx,
        "mini shows the count-only room and takes presses",
        |cx| {
            read_mini(cx, mini, |window, _| {
                window
                    .try_find("mini-room")
                    .is_some_and(|node| node.value() == Some("K관 열람실"))
                    && window
                        .try_find("mini-room-row-11")
                        .is_some_and(|row| row.disabled() != Some(true))
            })
        },
    )
    .await;
    read_mini(cx, mini, |window, _| {
        assert!(focused(window.find("mini-detail")));
        assert!(!focused(window.find("mini-room-row-5")));
        assert_eq!(
            window.find("mini-remaining").value(),
            Some("빈 좌석 2석 / 전체 311석")
        );
        assert!(status(window, "mini-current-state", "번호 확인 안 됨"));
        assert!(window
            .find("mini-room-row-5")
            .label()
            .is_some_and(|label| label.starts_with("로욜라 인벤툼 II · 빈 좌석 1석 · ")));
    });
    read_mini(cx, mini, |window, cx| {
        click_on(window, &window.find("mini-room-row-11"), cx)
    });
    // The switch takes presses again only once the room change's core call
    // has answered; a click before that would be refused.
    settle(cx, "mini shows the failed room without a count", |cx| {
        read_mini(cx, mini, |window, _| {
            status(window, "mini-current-state", "확인 실패")
                && window.try_find("mini-remaining").is_none()
                && window.try_find("mini-freshness").is_none()
                && window
                    .try_find("mini-automatic-switch")
                    .is_some_and(|switch| switch.disabled() != Some(true))
        })
    })
    .await;
    assert_eq!(
        harness
            .core(async |app| app.studium().snapshot().await)
            .preferences
            .view_room,
        "11"
    );
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, K, PA]
    );

    // With the automatic session on, its status sits in the footer row,
    // still inside the window.
    read_mini(cx, mini, |window, cx| {
        click_on(window, &window.find("mini-automatic-switch"), cx);
        // While the switch's call runs, the rows say they cannot be used.
        window.render_frame(cx);
        assert_eq!(window.find("mini-room-row-6").disabled(), Some(true));
    });
    // Core shows a next check time just before the first check starts, so
    // wait for that check's requests and its end, not for the time alone.
    settle(cx, "the session's first check completed", |_| {
        let snapshot = harness.core(async |app| app.studium().snapshot().await);
        requests.lock().unwrap().len() == 10
            && !snapshot.running
            && snapshot.automatic.next_check_at.is_some()
    })
    .await;
    // The display worker's change signal, which this test does not run.
    cx.update(mini::refresh);
    settle(cx, "the footer shows the next automatic check", |cx| {
        read_mini(cx, mini, |window, _| {
            window
                .try_find("mini-automatic")
                .and_then(|node| node.label().map(str::to_owned))
                .is_some_and(|label| label.starts_with("다음 자동 확인 "))
        })
    })
    .await;
    read_mini(cx, mini, |window, _| {
        let height = window.viewport_size().height;
        let footer = window.find("mini-footer");
        let status = window.within("mini-footer").find("mini-automatic");
        assert_eq!(status.role(), Some(Role::Status));
        assert!(footer.bounds().origin.y > window.find("mini-room-row-6").bounds().origin.y);
        assert!(status.bounds().bottom() <= footer.bounds().bottom());
        assert!(footer.bounds().bottom() <= height, "the active footer fits");
    });
    read_mini(cx, mini, |window, cx| {
        click_on(window, &window.find("mini-automatic-switch"), cx)
    });
    settle(cx, "the automatic session paused", |cx| {
        read_mini(cx, mini, |window, _| {
            window.try_find("mini-automatic").is_none()
        })
    })
    .await;
    assert_eq!(
        *requests.lock().unwrap(),
        [
            "/robots.txt",
            COMMON,
            LOYOLA,
            K,
            PA,
            "/robots.txt",
            COMMON,
            LOYOLA,
            K,
            PA
        ]
    );
    cx.update(mini::close_current);
    settle(cx, "the mini was closed", |cx| {
        cx.update(|cx| !cx.windows().contains(&mini))
    })
    .await;
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn mini_automatic_switch_runs_the_pages_session_and_reads_off_after_studium_was_off(
    cx: &mut TestAppContext,
) {
    let time = source_clock();
    // Each start of the session checks at once.
    let (network, requests) = script([
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
        (COMMON, Ok(common(&time)), None),
        (LOYOLA, Ok(detail("5", &[84], &time)), None),
    ]);
    let harness = open(cx, &["5"], network).await;
    let (mini, view) = open_mini_view(cx);
    let switch = |window: &Window| window.find("mini-automatic-switch");
    settle(cx, "mini shows the automatic switch", |cx| {
        read_mini(cx, mini, |window, _| {
            window.try_find("mini-automatic-switch").is_some()
        })
    })
    .await;
    read_mini(cx, mini, |window, cx| {
        assert_eq!(switch(window).role(), Some(Role::Switch));
        assert_eq!(switch(window).label(), Some("자동 확인"));
        assert_eq!(switch(window).checked(), Some(false));
        click_on(window, &switch(window), cx);
    });
    settle(cx, "the switch started the automatic session", |cx| {
        read_mini(cx, mini, |window, _| {
            switch(window).checked() == Some(true) && switch(window).disabled() != Some(true)
        })
    })
    .await;
    assert!(
        harness
            .core(async |app| app.studium().snapshot().await)
            .automatic
            .active
    );
    // The page's control follows the same session.
    cx.update(window::refresh_studium);
    harness.until(cx, |window, _| automatic_on(window)).await;
    // Turning it on checks at once, as 자동 확인 시작 does.
    settle(cx, "the session's first check completed", |_| {
        requests.lock().unwrap().len() == 3
            && !harness
                .core(async |app| app.studium().snapshot().await)
                .running
    })
    .await;

    read_mini(cx, mini, |window, cx| click_on(window, &switch(window), cx));
    settle(cx, "the switch paused the session", |cx| {
        read_mini(cx, mini, |window, _| {
            switch(window).checked() == Some(false) && switch(window).disabled() != Some(true)
        })
    })
    .await;
    assert!(
        !harness
            .core(async |app| app.studium().snapshot().await)
            .automatic
            .active
    );
    cx.update(window::refresh_studium);
    harness.until(cx, |window, _| !automatic_on(window)).await;

    // On again, then Studium off and on: the session ended and the switch
    // reads off, with no request since.
    read_mini(cx, mini, |window, cx| click_on(window, &switch(window), cx));
    settle(cx, "the switch started the session again", |cx| {
        read_mini(cx, mini, |window, _| switch(window).checked() == Some(true))
    })
    .await;
    settle(cx, "the second session's first check completed", |_| {
        requests.lock().unwrap().len() == 6
            && !harness
                .core(async |app| app.studium().snapshot().await)
                .running
    })
    .await;
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::STUDIUM, false)
            .await
    });
    harness.core(async |app| {
        app.settings()
            .set_extension(extensions::STUDIUM, true)
            .await
    });
    cx.update(|cx| view.update(cx, |view, cx| view.request_refresh(cx)));
    settle(cx, "the switch reads off after Studium was off", |cx| {
        read_mini(cx, mini, |window, _| {
            switch(window).checked() == Some(false)
        })
    })
    .await;
    assert!(
        !harness
            .core(async |app| app.studium().snapshot().await)
            .automatic
            .active
    );
    // Only the two explicit starts sent requests.
    assert_eq!(
        *requests.lock().unwrap(),
        ["/robots.txt", COMMON, LOYOLA, "/robots.txt", COMMON, LOYOLA]
    );
    cx.update_window(mini, |_, window, _| window.remove_window())
        .unwrap();
    harness.finish(cx).await;
}
