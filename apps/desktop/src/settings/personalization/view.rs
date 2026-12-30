//! Drawing 개인화: 프로필, the interest chips with their editor and quick add,
//! and 학습.

use super::{
    model::{
        aliases_invalid, chip_name, department_choices, parse_aliases, study_level_choices,
        ALIASES_INVALID, DIRECTIONS, EXPLICIT, INTERESTS_HINT, LEARNED, LEARNING_HINT, LOADING,
        POLARITIES, PRIORITIES, QUICK_ADD_LABELS, RESETTING,
    },
    Editor, PersonalizationPane, Write,
};
use crate::a11y::RevealExt as _;
use crate::settings::{
    interest_picker::{self, Picks},
    widgets::{
        group_heading_keyed, group_title, segmented, sync_select, trailing_select, Group, Hint, Row,
    },
};
use crate::{
    a11y, fonts,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::Input,
        popover::Popover,
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::personalization::{PersonalInterest, PersonalizationSnapshot};

impl PersonalizationPane {
    fn profile_group(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Group {
        let Some(data) = &self.data else {
            return Group::new("personalization-profile");
        };
        let department = data.profile.department.clone();
        let study_level = data.profile.study_level.clone();
        let department_items = department_choices(&department);
        if self.department_items != department_items {
            self.department.update(cx, |state, cx| {
                state.set_items(department_items.clone(), window, cx)
            });
            self.department_items = department_items;
        }
        let study_level_items = study_level_choices(&study_level);
        if self.study_level_items != study_level_items {
            self.study_level.update(cx, |state, cx| {
                state.set_items(study_level_items.clone(), window, cx)
            });
            self.study_level_items = study_level_items;
        }
        sync_select(&self.department, &department, self.busy, window, cx);
        sync_select(&self.study_level, &study_level, self.busy, window, cx);
        let disabled = self.busy || self.reset_pending;
        Group::new("personalization-profile")
            .row(Row::new("학과").control(trailing_select(
                &self.department,
                px(240.),
                "학과",
                disabled,
            )))
            .row(Row::new("학업 단계").control(trailing_select(
                &self.study_level,
                px(200.),
                "학업 단계",
                disabled,
            )))
    }

    /// One interest chip (`.interest-chip`) and its editor popover.
    fn interest_chip(
        &self,
        interest: &PersonalInterest,
        row: &str,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = interest.id;
        let learned = interest.origin == LEARNED;
        let editor = self.editor.as_ref().filter(|editor| editor.id == id);
        let trigger = Button::new(("interest", id as usize))
            .track_focus(&self.chip_focus.get(id, cx))
            .custom(interest_picker::hover_accent(palette, cx))
            .small()
            .label(interest.name.clone())
            .accessibility_label(chip_name(interest, row))
            .disabled(self.reset_pending)
            .min_h(px(26.))
            .px(px(11.))
            .border_1()
            .rounded(radius::PILL)
            .text_size(px(12.))
            .bg(palette.surface)
            .map(|chip| {
                if editor.is_some() {
                    chip.border_color(palette.accent).text_color(palette.accent)
                } else {
                    chip.border_color(palette.line_strong)
                        .text_color(if learned {
                            palette.text_2
                        } else {
                            palette.text
                        })
                }
            })
            .when(learned, |chip| chip.border_dashed());
        let pane = cx.entity().downgrade();
        let mut popover = Popover::new(("interest-editor", id as usize))
            .anchor(Anchor::TopCenter)
            .w(px(300.))
            .px(px(14.))
            .py(px(12.))
            .bg(palette.surface)
            .border_color(palette.line_strong)
            .rounded(radius::CARD)
            .text_size(px(12.))
            .line_height(relative(1.65))
            .text_color(palette.text_2)
            // Hiding it for the confirmation is no close: `on_open_change`
            // reports only the user's own opening and closing.
            .open(editor.is_some() && !self.confirming)
            .on_open_change(move |open, window, cx| {
                let _ = pane.update(cx, |this, cx| {
                    if *open {
                        this.edit(id, window, cx);
                    } else {
                        this.close_editor(id);
                    }
                    cx.notify();
                });
            })
            .trigger(trigger);
        if let Some(editor) = editor {
            popover = popover
                .track_focus(&editor.name.read(cx).focus_handle(cx))
                .child(self.editor_body(interest, editor, palette, cx));
        }
        div()
            .id(("interest-item", id as usize))
            .role(Role::ListItem)
            .child(popover)
            .into_any_element()
    }

    /// The chip editor: name, aliases, priority, direction, 저장 and 삭제.
    fn editor_body(
        &self,
        interest: &PersonalInterest,
        editor: &Editor,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = interest.id;
        let learned = interest.origin == LEARNED;
        let invalid = aliases_invalid(&parse_aliases(&editor.aliases.read(cx).value()));
        let blank = editor.name.read(cx).value().trim().is_empty();
        let field = |label: &'static str, control: AnyElement| {
            // `.popover-field`
            div()
                .v_flex()
                .gap(px(5.))
                .mt(px(10.))
                .text_color(palette.secondary)
                .child(label)
                .child(control)
        };
        div()
            .v_flex()
            .when(learned, |body| {
                body.child(a11y::text_node(
                    div()
                        .mb(px(4.))
                        .text_size(px(13.))
                        .font_weight(fonts::weight(650))
                        .text_color(palette.text),
                    format!(
                        "학습된 관심사 · 저장·관심 표시 {}개에서 배움",
                        interest.evidence_count
                    ),
                ))
                .when_some(interest.evidence_summary.clone(), |body, summary| {
                    body.child(a11y::text_node(div(), summary))
                })
            })
            .child(field(
                "이름",
                Input::new(&editor.name)
                    .small()
                    .aria_label("이름")
                    .into_any_element(),
            ))
            .child(field(
                "별칭",
                Input::new(&editor.aliases)
                    .small()
                    .aria_label("별칭")
                    .into_any_element(),
            ))
            .when(invalid, |body| {
                body.child(
                    a11y::alert("aliases-invalid", ALIASES_INVALID)
                        .pt(px(6.))
                        .text_color(palette.danger),
                )
            })
            .child(field(
                "우선순위",
                div()
                    .h_flex()
                    .child(segmented(
                        "interest-priority",
                        "우선순위",
                        &PRIORITIES,
                        Some(editor.priority),
                        false,
                        cx.listener(|this, priority: &u8, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.priority = *priority;
                                this.revision += 1;
                                cx.notify();
                            }
                        }),
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(field(
                "방향",
                div()
                    .h_flex()
                    .child(segmented(
                        "interest-polarity",
                        "관심 방향",
                        &POLARITIES,
                        Some(editor.polarity),
                        false,
                        cx.listener(|this, polarity: &&'static str, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.polarity = polarity;
                                this.revision += 1;
                                cx.notify();
                            }
                        }),
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(
                // `.popover-actions`
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(10.))
                    .child(
                        Button::new("interest-save")
                            .primary()
                            .small()
                            .label(if learned {
                                "직접 입력으로 저장"
                            } else {
                                "저장"
                            })
                            .disabled(self.busy || blank || invalid)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.save_editor(window, cx)
                            })),
                    )
                    .child(
                        Button::new("interest-delete")
                            .ghost()
                            .small()
                            .label("삭제")
                            .text_color(palette.danger)
                            .accessibility_label(format!("{} 삭제", interest.name))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.remove(id, window, cx)
                            })),
                    ),
            )
    }

    /// A "+ 추가" field (`.chip-input`): dashed, wider while focused.
    fn quick_add(&self, index: usize, palette: &Palette, window: &Window, cx: &App) -> AnyElement {
        let input = &self.quick[index].input;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id(("quick-add", index))
            .role(Role::ListItem)
            .child(
                Input::new(input)
                    .small()
                    .aria_label(QUICK_ADD_LABELS[index])
                    .disabled(self.reset_pending)
                    .w(px(if focused { 160. } else { 96. }))
                    .min_h(px(26.))
                    .rounded(radius::PILL)
                    .text_size(px(12.))
                    .map(|field| {
                        if focused {
                            field.border_color(palette.accent).bg(palette.field)
                        } else {
                            field.border_color(palette.line_strong).border_dashed()
                        }
                    }),
            )
            .into_any_element()
    }

    fn interests_group(
        &self,
        data: &PersonalizationSnapshot,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Group {
        let picker = interest_picker::picker(
            &data.interests,
            &self.entering,
            cx.listener(|this, label: &&'static str, window, cx| {
                this.toggle_pick(label, window, cx)
            }),
            cx,
        );
        let mut group =
            Group::new("personalization-interests").row(chip_row("추천 관심사", picker, palette));
        for (index, (polarity, row)) in DIRECTIONS.into_iter().enumerate() {
            let label = if index == 0 { "직접 추가" } else { row };
            let chips: Vec<_> = data
                .interests
                .iter()
                .filter(|interest| interest.origin == EXPLICIT && interest.polarity == polarity)
                .filter(|interest| {
                    !(polarity == "positive" && interest_picker::represented(interest))
                })
                .map(|interest| self.interest_chip(interest, row, palette, cx))
                .collect();
            let list = chip_list(label)
                .children(chips)
                .child(self.quick_add(index, palette, window, cx));
            group = group.row(chip_row(label, list, palette));
        }
        if !self.compact {
            let learned: Vec<_> = data
                .interests
                .iter()
                .filter(|interest| interest.origin == LEARNED)
                .map(|interest| self.interest_chip(interest, "학습된 관심사", palette, cx))
                .collect();
            let content = if learned.is_empty() {
                // `.chip-empty`
                a11y::text_node(
                    div()
                        .pt(px(3.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                    "아직 없음",
                )
                .into_any_element()
            } else {
                chip_list("학습된 관심사")
                    .children(learned)
                    .into_any_element()
            };
            group = group.row(chip_row("학습됨", content, palette));
        }
        group
    }

    fn learning_group(
        &self,
        data: &PersonalizationSnapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Group {
        Group::new("personalization-learning")
            .row(
                Row::new("행동으로 배우기")
                    .hint(Hint::new("행동으로 배우기", LEARNING_HINT))
                    .control(
                        Switch::new("personalization-learning")
                            .checked(data.learning_enabled)
                            .disabled(self.busy)
                            .accessibility_label("행동으로 배우기")
                            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                this.write(Write::Learning(*checked), window, cx, |_, _, _, _| {});
                            })),
                    ),
            )
            .row(
                Row::new("관심사 초기화").key("개인화 초기화").control(
                    Button::new("personalization-reset")
                        .track_focus(&self.reset_focus)
                        .outline()
                        .small()
                        .label("초기화")
                        .text_color(palette.danger)
                        .accessibility_label("관심사 데이터 초기화")
                        .disabled(self.busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.reset(window, cx)),
                        ),
                ),
            )
    }
}

