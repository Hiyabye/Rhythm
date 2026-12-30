//! Interests, confirmations and reversible recommendation feedback.

use super::*;
use crate::nav::Pane;
use rhythm_core::storage::personalization::PersonalInterestInput;

const TOPIC: &str = "로봇 설계";
const CHIP: &str = "로봇 설계 관심 수정";

async fn personalization(cx: &mut TestAppContext, seed: Option<Seed<'_>>) -> Harness {
    let harness = Harness::open(
        cx,
        Start {
            page: Page::Settings(Pane::Personalization),
            extensions: &[extensions::RECOMMENDATIONS],
            seed,
            ..Start::default()
        },
    )
    .await;
    harness
        .until(cx, |window, _| enabled(window, "관심사 추가"))
        .await;
    harness
}

fn seed_interest(store: &Store, _: &str) -> Result<(), String> {
    store
        .personalization_save_interest(&PersonalInterestInput {
            id: None,
            name: TOPIC.into(),
            aliases: Vec::new(),
            priority: 3,
            polarity: "positive".into(),
        })
        .map(drop)
}

#[gpui_kit::test]
async fn today_names_a_chronological_cold_start_and_offers_interest_settings(
    cx: &mut TestAppContext,
) {
    for personalized in [false, true] {
        let seed: Option<Seed<'_>> = if personalized {
            Some(&seed_interest)
        } else {
            None
        };
        let harness = Harness::open(
            cx,
            Start {
                extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
                notices: &["최근 공지 테스트"],
                seed,
                ..Start::default()
            },
        )
        .await;
        let expected = if personalized {
            "나를 위한 소식"
        } else {
            "최근 공지"
        };
        harness
            .until(cx, |window, _| {
                window
                    .try_find("picks-heading")
                    .is_some_and(|node| node.label() == Some(expected))
            })
            .await;
        harness.read(cx, |window, _| {
            assert_eq!(shown(window, "관심사 정하기"), !personalized)
        });
        harness.finish(cx).await;
    }
}

#[gpui_kit::test]
async fn today_distinguishes_an_empty_subscription_from_no_matching_interests(
    cx: &mut TestAppContext,
) {
    let seed = |store: &Store, board: &str| {
        let group = store.source(board)?.definition.group;
        let empty_board = store
            .sources()?
            .into_iter()
            .find(|source| {
                source.definition.id != board
                    && source.definition.supported
                    && source.extension.as_deref() == Some(extensions::NOTICES)
                    && source.definition.group == group
            })
            .ok_or("another board in the same group")?
            .definition
            .id;
        store.subscribe(board, false)?;
        store.subscribe(&empty_board, true)?;
        seed_interest(store, board)
    };
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            notices: &["구독하지 않은 공지"],
            seed: Some(&seed),
            ..Start::default()
        },
    )
    .await;
    let page = harness.core(async |app| {
        app.archive()
            .query(rhythm_core::archive::model::ArchiveQuery {
                subscribed_only: true,
                limit: Some(8),
                ..Default::default()
            })
            .await
    });
    assert_eq!(page.total, 0, "the subscribed board has no notices");
    let picks = harness.core(async |app| app.personalization().recommendations(8).await);
    assert!(picks.items.is_empty(), "there are no recommendations");
    harness
        .until(cx, |window, _| {
            window
                .find_all_by_role(Role::Label)
                .iter()
                .any(|node| node.value() == Some("구독한 게시판에 아직 공지가 없습니다."))
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(!window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|node| node.value() == Some("관심사와 맞는 새 소식이 없습니다.")));
        assert_eq!(
            window.find_by_label("게시판 고르기").role(),
            Some(Role::Button)
        );
    });
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| {
        click_in(window, "page", "게시판 고르기", cx)
    });
    harness
        .until(cx, |window, _| {
            window
                .try_find("settings-pane-title")
                .is_some_and(|node| node.label() == Some("게시판"))
        })
        .await;
    harness.finish(cx).await;
}

