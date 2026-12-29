//! The page column's banners (the window's error, a finished restore, an
//! available update) and the save notice.

use super::{MainWindow, NoticeAction};
use crate::{
    a11y::{self, LiveRegion as _},
    archive::count,
    backend::Backend,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _},
    nav::{Link, Page},
    reader,
    theme::{self, radius, text, Palette},
};
use gpui_kit::{
    component::{
        button::{Button, ButtonVariants as _},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{app::UpdateInfo, backup::RestoreOutcome};

fn toast_status(notice: SharedString) -> a11y::Live {
    div()
        .id("save-notice")
        .role(Role::Status)
        .aria_label(notice)
        .test_support()
        .live(accesskit::Live::Polite)
}

/// The save notice (`.save-notice`): bottom right of the window, rising 8 px
/// as it appears and fading out as it leaves. Its key changes with every
/// notice so each one animates.
fn toast(
    shown: &motion::Presence<(SharedString, u64)>,
    undo: bool,
    action: Option<NoticeAction>,
    cx: &mut Context<MainWindow>,
) -> impl IntoElement {
    let (notice, key) = shown.value.clone();
    let palette = theme::palette(cx);
    toast_status(notice.clone())
        .absolute()
        .right(px(28.))
        .bottom(px(24.))
        .h_flex()
        .items_center()
        .gap(px(8.))
        .px(px(17.))
        .py(px(12.))
        .border_1()
        .border_color(palette.line)
        .rounded(px(5.))
        .bg(palette.surface)
        .text_color(palette.accent)
        .child(icon(Name::Check).size(px(15.)))
        .child(text::META.apply(div()).child(notice))
        .when(undo, |toast| {
            toast.child(
                Button::new("notice-undo")
                    .small()
                    .link()
                    .role(Role::Button)
                    .label("되돌리기")
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        if this.notice_key == key {
                            this.undo_notice(window, cx);
                        }
                    })),
            )
        })
        .when_some(action, |toast, action| match action {
            NoticeAction::Calendar(day) => toast.child(
                Button::new("notice-calendar")
                    .small()
                    .link()
                    .role(Role::Button)
                    .label("캘린더에서 보기")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.notice_key == key {
                            this.open_link(&Link::Day(day.clone()), cx);
                        }
                    })),
            ),
            NoticeAction::Mail => toast.child(
                Button::new("notice-mail")
                    .small()
                    .link()
                    .role(Role::Button)
                    .label("메일 보기")
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.notice_key == key {
                            this.navigate(Page::Mail, String::new(), String::new(), cx);
                        }
                    })),
            ),
        })
        .map(|notice| shown.fade_out(notice))
        .enter(("save-notice", key), Enter::fade(motion::FLY).from(0., 8.))
}

/// Launch-wide restore report, cleared when the user dismisses it.
pub(super) struct RestoreAnnouncement(pub(super) Option<RestoreOutcome>);

impl Global for RestoreAnnouncement {}

/// An announcement and its dismissal outlive any one main window.
#[derive(Default)]
pub(super) struct UpdateAnnouncement {
    pub(super) available: Option<UpdateInfo>,
    pub(super) dismissed_version: Option<String>,
}

impl Global for UpdateAnnouncement {}

/// A successful check can explicitly clear the announced version.
pub(crate) fn set_update_announcement(available: Option<UpdateInfo>, cx: &mut App) {
    cx.default_global::<UpdateAnnouncement>().available = available;
}

pub(super) fn updater_configured(cx: &App) -> bool {
    cx.try_global::<Backend>()
        .is_some_and(|backend| backend.app.updater().configured())
}

#[cfg(test)]
pub(crate) struct TestUpdateAnnouncementRead {
    pub(crate) release: tokio::sync::oneshot::Receiver<()>,
    pub(crate) finished: tokio::sync::oneshot::Sender<()>,
}

#[cfg(test)]
impl Global for TestUpdateAnnouncementRead {}

pub(super) fn read_update_announcement(cx: &mut App) {
    let read = cx
        .global::<Backend>()
        .run(|app| async move { app.updater().auto_check() });
    #[cfg(test)]
    let held = cx
        .has_global::<TestUpdateAnnouncementRead>()
        .then(|| cx.remove_global::<TestUpdateAnnouncementRead>());
    cx.spawn(async move |cx| {
        let result = read.await;
        #[cfg(test)]
        let finished = if let Some(held) = held {
            let _ = held.release.await;
            Some(held.finished)
        } else {
            None
        };
        if let Ok(Some(info)) = result.map(|state| state.available) {
            cx.update(|cx| {
                // A live event or Settings result, including an explicit
                // clear, takes precedence over this cached read.
                if !cx.has_global::<UpdateAnnouncement>() {
                    set_update_announcement(Some(info), cx);
                }
            });
        }
        #[cfg(test)]
        if let Some(finished) = finished {
            let _ = finished.send(());
        }
    })
    .detach();
}

