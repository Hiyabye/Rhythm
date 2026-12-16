//! Dialogs and hand-offs to the OS (#345): the confirmation modal every
//! consequential action asks through, the native open and save panels, and
//! the two ways a notice reaches outside the app (its original page in the
//! browser and a downloaded file shown in the file manager).

use crate::{
    a11y::{self, LiveRegion as _},
    backend::Backend,
    theme::text,
};
use gpui_kit::{
    accesskit,
    component::{button::ButtonVariant, dialog::DialogButtonProps, WindowExt as _},
    div, App, KeyBinding, NoAction, ParentElement as _, PathPromptOptions, Styled as _, Window,
};
use std::{cell::RefCell, future::Future, path::PathBuf, rc::Rc};
use tokio::sync::oneshot;

/// Takes Return away from the dialog itself. gpui-base binds it to the
/// dialog's confirm action, which then ran even with keyboard focus on 취소
/// (a restore staged and Rhythm quit). Without it Return activates only the
/// focused button, and does nothing before one has focus. Call after
/// `gpui_kit::init`, so this binding outranks gpui-base's.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", NoAction {}, Some("Dialog"))]);
}

/// What confirming does, which sets the confirm button's style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Normal,
    /// Removes something for good: the confirm button takes the danger
    /// style, the cue macOS alerts give for an irreversible action.
    Destructive,
}

impl Kind {
    fn ok_variant(self) -> ButtonVariant {
        match self {
            Kind::Normal => ButtonVariant::Primary,
            Kind::Destructive => ButtonVariant::Danger,
        }
    }
}

/// Asks before a consequential action. `question` is the dialog's heading
/// and `detail` the text under it, which names what changes and what is
/// kept; an empty `detail` leaves the heading alone. Only `ok_label`
/// answers yes; 취소, Escape and a window closed under the modal all answer
/// no, so a caller must never act on anything but `true`. Keyboard focus
/// starts on 취소.
pub(crate) fn confirm(
    question: &str,
    detail: &str,
    ok_label: &str,
    kind: Kind,
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = bool> + 'static {
    let answer = confirm_with_error(question, detail, ok_label, kind, window, cx);
    async move { answer.await.unwrap_or(false) }
}

/// Lets a caller distinguish an interrupted dialog from a negative answer.
pub(crate) fn confirm_with_error(
    question: &str,
    detail: &str,
    ok_label: &str,
    kind: Kind,
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = Result<bool, oneshot::error::RecvError>> + 'static {
    let (sender, receiver) = oneshot::channel();
    let sender = Rc::new(RefCell::new(Some(sender)));
    let question = question.to_owned();
    let detail = detail.to_owned();
    let ok_label = ok_label.to_owned();
    window.open_alert_dialog(cx, move |alert, _, _| {
        let sender_on_ok = sender.clone();
        let sender_on_close = sender.clone();
        // AlertDialog derives its name and description from plain strings.
        // Keep the heading and the detail as separate accessibility nodes.
        // Focus lands on 취소, so both announce themselves: the question
        // first, then the detail after it.
        let alert = alert
            .confirm()
            // Drawn outside the window roots, so the app's font features are
            // set here again, on plain wrappers that add no accessibility node.
            .title(
                div().font_features(text::features()).child(
                    a11y::heading("confirm-title", 2, question.clone())
                        .live(accesskit::Live::Assertive),
                ),
            );
        let alert = if detail.is_empty() {
            alert
        } else {
            alert.description(div().font_features(text::features()).child(
                a11y::label("confirm-message", detail.clone()).live(accesskit::Live::Polite),
            ))
        };
        alert
            .button_props(
                DialogButtonProps::default()
                    .ok_text(ok_label.clone())
                    .ok_variant(kind.ok_variant())
                    .cancel_text("취소"),
            )
            // Restore the opener immediately while the exit animation plays.
            // `a11y::Opener::unmoved` checks focus there before handing it
            // to the next row or heading. The default close defers restoration
            // until the exit animation ends.
            .on_ok(move |_, window, cx| {
                window.close_dialog(cx);
                if let Some(sender) = sender_on_ok.borrow_mut().take() {
                    let _ = sender.send(true);
                }
                // Closed already; gpui-component must not close it again.
                false
            })
            // 취소 and Escape close at once, focus already back.
            .on_close(move |_, _, _| {
                if let Some(sender) = sender_on_close.borrow_mut().take() {
                    let _ = sender.send(false);
                }
            })
    });
    receiver
}

/// Makes the user's Documents folder the working directory on Windows. The
/// file panels get no starting folder (GPUI's open panel takes none), so
/// Windows opens the app's last-used folder or else the working directory
/// when it holds files: the install folder for launches from the shortcuts,
/// the `Run` value or an update. Documents is Windows' own fallback, so the
/// first panel opens there and later ones keep the last-used folder.
#[cfg(windows)]
pub(crate) fn start_in_documents() {
    let Some(documents) = dirs::document_dir() else {
        return;
    };
    if let Err(error) = std::env::set_current_dir(&documents) {
        eprintln!("문서 폴더를 작업 폴더로 정하지 못했습니다: {error}");
    }
}

/// The native save panel, starting with `suggested_name`. `Ok(None)` when
/// the user cancelled. The panel has no file-type filter (GPUI offers none),
/// so the suggested name carries the extension.
pub(crate) fn save_path(
    suggested_name: &str,
    cx: &App,
) -> impl Future<Output = Result<Option<PathBuf>, String>> + 'static {
    // An empty folder lets the OS pick its usual starting place
    // (`start_in_documents` on Windows).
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

#[cfg(test)]
mod tests {
    use super::Kind;
    use gpui_kit::component::button::ButtonVariant;

    #[test]
    fn only_a_destructive_confirmation_takes_the_danger_button() {
        assert_eq!(Kind::Destructive.ok_variant(), ButtonVariant::Danger);
        assert_eq!(Kind::Normal.ok_variant(), ButtonVariant::Primary);
    }
}