/// Renamed rows and headings keep the element IDs they had before the #742
/// glossary, beside their new names.
#[gpui_kit::test]
async fn renamed_rows_keep_their_element_ids(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    harness.read(cx, |window, _| {
        // (A row's label ID is not test-visible; its key is set the same way.)
        for id in ["group-title-관심 분야", "hint-button-관심 분야"] {
            assert!(window.try_find(id).is_some(), "{id}");
        }
        assert_eq!(window.find("group-title-관심 분야").label(), Some("관심사"));
        assert!(shown(window, "관심사 데이터 초기화"));
        assert!(shown(window, "보고 싶지 않은 주제 추가"));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn an_explicit_interest_survives_reopening_the_settings_pane(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "연구", cx);
    });
    harness
        .until(cx, |window, _| shown(window, "학부연구생"))
        .await;
    harness.read(cx, |window, _| {
        assert!(!shown(window, "연구 관심 수정"));
    });
    harness.read(cx, |window, cx| click(window, "일반", cx));
    harness.read(cx, |window, cx| click(window, "관심사", cx));
    harness
        .until(cx, |window, _| shown(window, "학부연구생"))
        .await;
    let data = harness.core(async |app| app.personalization().snapshot().await);
    assert_eq!(data.interests.len(), 1);
    assert_eq!(data.interests[0].origin, "explicit");
    assert_eq!(data.interests[0].name, "연구");
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn editing_an_interest_changes_its_direction_and_aliases_in_place(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_interest)).await;
    let id = harness
        .core(async |app| app.personalization().snapshot().await)
        .interests[0]
        .id;
    harness.read(cx, |window, cx| click_in(window, "page", CHIP, cx));
    harness.until(cx, |window, _| shown(window, "별칭")).await;
    harness.read(cx, |window, cx| {
        click(window, "별칭", cx);
        window.input("robotics", cx);
        click(window, "관심 없음", cx);
    });
    harness.read(cx, |window, cx| {
        assert_eq!(window.find_by_label("관심 없음").checked(), Some(true));
        assert_eq!(window.find_by_label("별칭").value(), Some("robotics"));
        window.click("interest-save", cx);
    });
    harness
        .until(cx, |window, _| {
            shown(window, "로봇 설계 관심 없음 수정") && !shown(window, "별칭")
        })
        .await;
    let data = harness.core(async |app| app.personalization().snapshot().await);
    assert_eq!(data.interests.len(), 1);
    let interest = &data.interests[0];
    assert_eq!(interest.id, id);
    assert_eq!(interest.polarity, "negative");
    assert_eq!(interest.aliases, ["robotics"]);
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn deleting_an_interest_can_be_cancelled_before_confirming(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_interest)).await;
    harness.read(cx, |window, cx| click_in(window, "page", CHIP, cx));
    for answer in ["cancel", "ok"] {
        harness
            .until(cx, |window, _| enabled(window, "로봇 설계 삭제"))
            .await;
        harness.read(cx, |window, cx| click(window, "로봇 설계 삭제", cx));
        harness
            .until(cx, |window, _| window.try_find(answer).is_some())
            .await;
        harness.read(cx, |window, cx| {
            assert_eq!(
                window.find("confirm-title").label(),
                Some("관심사 '로봇 설계'을(를) 삭제할까요?")
            );
            window.click(answer, cx);
        });
        if answer == "cancel" {
            assert!(harness
                .core(async |app| app.personalization().snapshot().await)
                .interests
                .iter()
                .any(|interest| interest.name == TOPIC));
        }
    }
    harness
        .until(cx, |window, _| {
            !shown(window, CHIP) && !shown(window, "별칭")
        })
        .await;
    assert!(harness
        .core(async |app| app.personalization().snapshot().await)
        .interests
        .is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn reset_requires_confirmation_and_clears_interests_and_the_draft(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_interest)).await;
    harness.read(cx, |window, cx| {
        click_in(window, "page", "관심사 추가", cx);
        window.input("미저장 주제", cx);
        click_in(window, "page", "관심사 데이터 초기화", cx);
    });
    harness
        .until(cx, |window, _| window.try_find("cancel").is_some())
        .await;
    harness.read(cx, |window, cx| {
        assert!(window
            .find("confirm-message")
            .value()
            .unwrap()
            .contains("관심사, 학습된 기억"));
        window.click("cancel", cx);
    });
    harness
        .until(cx, |window, _| {
            window.try_find("cancel").is_none() && enabled(window, "관심사 데이터 초기화")
        })
        .await;
    harness.read(cx, |window, cx| {
        assert!(shown(window, CHIP));
        assert_eq!(
            window.find_by_label("관심사 추가").value(),
            Some("미저장 주제")
        );
        click_in(window, "page", "관심사 데이터 초기화", cx);
    });
    harness
        .until(cx, |window, _| window.try_find("ok").is_some())
        .await;
    {
        // The reset takes this std mutex in spawn_blocking. Hold it through
        // confirmation and the pending frame, then drop it before awaiting
        // completion so the reset can proceed.
        let _store = harness.app.store_for_test().lock().expect("profile store");
        harness.read(cx, |window, cx| window.click("ok", cx));
        cx.run_until_parked();
        harness.read(cx, |window, cx| {
            assert_eq!(
                window.find("personalization-status").role(),
                Some(Role::Status)
            );
            assert_eq!(window.find_by_label("학과").disabled(), Some(true));
            assert_eq!(window.find_by_label("학업 단계").disabled(), Some(true));
            assert_eq!(window.find_by_label(CHIP).disabled(), Some(true));
            click_in(window, "page", "관심사 추가", cx);
            window.input("입력 시도", cx);
            assert_eq!(
                window
                    .find_by_label("관심사 추가")
                    .value()
                    .unwrap_or_default(),
                "미저장 주제"
            );
        });
    }
    harness
        .until(cx, |window, _| {
            !shown(window, CHIP) && enabled(window, "관심사 추가")
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window
            .find_by_label("관심사 추가")
            .value()
            .is_none_or(str::is_empty));
        assert_eq!(window.find_by_label("학과").value(), Some("선택 안 함"));
        assert_eq!(
            window.find_by_label("학업 단계").value(),
            Some("선택 안 함")
        );
    });
    assert!(harness
        .core(async |app| app.personalization().snapshot().await)
        .interests
        .is_empty());
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn a_picked_topic_is_not_repeated_in_the_direct_row(cx: &mut TestAppContext) {
    let harness = personalization(cx, Some(&seed_interest)).await;
    harness.read(cx, |window, _| {
        assert!(shown(window, CHIP));
        assert!(window
            .find_all_by_role(Role::Label)
            .iter()
            .any(|node| node.value() == Some("직접 추가")));
    });
    harness.read(cx, |window, cx| {
        click_in(window, "page", "장학금", cx);
    });
    harness
        .until(cx, |window, _| shown(window, "교내 장학금"))
        .await;
    harness.read(cx, |window, _| {
        // The picker's lit chip is the one control for 장학금; the direct
        // row keeps only interests that no chip represents.
        assert!(shown(window, "장학금"));
        assert!(!shown(window, "장학금 관심 수정"));
        assert!(shown(window, CHIP));
    });
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn suggesting_an_interest_opens_its_children_and_keeps_focus(cx: &mut TestAppContext) {
    let harness = personalization(cx, None).await;
    harness.read(cx, |window, _| assert!(!shown(window, "교내 장학금")));
    for _ in 0..30 {
        if harness.read(cx, |window, _| focused(window.find_by_label("장학금"))) {
            break;
        }
        harness.press(cx, "tab");
    }
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("장학금")))
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| shown(window, "교내 장학금"))
        .await;
    harness.read(cx, |window, _| {
        let category = window.find_by_label("장학금");
        assert_eq!(category.expanded(), Some(true));
        assert!(focused(category));
    });
    harness.press(cx, "tab");
    harness.read(cx, |window, _| {
        assert!(focused(window.find_by_label("교내 장학금")))
    });
    harness.press(cx, "enter");
    harness
        .until(cx, |window, _| {
            let item = window.find_by_label("교내 장학금");
            item.checked() == Some(true) && focused(item)
        })
        .await;
    assert!(harness
        .core(async |app| app.personalization().snapshot().await)
        .interests
        .iter()
        .any(|interest| interest.name == "교내 장학금"));
    harness.finish(cx).await;
}

