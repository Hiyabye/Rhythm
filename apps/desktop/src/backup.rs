//! Backup and restore in 데이터 및 정보 (`BackupSettings.svelte`, with its
//! wording): save a backup, or pick one, have core inspect it, check what it
//! holds (복원할 백업 확인), confirm and stage the restore, after which Rhythm
//! quits without relaunching and the next launch finishes it.

use crate::a11y::RevealExt as _;
use crate::{
    a11y::{self, LiveRegion as _},
    archive::count,
    backend::Backend,
    clock::{self, ClockFormat},
    dialog,
    reader::archive_size,
    settings::widgets::{group_title, Group, Hint, Row},
    theme,
};
use chrono::{DateTime, Datelike as _, Local, TimeZone};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        spinner::Spinner,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::backup::BackupPreview;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::sync::oneshot;

const BACKUP_NAME: &str = "Rhythm-backup.rhythm-backup";
const RESTORE_WARNING: &str = "지금 데이터를 이 백업으로 바꿉니다. 지금 데이터는 복구용으로 남겨 둡니다.\n\n복원하면 Rhythm이 종료됩니다. 직접 다시 열면 복원이 끝납니다.\n\n계속할까요?";
const HINT: &str = "설정, 공지, 첨부 자료를 파일 하나에 담습니다. 파일은 암호화되지 않으니 안전한 곳에 보관하세요. AI 모델 파일은 포함하지 않습니다. 복원하면 Rhythm이 종료되고, 직접 다시 열면 복원이 끝납니다.";
const PREVIEW_NOTE: &str =
    "모델 파일은 포함되지 않습니다. 복원하면 Rhythm이 종료되며, 직접 다시 열어야 복원이 끝납니다.";

/// When a backup was made (`createdAt`): its Unix seconds as the Korean
/// numeric date with the time and seconds in the clock format; anything else
/// as it is.
fn created_at<Z: TimeZone>(value: &str, format: ClockFormat, zone: &Z) -> String {
    let Some(at) = value
        .parse::<i64>()
        .ok()
        .and_then(|seconds| DateTime::from_timestamp(seconds, 0))
    else {
        return value.to_owned();
    };
    let local = at.with_timezone(zone).naive_local();
    format!(
        "{}. {}. {}. {}",
        local.year(),
        local.month(),
        local.day(),
        clock::time(local.time(), true, format)
    )
}

/// The 복원할 백업 확인 line: what the backup holds and when it was made.
fn preview_line<Z: TimeZone>(preview: &BackupPreview, format: ClockFormat, zone: &Z) -> String {
    format!(
        "공지 {}건 · 첨부 자료 {}개 ({}) · {}",
        count(preview.documents),
        count(preview.resources),
        archive_size(Some(preview.resource_bytes)),
        created_at(&preview.created_at, format, zone)
    )
}

