//! 공지 피드 (#351) shows the signed notice
//! feed's age, how its last sync ended, the boards the server keeps failing
//! on and 지금 받기, at the top of the 게시판 pane.
//!
//! A [`FeedPane`] reads `App::feed().status()` when it is made and then
//! every second while a sync runs, else every ten seconds, as long as it
//! lives and the `sogang_notices` extension is on (core refuses the status
//! while it is off). Only 지금 받기 syncs, on its click.

use super::widgets::Hint;
use crate::a11y::RevealExt as _;
use crate::states::error_line;
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    backend::Backend,
    clock::{self, ClockFormat},
    fonts,
    reader::archive_error,
    theme::{self, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{button::Button, spinner::Spinner, Sizable as _, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::feed::{state::FeedBoard, FeedStatus};
use std::time::Duration;

const HINT: &str = "서버가 30분마다 학교 게시판을 모아 서명한 공지 목록입니다. Rhythm은 서명을 확인한 뒤에만 반영합니다. 본문과 첨부 파일은 공지를 열 때 학교 사이트에서 받습니다.";
const OFFLINE: &str = "인터넷에 연결되지 않았습니다. 연결되면 다시 받습니다.";
const FAILING_TITLE: &str = "요즘 새 소식을 받지 못한 게시판";

const TICK: Duration = Duration::from_secs(1);

/// The poll's pace: every tick while a sync runs, otherwise every tenth.
#[derive(Default)]
struct Cadence {
    wait: u32,
}

impl Cadence {
    /// One one-second tick; whether to read the status now.
    fn due(&mut self, running: bool) -> bool {
        if !running {
            self.wait += 1;
            if self.wait < 10 {
                return false;
            }
        }
        self.wait = 0;
        true
    }
}

/// The state beside 지금 받기 (`.feed-state`): a spinner while a sync runs.
#[derive(Debug, PartialEq, Eq)]
struct StateLine {
    spinner: bool,
    text: String,
}

fn state_line(
    feed: Option<&FeedStatus>,
    now: &jiff::ZonedDateTime,
    clock: ClockFormat,
) -> Option<StateLine> {
    let feed = feed?;
    let (spinner, text) = if feed.running {
        (true, "받는 중".to_owned())
    } else {
        (
            false,
            match feed.checked_at.as_deref() {
                Some(checked) => format!(
                    "마지막 확인 {}",
                    crate::sidebar::checked_label(checked, now, clock)
                ),
                None => "아직 받지 않음".to_owned(),
            },
        )
    };
    Some(StateLine { spinner, text })
}

/// What shows under the bar once no sync runs.
#[derive(Debug, PartialEq)]
struct Notes<'a> {
    /// The last sync's error, for `update_required` and `failed`.
    error: Option<&'a str>,
    offline: bool,
    stale: bool,
    failing: &'a [FeedBoard],
}

fn notes(feed: &FeedStatus) -> Option<Notes<'_>> {
    if feed.running {
        return None;
    }
    let result = feed.result.as_deref();
    Some(Notes {
        error: matches!(result, Some("update_required" | "failed"))
            .then(|| feed.error.as_deref())
            .flatten(),
        offline: result == Some("offline"),
        stale: feed.stale && !matches!(result, Some("offline" | "update_required")),
        failing: &feed.failing_boards,
    })
}

fn stale_line(feed: &FeedStatus, clock: ClockFormat) -> String {
    format!(
        "{} 이후 새 공지가 들어오지 않았습니다.",
        clock::archive_date(feed.generated_at.as_deref(), Some(clock))
    )
}

fn failing_line(board: &FeedBoard, clock: ClockFormat) -> String {
    match board.last_success_at.as_deref() {
        Some(value) => format!(
            "{} 이후 소식 없음",
            clock::archive_date(Some(value), Some(clock))
        ),
        None => "아직 받은 소식 없음".to_owned(),
    }
}

pub(crate) enum FeedEvent {
    /// A 지금 받기 sync ended with a new status, so the sidebar and its
    /// counts can follow it.
    Synced,
}

impl EventEmitter<FeedEvent> for FeedPane {}

