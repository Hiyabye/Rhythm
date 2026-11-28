//! The 캘린더 page's `.ics` export, with the Tauri page's wording
//! (`CalendarView.svelte`), until the page itself (#348).

use crate::{backend::Backend, dialog, theme};
use gpui_kit::{
    base::Disableable as _,
    component::{button::Button, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};

const CALENDAR_NAME: &str = "Rhythm-calendar.ics";

#[derive(Default)]
pub(crate) struct CalendarExport {
    busy: bool,
    notice: Option<SharedString>,
    error: Option<SharedString>,
}

impl CalendarExport {
    fn export(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.notice = None;
        self.error = None;
        let destination = dialog::save_path(CALENDAR_NAME, cx);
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
                this.busy = true;
                cx.notify();
                cx.global::<Backend>()
                    .run(move |app| async move { app.calendar().export(&destination).await })
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(export) => {
                        this.notice = Some(exported(export.todos, export.deadlines).into())
                    }
                    Err(error) => this.error = Some(error.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

/// The Tauri page's message, word for word.
fn exported(todos: usize, deadlines: usize) -> String {
    let parts: Vec<String> = [(todos, "할 일"), (deadlines, "마감")]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, name)| format!("{name} {count}개"))
        .collect();
    format!(
        "{}를 내보냈습니다. 내보낸 파일은 Rhythm이 관리하지 않습니다. 일정이 바뀌면 다시 내보내 주세요.",
        parts.join("와 ")
    )
}

impl Render for CalendarExport {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        div()
            .v_flex()
            .items_start()
            .gap_2()
            .child(
                Button::new("calendar-export")
                    .label("내보내기")
                    .tooltip("완료하지 않은 할 일과 남은 eClass 마감을 .ics 파일로 저장합니다.")
                    .disabled(self.busy)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.export(cx))),
            )
            .when_some(self.notice.clone(), |page, notice| page.child(notice))
            .when_some(self.error.clone(), |page, error| {
                page.child(div().text_color(palette.danger).child(error))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::exported;

    #[test]
    fn export_message_matches_the_tauri_page() {
        assert!(exported(2, 3).starts_with("할 일 2개와 마감 3개를 내보냈습니다."));
        assert!(exported(0, 1).starts_with("마감 1개를 내보냈습니다."));
        assert!(exported(4, 0).starts_with("할 일 4개를 내보냈습니다."));
    }
}