/// A new ID for core's backup operation registry, which refuses a reused one.
fn operation_id() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("gpui-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

pub(crate) struct BackupPane {
    /// The running backup, inspection or restore, which 작업 취소 cancels.
    operation: Option<String>,
    cancelling: bool,
    /// `None` while the check runs, then why restore cannot run, if it cannot.
    restore_support: Option<Result<(), String>>,
    /// This launch finished a restore that the previous one staged.
    restored: bool,
    /// The backup picked and inspected, waiting for 이 백업으로 복원.
    selected: Option<(PathBuf, BackupPreview)>,
    /// The window's clock setting, for the backup's creation time.
    clock: ClockFormat,
    notice: Option<SharedString>,
    error: Option<SharedString>,
}

impl BackupPane {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let restored = cx
            .global::<Backend>()
            .app
            .backup()
            .restore_outcome()
            .is_some();
        let mut this = Self {
            operation: None,
            cancelling: false,
            restore_support: None,
            restored,
            selected: None,
            clock: ClockFormat::Twelve,
            notice: None,
            error: None,
        };
        this.check_restore_support(cx);
        this
    }

    pub(crate) fn set_clock(&mut self, clock: ClockFormat, cx: &mut Context<Self>) {
        if self.clock != clock {
            self.clock = clock;
            cx.notify();
        }
    }

    fn check_restore_support(&mut self, cx: &mut Context<Self>) {
        self.restore_support = None;
        // Core's own error is the reason restore cannot run.
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.backup().restore_support() });
        cx.spawn(async move |this, cx| {
            let support = task.await;
            let _ = this.update(cx, |this, cx| {
                this.restore_support = Some(support);
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, cx: &mut Context<Self>) -> String {
        let id = operation_id();
        self.operation = Some(id.clone());
        self.cancelling = false;
        self.notice = None;
        self.error = None;
        cx.notify();
        id
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        self.operation = None;
        self.cancelling = false;
        cx.notify();
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_some() {
            return;
        }
        self.notice = None;
        self.error = None;
        let destination = dialog::save_path(BACKUP_NAME, cx);
        cx.spawn(async move |this, cx| {
            let destination = match destination.await {
                Ok(Some(destination)) => destination,
                Ok(None) => return,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(error.into());
                        cx.notify();
                    });
                    return;
                }
            };
            let Ok(task) = this.update(cx, |this, cx| {
                let id = this.start(cx);
                cx.global::<Backend>()
                    .run(move |app| async move { app.backup().create(destination, id).await })
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(made) => {
                        this.notice = Some(
                            format!(
                                "백업을 만들었습니다(공지 {}건, 첨부 자료 {}개).",
                                count(made.documents),
                                count(made.resources)
                            )
                            .into(),
                        )
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                this.finish(cx);
            });
        })
        .detach();
    }

    /// Picks a backup and has core check it; one that is not a usable
    /// backup stops here, a usable one waits under 복원할 백업 확인.
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.operation.is_some() || !matches!(self.restore_support, Some(Ok(()))) {
            return;
        }
        self.notice = None;
        self.error = None;
        let source = dialog::open_path("선택", cx);
        cx.spawn(async move |this, cx| {
            let source = match source.await {
                Ok(Some(source)) => source,
                Ok(None) => return,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.error = Some(error.into());
                        cx.notify();
                    });
                    return;
                }
            };
            let Ok(inspect) = this.update(cx, |this, cx| {
                this.selected = None;
                let id = this.start(cx);
                let source = source.clone();
                cx.global::<Backend>()
                    .run(move |app| async move { app.backup().inspect(source, id).await })
            }) else {
                return;
            };
            let inspected = inspect.await;
            let _ = this.update(cx, |this, cx| {
                match inspected {
                    Ok(preview) => this.selected = Some((source, preview)),
                    Err(error) => this.error = Some(error.into()),
                }
                this.finish(cx);
            });
        })
        .detach();
    }

    /// Asks, then stages the restore of the checked backup, after which core
    /// has Rhythm quit and the next launch finishes it.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation.is_some() || !matches!(self.restore_support, Some(Ok(()))) {
            return;
        }
        let Some((source, _)) = self.selected.clone() else {
            return;
        };
        self.notice = None;
        self.error = None;
        let answer = dialog::confirm(RESTORE_WARNING, "복원하고 종료", window, cx);
        cx.spawn(async move |this, cx| {
            if !answer.await {
                return;
            }
            let (exit, exited) = oneshot::channel();
            let Ok(Some(restore)) = this.update(cx, |this, cx| {
                // While the question was open another operation may have
                // started, or the preview may have been cleared or replaced:
                // stage only the backup the question was about.
                let same = this
                    .selected
                    .as_ref()
                    .is_some_and(|(selected, _)| *selected == source);
                if this.operation.is_some() || !same {
                    return None;
                }
                let id = this.start(cx);
                Some(cx.global::<Backend>().run(move |app| async move {
                    app.backup()
                        .restore(source, true, id, move || {
                            let _ = exit.send(());
                        })
                        .await
                }))
            }) else {
                return;
            };
            let result = restore.await;
            // Core asks for the exit once the restore is staged, and also
            // after a failed step that left its journal: quit either way, and
            // never relaunch (the next manual launch finishes the restore).
            if exited.await.is_ok() {
                cx.update(|cx| cx.quit());
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = result {
                    this.error = Some(error.into());
                }
                this.finish(cx);
            });
        })
        .detach();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.operation.clone().filter(|_| !self.cancelling) else {
            return;
        };
        self.cancelling = true;
        cx.notify();
        let accepted = cx.global::<Backend>().app.backup().cancel(&id);
        match accepted {
            Ok(true) => {
                self.notice =
                    Some("취소를 요청했습니다. 진행 중인 작업을 정리하는 중입니다.".into())
            }
            Ok(false) => {
                self.notice = Some(
                    "이미 마무리 단계라 취소할 수 없습니다. 작업이 끝날 때까지 기다려 주세요."
                        .into(),
                )
            }
            Err(error) => {
                self.cancelling = false;
                self.error = Some(error.into());
            }
        }
    }
}

