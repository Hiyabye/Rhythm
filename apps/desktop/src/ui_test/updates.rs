//! The updater in the window (#355): 데이터 및 정보's update section with and
//! without a compiled-in key, the update banner, the setup flow's update
//! step and retrying a failed install.

use super::*;

#[gpui_kit::test]
async fn keyless_data_settings_only_offer_manual_update_steps(cx: &mut TestAppContext) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Data),
            ..Start::default()
        },
    )
    .await;
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("설치 방법").role(), Some(Role::Button));
        assert!(!shown(window, "업데이트 확인"));
        assert!(!shown(window, "자동으로 업데이트 확인"));
    });
    // The steps unfold, then fold away and leave the tree once closed.
    let (_, footnote) = crate::settings::update_steps();
    harness.read(cx, |window, _| assert!(window.try_find(footnote).is_none()));
    harness.read(cx, |window, cx| click(window, "설치 방법", cx));
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("설치 방법").expanded(), Some(true));
        assert!(window.try_find(footnote).is_some());
        click(window, "설치 방법", cx);
    });
    harness.read(cx, |window, _| {
        assert_eq!(window.find_by_label("설치 방법").expanded(), Some(false));
        assert!(
            window.try_find(footnote).is_some(),
            "the steps stay while they fold"
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, _| assert!(window.try_find(footnote).is_none()));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn keyed_data_settings_expose_the_persisted_switch_and_latest_status(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Data),
            updater: Some("0.0.0"),
            ..Start::default()
        },
    )
    .await;
    let auto = "자동으로 업데이트 확인";
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, cx| {
        assert!(!shown(window, "설치 방법"));
        let switch = window.find_by_label(auto);
        assert_eq!(switch.role(), Some(Role::Switch));
        assert_eq!(switch.checked(), Some(true));
        click_in(window, "page", auto, cx);
    });
    harness
        .until(cx, |window, _| {
            window.find_by_label(auto).checked() == Some(false)
        })
        .await;
    assert!(!harness.core(async |app| app.settings().update_check()));
    harness.read(cx, |window, cx| click(window, "일반", cx));
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    harness.until(cx, |window, _| enabled(window, auto)).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(auto).checked(), Some(false));
        assert_eq!(
            window.find_by_label("업데이트 확인").role(),
            Some(Role::Button)
        );
        click_in(window, "page", "업데이트 확인", cx);
        window.render_frame(cx);
        let busy = window.find_by_label("확인 중…");
        assert_eq!(busy.role(), Some(Role::Button));
        assert_eq!(busy.disabled(), Some(true));
    });
    harness
        .until(cx, |window, _| shown(window, "최신 버전입니다."))
        .await;
    harness.read(cx, |window, _| {
        assert_eq!(
            window.find_by_label("최신 버전입니다.").role(),
            Some(Role::Status)
        );
    });
    harness.finish(cx).await;
}

#[cfg(any(
    all(target_os = "macos", target_arch = "aarch64"),
    all(windows, target_arch = "x86_64"),
    all(target_os = "linux", target_arch = "x86_64")
))]
#[gpui_kit::test]
async fn cancelling_update_confirmation_preserves_the_staged_install_action(
    cx: &mut TestAppContext,
) {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::General),
            updater: Some("9.9.9"),
            ..Start::default()
        },
    )
    .await;
    assert!(harness
        .core(async |app| app.updater().check().await)
        .is_some());
    harness.read(cx, |window, cx| click(window, "데이터 및 정보", cx));
    let fetch = "내려받기 및 설치";
    harness.until(cx, |window, _| enabled(window, fetch)).await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(fetch).role(), Some(Role::Button));
        click_in(window, "page", fetch, cx);
        window.render_frame(cx);
        assert_eq!(window.find_by_label("업데이트 중…").disabled(), Some(true));
        assert_eq!(
            window.find_by_label("업데이트 내려받기").role(),
            Some(Role::ProgressIndicator)
        );
    });
    harness.until(cx, |window, _| shown(window, "취소")).await;
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("취소")))
    });
    // Let the entrance run on GPUI's test clock so Escape plays the exit.
    cx.executor().advance_clock(Duration::from_millis(300));
    harness.press(cx, "escape");
    harness.until_dialog_closed(cx).await;
    let install = "설치 및 다시 시작";
    harness
        .until(cx, |window, _| enabled(window, install))
        .await;
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label(install).role(), Some(Role::Button));
        assert!(window.try_find("update-error").is_none());
        assert!(
            window
                .try_find("업데이트를 설치할 준비가 됐습니다.")
                .is_none(),
            "the install button already says what happens next"
        );
        click_in(window, "page", install, cx);
    });
    harness.until(cx, |window, _| shown(window, "취소")).await;
    cx.executor().advance_clock(Duration::from_millis(300));
    harness.press(cx, "escape");
    harness.until_dialog_closed(cx).await;
    harness
        .until(cx, |window, _| enabled(window, install))
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("update-error").is_none());
    });
    harness.finish(cx).await;
}

