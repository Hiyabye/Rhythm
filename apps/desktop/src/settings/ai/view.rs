//! Drawing AI: 공지 분류's row, model removal, retired models and the
//! advanced section.

use super::{
    model::{
        classification_saved, download_line, download_size_line, embedding_entry, embedding_model,
        folder_label, managed, model_hint, remove_label, remove_message, remove_success,
        retired_detail, retired_models, retired_remove_label, space_line, status_detail, variant,
        Variant, AUTO_HINT, CLASSIFICATION_HINT, CLASSIFICATION_RETRIED, FOLDER_HINT, FOLDER_RESET,
        INSTALL_STARTED, KEEP_FILES_NOTE, LOADING, NO_MODEL, RETIRED_DETAIL,
    },
    Action, AiPane,
};
use crate::a11y::RevealExt as _;
use crate::settings::widgets::{disclosure, group_title, Group, Hint, Row};
use crate::states::{error_line, footnote};
use crate::theme::text::Tabular as _;
use crate::{
    a11y, fonts,
    motion::{self, Enter, EnterExt as _},
    progress::Progress,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{app::AiSnapshot, storage::intelligence::AiModel};

impl AiPane {
    /// 공지 분류's one row: the model, its state and what can be done now.
    fn classification_row(
        &self,
        data: &AiSnapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entry = embedding_entry(&data.catalog);
        let model = embedding_model(&data.models, data.preferences.embedding_model_id.as_deref());
        let busy = self.controls_busy();
        if model.is_none() && entry.is_none() {
            return Row::new(NO_MODEL).into_any_element();
        }
        let enabled = data.preferences.classification_enabled;
        let kind = variant(model, entry);
        let mut state = status_detail(model, enabled, &data.classification);
        if matches!(kind, Variant::Offer { .. }) {
            if let Some(entry) = entry {
                state = format!("{state} · {}", download_size_line(entry));
            }
        }
        let mut row = Row::new("분류 모델")
            .hint(Hint::new("분류 모델", model_hint(model, entry)))
            .detail(state)
            .stacked();
        match (kind, model) {
            (Variant::Installed, Some(model)) => {
                let confirming = self.removal.as_deref() == Some(model.id.as_str());
                let slot = if confirming {
                    self.remove_confirm(model, palette, cx).into_any_element()
                } else {
                    let id = model.id.clone();
                    leading(
                        Button::new("ai-remove-embedding")
                            .link()
                            .role(Role::Button)
                            .label("분류 모델 삭제")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.removal = Some(id.clone());
                                cx.notify();
                            })),
                    )
                    .enter("ai-remove-embedding-fade", Enter::fade(motion::ENTRY_FADE))
                    .into_any_element()
                };
                row = row.control(removal_slot(&model.id, confirming, slot));
                if data.classification.state == "failed" {
                    row = row.control(leading(
                        Button::new("ai-classification-retry")
                            .link()
                            .role(Role::Button)
                            .label("분류 다시 시도")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.action(
                                    Action::Classification(enabled),
                                    CLASSIFICATION_RETRIED,
                                    cx,
                                )
                            })),
                    ));
                }
            }
            (Variant::Downloading, Some(model)) => {
                row = row
                    .control(
                        // `.ai-progress`
                        div()
                            .v_flex()
                            .gap(px(4.))
                            .mt(px(6.))
                            .text_size(px(11.))
                            .text_color(palette.secondary)
                            .child(Progress::new("ai-download", "분류 모델 내려받기").value(
                                model.downloaded_bytes as f64,
                                model.expected_bytes.unwrap_or(0) as f64,
                            ))
                            .child(a11y::label("ai-download-line", download_line(model)).tabular()),
                    )
                    .control(leading(
                        Button::new("ai-cancel-download")
                            .outline()
                            .small()
                            .label("중단")
                            .disabled(self.cancelling)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.cancel_download(cx)),
                            ),
                    ));
            }
            (Variant::Verifying, _) => {
                row = row.control(
                    a11y::live_status("ai-verifying", "파일 확인 중")
                        .text_size(px(12.))
                        .line_height(relative(1.5))
                        .text_color(palette.secondary),
                );
            }
            (Variant::Offer { reinstall, resume }, _) => {
                if let Some(entry) = entry {
                    let catalog_id = entry.id.clone();
                    row = row.control(leading(
                        Button::new("ai-install")
                            .primary()
                            .small()
                            .label(if resume {
                                "이어서 설치"
                            } else if reinstall {
                                "다시 설치"
                            } else {
                                "분류 모델 설치"
                            })
                            .disabled(busy)
                            // The only way a model download starts.
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.action(
                                    Action::Install(catalog_id.clone()),
                                    INSTALL_STARTED,
                                    cx,
                                )
                            })),
                    ));
                }
            }
            _ => {}
        }
        if let Some(error) = model.and_then(|model| model.error.clone()) {
            row = row.control(error_line("ai-model-error", error, None, palette));
        }
        row.into_any_element()
    }

    /// The installed model's own row: 새 공지 자동 분류's switch and its ⓘ.
    fn auto_classification_row(&self, data: &AiSnapshot, cx: &mut Context<Self>) -> Row {
        let enabled = data.preferences.classification_enabled;
        let busy = self.controls_busy();
        Row::new("새 공지 자동 분류")
            .hint(Hint::new("새 공지 자동 분류", AUTO_HINT))
            .control(
                Switch::new("ai-classification-enabled")
                    .checked(enabled)
                    .disabled(busy)
                    .accessibility_label("새 공지 자동 분류")
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.action(
                            Action::Classification(*checked),
                            classification_saved(*checked),
                            cx,
                        )
                    })),
            )
    }

    /// The removal confirmation appears inline below the model.
    fn remove_confirm(
        &self,
        model: &AiModel,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let busy = self.controls_busy();
        let keep_files = managed(model);
        let id = model.id.clone();
        let remove = {
            let id = id.clone();
            let success = remove_success(model, false);
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.action(
                    Action::Remove {
                        id: id.clone(),
                        keep_files: false,
                    },
                    success,
                    cx,
                )
            }
        };
        let keep = {
            let id = id.clone();
            let success = remove_success(model, true);
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.action(
                    Action::Remove {
                        id: id.clone(),
                        keep_files: true,
                    },
                    success,
                    cx,
                )
            }
        };
        div()
            .id(SharedString::from(format!("ai-confirm-{id}")))
            .role(Role::Group)
            .aria_label(format!("{} 삭제 확인", model.name))
            .v_flex()
            // `.ai-confirm`'s margin, on top of the stacked row's gap.
            .mt(px(10.))
            .px(px(14.))
            .py(px(12.))
            .border_1()
            .border_color(palette.line_strong)
            .rounded(radius::CARD)
            .bg(palette.surface)
            .text_size(px(12.))
            .text_color(palette.text)
            .child(a11y::text_node(div(), remove_message(model)))
            .when(keep_files, |confirm| {
                confirm.child(footnote(KEEP_FILES_NOTE, crate::theme::palette(cx)).mt(px(4.)))
            })
            .child(
                actions()
                    .child(
                        Button::new(SharedString::from(format!("ai-confirm-remove-{id}")))
                            .outline()
                            .small()
                            .label(remove_label(model))
                            .disabled(busy)
                            .on_click(cx.listener(remove)),
                    )
                    .when(keep_files, |actions| {
                        actions.child(
                            Button::new(SharedString::from(format!("ai-confirm-keep-{id}")))
                                .link()
                                .role(Role::Button)
                                .label("파일을 남기고 목록에서 제거")
                                .disabled(busy)
                                .on_click(cx.listener(keep)),
                        )
                    })
                    .child(
                        Button::new(SharedString::from(format!("ai-confirm-cancel-{id}")))
                            .link()
                            .role(Role::Button)
                            .label("취소")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.removal = None;
                                cx.notify();
                            })),
                    ),
            )
            .enter(
                SharedString::from(format!("ai-confirm-fade-{id}")),
                Enter::fade(motion::ENTRY_FADE),
            )
    }

    fn retired_row(&self, model: &AiModel, palette: &Palette, cx: &mut Context<Self>) -> Row {
        let row = Row::new(model.name.clone())
            .detail(retired_detail(model))
            .detail(RETIRED_DETAIL)
            .stacked();
        if self.removal.as_deref() == Some(model.id.as_str()) {
            let confirm = self.remove_confirm(model, palette, cx);
            return row.control(removal_slot(&model.id, true, confirm));
        }
        let id = model.id.clone();
        let fade = SharedString::from(format!("ai-retired-remove-fade-{id}"));
        let slot = actions()
            .child(
                Button::new(SharedString::from(format!("ai-retired-remove-{id}")))
                    .link()
                    .role(Role::Button)
                    .label(retired_remove_label(model))
                    .disabled(self.controls_busy())
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.removal = Some(id.clone());
                        cx.notify();
                    })),
            )
            .enter(fade, Enter::fade(motion::ENTRY_FADE));
        row.control(removal_slot(&model.id, false, slot))
    }

    /// 고급: this device and the model folder.
    fn advanced(
        &self,
        data: &AiSnapshot,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let busy = self.controls_busy();
        let storage = &data.model_storage;
        let open = self.advanced_open;
        let mut folder = Row::new(folder_label(storage.custom))
            .hint(Hint::new("모델 설치 폴더", FOLDER_HINT))
            .detail(space_line(storage.available_bytes))
            .stacked()
            .control(
                // `.path`: held to the row's width, where GPUI breaks a
                // word longer than the line anywhere, as `overflow-wrap:
                // anywhere` does.
                div()
                    .w_full()
                    .min_w_0()
                    .font_family(fonts::MONO)
                    .text_size(px(11.))
                    .line_height(relative(1.7))
                    .text_color(palette.secondary)
                    .child(storage.directory.clone()),
            );
        if let Some(error) = storage.error.clone() {
            folder = folder.control(error_line("ai-storage-error", error, None, palette));
        }
        folder = folder.control(
            actions()
                .child(
                    Button::new("ai-choose-folder")
                        .outline()
                        .small()
                        .label("설치 폴더 선택")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.choose_folder(cx)),
                        ),
                )
                .child(
                    Button::new("ai-reset-folder")
                        .link()
                        .role(Role::Button)
                        .label("기본 위치로 되돌리기")
                        .disabled(busy || !storage.custom)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.action(Action::ResetFolder, FOLDER_RESET, cx)
                        })),
                ),
        );
        // `.advanced`
        div()
            .v_flex()
            .items_start()
            .mt(px(28.))
            .section(
                "ai-advanced-toggle",
                // `.advanced>summary`
                disclosure(
                    "ai-advanced",
                    "고급",
                    open,
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    }),
                    cx,
                )
                .text_size(px(13.))
                .px(px(4.)),
            )
            .section(
                "ai-advanced-content",
                // The 10 px under the summary folds away with the content.
                div().w_full().children(
                    motion::presence("ai-advanced-presence", open.then_some(()), window, cx).map(
                        |shown| {
                            shown.reveal(
                                div().w_full().pt(px(10.)).child(
                                    div()
                                        .v_flex()
                                        .child(group_title("모델 설치 폴더", None))
                                        .child(Group::new("ai-folder").row(folder)),
                                ),
                                px(0.),
                            )
                        },
                    ),
                ),
            )
    }
}