#[gpui_kit::test]
async fn today_pick_feedback_can_be_reversed_without_opening_the_reader(cx: &mut TestAppContext) {
    const NOTICE: &str = "새 장학금 안내";
    let harness = Harness::open(
        cx,
        Start {
            extensions: &[extensions::NOTICES, extensions::RECOMMENDATIONS],
            seed: Some(&|store, board| {
                let mut item = notice(0, NOTICE);
                item.published_at = jiff::ZonedDateTime::now().date().to_string();
                store.upsert_article(board, &item, false).map(drop)
            }),
            ..Start::default()
        },
    )
    .await;
    let label = format!("{NOTICE} 관심 없어요");
    harness.until(cx, |window, _| enabled(window, &label)).await;
    for on in [true, false] {
        harness.settle_motion(cx);
        harness.read(cx, |window, cx| {
            if on {
                click_in(window, "page", &label, cx);
            } else {
                assert!(shown(window, "관심 없음으로 표시했습니다."));
                click(window, "되돌리기", cx);
            }
        });
        harness
            .until(cx, |window, _| {
                window.try_find_by_label(&label).is_some_and(|button| {
                    button.checked() == Some(on) && button.disabled() != Some(true)
                })
            })
            .await;
    }
    let interested = format!("{NOTICE} 관심 있어요");
    harness.read(cx, |window, cx| click_in(window, "page", &interested, cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(&interested).checked() == Some(true)
        })
        .await;
    harness.read(cx, |window, cx| click_in(window, "page", &label, cx));
    harness
        .until(cx, |window, _| shown(window, "되돌리기"))
        .await;
    harness.settle_motion(cx);
    harness.read(cx, |window, cx| click(window, "되돌리기", cx));
    harness
        .until(cx, |window, _| {
            window.find_by_label(&interested).checked() == Some(true)
        })
        .await;
    harness.read(cx, |window, _| {
        assert!(window.try_find("reader-title").is_none())
    });
    harness.finish(cx).await;
}