mod update_banner {
    // Some tests below need an updater package for the host.
    use super::{
        click, click_in, enabled, focused, open_page, settle, shown, title, window, App, Harness,
        Role, Start, TestAppContext,
    };
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use rhythm_core::{app::UpdateInfo, shell::Event};

    fn announce(version: &str, cx: &mut App) {
        window::apply_event(
            Event::UpdateAvailable(UpdateInfo {
                version: version.into(),
                current_version: "0.0.0".into(),
                date: None,
                notes: None,
            }),
            cx,
        );
    }

    #[gpui_kit::test]
    async fn update_banner_is_absent_without_a_key(cx: &mut TestAppContext) {
        let harness = Harness::open(cx, Start::default()).await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
            assert!(window.try_find("restore-banner").is_none());
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_banner_routes_to_about_and_remembers_dismissal(cx: &mut TestAppContext) {
        let mut harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                ..Start::default()
            },
        )
        .await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        cx.update(|cx| announce("9.9.9", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert_eq!(
                window
                    .try_find("update-banner")
                    .and_then(|node| node.role()),
                Some(Role::Status),
                "the update event exposes the banner as a status"
            );
            click(window, "업데이트 보기", cx);
        });
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("정보")
                    .is_some_and(|heading| heading.visible() && focused(heading))
            })
            .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert_eq!(
                window.find("settings-pane-title").label(),
                Some("데이터 및 정보")
            );
            assert!(window.try_find("update-banner").is_none());
            click(window, "일반", cx);
        });
        harness.read(cx, |window, cx| {
            assert!(window.try_find("update-banner").is_none());
            open_page(window, "오늘", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(enabled(window, "나중에"));
            click(window, "나중에", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        harness.reopen(cx).await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        cx.update(|cx| announce("9.9.10", cx));
        harness.read(cx, |window, _| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
        });
        harness.reopen(cx).await;
        harness.read(cx, |window, _| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
        });
        harness.finish(cx).await;
    }

    /// The banner fits the page column beside 오늘's week pane and at
    /// 640 px: its copy wraps instead of running past the column, the icon
    /// shares the title's row and the actions stay inside the banner.
    #[gpui_kit::test]
    async fn update_banner_wraps_within_the_page_column(cx: &mut TestAppContext) {
        use gpui_kit::{px, size};
        use rhythm_core::extensions;

        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                extensions: &[extensions::RECOMMENDATIONS, extensions::WEEK],
                ..Start::default()
            },
        )
        .await;
        cx.update(|cx| announce("9.9.9", cx));
        for width in [None, Some(px(640.))] {
            if let Some(width) = width {
                cx.simulate_window_resize(harness.window, size(width, px(800.)));
            }
            harness.settle_motion(cx);
            harness.read(cx, |window, _| {
                let page = window.find("page").bounds();
                let banner = window.find("update-banner").bounds();
                // The page column's padding is the same on both sides.
                let padding = banner.left() - page.left();
                assert!(
                    padding >= px(0.) && banner.right() <= page.right() - padding,
                    "the banner {banner:?} stays inside the page column {page:?} ({width:?})"
                );
                let title = window.find("update-banner-title").bounds();
                assert!(
                    title.top() - banner.top() < px(20.),
                    "the title shares the icon's row ({width:?})"
                );
                for id in [
                    "update-banner-detail",
                    "update-banner-open",
                    "update-banner-dismiss",
                ] {
                    let part = window.find(id).bounds();
                    assert!(
                        part.right() <= banner.right() && part.bottom() <= banner.bottom(),
                        "{id} {part:?} stays inside the banner {banner:?} ({width:?})"
                    );
                }
            });
        }
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn a_dismissed_banner_folds_away_without_answering_clicks(cx: &mut TestAppContext) {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                ..Start::default()
            },
        )
        .await;
        cx.update(|cx| announce("9.9.9", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| click(window, "나중에", cx));
        harness.read(cx, |window, cx| {
            assert!(
                window.try_find("update-banner").is_some(),
                "the banner stays on screen while it leaves"
            );
            click(window, "업데이트 보기", cx);
        });
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
            assert_eq!(
                title(window).as_deref(),
                Some("오늘"),
                "a leaving banner's buttons no longer answer"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_reads_core_when_the_window_opens(cx: &mut TestAppContext) {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                cache_update: true,
                ..Start::default()
            },
        )
        .await;
        settle(cx, "the banner did not show core's cached update", |cx| {
            harness.read(cx, |window, _| {
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다")
            })
        })
        .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    async fn open_update_settings(cx: &mut TestAppContext, version: &'static str) -> Harness {
        let harness = Harness::open(
            cx,
            Start {
                updater: Some(version),
                ..Start::default()
            },
        )
        .await;
        cx.update(|cx| announce("9.9.8", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(shown(window, "Rhythm 9.9.8 버전을 설치할 수 있습니다"));
            click(window, "업데이트 보기", cx);
        });
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_clears_when_settings_finds_no_update(cx: &mut TestAppContext) {
        let mut harness = open_update_settings(cx, "0.0.0").await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| shown(window, "최신 버전입니다."))
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(
                window.try_find("update-banner").is_none(),
                "a check that finds no update clears the old banner"
            );
        });
        harness.reopen(cx).await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none());
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_shows_the_version_found_by_settings(cx: &mut TestAppContext) {
        let harness = open_update_settings(cx, "9.9.9").await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "내려받기 및 설치"))
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.read(cx, |window, _| {
            assert!(
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다"),
                "the new check result replaces the announced version"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_shows_the_version_of_a_staged_download(cx: &mut TestAppContext) {
        let harness = open_update_settings(cx, "9.9.9").await;
        // Deliver the old version to the Settings pane after its initial read.
        cx.update(|cx| announce("9.9.8", cx));
        harness
            .until(cx, |window, _| enabled(window, "내려받기 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "내려받기 및 설치", cx)
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.press(cx, "escape");
        harness
            .until(cx, |window, _| {
                !shown(window, "취소") && enabled(window, "설치 및 다시 시작")
            })
            .await;
        harness.read(cx, |window, cx| open_page(window, "오늘", cx));
        harness.read(cx, |window, _| {
            assert!(
                shown(window, "Rhythm 9.9.9 버전을 설치할 수 있습니다"),
                "the banner names the version that was staged"
            );
        });
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_banner_ignores_a_cached_read_after_an_event_and_dismissal(
        cx: &mut TestAppContext,
    ) {
        let (release, held) = tokio::sync::oneshot::channel();
        let (finished, mut applied) = tokio::sync::oneshot::channel();
        cx.update(|cx| {
            cx.set_global(window::TestUpdateAnnouncementRead {
                release: held,
                finished,
            });
        });
        let harness = Harness::open(
            cx,
            Start {
                updater: Some("9.9.9"),
                cache_update: true,
                ..Start::default()
            },
        )
        .await;
        harness.read(cx, |window, _| {
            assert!(window.try_find("update-banner").is_none())
        });
        cx.update(|cx| announce("9.9.10", cx));
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            assert!(shown(window, "Rhythm 9.9.10 버전을 설치할 수 있습니다"));
            click(window, "나중에", cx);
        });
        release.send(()).expect("the open-time read is waiting");
        settle(cx, "the open-time read did not finish", |_| {
            match applied.try_recv() {
                Ok(()) => true,
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => false,
                Err(error) => panic!("the open-time read was dropped: {error}"),
            }
        })
        .await;
        harness.settle_motion(cx);
        harness.read(cx, |window, _| {
            assert!(
                window.try_find("update-banner").is_none(),
                "the cached version cannot replace the dismissed event"
            );
        });
        harness.finish(cx).await;
    }
}

mod setup_update {
    use super::{click_in, enabled, shown, Harness, Role, Start, TestAppContext};
    use crate::settings::{TestUpdateActions, UpdateAction};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

    const AUTO: &str = "자동으로 업데이트 확인";

    async fn open(cx: &mut TestAppContext) -> Harness {
        Harness::open_profile(
            cx,
            Start {
                updater: Some("9.9.9"),
                seed: Some(&|store, _| store.set_update_check(false)),
                ..Start::default()
            },
            false,
        )
        .await
    }

    #[gpui_kit::test]
    async fn setup_update_switch_is_absent_without_a_key(cx: &mut TestAppContext) {
        let harness = Harness::open_first_run(cx).await;
        harness.read(cx, |window, _| assert!(!shown(window, AUTO)));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_reads_and_saves_the_preference(cx: &mut TestAppContext) {
        let harness = open(cx).await;
        harness.read(cx, |window, _| {
            assert_eq!(
                window.try_find_by_label(AUTO).and_then(|node| node.role()),
                Some(Role::Switch),
                "keyed setup exposes the automatic update switch"
            );
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| {
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
            click_in(window, "setup-flow", AUTO, cx);
        });
        harness
            .until(cx, |window, _| {
                window.find_by_label(AUTO).checked() == Some(true)
            })
            .await;
        assert!(harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_keeps_the_preference_after_a_failed_save(cx: &mut TestAppContext) {
        let harness = open(cx).await;
        harness.read(cx, |window, cx| {
            assert!(shown(window, AUTO), "keyed setup has a switch to toggle");
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![UpdateAction::SavePreference(true)],
            });
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| click_in(window, "setup-flow", AUTO, cx));
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| {
            assert!(cx.global::<TestUpdateActions>().fail.is_empty());
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
        });
        assert!(!harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }

    async fn retry(harness: &Harness, cx: &mut TestAppContext, expected: &[UpdateAction]) {
        harness
            .until(cx, |window, _| {
                window
                    .try_find("update-error")
                    .is_some_and(|alert| alert.role() == Some(Role::Alert))
                    && enabled(window, "다시 시도")
            })
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "setup-flow", "다시 시도", cx);
            assert_eq!(cx.global::<TestUpdateActions>().attempts, expected);
        });
    }

    #[gpui_kit::test]
    async fn setup_update_switch_says_why_a_read_failed_and_retries(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![UpdateAction::Load],
            })
        });
        let harness = open(cx).await;
        retry(&harness, cx, &[UpdateAction::Load, UpdateAction::Load]).await;
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, _| {
            assert_eq!(window.find_by_label(AUTO).checked(), Some(false));
            assert!(window.try_find("update-error").is_none());
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn setup_update_switch_says_why_a_save_failed_and_retries(cx: &mut TestAppContext) {
        let save = UpdateAction::SavePreference(true);
        let harness = open(cx).await;
        harness.read(cx, |_, cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail: vec![save],
            })
        });
        harness.until(cx, |window, _| enabled(window, AUTO)).await;
        harness.read(cx, |window, cx| click_in(window, "setup-flow", AUTO, cx));
        retry(&harness, cx, &[save, save]).await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(AUTO).checked() == Some(true)
                    && window.try_find("update-error").is_none()
            })
            .await;
        assert!(harness.core(async |app| app.settings().update_check()));
        harness.finish(cx).await;
    }
}