impl Render for BackupPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let busy = self.operation.is_some();
        let can_restore = matches!(self.restore_support, Some(Ok(())));
        let mut restore_row = Row::new("백업에서 복원");
        match &self.restore_support {
            None => restore_row = restore_row.detail("복원할 수 있는지 확인하는 중입니다."),
            Some(Err(reason)) => {
                restore_row = restore_row
                    .detail(format!("복원할 수 없습니다. {reason}"))
                    .control(
                        Button::new("backup-recheck")
                            .ghost()
                            .small()
                            .label("다시 확인")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.check_restore_support(cx)
                            })),
                    )
            }
            Some(Ok(())) => {}
        }
        let restore_row = restore_row.control(
            Button::new("backup-restore")
                .outline()
                .small()
                .label(if busy {
                    "검사 중…"
                } else {
                    "백업 파일 선택"
                })
                .disabled(busy || !can_restore)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.choose(cx))),
        );
        let busy_row = busy.then(|| {
            // `.busy-line`
            let message = if self.cancelling {
                "취소하고 임시 파일을 정리하는 중…"
            } else {
                "작업 중…"
            };
            let line = div()
                .h_flex()
                .items_center()
                .gap(px(6.))
                .flex_1()
                .text_size(px(12.))
                .text_color(palette.secondary)
                .child(Spinner::new().xsmall())
                .child(message);
            div()
                .id("backup-busy")
                .role(Role::Status)
                .aria_label(message)
                .test_support()
                .live(accesskit::Live::Polite)
                .h_flex()
                .items_center()
                .gap(px(10.))
                .min_h(px(46.))
                .px(px(14.))
                .py(px(8.))
                .child(line)
                .child(
                    Button::new("backup-cancel")
                        .ghost()
                        .small()
                        .label(if self.cancelling {
                            "취소 요청됨"
                        } else {
                            "작업 취소"
                        })
                        .disabled(self.cancelling)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                )
        });
        let preview_row = self.selected.as_ref().map(|(_, preview)| {
            Row::new("복원할 백업 확인")
                .detail(preview_line(preview, self.clock, &Local))
                .detail(PREVIEW_NOTE)
                .stacked()
                .control(
                    // `.popover-actions`
                    div()
                        .h_flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            Button::new("backup-restore-confirm")
                                .primary()
                                .small()
                                .label("이 백업으로 복원")
                                .disabled(busy || !can_restore)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.restore(window, cx)
                                })),
                        )
                        .child(
                            Button::new("backup-preview-cancel")
                                .ghost()
                                .small()
                                .label("취소")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.selected = None;
                                    cx.notify();
                                })),
                        ),
                )
        });
        div()
            .v_flex()
            .section(
                "backup-title",
                group_title("백업 및 복원", Some(Hint::new("백업 및 복원", HINT))),
            )
            .when(self.restored, |pane| {
                pane.section(
                    "backup-restored",
                    a11y::text_node(
                        div().pb_2().text_color(palette.secondary),
                        "지난번에 준비한 복원을 마쳤습니다.",
                    ),
                )
            })
            .section(
                "backup-controls",
                Group::new("backup")
                    .row(
                        Row::new("백업 만들기").control(
                            Button::new("backup-create")
                                .outline()
                                .small()
                                .label(if busy {
                                    "처리 중…"
                                } else {
                                    "백업 파일 저장"
                                })
                                .disabled(busy)
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.create(cx)),
                                ),
                        ),
                    )
                    .row(restore_row)
                    .rows(busy_row)
                    .rows(preview_row),
            )
            // `.archive-error` and `.archive-feedback`
            .when_some(self.error.clone(), |pane, error| {
                pane.section(
                    "backup-error",
                    div()
                        .py(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger)
                        .child(error),
                )
            })
            .when_some(self.notice.clone(), |pane, notice| {
                pane.section(
                    "backup-notice",
                    div()
                        .my(px(8.))
                        .text_size(px(12.))
                        .line_height(relative(1.6))
                        .text_color(palette.secondary)
                        .child(notice),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{created_at, preview_line, BackupPreview, ClockFormat};
    use chrono::FixedOffset;

    fn preview(created_at: &str) -> BackupPreview {
        BackupPreview {
            format_version: 1,
            created_at: created_at.into(),
            database_schema: 33,
            documents: 1234,
            resources: 56,
            resource_bytes: 3 * 1024 * 1024 + 300_000,
            includes_model_weights: false,
        }
    }

    #[test]
    fn the_preview_line_counts_the_backup_and_dates_it_in_the_clock_format() {
        let seoul = FixedOffset::east_opt(9 * 3600).unwrap();
        // 2025-11-29 07:10:05 UTC, 16:10:05 in Seoul.
        let backup = preview("1764400205");
        assert_eq!(
            preview_line(&backup, ClockFormat::Twelve, &seoul),
            "공지 1,234건 · 첨부 자료 56개 (3.3 MB) · 2025. 11. 29. 오후 4:10:05"
        );
        assert_eq!(
            preview_line(&backup, ClockFormat::TwentyFour, &seoul),
            "공지 1,234건 · 첨부 자료 56개 (3.3 MB) · 2025. 11. 29. 16:10:05"
        );
    }

    #[test]
    fn a_creation_time_that_is_not_seconds_is_shown_as_it_is() {
        let utc = FixedOffset::east_opt(0).unwrap();
        assert_eq!(created_at("test", ClockFormat::Twelve, &utc), "test");
        assert_eq!(
            created_at("0", ClockFormat::Twelve, &utc),
            "1970. 1. 1. 오전 12:00:00"
        );
    }
}
