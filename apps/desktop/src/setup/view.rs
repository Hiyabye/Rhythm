//! Drawing the setup flow: the step frame and footer, each step's body, the
//! AI model tile and the summary.

use super::model::{
    boards_step, offers_import, setup_model, summary_rows, tile, Step, StepId, TileBody,
    AI_FOOTNOTE, AI_LOADING, IMPORT_HINT,
};
use crate::a11y::RevealExt as _;
use crate::states::{error_line, footnote};
use crate::theme::text::Tabular as _;
use crate::{
    a11y, fonts,
    icon::{beat, icon, Name},
    motion::{self, Enter, EnterExt as _},
    progress::Progress,
    reader::archive_size,
    settings::widgets::{Group, Hint, Row},
    theme::{self, text, Palette},
    window::MainWindow,
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{intelligence::models::CatalogEntry, storage::intelligence::AiModel};

impl MainWindow {
    /// The setup flow in place of the shell (`.setup-flow`): the brand, the
    /// step indicator, the step's header, error and body, and the footer.
    pub(crate) fn setup_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let steps = self.setup_steps();
        let Some((index, step)) = self.setup_step() else {
            return div().into_any_element();
        };
        let palette = *theme::palette(cx);
        let body = self.setup_body(step.id, cx);
        let Some(setup) = self.setup.as_mut() else {
            return div().into_any_element();
        };
        if std::mem::take(&mut setup.focus_heading) {
            a11y::focus(&setup.heading, window, cx);
        }
        let (heading, scroll, key, shift) = (
            setup.heading.clone(),
            setup.scroll.clone(),
            setup.key,
            12. * setup.direction,
        );
        let last = index + 1 == steps.len();
        let flow = text::BODY
            .apply(div())
            .id("setup-flow")
            .test_support()
            .track_scroll(&scroll)
            .size_full()
            .overflow_y_scroll()
            .bg(palette.bg)
            .text_color(palette.text)
            .pt(px(26.))
            .px(px(16.))
            .pb(px(32.))
            .child(
                // `.setup-column`; every part is scrolled into view as
                // keyboard focus reaches it.
                div()
                    .v_flex()
                    .w_full()
                    .max_w(px(600.))
                    .min_h_full()
                    .mx_auto()
                    .section(
                        "setup-brand",
                        // `.brand`
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .pt(px(2.))
                            .pb(px(18.))
                            .text_size(px(14.))
                            .font_weight(fonts::weight(650))
                            .text_color(palette.text_2)
                            .child(beat(palette.accent))
                            .child("Rhythm"),
                    )
                    .section(
                        "setup-step-indicator",
                        step_indicator(&steps, index, &palette),
                    )
                    .section(
                        "setup-body",
                        // `.setup-body`
                        div()
                            .id("setup-body")
                            .v_flex()
                            .flex_1()
                            .child(
                                div()
                                    .v_flex()
                                    .mb(px(22.))
                                    .child(
                                        text::DISPLAY
                                            .apply(div())
                                            .id("setup-title")
                                            .test_support()
                                            .track_focus(&heading)
                                            .role(Role::Heading)
                                            .aria_level(1)
                                            .aria_label(step.title)
                                            .child(step.title),
                                    )
                                    .child(a11y::text_node(
                                        div().mt(px(4.)).text_color(palette.secondary),
                                        step.line,
                                    )),
                            )
                            .when_some(self.error.clone(), |body, error| {
                                body.child(error_line("setup-error", error.message, None, &palette))
                            })
                            // Each step slides in from the side the user is
                            // moving towards; reduced motion only fades it in.
                            .child(div().v_flex().child(body).enter(
                                ("setup-step", key),
                                Enter::fade(motion::FLY).from(shift, 0.),
                            )),
                    )
                    .child(a11y::reveal(
                        "setup-footer-unit",
                        self.setup_footer(index, last, &palette, cx),
                    )),
            );
        a11y::reveal_scope("setup-scope", &scroll, flow).into_any_element()
    }

    fn setup_footer(
        &self,
        index: usize,
        last: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // `.setup-footer`
        div()
            .h_flex()
            .items_center()
            .gap(px(10.))
            .mt(px(28.))
            .pt(px(14.))
            .border_t_1()
            .border_color(palette.line)
            .when(!last, |footer| {
                footer.child(
                    // It ends the setup, not the step (#742 B10).
                    Button::new("setup-skip")
                        .link()
                        .role(Role::Button)
                        .label("나중에 설정하기")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.finish_setup(cx))),
                )
            })
            .child(
                div()
                    .h_flex()
                    .gap(px(8.))
                    .ml_auto()
                    .when(index > 0, |actions| {
                        actions.child(Button::new("setup-back").outline().label("이전").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.setup_go(index - 1, cx)
                            }),
                        ))
                    })
                    .child(if last {
                        Button::new("setup-finish")
                            .primary()
                            .label("시작하기")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.finish_setup(cx)),
                            )
                    } else {
                        Button::new("setup-next")
                            .primary()
                            .label("다음")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.setup_go(index + 1, cx)
                            }))
                    }),
            )
    }

    fn setup_body(&self, step: StepId, cx: &mut Context<Self>) -> AnyElement {
        let setup = self.setup.as_ref();
        match step {
            // 일반's theme and clock choices, plus the automatic update preference in keyed builds.
            StepId::Start => self
                .general(
                    false,
                    false,
                    setup.and_then(|setup| setup.update_preference.clone()),
                    cx,
                )
                .into_any_element(),
            StepId::Extensions => self.extensions(true, cx).into_any_element(),
            StepId::Boards => div()
                .children(
                    setup
                        .and_then(|setup| setup.sources.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Cybercampus => div()
                .v_flex()
                .children(
                    setup
                        .and_then(|setup| setup.sources.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .children(
                    setup
                        .and_then(|setup| setup.proactive.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Interests => div()
                .children(
                    setup
                        .and_then(|setup| setup.personalization.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Background | StepId::Notifications => div()
                .children(
                    setup
                        .and_then(|setup| setup.proactive.as_ref())
                        .map(|(pane, _)| pane.clone()),
                )
                .into_any_element(),
            StepId::Ai => self.setup_ai(cx).into_any_element(),
            StepId::Done => self.setup_summary(cx).into_any_element(),
        }
    }

    /// The AI step: its own model tile and the footnote.
    fn setup_ai(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let Some(setup) = &self.setup else {
            return div();
        };
        let tile_view = setup.ai.as_ref().and_then(|ai| {
            let (entry, model) = setup_model(&ai.catalog, &ai.models);
            entry.map(|entry| (ai, entry, model))
        });
        div()
            .v_flex()
            .when_some(setup.ai_error.clone(), |step, error| {
                step.section(
                    "setup-ai-error",
                    error_line("setup-ai-error", error, None, &palette),
                )
            })
            .map(|step| match tile_view {
                Some((ai, entry, model)) => step
                    .section(
                        "setup-model",
                        self.model_tile(entry, model, ai.busy, &palette, cx),
                    )
                    .section(
                        "setup-ai-note",
                        footnote(AI_FOOTNOTE, crate::theme::palette(cx)).mx(px(4.)),
                    ),
                None if setup.ai_error.is_none() => step.section(
                    "setup-ai-loading",
                    a11y::live_status("setup-ai-loading", AI_LOADING)
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                ),
                None => step,
            })
    }

    /// `.model-tile` in its `.model-grid` list named 분류 모델.
    fn model_tile(
        &self,
        entry: &CatalogEntry,
        model: Option<&AiModel>,
        installing: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view = tile(model);
        let busy = self.setup.as_ref().is_some_and(|setup| setup.ai_busy) || installing;
        let name = entry.name.clone();
        let catalog_id = entry.id.clone();
        div()
            .id("setup-models")
            .role(Role::List)
            .aria_label("분류 모델")
            .h_flex()
            .child(
                div()
                    .id("setup-model-tile")
                    .role(Role::ListItem)
                    .aria_label(if view.installed {
                        format!("{name} · 설치됨")
                    } else {
                        name.to_string()
                    })
                    .aria_description(format!(
                        "{} · {}",
                        entry.use_case,
                        archive_size(Some(entry.bytes))
                    ))
                    .v_flex()
                    .gap(px(3.))
                    .w(px(280.))
                    .max_w_full()
                    .min_h(px(112.))
                    .pt(px(12.))
                    .pr(px(12.))
                    .pb(px(10.))
                    .pl(px(14.))
                    .border_1()
                    .border_color(palette.line_strong)
                    .rounded(theme::radius::CARD)
                    .bg(palette.surface)
                    .child(
                        div()
                            .h_flex()
                            .items_baseline()
                            .justify_between()
                            .gap(px(8.))
                            .child(
                                a11y::heading("setup-model-name", 2, name.clone())
                                    .text_size(px(14.))
                                    .font_weight(fonts::weight(650)),
                            )
                            .when(view.installed, |heading| {
                                heading.child(
                                    div()
                                        .h_flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_size(px(12.))
                                        .font_weight(fonts::weight(600))
                                        .text_color(palette.accent)
                                        .whitespace_nowrap()
                                        .child(icon(Name::Check).size(px(13.)))
                                        .child("설치됨"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .child(format!(
                                "{} · {}",
                                entry.use_case,
                                archive_size(Some(entry.bytes))
                            )),
                    )
                    .map(|tile| match (&view.body, model) {
                        (TileBody::Progress, Some(model)) => tile.child(
                            // `.ai-progress`
                            div()
                                .v_flex()
                                .gap(px(4.))
                                .mt(px(6.))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(
                                    Progress::new("setup-ai-download", format!("{name} 내려받기"))
                                        .value(
                                            model.downloaded_bytes as f64,
                                            model.expected_bytes.unwrap_or(0) as f64,
                                        ),
                                )
                                .child(div().tabular().child(format!(
                                    "{} / {}",
                                    archive_size(Some(model.downloaded_bytes)),
                                    archive_size(Some(model.expected_bytes.unwrap_or(0)))
                                ))),
                        ),
                        (TileBody::Verifying, _) => tile.child(
                            a11y::live_status("setup-ai-verifying", "파일 확인 중")
                                .text_size(px(12.))
                                .text_color(palette.secondary),
                        ),
                        _ => tile,
                    })
                    .when_some(view.install, |tile, label| {
                        tile.child(
                            // `.model-actions`
                            div()
                                .h_flex()
                                .items_center()
                                .gap(px(10.))
                                .mt_auto()
                                .pt(px(8.))
                                .child(
                                    // Outline, so 다음 stays the step's one primary.
                                    Button::new("setup-ai-install")
                                        .outline()
                                        .small()
                                        .label(label)
                                        .accessibility_label(format!("{name} {label}"))
                                        .disabled(busy)
                                        // The only way the setup flow starts a download.
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.setup_install(catalog_id.clone(), cx)
                                            },
                                        )),
                                ),
                        )
                    }),
            )
    }

    /// 완료: the summary group named 선택한 설정.
    fn setup_summary(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let (Some(setup), Some(snapshot)) = (&self.setup, &self.snapshot) else {
            return div();
        };
        let model = setup
            .ai
            .as_ref()
            .and_then(|ai| setup_model(&ai.catalog, &ai.models).1)
            .map(|model| model.status.as_str());
        let rows = summary_rows(
            &snapshot.extensions,
            setup.sources_list.as_deref(),
            model,
            setup.proactive_settings.as_ref(),
        );
        let boards_step = boards_step(&snapshot.extensions);
        let mut group = Group::new("setup-summary").rows(rows.into_iter().map(|row| {
            let mut line = Row::new(row.label);
            if let Some(detail) = row.detail {
                line = line.detail(detail);
            }
            if let Some(text) = row.value {
                line = line.control(value(text, row.warning, &palette));
            }
            if row.warning {
                line = line.control(
                    Button::new("setup-pick-boards")
                        .link()
                        .small()
                        .label("게시판 고르기")
                        .child(icon(Name::Arrow).size(px(14.)))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.setup_go_to(boards_step, cx)
                        })),
                );
            }
            line
        }));
        if offers_import(
            &snapshot.extensions,
            setup.sources_list.as_deref().unwrap_or_default(),
        ) {
            let mut row = Row::new("사이버캠퍼스 공지·과제")
                .key("사이버캠퍼스 가져오기")
                .hint(
                    Hint::new("사이버캠퍼스 공지·과제", IMPORT_HINT).key("사이버캠퍼스 가져오기"),
                );
            if let Some(message) = &setup.sync_message {
                row = row.detail(message.clone());
            }
            group = group.row(
                row.control(
                    Button::new("setup-import")
                        .outline()
                        .small()
                        .label("지금 받기")
                        .disabled(setup.sync_busy || setup.sync_message.is_some())
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.setup_import(cx))),
                ),
            );
        }
        div()
            .v_flex()
            .when_some(setup.summary_error.clone(), |summary, error| {
                summary.child(error_line("setup-summary-error", error, None, &palette))
            })
            .child(
                div()
                    .id("setup-summary")
                    .role(Role::Group)
                    .aria_label("선택한 설정")
                    .child(group),
            )
    }
}

/// A summary row's value (`.value`), with the warning mark in the danger
/// color when it is a `warning`.
fn value(text: String, warning: bool, palette: &Palette) -> impl IntoElement {
    div()
        .h_flex()
        .items_center()
        .gap(px(4.))
        .flex_shrink_0()
        .text_size(px(13.))
        .text_color(if warning {
            palette.danger
        } else {
            palette.secondary
        })
        .when(warning, |value| {
            value.child(icon(Name::Warning).size(px(14.)))
        })
        .child(a11y::label("summary-value", text))
}

/// The step indicator (`.setup-steps`): one connected row in which each
/// step after the first draws the line leading to it, filled once reached.
/// Only the current step shows its label; the others name themselves to
/// screen readers and in a tooltip. GPUI has no `aria-current`, so the
/// current step is exposed as selected.
fn step_indicator(steps: &[&'static Step], current: usize, palette: &Palette) -> impl IntoElement {
    let palette = *palette;
    let size = steps.len();
    div()
        .id("setup-steps")
        .role(Role::List)
        .aria_label("초기 설정 단계")
        .h_flex()
        .items_center()
        .mb(px(26.))
        .text_size(px(12.))
        .text_color(palette.secondary)
        .children(steps.iter().enumerate().map(move |(index, step)| {
            let done = index < current;
            let here = index == current;
            let label = step.label;
            let mark = div()
                .flex_none()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .text_size(px(11.))
                // Drawn in every state, so it settles as the step is done.
                .child(motion::settling(
                    ("setup-step-check", index),
                    icon(Name::Check).size(px(12.)),
                    done,
                ))
                .map(|mark| {
                    if done {
                        mark.border_1()
                            .border_color(palette.accent_fill)
                            .bg(palette.accent_fill)
                            .text_color(palette.accent_text)
                    } else if here {
                        mark.border(px(1.5))
                            .border_color(palette.accent)
                            .bg(palette.bg)
                            .text_color(palette.accent)
                            .font_weight(fonts::weight(650))
                            // `box-shadow: 0 0 0 3px var(--soft)`
                            .shadow(vec![BoxShadow {
                                color: palette.soft.into(),
                                offset: point(px(0.), px(0.)),
                                blur_radius: px(0.),
                                spread_radius: px(3.),
                                inset: false,
                            }])
                            .child((index + 1).to_string())
                    } else {
                        mark.border_1()
                            .border_color(palette.line_strong)
                            .bg(palette.bg)
                            .child((index + 1).to_string())
                    }
                });
            div()
                .id(("setup-step", index))
                .role(Role::ListItem)
                .aria_label(label)
                .aria_selected(here)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(size)
                .h_flex()
                .items_center()
                .min_w_0()
                // The current step grows even when it is the first step.
                .map(|item| match (index, here) {
                    (_, true) => item.flex_grow(1.).flex_shrink_0(),
                    (0, _) => item.flex_none(),
                    _ => item.flex_1().flex_basis(px(32.)),
                })
                .when(index > 0, |item| {
                    item.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h(px(1.5))
                            .mx(px(6.))
                            .rounded(px(1.))
                            .bg(if done || here {
                                palette.accent_fill
                            } else {
                                palette.line_strong
                            }),
                    )
                })
                .child(mark)
                .when(here, |item| {
                    item.child(
                        div()
                            .ml(px(8.))
                            .text_color(palette.text)
                            .font_weight(fonts::weight(600))
                            .whitespace_nowrap()
                            .child(label),
                    )
                })
                .when(!here, |item| {
                    item.tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                })
        }))
}
