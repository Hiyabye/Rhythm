//! Windows notification clicks that arrive as launch arguments (#344): the
//! toast's `rhythm-win:` URI starts Rhythm, or a later launch forwards it to
//! the running one. Core checks the one-use token, shows the main window and
//! emits the click, which `window::apply_event` routes (#345).

use gpui_kit::App;

/// Hands a notification URI among `args` to core. Returns whether `args`
/// were a notification click, so a click never also counts as a launch.
#[cfg(windows)]
pub(crate) fn dispatch(args: &[String], cx: &mut App) -> bool {
    use rhythm_core::{notification, proactive, studium, windows_identity};
    let identity = windows_identity::current();
    let Some(uri) = args.iter().find(|value| {
        [
            &identity.notification_prefix,
            &identity.studium_prefix,
            &identity.reminder_prefix,
        ]
        .iter()
        .any(|prefix| value.starts_with(prefix.as_str()))
    }) else {
        return false;
    };
    if notification::windows::token_from_uri(uri).is_none()
        && studium::notification::token_from_uri(uri).is_none()
        && proactive::reminder_token_from_uri(uri).is_none()
    {
        eprintln!("올바르지 않은 알림 연결을 거부했습니다.");
        return true;
    }
    let Some(backend) = cx.try_global::<crate::backend::Backend>() else {
        return true;
    };
    let uri = uri.clone();
    let task = backend.run(move |app| async move { app.notification_activation(&uri).await });
    cx.spawn(async move |_| {
        if let Err(error) = task.await {
            eprintln!("알림을 열지 못했습니다: {error}");
        }
    })
    .detach();
    true
}

#[cfg(not(windows))]
pub(crate) fn dispatch(_: &[String], _: &mut App) -> bool {
    false
}
