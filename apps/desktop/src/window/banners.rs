//! The page column's banners (the window's error, a finished restore, an
//! available update) and the save notice.

use super::{MainWindow, PageFocus};
use crate::{
    a11y::{self, LiveRegion as _},
    archive::count,
    backend::Backend,
    icon::{icon, Name},
    motion,
    nav::{Page, Pane},
    settings,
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

fn banner_frame(id: &'static str, role: Role, label: String, palette: &Palette) -> a11y::Node {
    let error = role == Role::Alert;
    let color = if error {
        palette.danger
    } else {
        palette.accent
    };
    div()
        .id(id)
        .test_support()
        .role(role)
        .aria_label(label)
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .p_3()
        .rounded(radius::PANEL)
        .border_1()
        .when(error, |banner| {
            banner
                .text_color(palette.danger)
                .border_color(palette.danger)
        })
        .when(!error, |banner| {
            banner.bg(palette.pane).border_color(palette.line)
        })
        .child(icon(Name::Info).size(px(16.)).text_color(color))
}

fn banner_copy(
    [title_id, detail_id]: [&'static str; 2],
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    color: Rgba,
) -> Div {
    div()
        .v_flex()
        .flex_1()
        .min_w(px(180.))
        .child(text::HEADLINE.apply(a11y::heading(title_id, 2, title)))
        .child(text::BODY.apply(a11y::label(detail_id, detail).text_color(color)))
}

impl MainWindow {
    /// The window's error and whether it offers 다시 시도 (nothing has
    /// loaded yet).
    pub(super) fn error_banner(
        &self,
        (error, retry): &(SharedString, bool),
        cx: &Context<Self>,
    ) -> a11y::Live {
        let title = "작업을 완료하지 못했습니다";
        let palette = theme::palette(cx);
        let mut banner = banner_frame(
            "shell-error",
            Role::Alert,
            format!("{title}. {error}"),
            palette,
        )
        .child(banner_copy(
            ["shell-error-title", "shell-error-detail"],
            title,
            error.clone(),
            palette.danger,
        ));
        if *retry {
            banner = banner.child(
                Button::new("shell-error-retry")
                    .link()
                    .small()
                    .label("다시 시도")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.error = None;
                        this.load(None, cx);
                        cx.notify();
                    })),
            );
        }
        banner.live(accesskit::Live::Assertive)
    }

    /// What the restore banner says after its title, while a finished
    /// restore is announced.
    pub(super) fn restore_detail(cx: &App) -> Option<String> {
        let outcome = cx.try_global::<RestoreAnnouncement>()?.0.as_ref()?;
        let mut detail = format!(
            "공지 {}건과 첨부 자료 {}개를 복원하고 무결성을 확인했습니다.",
            count(outcome.documents()),
            count(outcome.resources()),
        );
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
        banner_frame(
            "restore-banner",
            Role::Status,
            format!("{title}. {detail}"),
            palette,
        )
        .child(banner_copy(
            ["restore-banner-title", "restore-banner-detail"],
            title,
            detail,
            palette.secondary,
        ))
        .child(
            Button::new("restore-banner-dismiss")
                .link()
                .small()
                .label("닫기")
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    cx.global_mut::<RestoreAnnouncement>().0 = None;
                    cx.notify();
                })),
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
        motion::presence("save-notice-presence", notice, window, cx)
            .map(|shown| settings::save_notice(&shown, cx))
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
        banner_frame(
            "update-banner",
            Role::Status,
            format!("{title}. {detail}"),
            palette,
        )
        .child(banner_copy(
            ["update-banner-title", "update-banner-detail"],
            title,
            detail,
            palette.secondary,
        ))
        .child(
            div()
                .h_flex()
                .gap_2()
                .child(
                    Button::new("update-banner-open")
                        .link()
                        .small()
                        .label("업데이트 보기")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_settings(Pane::Data, cx);
                            this.focus_to = Some(PageFocus::About);
                        })),
                )
                .child(
                    Button::new("update-banner-dismiss")
                        .link()
                        .small()
                        .label("나중에")
                        .on_click(move |_, _, cx| {
                            cx.global_mut::<UpdateAnnouncement>().dismissed_version =
                                Some(version.clone());
                        }),
                ),
        )
        .live(accesskit::Live::Polite)
    }
}