pub(crate) struct FeedPane {
    enabled: bool,
    clock: ClockFormat,
    feed: Option<FeedStatus>,
    /// 지금 받기 is running.
    busy: bool,
    /// A status read is running; a tick skips while one is.
    reading: bool,
    /// A failed 지금 받기, kept until the next one starts.
    error: Option<SharedString>,
    /// A failed status read; the next read that works clears it.
    status_error: Option<SharedString>,
    cadence: Cadence,
    _poll: Task<()>,
}

impl FeedPane {
    pub(crate) fn new(enabled: bool, clock: ClockFormat, cx: &mut Context<Self>) -> Self {
        // Ends when the pane is dropped, which drops the task.
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(TICK).await;
            if this.update(cx, |this, cx| this.tick(cx)).is_err() {
                return;
            }
        });
        let mut this = Self {
            enabled,
            clock,
            feed: None,
            busy: false,
            reading: false,
            error: None,
            status_error: None,
            cadence: Cadence::default(),
            _poll: poll,
        };
        if enabled {
            this.load(cx);
        }
        this
    }

    pub(crate) fn set_context(
        &mut self,
        enabled: bool,
        clock: ClockFormat,
        cx: &mut Context<Self>,
    ) {
        if (self.enabled, self.clock) != (enabled, clock) {
            self.enabled = enabled;
            self.clock = clock;
            cx.notify();
        }
    }

    fn running(&self) -> bool {
        self.feed.as_ref().is_some_and(|feed| feed.running)
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.enabled || self.reading {
            return;
        }
        if self.cadence.due(self.running()) {
            self.load(cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.feed().status().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = false;
                match result {
                    Ok(feed) => {
                        this.feed = Some(feed);
                        this.status_error = None;
                    }
                    Err(error) => this.status_error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 지금 받기: syncs now, or waits for the sync already running.
    fn sync(&mut self, cx: &mut Context<Self>) {
        if !self.enabled || self.busy || self.running() {
            return;
        }
        self.busy = true;
        self.error = None;
        if let Some(feed) = &mut self.feed {
            feed.running = true;
        }
        cx.notify();
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.feed().sync().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(feed) => {
                        this.feed = Some(feed);
                        cx.emit(FeedEvent::Synced);
                    }
                    Err(error) => {
                        this.error = Some(archive_error(&error).into());
                        this.load(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn notes(&self, feed: &FeedStatus, palette: &Palette, cx: &App) -> Option<Div> {
        let notes = notes(feed)?;
        let clock = self.clock;
        Some(
            div()
                .v_flex()
                .when_some(notes.error, |body, error| {
                    body.child(error_line(
                        "feed-result-error",
                        error.to_owned(),
                        None,
                        palette,
                    ))
                })
                .when(notes.offline, |body| body.child(footnote_line(OFFLINE, cx)))
                .when(notes.stale, |body| {
                    // `.archive-error` without `role="alert"`.
                    body.child(
                        div()
                            .py(px(10.))
                            .text_size(px(12.))
                            .line_height(relative(1.8))
                            .text_color(palette.danger)
                            .child(stale_line(feed, clock)),
                    )
                })
                .when(!notes.failing.is_empty(), |body| {
                    body.child(
                        // `.popover-subtitle`
                        a11y::text_node(
                            div()
                                .mt(px(10.))
                                .text_size(px(12.))
                                .font_weight(fonts::weight(650))
                                .text_color(palette.text),
                            FAILING_TITLE,
                        ),
                    )
                    .child(
                        // `.feed-failing`
                        div()
                            .id("feed-failing")
                            .test_support()
                            .role(Role::List)
                            .aria_label(FAILING_TITLE)
                            .v_flex()
                            .gap(px(4.))
                            .mt(px(6.))
                            .text_size(px(13.))
                            .children(notes.failing.iter().enumerate().map(|(index, board)| {
                                let line = failing_line(board, clock);
                                div()
                                    .id(("feed-failing-board", index))
                                    .test_support()
                                    .role(Role::ListItem)
                                    .aria_label(format!("{} · {}", board.name, line))
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(4.))
                                    .child(board.name.clone())
                                    .child(
                                        // `.muted`
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(palette.secondary)
                                            .child(format!("· {line}")),
                                    )
                            })),
                    )
                }),
        )
    }
}

/// `.footnote`, without the top margin of a pane's closing note.
fn footnote_line(text: impl Into<SharedString>, cx: &App) -> a11y::Node {
    crate::states::footnote(text, crate::theme::palette(cx)).mt(px(4.))
}

impl Render for FeedPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let running = self.running();
        let now = clock::local_now();
        let state = state_line(self.feed.as_ref(), &now, self.clock);
        let error = self.error.clone().or_else(|| self.status_error.clone());
        let notes = self
            .feed
            .as_ref()
            .and_then(|feed| self.notes(feed, &palette, cx));
        div()
            .id("feed-settings")
            .role(Role::Group)
            .aria_label("공지 받기")
            .v_flex()
            .mb(px(20.))
            .section(
                "feed-toolbar",
                // `.feed-bar`
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(22.))
                    .child(
                        div()
                            .id("feed-settings-title")
                            .role(Role::Heading)
                            .aria_level(2)
                            .aria_label("공지 받기")
                            .text_size(px(13.))
                            .font_weight(fonts::weight(650))
                            .child("공지 받기"),
                    )
                    .child(
                        Button::new("feed-sync")
                            .outline()
                            .small()
                            .label("지금 받기")
                            .disabled(!self.enabled || self.busy || running)
                            // The only way this pane starts a sync.
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.sync(cx))),
                    )
                    .child(
                        // `.feed-state`
                        div()
                            .id("feed-state")
                            .test_support()
                            // Named, not live: it ages with the clock.
                            .role(Role::Status)
                            .when_some(state.as_ref(), |line, state| {
                                line.aria_label(state.text.clone())
                            })
                            .flex_1()
                            .min_w_0()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .ml(px(6.))
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .tabular()
                            .when_some(state, |line, state| {
                                line.when(state.spinner, |line| line.child(Spinner::new().xsmall()))
                                    .child(state.text)
                            }),
                    )
                    .child(Hint::new("공지 받기", HINT).key("공지 피드")),
            )
            .when_some(error, |pane, error| {
                pane.section(
                    "feed-error",
                    error_line("feed-error", error, None, &palette),
                )
            })
            .when_some(notes, |pane, notes| pane.section("feed-notes", notes))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        failing_line, notes, stale_line, state_line, Cadence, ClockFormat, FeedBoard, FeedStatus,
        StateLine,
    };

    fn feed() -> FeedStatus {
        FeedStatus {
            running: false,
            generated_at: None,
            checked_at: None,
            stale: false,
            result: None,
            error: None,
            failing_boards: Vec::new(),
        }
    }

    #[test]
    fn the_poll_runs_every_tick_during_a_sync_and_every_tenth_otherwise() {
        let mut cadence = Cadence::default();
        let idle: Vec<bool> = (0..20).map(|_| cadence.due(false)).collect();
        assert_eq!(
            idle.iter()
                .enumerate()
                .filter(|(_, due)| **due)
                .map(|(i, _)| i)
                .collect::<Vec<_>>(),
            [9, 19]
        );
        assert!(cadence.due(true));
        assert!(cadence.due(true));
        // A sync that ends starts the count again.
        assert!((0..9).all(|_| !cadence.due(false)));
        assert!(cadence.due(false));
    }

    /// 2026-11-29 15:00 in Seoul, the afternoon of the checked labels.
    fn now() -> jiff::ZonedDateTime {
        jiff::civil::date(2026, 11, 29)
            .at(15, 0, 0, 0)
            .to_zoned_datetime(jiff::tz::TimeZone::fixed(jiff::tz::Offset::constant(9)))
            .unwrap()
    }

    #[test]
    fn the_state_line_names_the_last_check() {
        let clock = ClockFormat::TwentyFour;
        assert_eq!(state_line(None, &now(), clock), None);
        assert_eq!(
            state_line(Some(&feed()), &now(), clock),
            Some(StateLine {
                spinner: false,
                text: "아직 받지 않음".into()
            })
        );
        // The manifest's publication time belongs to the stale warning, not
        // to the standing line beside the button.
        let generated = FeedStatus {
            generated_at: Some("2026-11-20".into()),
            ..feed()
        };
        assert_eq!(
            state_line(Some(&generated), &now(), clock),
            Some(StateLine {
                spinner: false,
                text: "아직 받지 않음".into()
            })
        );
        let checked = FeedStatus {
            checked_at: Some("2026-11-29T03:05:00Z".into()),
            ..generated
        };
        assert_eq!(
            state_line(Some(&checked), &now(), clock),
            Some(StateLine {
                spinner: false,
                text: "마지막 확인 오늘 12:05".into()
            })
        );
        let yesterday = FeedStatus {
            checked_at: Some("2026-11-28T03:05:00Z".into()),
            ..feed()
        };
        assert_eq!(
            state_line(Some(&yesterday), &now(), ClockFormat::Twelve),
            Some(StateLine {
                spinner: false,
                text: "마지막 확인 11월 28일".into()
            })
        );
        let running = FeedStatus {
            running: true,
            ..checked
        };
        assert_eq!(
            state_line(Some(&running), &now(), clock),
            Some(StateLine {
                spinner: true,
                text: "받는 중".into()
            })
        );
    }

    #[test]
    fn notes_wait_for_the_sync_to_end() {
        let running = FeedStatus {
            running: true,
            result: Some("failed".into()),
            error: Some("서명이 올바르지 않습니다.".into()),
            ..feed()
        };
        assert_eq!(notes(&running), None);
    }

    #[test]
    fn each_result_shows_its_own_notes() {
        let with = |result: &str, stale: bool| FeedStatus {
            result: Some(result.into()),
            error: Some("오류".into()),
            stale,
            ..feed()
        };
        // (result, stale) → (error, offline, stale)
        for (result, stale, expected) in [
            ("ok", false, (None, false, false)),
            ("ok", true, (None, false, true)),
            ("failed", false, (Some("오류"), false, false)),
            ("failed", true, (Some("오류"), false, true)),
            ("update_required", true, (Some("오류"), false, false)),
            ("offline", true, (None, true, false)),
        ] {
            let status = with(result, stale);
            let notes = notes(&status).unwrap();
            assert_eq!(
                (notes.error, notes.offline, notes.stale),
                expected,
                "{result} {stale}"
            );
        }
        // The check time is no longer a note: the bar names it.
        let checked = FeedStatus {
            checked_at: Some("2026-11-20 03:00:00".into()),
            ..feed()
        };
        assert_eq!(notes(&checked).unwrap(), notes(&feed()).unwrap());
        // Before the first attempt a stale feed still warns.
        let first = FeedStatus {
            stale: true,
            ..feed()
        };
        assert!(notes(&first).unwrap().stale);
    }

    #[test]
    fn notes_carry_the_failing_boards_and_name_the_last_news() {
        let status = FeedStatus {
            failing_boards: vec![
                FeedBoard {
                    source_id: "a".into(),
                    name: "학사공지".into(),
                    last_success_at: None,
                    consecutive_failures: 4,
                },
                FeedBoard {
                    source_id: "b".into(),
                    name: "장학공지".into(),
                    last_success_at: Some("2026-11-20 03:00:00".into()),
                    consecutive_failures: 3,
                },
            ],
            ..feed()
        };
        let notes = notes(&status).unwrap();
        assert_eq!(notes.failing.len(), 2);
        assert_eq!(
            failing_line(&notes.failing[0], ClockFormat::Twelve),
            "아직 받은 소식 없음"
        );
        assert_eq!(
            failing_line(&notes.failing[1], ClockFormat::Twelve),
            "2026년 11월 20일 오후 12:00 이후 소식 없음"
        );
    }

    #[test]
    fn the_stale_line_names_the_feed_date() {
        assert_eq!(
            stale_line(&feed(), ClockFormat::Twelve),
            "기록 없음 이후 새 공지가 들어오지 않았습니다."
        );
    }
}