/// A `.chip-row`: the label in a 76 px column, then the chips wrapping.
fn chip_row(label: &'static str, content: impl IntoElement, palette: &Palette) -> Div {
    div()
        .h_flex()
        .items_start()
        .gap(px(10.))
        .px(px(14.))
        .py(px(10.))
        .child(
            a11y::label(label, label)
                .flex_none()
                .w(px(76.))
                .min_h(px(26.))
                .h_flex()
                .items_center()
                .text_size(px(13.))
                .font_weight(fonts::weight(500))
                .text_color(palette.text),
        )
        .child(div().flex_1().min_w_0().h_flex().child(content))
}

/// A `.chip-list`, named for screen readers.
fn chip_list(label: &str) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("chips-{label}")))
        .role(Role::List)
        .aria_label(label.to_owned())
        .flex_1()
        .min_w_0()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
}

impl Render for PersonalizationPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.chip_focus.prune(window);
        let palette = *theme::palette(cx);
        if let Some(data) = &self.data {
            let rows = Picks::new(&data.interests).rows();
            self.entering
                .update(rows.into_iter().map(|row| row.node.label));
        }
        let body = match self.data.clone() {
            Some(data) => div()
                .v_flex()
                .section("personalization-profile-title", group_title("프로필", None))
                .section("personalization-profile", self.profile_group(window, cx))
                .section(
                    "personalization-interests-title",
                    // Keyed on the old title so the IDs stay (#742).
                    group_heading_keyed(
                        "관심 분야",
                        "관심사",
                        Some(Hint::new("관심사", INTERESTS_HINT).key("관심 분야")),
                        Some(&self.interests_heading),
                    ),
                )
                .section(
                    "personalization-interests",
                    self.interests_group(&data, &palette, window, cx),
                )
                .when(!self.compact, |body| {
                    body.section(
                        "personalization-learning",
                        div()
                            .mt(px(14.))
                            .child(self.learning_group(&data, &palette, cx)),
                    )
                })
                .into_any_element(),
            // `.loading`
            None if self.loading => div()
                .child(
                    a11y::live_status("personalization-loading", LOADING)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
                .into_any_element(),
            None => div()
                .child(
                    Button::new("personalization-retry")
                        .link()
                        .role(Role::Button)
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.load(window, cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        };
        div()
            .v_flex()
            // `.archive-error` (`role="alert"`)
            .when_some(self.error.clone(), |pane, error| {
                pane.section(
                    "personalization-error",
                    a11y::alert("personalization-error", error)
                        .py(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger),
                )
            })
            .when(self.reset_pending, |pane| {
                pane.section(
                    "personalization-status",
                    a11y::live_status("personalization-status", RESETTING)
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .section("personalization-body", body)
    }
}