/// A failed settings read or change, and what failed (the banner's title).
#[derive(Clone, PartialEq)]
pub(crate) struct ShellError {
    pub(crate) title: &'static str,
    pub(crate) message: SharedString,
    /// A settings read, which runs again by itself once maintenance that
    /// refused it ends. A write waits for the person to redo it.
    pub(crate) read: bool,
}

/// How a banner reads: a failure (danger, the warning icon, an alert) or a
/// status.
#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Failure,
    Status,
}

/// The banners' one layout: the icon on the left, copy that wraps in the
/// middle and the actions on the right, which move under the copy when the
/// column is too narrow for both.
fn banner(
    id: &'static str,
    tone: Tone,
    label: String,
    (title_id, title): (&'static str, SharedString),
    [detail_id, detail]: [SharedString; 2],
    actions: Vec<AnyElement>,
    palette: &Palette,
) -> a11y::Node {
    let failure = tone == Tone::Failure;
    let (name, color) = match tone {
        Tone::Failure => (Name::Warning, palette.danger),
        Tone::Status => (Name::Info, palette.accent),
    };
    let detail_color = if failure {
        palette.danger
    } else {
        palette.secondary
    };
    // The icon's box is as tall as the title's line, so it centres on it.
    let first_line = text::HEADLINE.size * text::HEADLINE.line_height;
    let copy = div()
        .v_flex()
        // Reserves room for the copy when choosing whether the actions fit
        // beside it; it grows into the rest and wraps within it.
        .flex_grow(1.)
        .flex_shrink(1.)
        .flex_basis(px(240.))
        .min_w_0()
        .max_w_full()
        .child(text::HEADLINE.apply(a11y::heading(title_id, 2, title)))
        .child(text::BODY.apply(a11y::label(detail_id, detail).text_color(detail_color)));
    div()
        .id(id)
        .test_support()
        .role(if failure { Role::Alert } else { Role::Status })
        .aria_label(label)
        .w_full()
        .h_flex()
        .items_start()
        .gap_3()
        .p_3()
        .rounded(radius::PANEL)
        .border_1()
        .when(failure, |banner| {
            banner
                .text_color(palette.danger)
                .border_color(palette.danger)
        })
        .when(!failure, |banner| {
            banner.bg(palette.pane).border_color(palette.line)
        })
        .child(
            div()
                .flex_shrink_0()
                .h(first_line)
                .flex()
                .items_center()
                .child(icon(name).size(px(16.)).text_color(color)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap_x_3()
                .gap_y_2()
                .child(copy)
                .when(!actions.is_empty(), |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .h_flex()
                            .items_center()
                            .gap_2()
                            .children(actions),
                    )
                }),
        )
}

