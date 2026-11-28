//! Backup and restore in 데이터 및 정보: the Tauri pane's two actions
//! (`BackupSettings.svelte`) with its wording, until the real pane (#351)
//! adds the backup preview and the rest of the page.

use crate::{
    backend::Backend,
    dialog,
    theme::{self, spacing, text},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::oneshot;

const BACKUP_NAME: &str = "Rhythm-backup.rhythm-backup";
const RESTORE_WARNING: &str = "지금 데이터를 이 백업으로 바꿉니다. 지금 데이터는 복구용으로 남겨 둡니다.\n\n복원하면 Rhythm이 종료됩니다. 직접 다시 열면 복원이 끝납니다.\n\n계속할까요?";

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
            notice: None,
            error: None,
        };
        this.check_restore_support(cx);
        this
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
                    Ok(_) => this.notice = Some("백업을 만들었습니다.".into()),
                    Err(error) => this.error = Some(error.into()),
                }
                this.finish(cx);
            });
        })
        .detach();
    }

    /// Picks a backup, has core check it, asks, then stages the restore,
    /// after which core has Rhythm quit and the next launch finishes it.
    fn restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.operation.is_some() || !matches!(self.restore_support, Some(Ok(()))) {
            return;
        }
        self.notice = None;
        self.error = None;
        let source = dialog::open_path("선택", cx);
        let window = window.window_handle();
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
            // A file that is not a usable backup stops here, before the question.
            let Ok(inspect) = this.update(cx, |this, cx| {
                let id = this.start(cx);
                let source = source.clone();
                cx.global::<Backend>()
                    .run(move |app| async move { app.backup().inspect(source, id).await })
            }) else {
                return;
            };
            let inspected = inspect.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(error) = &inspected {
                    this.error = Some(error.clone().into());
                }
                this.finish(cx);
            });
            if inspected.is_err() {
                return;
            }
            let Ok(answer) = cx.update_window(window, |_, window, cx| {
                dialog::confirm(RESTORE_WARNING, "복원하고 종료", window, cx)
            }) else {
                return;
            };
            if !answer.await {
                return;
            }
            let (exit, exited) = oneshot::channel();
            let Ok(restore) = this.update(cx, |this, cx| {
                let id = this.start(cx);
                cx.global::<Backend>().run(move |app| async move {
                    app.backup()
                        .restore(source, true, id, move || {
                            let _ = exit.send(());
                        })
                        .await
                })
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
        let restore_detail = match &self.restore_support {
            None => Some(SharedString::from("복원할 수 있는지 확인하는 중입니다.")),
            Some(Err(reason)) => Some(format!("복원할 수 없습니다. {reason}").into()),
            Some(Ok(())) => None,
        };
        let row = |title: &'static str, detail: Option<SharedString>| {
            div()
                .h_flex()
                .justify_between()
                .gap_4()
                .py_2()
                .border_b_1()
                .border_color(palette.line)
                .child(
                    div()
                        .v_flex()
                        .gap_0p5()
                        .child(text::TITLE.apply(div()).child(title))
                        .when_some(detail, |row, detail| {
                            row.child(
                                text::META
                                    .apply(div())
                                    .text_color(palette.secondary)
                                    .child(detail),
                            )
                        }),
                )
        };
        div()
            .v_flex()
            .max_w(spacing::SETTINGS_PANE)
            .child(text::TITLE.apply(div()).pb_1().child("백업 및 복원"))
            .when(self.restored, |pane| {
                pane.child(
                    div()
                        .pb_2()
                        .text_color(palette.secondary)
                        .child("지난번에 준비한 복원을 마쳤습니다."),
                )
            })
            .child(
                row("백업 만들기", None).child(
                    Button::new("backup-create")
                        .label(if busy {
                            "처리 중…"
                        } else {
                            "백업 파일 저장"
                        })
                        .disabled(busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.create(cx))),
                ),
            )
            .child(
                row("백업에서 복원", restore_detail)
                    .when(matches!(self.restore_support, Some(Err(_))), |row| {
                        row.child(
                            Button::new("backup-recheck")
                                .ghost()
                                .label("다시 확인")
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.check_restore_support(cx)
                                })),
                        )
                    })
                    .child(
                        Button::new("backup-restore")
                            .label(if busy {
                                "검사 중…"
                            } else {
                                "백업 파일 선택"
                            })
                            .disabled(busy || !matches!(self.restore_support, Some(Ok(()))))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.restore(window, cx)
                            })),
                    ),
            )
            .when(busy, |pane| {
                pane.child(
                    row(
                        if self.cancelling {
                            "취소하고 임시 파일을 정리하는 중…"
                        } else {
                            "작업 중…"
                        },
                        None,
                    )
                    .child(
                        Button::new("backup-cancel")
                            .ghost()
                            .label(if self.cancelling {
                                "취소 요청됨"
                            } else {
                                "작업 취소"
                            })
                            .disabled(self.cancelling)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.cancel(cx))),
                    ),
                )
            })
            .when_some(self.notice.clone(), |pane, notice| {
                pane.child(div().pt_2().child(notice))
            })
            .when_some(self.error.clone(), |pane, error| {
                pane.child(div().pt_2().text_color(palette.danger).child(error))
            })
    }
}
