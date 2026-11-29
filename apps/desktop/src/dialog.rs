//! Dialogs and hand-offs to the OS (#345): the confirmation modal every
//! consequential action asks through, the native open and save panels, and
//! the two ways a notice reaches outside the app (its original page in the
//! browser and a downloaded file shown in the file manager).

use crate::{
    a11y::{self, LiveRegion as _},
    backend::Backend,
};
use gpui_kit::{
    accesskit,
    component::{
        dialog::{DialogButtonProps, ANIMATION_DURATION},
        WindowExt as _,
    },
    App, FocusHandle, KeyBinding, NoAction, PathPromptOptions, Window,
};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    path::PathBuf,
    rc::Rc,
    time::Duration,
};
use tokio::sync::oneshot;

/// Takes Return away from the dialog itself. gpui-base binds it to the
/// dialog's confirm action, which then ran even with keyboard focus on 취소
/// (a restore staged and Rhythm quit). Without it Return activates only the
/// focused button, and does nothing before one has focus. Call after
/// `gpui_kit::init`, so this binding outranks gpui-base's.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction {}, Some("Dialog"))]);
}

/// Asks before a consequential action, as `confirmAction` does in the Tauri
/// app. Only `ok_label` answers yes; 취소, Escape and a window closed under
/// the modal all answer no, so a caller must never act on anything but
/// `true`. Keyboard focus starts on 취소.
pub(crate) fn confirm(
    message: &str,
    ok_label: &str,
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = bool> + 'static {
    let answer = confirm_with_error(message, ok_label, window, cx);
    async move { answer.await.unwrap_or(false) }
}

/// Lets a caller distinguish an interrupted dialog from a negative answer.
pub(crate) fn confirm_with_error(
    message: &str,
    ok_label: &str,
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = Result<bool, oneshot::error::RecvError>> + 'static {
    let (sender, receiver) = oneshot::channel();
    let sender = Rc::new(RefCell::new(Some(sender)));
    let confirmed = Rc::new(Cell::new(false));
    let message = message.to_owned();
    let ok_label = ok_label.to_owned();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let confirmed_on_ok = confirmed.clone();
        let confirmed_on_close = confirmed.clone();
        let sender = sender.clone();
        // gpui-component's AlertDialog does not pass a name to its
        // `AlertDialog` node, so the title and message are our own named
        // nodes, the message announced as the dialog opens.
        alert
            .confirm()
            .title(a11y::heading("confirm-title", 2, "Rhythm"))
            .description(
                a11y::label("confirm-message", message.clone()).live(accesskit::Live::Assertive),
            )
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok_label.clone())
                    .cancel_text("취소"),
            )
            .on_ok(move |_, _, _| {
                confirmed_on_ok.set(true);
                true
            })
            // Runs after OK, 취소 and Escape alike.
            .on_close(move |_, _, cx| {
                let Some(sender) = sender.borrow_mut().take() else {
                    return;
                };
                let confirmed = confirmed_on_close.get();
                if !confirmed {
                    // 취소 and Escape close at once, focus already back.
                    let _ = sender.send(false);
                    return;
                }
                // OK closes with the exit animation, and gpui-component
                // then puts focus back on the element that opened the
                // dialog, whether or not it is still drawn. The action runs
                // after that, so the focus it moves (the next row after a
                // removal, a heading) is not undone, and it starts from its
                // own button as `a11y::Opener::unmoved` expects.
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(*ANIMATION_DURATION + RESTORE_MARGIN)
                        .await;
                    let _ = sender.send(true);
                })
                .detach();
            })
    });
    // Opening focuses the dialog itself, synchronously.
    if let Some(dialog) = window.focused(cx) {
        focus_cancel(dialog, window, CANCEL_FOCUS_TRIES);
    }
    receiver
}

/// How long after gpui-component's own restore (its exit animation) a
/// confirmed action starts: a frame or two, so the restore has run.
const RESTORE_MARGIN: Duration = Duration::from_millis(50);

/// Frames' worth of attempts to move focus onto 취소; the first normally
/// succeeds.
const CANCEL_FOCUS_TRIES: u8 = 3;