mod update_retry {
    // Some tests below need an updater package for the host.
    use super::{
        click, click_in, enabled, shown, Duration, Harness, Page, Pane, Start, TestAppContext,
    };
    use crate::settings::{TestUpdateActions, UpdateAction as Action};
    use gpui_kit::test::TestQueryExt as _;

    async fn open(cx: &mut TestAppContext, version: &'static str, fail: Vec<Action>) -> Harness {
        cx.update(|cx| {
            cx.set_global(TestUpdateActions {
                attempts: Vec::new(),
                fail,
            })
        });
        Harness::open(
            cx,
            Start {
                page: Page::Settings(Pane::Data),
                updater: Some(version),
                ..Start::default()
            },
        )
        .await
    }

    async fn retry(harness: &Harness, cx: &mut TestAppContext, expected: &[Action]) {
        harness
            .until(cx, |window, _| enabled(window, "다시 시도"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "다시 시도", cx);
            assert_eq!(cx.global::<TestUpdateActions>().attempts, expected);
        });
    }

    #[gpui_kit::test]
    async fn update_retry_reloads_the_automatic_check_setting(cx: &mut TestAppContext) {
        let harness = open(cx, "0.0.0", vec![Action::Load]).await;
        let auto = "자동으로 업데이트 확인";
        harness.read(cx, |window, _| assert!(!enabled(window, auto)));
        retry(&harness, cx, &[Action::Load, Action::Load]).await;
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, _| {
            assert_eq!(window.find_by_label(auto).checked(), Some(true));
            assert!(!shown(window, "다시 시도"));
        });
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_retry_resaves_the_intended_preference_without_checking(
        cx: &mut TestAppContext,
    ) {
        let save = Action::SavePreference(false);
        let harness = open(cx, "0.0.0", vec![save]).await;
        let auto = "자동으로 업데이트 확인";
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
        assert!(harness.core(async |app| app.settings().update_check()));
        retry(&harness, cx, &[Action::Load, save, save]).await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(auto).checked() == Some(false)
            })
            .await;
        assert!(!harness.core(async |app| app.settings().update_check()));
        harness.read(cx, |window, _| assert!(!shown(window, "취소")));
        harness.finish(cx).await;
    }

    #[gpui_kit::test]
    async fn update_retry_repeats_a_failed_check(cx: &mut TestAppContext) {
        let harness = open(cx, "0.0.0", vec![Action::Check]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        retry(&harness, cx, &[Action::Load, Action::Check, Action::Check]).await;
        harness
            .until(cx, |window, _| shown(window, "최신 버전입니다."))
            .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_retry_repeats_a_failed_download(cx: &mut TestAppContext) {
        let harness = open(cx, "9.9.9", vec![Action::Download]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "내려받기 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "내려받기 및 설치", cx)
        });
        retry(
            &harness,
            cx,
            &[
                Action::Load,
                Action::Check,
                Action::Download,
                Action::Download,
            ],
        )
        .await;
        harness.until(cx, |window, _| shown(window, "취소")).await;
        cx.executor().advance_clock(Duration::from_millis(300));
        harness.press(cx, "escape");
        harness.until_dialog_closed(cx).await;
        harness
            .until(cx, |window, _| enabled(window, "설치 및 다시 시작"))
            .await;
        harness.finish(cx).await;
    }

    #[cfg(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(windows, target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64")
    ))]
    #[gpui_kit::test]
    async fn update_retry_confirms_and_installs_the_staged_package_again(cx: &mut TestAppContext) {
        let save = Action::SavePreference(false);
        let harness = open(cx, "9.9.9", vec![save, Action::Install, Action::Install]).await;
        harness
            .until(cx, |window, _| enabled(window, "업데이트 확인"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "업데이트 확인", cx)
        });
        harness
            .until(cx, |window, _| enabled(window, "내려받기 및 설치"))
            .await;
        harness.read(cx, |window, cx| {
            click_in(window, "page", "내려받기 및 설치", cx)
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        // Let the entrance run on GPUI's test clock so dismissal exercises
        // the exit animation. Its controls can still be found after closing.
        cx.executor().advance_clock(Duration::from_millis(300));
        harness.press(cx, "escape");
        harness.until(cx, |window, _| !shown(window, "취소")).await;
        let auto = "자동으로 업데이트 확인";
        harness.until(cx, |window, _| enabled(window, auto)).await;
        harness.read(cx, |window, cx| click_in(window, "page", auto, cx));
        retry(
            &harness,
            cx,
            &[Action::Load, Action::Check, Action::Download, save, save],
        )
        .await;
        harness
            .until(cx, |window, _| {
                window.find_by_label(auto).checked() == Some(false)
            })
            .await;
        harness.read(cx, |window, cx| {
            assert!(
                !shown(window, "취소"),
                "a preference retry cannot offer installation"
            );
            click_in(window, "page", "설치 및 다시 시작", cx);
        });
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.read(cx, |window, cx| click(window, "설치 및 다시 시작", cx));
        harness.until(cx, |window, _| !shown(window, "취소")).await;
        let attempts = [
            Action::Load,
            Action::Check,
            Action::Download,
            save,
            save,
            Action::Install,
        ];
        retry(&harness, cx, &attempts).await;
        harness.until(cx, |window, _| shown(window, "취소")).await;
        harness.read(cx, |window, cx| click(window, "설치 및 다시 시작", cx));
        harness
            .until(cx, |window, _| enabled(window, "다시 시도"))
            .await;
        harness.read(cx, |_, cx| {
            assert_eq!(
                cx.global::<TestUpdateActions>().attempts,
                [attempts.as_slice(), &[Action::Install]].concat()
            );
        });
        harness.finish(cx).await;
    }
}
