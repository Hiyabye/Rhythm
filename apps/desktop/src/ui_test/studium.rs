//! Headless Studium flows over real core state and a scripted seat server.

use super::*;
use crate::studium::{mini, worker::Views, MiniView};
use chrono::Utc;
use gpui_kit::{px, size, Bounds, Entity, WindowBounds, WindowOptions};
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

const COMMON: &str = "/SEAT/domian5.asp";
const LOYOLA: &str = "/SEAT/roomview5.asp?room_no=5";
const K: &str = "/SEAT/roomview5.asp?room_no=6";
const PA: &str = "/SEAT/roomview5.asp?room_no=11";
const START: &str = "지금 확인";
const CANCEL: &str = "확인 취소";
const AUTOMATIC: &str = "자동 확인 시작";
const PAUSE: &str = "자동 확인 일시정지";

struct Gate {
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

type Reply = Result<String, FetchError>;
type Step = (&'static str, Reply, Option<Arc<Gate>>);

fn script(steps: impl IntoIterator<Item = Step>) -> (TestNetwork, Arc<Mutex<Vec<String>>>) {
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

fn source_clock() -> String {
    Utc::now()
        .with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).unwrap())
        .format("%Y-%m-%d %p %-I:%M:%S 현재")
        .to_string()
        .replace("AM", "오전")
        .replace("PM", "오후")
}

fn common(time: &str) -> String {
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

fn detail(id: &str, empty: &[u32], time: &str) -> String {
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

fn start_display_worker(harness: &Harness, cx: &mut TestAppContext) -> Arc<Views> {
    cx.update(|cx| {
        let views = Views::new(
            harness.app.studium_view_parts(),
            harness.runtime.handle().clone(),
            cx,
        );
        views.clone().start().expect("the display worker starts");
        views
    })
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
    harness.read(cx, |window, cx| click_in(window, "page", AUTOMATIC, cx));
    harness
        .until(cx, |window, _| gate.entered() && enabled(window, PAUSE))
        .await;
    gate.release();
    harness
        .until(cx, |window, _| {
            window
                .try_find("studium-automatic-status")
                .is_some_and(|node| {
                    node.label()
                        .is_some_and(|label| label.starts_with("다음 자동 확인: "))
                })
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.read(cx, |window, cx| open_page(window, "열람실", cx));
    harness.until(cx, |window, _| enabled(window, PAUSE)).await;
    harness.read(cx, |window, cx| click_in(window, "page", PAUSE, cx));
    harness
        .until(cx, |window, _| enabled(window, AUTOMATIC))
        .await;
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
    harness.read(cx, |window, cx| click_in(window, "page", AUTOMATIC, cx));
    harness.until(cx, |window, _| enabled(window, PAUSE)).await;
    harness.read(cx, |window, cx| click_in(window, "page", PAUSE, cx));
    harness
        .until(cx, |window, _| enabled(window, AUTOMATIC))
        .await;
    let after_pause = harness.core(async |app| app.studium().snapshot().await);
    assert!(after_pause.running);
    assert_eq!(after_pause.job_id, job);
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON]);
    manual.release();
    harness.until(cx, |window, _| enabled(window, START)).await;

    harness.read(cx, |window, cx| click_in(window, "page", AUTOMATIC, cx));
    harness
        .until(cx, |window, _| {
            automatic.entered() && enabled(window, PAUSE)
        })
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", PAUSE, cx));
    harness
        .until(cx, |window, _| {
            enabled(window, START) && enabled(window, AUTOMATIC)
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
    harness.read(cx, |window, cx| click_in(window, "page", AUTOMATIC, cx));
    harness
        .until(cx, |window, _| {
            enabled(window, AUTOMATIC)
                && status(
                    window,
                    "studium-automatic-status",
                    "자동 확인이 중단되었습니다.",
                )
        })
        .await;
    harness.read(cx, |window, cx| open_page(window, "오늘", cx));
    harness.read(cx, |window, cx| open_page(window, "열람실", cx));
    harness
        .until(cx, |window, _| enabled(window, AUTOMATIC))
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
    for previous in ["12", "42"] {
        harness.core(async |app| {
            app.studium()
                .save_favorites("6", &[previous.parse().unwrap()])
                .await
        });
        harness.core(async |app| app.studium().set_view_room("6").await);
        cx.update(|cx| window::apply_event(Event::StudiumClicked("6".into()), cx));
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("선호 좌석 번호")
                    .is_some_and(|field| field.value() == Some(previous))
            })
            .await;
    }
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
    cx.update(|cx| {
        Views::new(
            harness.app.studium_view_parts(),
            harness.runtime.handle().clone(),
            cx,
        )
    });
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
    let mini = handle.unwrap();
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
    read_mini(cx, mini, |window, cx| {
        tab_to(window, "미니 창 닫기", cx);
        window.press("enter", cx);
    });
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
    harness
        .until(cx, |window, _| {
            window.find_by_label("선호 좌석 번호").value() == Some("42")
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

fn open_mini_view(cx: &mut App) -> (AnyWindowHandle, Entity<MiniView>) {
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
        |window, cx| cx.new(|cx| MiniView::new(window, cx)),
    )
    .expect("the test mini window opens")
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
    let (mini, _) = cx.update(open_mini_view);
    settle(
        cx,
        "mini offers a retry after core refused the read",
        |cx| read_mini(cx, mini, |window, _| enabled(window, "다시 불러오기")),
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
    read_mini(cx, mini, |window, cx| click(window, "다시 불러오기", cx));
    settle(cx, "the retry loaded the current room", |cx| {
        read_mini(cx, mini, |window, _| {
            enabled(window, START)
                && status(window, "mini-current-state", "아직 확인하지 않았습니다")
        })
    })
    .await;
    read_mini(cx, mini, |window, _| {
        assert!(!shown(window, "다시 불러오기"))
    });
    assert!(requests.lock().unwrap().is_empty());
    cx.update_window(mini, |_, window, _| window.remove_window())
        .unwrap();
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
    let observed = chrono::DateTime::parse_from_rfc3339(
        &stored.results[0].result.as_ref().unwrap().source_time,
    )
    .unwrap()
    .with_timezone(&chrono::FixedOffset::east_opt(9 * 3600).unwrap());
    let label = format!(
        "로욜라 인벤툼 II · 빈 좌석 1석 · 기준 {} · 한국시간",
        observed.format("%-m. %-d. %H:%M:%S")
    );
    let mini = cx.update(|cx| {
        let (window, view) = open_mini_view(cx);
        // The first read has started but cannot reach the UI during this turn.
        // Its saved format is still 12h when the newer clock event arrives.
        view.update(cx, |view, cx| {
            view.apply_event(&Event::ClockFormatChanged("24h".into()), cx);
        });
        window
    });
    settle(cx, "the mini loaded the seat snapshot", |cx| {
        read_mini(cx, mini, |window, _| enabled(window, START))
    })
    .await;
    read_mini(cx, mini, |window, _| {
        let displayed = window.find(("mini-summary", 0_usize));
        assert_eq!(displayed.role(), Some(Role::ListItem));
        assert_eq!(displayed.label(), Some(label.as_str()));
    });
    assert_eq!(*requests.lock().unwrap(), ["/robots.txt", COMMON, LOYOLA]);
    cx.update_window(mini, |_, window, _| window.remove_window())
        .unwrap();
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn saving_a_seat_alert_does_not_enable_notifications_or_query_seats(cx: &mut TestAppContext) {
    const TOGGLE: &str = "이 열람실 좌석 알림";
    const SAVE: &str = "알림 조건 저장";
    const POLICY: &str = "알림·백그라운드 확장 기능이 꺼져 있어 좌석 알림을 보내지 않습니다.";
    let (network, requests) = script([]);
    let harness = open(cx, &["5"], network).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(TOGGLE).checked(), Some(false));
        assert!(!enabled(window, SAVE));
        assert!(status(window, "studium-notification-policy", POLICY));
        click_in(window, "page", TOGGLE, cx);
    });
    harness.read(cx, |window, cx| click_in(window, "page", SAVE, cx));
    harness
        .until(cx, |window, _| {
            window
                .try_find("저장한 조건: 켜짐 · 빈 좌석 1석 이상")
                .is_some_and(|node| node.role() == Some(Role::Label))
        })
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(TOGGLE).checked(), Some(true));
        click_in(window, "page", "알림 상태 새로 확인", cx);
    });
    harness.read(cx, |window, _| {
        assert!(status(window, "studium-notification-policy", POLICY));
        assert!(window.find_all_by_role(Role::Alert).is_empty());
    });
    let snapshot = harness.core(async |app| app.studium().snapshot().await);
    assert!(snapshot.alert_rules["5"].enabled);
    assert!(!snapshot.running && !snapshot.automatic.active);
    let foundation = harness.core(async |app| app.settings().snapshot().await);
    assert!(foundation
        .extensions
        .iter()
        .any(|extension| { extension.id == extensions::PROACTIVE && !extension.enabled }));
    assert!(requests.lock().unwrap().is_empty());
    harness.finish(cx).await;
}