/// A model's 삭제 and its confirmation share one slot, which eases between
/// their heights as one gives way to the other.
fn removal_slot(id: &str, confirming: bool, control: impl IntoElement) -> motion::Morph {
    motion::morph(
        SharedString::from(format!("ai-removal-{id}")),
        if confirming { "confirm" } else { "remove" },
        control,
    )
}

/// A button at its own width at the start of a stacked row.
fn leading(button: Button) -> Div {
    div().h_flex().child(button)
}

/// `.popover-actions`: buttons at the end of the row.
fn actions() -> Div {
    div()
        .h_flex()
        .items_center()
        .justify_end()
        .gap(px(14.))
        .mt(px(8.))
}

impl Render for AiPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let loading = self.data.is_none() && self.fetch_error.is_none();
        let body = self.data.as_ref().map(|data| {
            let retired = retired_models(&data.models);
            let installed =
                embedding_model(&data.models, data.preferences.embedding_model_id.as_deref())
                    .is_some_and(|model| model.status == "installed");
            let classification =
                Group::new("ai-classification").row(self.classification_row(data, &palette, cx));
            let classification = if installed {
                classification.row(self.auto_classification_row(data, cx))
            } else {
                classification
            };
            div()
                .v_flex()
                .section(
                    "ai-classification-title",
                    group_title(
                        "공지 분류",
                        Some(Hint::new("공지 분류", CLASSIFICATION_HINT)),
                    ),
                )
                .section("ai-classification", classification)
                .when(!retired.is_empty(), |body| {
                    let rows: Vec<_> = retired
                        .iter()
                        .map(|model| self.retired_row(model, &palette, cx))
                        .collect();
                    body.section(
                        "ai-retired-title",
                        group_title("더 이상 제공하지 않는 모델", None),
                    )
                    .section(
                        "ai-retired",
                        Group::new("ai-retired")
                            .list("더 이상 제공하지 않는 모델")
                            .rows(rows),
                    )
                })
                .section("ai-advanced", self.advanced(data, &palette, window, cx))
        });
        div()
            .id("ai-settings")
            .v_flex()
            .when(loading, |pane| {
                // `.loading`
                pane.section(
                    "ai-loading",
                    a11y::live_status("ai-loading", LOADING)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when_some(self.error.clone(), |pane, error| {
                pane.section("ai-error", error_line("ai-error", error, None, &palette))
            })
            .when_some(self.fetch_error.clone(), |pane, error| {
                pane.section(
                    "ai-fetch-error",
                    error_line("ai-fetch-error", error, None, &palette),
                )
                .section(
                    "ai-retry",
                    div().h_flex().child(
                        Button::new("ai-refetch")
                            .link()
                            .role(Role::Button)
                            .label("모델 정보 다시 확인")
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.refresh(cx);
                                cx.notify();
                            })),
                    ),
                )
            })
            .when_some(body, |pane, body| pane.section("ai-body", body))
    }
}