/// Moves keyboard focus from the opened dialog to 취소 (user decision,
/// 2026-11-30), so Return and Space cancel and Tab reaches the action.
/// gpui-base gives no handle on its footer buttons, so focus steps to the
/// dialog's first tab stop, which is 취소: the footer renders it before the
/// action, and the dialog draws after the page, so its stops follow the
/// dialog's own node. Tab stops are known only after the dialog has drawn,
/// and next-frame callbacks run before their frame draws, so this waits two
/// frames, and if focus did not land inside the dialog it hands focus back
/// and tries again.
fn focus_cancel(dialog: FocusHandle, window: &Window, tries: u8) {
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            // Focus already moved on (the user, or the dialog closed).
            if !dialog.is_focused(window) {
                return;
            }
            window.focus_next(cx);
            let inside = window
                .focused(cx)
                .is_some_and(|focused| focused != dialog && dialog.contains(&focused, window));
            if !inside {
                window.focus(&dialog, cx);
                if tries > 1 {
                    focus_cancel(dialog, window, tries - 1);
                }
            }
        });
    });
}

/// The native save panel, starting with `suggested_name`. `Ok(None)` when
/// the user cancelled. The panel has no file-type filter (GPUI offers none),
/// so the suggested name carries the extension.
pub(crate) fn save_path(
    suggested_name: &str,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, String>> + 'static {
    // An empty folder lets the OS pick its usual starting place.
    let receiver = cx.prompt_for_new_path(std::path::Path::new(""), Some(suggested_name));
    async move {
        match receiver.await {
            Ok(Ok(path)) => Ok(path),
            Ok(Err(_)) | Err(_) => {
                Err("저장 창을 열지 못했습니다. 파일 접근 권한을 확인해 주세요.".into())
            }
        }
    }
}

/// The native open panel for one file, its confirm button reading `button`
/// (GPUI sets no panel title). `Ok(None)` when the user cancelled.
pub(crate) fn open_path(
    button: &str,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, String>> + 'static {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: Some(button.to_owned().into()),
    });
    async move {
        match receiver.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
            Ok(Err(_)) | Err(_) => {
                Err("파일 선택 창을 열지 못했습니다. 파일 접근 권한을 확인해 주세요.".into())
            }
        }
    }
}

/// The native open panel for one folder, its confirm button reading
/// `button`. GPUI can neither title the panel nor choose the folder it
/// starts in. `Ok(None)` when the user cancelled.
pub(crate) fn pick_folder(
    button: &str,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, String>> + 'static {
    let receiver = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some(button.to_owned().into()),
    });
    async move {
        match receiver.await {
            Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
            // The Tauri command's wording.
            Ok(Err(_)) | Err(_) => Err("폴더 선택 창을 열지 못했습니다.".into()),
        }
    }
}

/// Opens a notice's original page in the OS browser. Call it only from the
/// user's own click: core accepts only the links it allows
/// (`original_link`), and the browser, never the app, loads the page.
pub(crate) fn open_original(url: &str, cx: &App) -> Result<(), String> {
    let link = rhythm_core::app::original_link(url)?;
    cx.open_url(link.as_str());
    Ok(())
}

/// Shows an archived file in Finder or Explorer, selected and never opened.
/// Core checks that the file belongs to the archive and still exists.
pub(crate) fn reveal_resource(
    id: i64,
    cx: &mut App,
) -> impl Future<Output = Result<(), String>> + 'static {
    let task = cx.global::<Backend>().run(move |app| async move {
        let path = app.archive().resource_to_reveal(id).await?;
        // Explorer selection through core, which never runs the file.
        #[cfg(windows)]
        {
            let root = app.data_root().to_path_buf();
            tokio::task::spawn_blocking(move || {
                rhythm_core::archive::windows_reveal::reveal(&root, &path)
            })
            .await
            .map_err(|_| REVEAL_FAILED.to_owned())??;
            Ok(None::<PathBuf>)
        }
        #[cfg(not(windows))]
        Ok(Some(path))
    });
    let cx = cx.to_async();
    async move {
        // Finder's selection, which only shows the file.
        if let Some(path) = task.await? {
            cx.update(|cx| cx.reveal_path(&path));
        }
        Ok(())
    }
}

#[cfg(windows)]
const REVEAL_FAILED: &str = "저장 폴더를 열지 못했습니다. 데이터 저장 위치를 확인해 주세요.";