impl MainWindow {
    /// The window's error and whether it offers 다시 시도 (nothing has
    /// loaded yet), unless maintenance refused a read, which runs again by
    /// itself. Once something has loaded, 닫기 takes it away instead.
    pub(super) fn error_banner(
        &self,
        (error, retry): &(ShellError, bool),
        cx: &Context<Self>,
    ) -> a11y::Live {
        let palette = theme::palette(cx);
        // A read refused by maintenance runs again by itself once it ends,
        // so it offers no 다시 시도 (#779).
        let waits = error.read && reader::is_maintenance(&error.message);
        let mut actions = Vec::new();
        if *retry && !waits {
            actions.push(
                Button::new("shell-error-retry")
                    .link()
                    .small()
                    .label("다시 시도")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.error = None;
                        this.load(None, cx);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        } else if !*retry {
            actions.push(
                Button::new("shell-error-dismiss")
                    .link()
                    .small()
                    .label("닫기")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.error = None;
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        // Maintenance the person started is a wait, not a failure; the
        // title still says what to try again, and a read runs again by
        // itself once maintenance ends.
        if reader::is_maintenance(&error.message) {
            let wait = match error.read {
                true => reader::MAINTENANCE_RETRY,
                false => reader::MAINTENANCE_WAIT,
            };
            return banner(
                "shell-error",
                Tone::Status,
                format!("{}. {wait}", error.title),
                ("shell-error-title", error.title.into()),
                ["shell-error-detail".into(), wait.into()],
                actions,
                palette,
            )
            .live(accesskit::Live::Polite);
        }
        banner(
            "shell-error",
            Tone::Failure,
            format!("{}. {}", error.title, error.message),
            ("shell-error-title", error.title.into()),
            ["shell-error-detail".into(), error.message.clone()],
            actions,
            palette,
        )
        .live(accesskit::Live::Assertive)
    }

    /// What the restore banner says after its title, while a finished
    /// restore is announced. Counts of zero are left out.
    pub(super) fn restore_detail(cx: &App) -> Option<String> {
        let outcome = cx.try_global::<RestoreAnnouncement>()?.0.as_ref()?;
        let documents = format!("공지 {}개", count(outcome.documents()));
        let resources = format!("첨부 자료 {}개", count(outcome.resources()));
        let restored = match (outcome.documents() > 0, outcome.resources() > 0) {
            (true, true) => format!("{documents}와 {resources}를"),
            (true, false) => format!("{documents}를"),
            (false, true) => format!("{resources}를"),
            (false, false) => "데이터를".into(),
        };
        let mut detail = format!("{restored} 복원했습니다.");
        if outcome.unavailable_resources() > 0 {
            detail.push_str(&format!(
                " 백업 당시 내려받지 못한 첨부 자료 {}개는 포함되지 않았습니다.",
                count(outcome.unavailable_resources()),
            ));
        }
        if outcome.models_needing_reinstall() > 0 {
            detail.push_str(&format!(
                " 사용할 수 없는 AI 모델 {}개는 다시 설치해 주세요.",
                count(outcome.models_needing_reinstall()),
            ));
        }
        detail.push_str(" 이전 데이터는 복구용으로 데이터 폴더에 남아 있습니다.");
        Some(detail)
    }

    pub(super) fn restore_banner(detail: String, cx: &Context<Self>) -> a11y::Live {
        let title = "백업 복원을 마쳤습니다";
        let palette = theme::palette(cx);
        banner(
            "restore-banner",
            Tone::Status,
            format!("{title}. {detail}"),
            ("restore-banner-title", title.into()),
            ["restore-banner-detail".into(), detail.into()],
            vec![Button::new("restore-banner-dismiss")
                .link()
                .small()
                .label("닫기")
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.global_mut::<RestoreAnnouncement>().0 = None;
                    cx.notify();
                }))
                .into_any_element()],
            palette,
        )
        .live(accesskit::Live::Polite)
    }

    /// The save notice, kept while it fades out after a change of page.
    pub(super) fn save_notice(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let notice = self.notice.clone().map(|notice| (notice, self.notice_key));
        let action = if self.notice.is_some() {
            self.notice_action.clone()
        } else {
            None
        };
        motion::presence("save-notice-presence", notice, window, cx).map(|shown| {
            toast(
                &shown,
                self.notice.is_some() && self.undo.is_some(),
                action,
                cx,
            )
        })
    }

    /// The version the update banner offers, unless it was put off or the
    /// page is 설정 (which has its own update section).
    pub(super) fn update_version(&self, cx: &App) -> Option<String> {
        if matches!(self.page, Page::Settings(_)) {
            return None;
        }
        let announcement = cx.try_global::<UpdateAnnouncement>()?;
        let info = announcement.available.as_ref()?;
        (announcement.dismissed_version.as_deref() != Some(info.version.as_str()))
            .then(|| info.version.clone())
    }

    pub(super) fn update_banner(version: String, cx: &mut Context<Self>) -> a11y::Live {
        let title = format!("Rhythm {version} 버전을 설치할 수 있습니다");
        let detail = "설정 → 데이터 및 정보에서 내려받으면 서명을 확인하고 설치 여부를 묻습니다. 그 전에는 아무것도 바뀌지 않습니다.";
        let palette = theme::palette(cx);
        banner(
            "update-banner",
            Tone::Status,
            format!("{title}. {detail}"),
            ("update-banner-title", title.into()),
            ["update-banner-detail".into(), detail.into()],
            vec![
                Button::new("update-banner-open")
                    .link()
                    .small()
                    .label("업데이트 보기")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_about(cx)))
                    .into_any_element(),
                Button::new("update-banner-dismiss")
                    .link()
                    .small()
                    .label("나중에")
                    .on_click(move |_, _, cx| {
                        cx.global_mut::<UpdateAnnouncement>().dismissed_version =
                            Some(version.clone());
                    })
                    .into_any_element(),
            ],
            palette,
        )
        .live(accesskit::Live::Polite)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{accesskit, Element as _, Role};

    #[test]
    fn the_action_confirmation_is_polite() {
        let text = "공지 2개를 휴지통으로 옮겼습니다.";
        let status = super::toast_status(text.into());
        let mut node = accesskit::Node::new(status.a11y_role().unwrap());
        status.write_a11y_info(&mut node);
        assert_eq!(node.role(), Role::Status);
        assert_eq!(node.live(), Some(accesskit::Live::Polite));
        assert_eq!(node.value(), Some(text));
    }
}
