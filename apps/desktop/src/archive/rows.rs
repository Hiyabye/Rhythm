//! A list page's rows: each notice's line with its read state, source,
//! dates and badges, its preview link and its own actions.

use super::{
    format::{collapse_whitespace, deadline_of, fold_rows, highlight_ranges, read_state},
    ArchiveList, ListEvent,
};
use crate::theme::text::Tabular as _;
use crate::{
    a11y::{self, Press as _},
    icon::{icon, Name},
    motion::{self, FlipExt as _, HoverOpacityExt as _},
    nav::{Link, Page},
    preview::{Preview, Subject},
    sidebar,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::archive::model::DocumentItem;
use std::collections::HashMap;

impl ArchiveList {
    pub(super) fn rows(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ai = self.ai_on();
        let ids: Vec<i64> = self.result.items.iter().map(|item| item.id).collect();
        let duplicates: HashMap<i64, Vec<i64>> = if ai {
            self.duplicates
                .iter()
                .map(|(id, copies)| (*id, copies.iter().map(|copy| copy.document_id).collect()))
                .collect()
        } else {
            HashMap::new()
        };
        let items: HashMap<i64, &DocumentItem> = self
            .result
            .items
            .iter()
            .map(|item| (item.id, item))
            .collect();
        // Read when the list renders, so a page left open past midnight
        // relabels on its next refresh.
        let now = crate::clock::utc_now();
        fold_rows(&ids, &duplicates, &self.expanded)
            .into_iter()
            .filter_map(|row| {
                let item = items.get(&row.id)?;
                let folded: Vec<&DocumentItem> = row
                    .folded
                    .iter()
                    .filter_map(|id| items.get(id).copied())
                    .collect();
                // Keyed by notice, not position: after a removal the
                // focused row's unit is still its own (`a11y::reveal`
                // reads containment from the last frame).
                Some(
                    a11y::reveal(
                        ("notice-unit", row.id as u64),
                        self.row(item, &folded, row.member, now, window, cx),
                    )
                    .flip(("notice-flip", row.id as u64))
                    .into_any_element(),
                )
            })
            .collect()
    }

    fn row(
        &self,
        item: &DocumentItem,
        folded: &[&DocumentItem],
        member: bool,
        now: Timestamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let id = item.id;
        let expanded = self.expanded.contains(&id);
        // Not a tab stop: it only tells whether keyboard focus is in the
        // row (`li:focus-within`), which shows the trash button.
        let focus = window
            .use_keyed_state(("notice-row-focus", id as u64), cx, |_, cx| {
                cx.focus_handle()
            })
            .read(cx)
            .clone();
        let focused =
            a11y::keyboard_focus_within(("notice-row-reveal", id as u64), &focus, window, cx);
        // A collapsed leader also carries the unread state of its copies.
        let hidden_unread = if expanded {
            0
        } else {
            folded.iter().filter(|copy| !copy.is_read).count()
        };
        let group: SharedString = format!("notice-row-{id}").into();
        div()
            .id(("notice-row", id as u64))
            .track_focus(&focus)
            .group(group.clone())
            .relative()
            .h_flex()
            .flex_wrap()
            .items_start()
            .border_b_1()
            .border_color(palette.line)
            .rounded(radius::PANEL)
            .child(motion::hover_layer("hover", palette.hover, radius::PANEL).group(group.clone()))
            .when(self.selecting, |this| {
                this.child(
                    div().mt(px(15.)).ml(px(12.)).child(
                        Checkbox::new(("notice-select", id as u64))
                            .accessibility_label(format!("{} 선택", item.title))
                            .checked(self.chosen.contains(&id))
                            .on_click(cx.listener(move |this, _: &bool, _, cx| {
                                if !this.chosen.remove(&id) {
                                    this.chosen.insert(id);
                                }
                                cx.notify();
                            })),
                    ),
                )
            })
            .child(self.row_body(item, hidden_unread, member, now, cx))
            .child(self.row_actions(item, &group, focused, cx))
            .when(!folded.is_empty(), |this| {
                let label = if expanded {
                    format!("같은 공지 {}개 접기", folded.len())
                } else if hidden_unread > 0 {
                    format!(
                        "같은 공지 {}개 펼치기 · 읽지 않음 {hidden_unread}개",
                        folded.len()
                    )
                } else {
                    format!("같은 공지 {}개 펼치기", folded.len())
                };
                this.child(
                    div()
                        .w_full()
                        .h_flex()
                        .ml(px(22.))
                        .mt(px(-6.))
                        .mb(px(8.))
                        .child(
                            Button::new(("notice-duplicates", id as u64))
                                .link()
                                .role(Role::Button)
                                .text_size(px(12.))
                                .label(label)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if !this.expanded.remove(&id) {
                                        this.expanded.insert(id);
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    fn row_body(
        &self,
        item: &DocumentItem,
        hidden_unread: usize,
        member: bool,
        now: Timestamp,
        cx: &mut Context<Self>,
    ) -> a11y::Node {
        let palette = theme::palette(cx);
        let id = item.id;
        let unread = !item.is_read || hidden_unread > 0;
        let label = self
            .labels
            .get(&id)
            .filter(|_| self.ai_on() && self.page != Page::Search);
        let copies = self
            .duplicates
            .get(&id)
            .filter(|copies| self.ai_on() && !copies.is_empty());
        let deadline = self
            .result
            .deadlines
            .iter()
            .find(|deadline| deadline.document_id == id)
            .map(|deadline| deadline_of(deadline, now, self.clock));
        let left = match (self.selecting, member) {
            // Clear the selection checkbox before the title's unread dot,
            // which sits 14 px left of the title text.
            (true, _) => px(22.),
            (false, true) => px(40.),
            (false, false) => px(22.),
        };
        let right = if self.page == Page::Trash {
            px(150.)
        } else {
            px(92.)
        };
        let small_note = |text: String| {
            div()
                .text_size(px(11.))
                .text_color(palette.secondary)
                .child(text)
        };
        let published = crate::clock::archive_date(Some(&item.published_at), None);
        let ai_category = label.map(|label| label.category.clone());
        let label = label.map(|label| {
            format!(
                "AI 분류 {}{}",
                label.category,
                if label.low_confidence {
                    " · 확신 낮음"
                } else {
                    ""
                }
            )
        });
        let meaning_only = self
            .result
            .meaning_only
            .contains(&id)
            .then_some("검색어는 없지만 뜻이 비슷한 공지");
        let copies = copies.map(|copies| {
            let mut boards: Vec<&str> = Vec::new();
            for copy in copies {
                if !boards.contains(&copy.source_name.as_str()) {
                    boards.push(&copy.source_name);
                }
            }
            format!("같은 공지 {}건 · {}", copies.len(), boards.join(", "))
        });
        // The snippet shows where a search matched, so it needs a query. The
        // body's line breaks would stretch the row, so whitespace runs become
        // single spaces and it is clamped to two lines.
        let snippet = (self.page == Page::Search && !self.query.is_empty())
            .then(|| collapse_whitespace(&item.snippet))
            .filter(|snippet| !snippet.is_empty());
        let missing = (item.content_status == "missing_resources").then_some("첨부 자료 일부 없음");
        // The accessible name includes the title and read state. The
        // remaining lines form its description.
        let mut about = vec![item.source_name.clone(), published.clone()];
        about.extend(item.category.clone());
        about.extend(deadline.as_ref().map(|deadline| deadline.text.clone()));
        about.extend(label.clone());
        about.extend(meaning_only.map(str::to_owned));
        about.extend(copies.clone());
        about.extend(snippet.clone());
        about.extend(missing.map(str::to_owned));
        div()
            .id(("notice-open", id as u64))
            .test_support()
            .track_focus(&self.row_focus.get(id, cx))
            .role(Role::Button)
            .aria_label(format!(
                "{} {}",
                item.title,
                read_state(item.is_read, hidden_unread)
            ))
            .aria_description(about.join(" · "))
            .v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .pl(left)
            .pr(right)
            .py(px(11.))
            .rounded(radius::PANEL)
            .cursor_pointer()
            .focus_visible(|this| a11y::focus_ring(this, palette.accent))
            .on_press(cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(ListEvent::Open(id))))
            .child(
                // `.notice-title` with its read dot.
                div()
                    .id(("notice-title", id as u64))
                    .test_support()
                    .relative()
                    .text_size(px(14.))
                    .line_height(relative(1.5))
                    .font_weight(crate::fonts::weight(if unread { 650 } else { 500 }))
                    .text_color(if unread { palette.text } else { palette.text_2 })
                    .child(
                        div()
                            .absolute()
                            .left(px(-14.))
                            .top(px(8.))
                            .size(px(7.))
                            .rounded_full()
                            .when(unread, |dot| dot.bg(palette.accent)),
                    )
                    .child(highlighted(&item.title, &self.query, palette)),
            )
            .child(
                // `.notice-meta`
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(10.))
                    .gap_y(px(2.))
                    .text_size(px(12.))
                    .line_height(relative(1.5))
                    .text_color(palette.secondary)
                    .child(self.row_source(item, cx))
                    .child(div().tabular().child(published))
                    .when_some(item.category.clone(), |this, category| this.child(category))
                    .when_some(
                        ai_category.filter(|category| item.category.as_ref() != Some(category)),
                        |this, category| this.child(category),
                    )
                    .when_some(deadline, |this, deadline| {
                        // Not tabular: Interlude's `tnum` widens the hyphen of `D-9` (#642).
                        this.child(
                            div()
                                .font_weight(crate::fonts::weight(if deadline.closed {
                                    400
                                } else {
                                    600
                                }))
                                .text_color(if deadline.closed {
                                    palette.muted
                                } else if deadline.urgent {
                                    palette.danger
                                } else {
                                    palette.text_2
                                })
                                .child(deadline.text),
                        )
                    }),
            )
            .when_some(meaning_only, |this, note| {
                this.child(small_note(note.into()))
            })
            .when_some(copies, |this, copies| {
                this.child(
                    small_note(copies)
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .overflow_hidden(),
                )
            })
            .when_some(snippet, |this, snippet| {
                this.child(
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.85))
                        .text_color(palette.secondary)
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(highlighted(&snippet, &self.query, palette)),
                )
            })
            .when_some(missing, |this, note| this.child(small_note(note.into())))
    }

    fn row_source(&self, item: &DocumentItem, cx: &mut Context<Self>) -> AnyElement {
        let name = item.source_name.clone();
        let link = Link::Board(item.source_id.clone());
        if self.page == Page::Trash
            || self.source == item.source_id
            || sidebar::link_target(&link, &self.enabled, &self.link_sources).is_none()
        {
            return name.into_any_element();
        }
        let focus = self.source_focus.get(item.id, cx);
        let button = Button::new(("notice-source", item.id as u64))
            .track_focus(&focus)
            .link()
            .xsmall()
            .line_height(relative(1.5))
            .max_w_full()
            .label(name)
            // A press that leaves the link must never activate the row.
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                // The link sits inside the row's reader-opening hitbox.
                cx.stop_propagation();
                cx.emit(ListEvent::Link(link.clone()));
            }));
        // The row itself shows no preview: it already shows what a notice
        // card would. Its board link points elsewhere, so it does.
        Preview::new(
            ("notice-source-preview", item.id as u64),
            Subject::Board(item.source_id.clone()),
            self.clock,
            &focus,
            button,
        )
        .min_w_0()
        .max_w_full()
        .into_any_element()
    }

    fn row_actions(
        &self,
        item: &DocumentItem,
        group: &SharedString,
        focused: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let palette = theme::palette(cx);
        let id = item.id;
        let title = item.title.clone();
        if self.page == Page::Trash {
            // `.notice-trash-actions`
            return div()
                .id(("notice-actions", id as u64))
                .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .cursor_default()
                .absolute()
                .top(px(12.))
                .right(px(8.))
                .child(
                    div()
                        .h_flex()
                        .gap(px(12.))
                        .child(
                            Button::new(("notice-restore", id as u64))
                                .link()
                                .role(Role::Button)
                                .label("복원")
                                .accessibility_label(format!("{title} 복원"))
                                .disabled(self.trash_busy)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.move_to_trash(vec![id], false, window, cx)
                                })),
                        )
                        .child(
                            Button::new(("notice-purge", id as u64))
                                .link()
                                .role(Role::Button)
                                .when(!self.trash_busy, |this| this.text_color(palette.danger))
                                .label("영구 삭제")
                                .accessibility_label(format!("{title} 영구 삭제"))
                                .disabled(self.trash_busy)
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.delete_permanently(Some(vec![id]), window, cx)
                                })),
                        )
                        .hover_opacity(
                            group.clone(),
                            if self.selecting || focused { 1. } else { 0. },
                            1.,
                        ),
                );
        }
        let saved = item.saved;
        let item = item.clone();
        div()
            .id(("notice-actions", id as u64))
            // Keep the row's hover hitbox active while shielding it from
            // presses and releases over the buttons and the gap between them.
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .cursor_default()
            .absolute()
            .top(px(10.))
            .right(px(4.))
            .h_flex()
            .gap(px(8.))
            .child(
                // Out of the way until the row is pointed at or holds
                // keyboard focus, or while selecting.
                div()
                    .child(
                        Button::new(("notice-trash", id as u64))
                            .small()
                            .outline()
                            .icon(icon(Name::Trash))
                            .accessibility_label(format!("{title} 휴지통으로 이동"))
                            .disabled(self.trash_busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.move_to_trash(vec![id], true, window, cx)
                            })),
                    )
                    .hover_opacity(
                        group.clone(),
                        if self.selecting || focused { 1. } else { 0. },
                        1.,
                    ),
            )
            .child(
                Button::new(("notice-save", id as u64))
                    .small()
                    .outline()
                    .icon(icon(Name::Bookmark))
                    .when(saved, |this| {
                        this.text_color(palette.accent).bg(palette.soft)
                    })
                    .selected(saved)
                    .accessibility_label(format!(
                        "{title} {}",
                        if saved {
                            "저장 해제"
                        } else {
                            "보관함에 저장"
                        }
                    ))
                    .disabled(self.saving.contains(&id))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.save(&item, cx))),
            )
    }
}

/// `text` with the search terms marked.
fn highlighted(text: &str, query: &str, palette: &Palette) -> StyledText {
    let style = HighlightStyle {
        color: Some(palette.text.into()),
        background_color: Some(palette.soft.into()),
        underline: Some(UnderlineStyle {
            thickness: px(1.),
            color: Some(palette.text.into()),
            wavy: false,
        }),
        ..Default::default()
    };
    StyledText::new(text.to_owned()).with_highlights(
        highlight_ranges(text, query)
            .into_iter()
            .map(|range| (range, style)),
    )
}
