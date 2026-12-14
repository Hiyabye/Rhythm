//! Drawing the reader: its header and controls, dates, similar notices, the
//! body with its keyboard scrolling, attachments and footer.

use super::{
    body::Body,
    format::{archive_size, notice_date_mark, notice_date_span, resource_status},
    images::{image_resource, inline_image_node},
    text::{self, Colors},
    CloseReader, NoticeReader, ReaderEvent, CONTEXT,
};
use crate::{
    a11y::{self, RevealExt as _},
    calendar::notice_date_todo,
    clock,
    icon::{icon, Name},
    nav::Link,
    preview::{Preview, Subject},
    theme::{self, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        select::Select,
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::archive::model::{DocumentDetail, ResourceRecord};
use std::{cell::Cell, collections::HashMap, rc::Rc};

/// The status line under the header (`.archive-local-status`).
fn local_status(detail: &DocumentDetail, file_errors: &HashMap<i64, String>) -> String {
    if detail.summary_only {
        return "아직 공지 요약만 있습니다. 본문은 학교 사이트에서 가져와 이 기기에 보관합니다."
            .into();
    }
    let files = if detail
        .resources
        .iter()
        .any(|r| file_errors.contains_key(&r.id))
    {
        "일부 로컬 자료가 없거나 손상되었을 수 있습니다. 아래에서 확인하거나 다시 내려받아 주세요."
    } else if detail.resources.iter().all(|r| r.status == "downloaded") {
        "연결된 자료도 모두 저장되어 있습니다."
    } else {
        "일부 자료는 로컬에 없습니다. 아래에서 상태를 확인하세요."
    };
    if detail.body_html.is_empty() && detail.body_text.is_empty() {
        if detail.resources.is_empty() {
            "본문은 지원되지 않아 로컬에 보관되지 않았습니다.".into()
        } else {
            format!("본문은 지원되지 않아 로컬에 보관되지 않았습니다. {files}")
        }
    } else {
        format!("본문은 로컬에 보관되어 있습니다. {files}")
    }
}

impl NoticeReader {
    /// A note above the meta line, named by its text (it may hold buttons).
    fn note(palette: &Palette, text: &'static str) -> a11y::Node {
        // `.reader-trash`
        div()
            .id(text)
            .test_support()
            .role(Role::Note)
            .aria_label(text)
            .w_full()
            .my(px(10.))
            .px(px(14.))
            .py(px(10.))
            .rounded(theme::radius::PANEL)
            .bg(palette.soft)
            .text_size(px(12.))
            .child(text)
    }

    pub(super) fn header(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let classification = self
            .classification
            .as_ref()
            .filter(|_| self.ai_on())
            .map(|c| {
                format!(
                    "분류 · {}{}",
                    c.category,
                    if c.low_confidence {
                        " · 확신 낮음"
                    } else {
                        ""
                    }
                )
            });
        let meta = [
            Some(clock::archive_date(Some(&detail.item.published_at), None)),
            detail.item.author.clone(),
            detail.item.category.clone(),
        ];
        // The meta line is read as one label, as it shows.
        let meta_line = meta
            .iter()
            .flatten()
            .chain(classification.as_ref())
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(" · ");
        let url = detail.canonical_url.clone();
        let busy = self.busy;
        let trashed = detail.item.trashed;
        let board = Link::Board(detail.item.source_id.clone());
        let source_name = detail.item.source_name.clone();
        let source = if self.link_is_reachable(&board) {
            div()
                .h_flex()
                .child(
                    Preview::new(
                        "reader-source-preview",
                        Subject::Board(detail.item.source_id.clone()),
                        self.clock,
                        &self.source_focus,
                        Button::new("reader-source")
                            .track_focus(&self.source_focus)
                            .link()
                            .xsmall()
                            .label(source_name)
                            .max_w_full()
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ReaderEvent::Link(board.clone()));
                            })),
                    )
                    .min_w_0()
                    .max_w_full(),
                )
                .into_any_element()
        } else {
            a11y::label("reader-source", source_name)
                .text_size(px(11.))
                .text_color(palette.secondary)
                .into_any_element()
        };
        div()
            .v_flex()
            .w_full()
            .mt(px(12.))
            .mb(px(28.))
            .pb(px(25.))
            .border_b_1()
            .border_color(palette.line)
            .child(source)
            .child(
                a11y::heading("reader-title", 1, detail.item.title.clone())
                    .track_focus(&self.title_focus)
                    .my(px(12.))
                    .text_size(px(25.))
                    .font_weight(crate::fonts::weight(600))
                    .line_height(relative(1.6)),
            )
            .when(trashed, |this| {
                this.child(
                    Self::note(
                        palette,
                        "휴지통에 있는 공지입니다. 목록, 검색, 추천과 알림에 나타나지 않습니다.",
                    )
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(12.))
                    .gap_y(px(10.))
                    .mb(px(14.))
                    .child(
                        Button::new("reader-restore")
                            .track_focus(&self.restore_focus)
                            .small()
                            .outline()
                            .label("복원")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.set_trashed(false, window, cx)
                            })),
                    )
                    .child(
                        Button::new("reader-purge")
                            .small()
                            .outline()
                            .text_color(palette.danger)
                            .label("영구 삭제")
                            .disabled(busy)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.purge(window, cx)
                            })),
                    ),
                )
            })
            .when(detail.removed, |this| {
                this.child(Self::note(
                    palette,
                    "원문 삭제됨 · 학교 사이트에서 삭제된 공지입니다. 저장해 둔 내용은 이 기기에 남아 있습니다.",
                ))
            })
            .when(self.revised, |this| {
                this.child(Self::note(
                    palette,
                    "원문이 수정됨 · 학교 사이트의 본문이 받아 둔 요약과 달라서 현재 본문을 보관했습니다.",
                ))
            })
            .child(
                div()
                    .id("reader-meta")
                    .role(Role::Label)
                    .aria_value(meta_line)
                    .h_flex()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    // The first item is the published date.
                    .children(meta.into_iter().enumerate().flat_map(|(index, item)| {
                        item.map(|item| div().when(index == 0, |date| date.tabular()).child(item))
                    }))
                    .when_some(classification, |this, label| {
                        this.child(div().text_size(px(11.)).child(label))
                    }),
            )
            .child(
                actions_row()
                    .child(
                        Button::new("reader-read")
                            .small()
                            .outline()
                            .label(if detail.item.is_read {
                                "읽지 않음으로 표시"
                            } else {
                                "읽음으로 표시"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_read(cx)),
                            ),
                    )
                    .child(
                        Button::new("reader-save")
                            .small()
                            .outline()
                            .label(if detail.item.saved {
                                "저장 해제"
                            } else {
                                "보관함에 저장"
                            })
                            .disabled(busy)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_saved(cx)),
                            ),
                    )
                    .child(
                        Button::new("reader-original")
                            .link()
                            .label("학교 원문 열기")
                            .child(icon(Name::External).size(px(14.)))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_link(&url, cx)
                            })),
                    )
                    .when(!trashed, |this| {
                        this.child(
                            Button::new("reader-trash")
                                .track_focus(&self.trash_focus)
                                .link()
                                .role(Role::Button)
                                .label("휴지통으로 이동")
                                .disabled(busy)
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.set_trashed(true, window, cx)
                                })),
                        )
                    }),
            )
            .child(self.interest_row(busy, cx))
            .child(
                a11y::label("reader-local-status", local_status(detail, &self.file_errors))
                    .text_size(px(13.))
                    .line_height(relative(1.9))
                    .text_color(palette.secondary),
            )
            .when_some(self.revision_select.as_ref(), |this, select| {
                // `.revision-label`
                this.child(
                    div()
                        .v_flex()
                        .gap(px(7.))
                        .mt(px(18.))
                        .text_size(px(11.))
                        .text_color(palette.secondary)
                        .child("보관 이력")
                        .child(
                            Select::new(&select.state)
                                .small()
                                .w(px(260.))
                                .menu_width(px(260.))
                                .accessibility_label("보관 이력")
                                .disabled(self.loading),
                        ),
                )
            })
    }

    /// `관심 피드백`: each choice toggles, and 피드백 취소 takes it back.
    fn interest_row(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.interest.as_deref();
        let choice = |id: &'static str, value: &'static str, label: &'static str| {
            let pressed = current == Some(value);
            Button::new(id)
                .small()
                .outline()
                .label(label)
                .selected(pressed)
                .toggled(pressed)
                .disabled(busy)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.set_interest((!pressed).then_some(value), cx)
                }))
        };
        let interested = choice("reader-interested", "interested", "관심 있어요");
        let not_interested = choice("reader-not-interested", "not_interested", "관심 없어요");
        actions_row()
            .id("reader-interest")
            .role(Role::Group)
            .aria_label(INTEREST_QUESTION)
            .mt(px(0.))
            .text_size(px(13.))
            .child(INTEREST_QUESTION)
            .child(interested)
            .child(not_interested)
            .when(current.is_some(), |this| {
                this.child(
                    Button::new("reader-interest-clear")
                        .link()
                        .role(Role::Button)
                        .label("피드백 취소")
                        .disabled(busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.set_interest(None, cx)),
                        ),
                )
            })
    }

    /// A section below the body (`.reader-resources`): its heading with a
    /// count, then a footnote.
    fn section(palette: &Palette, title: &'static str, count: usize, note: &'static str) -> Div {
        div()
            .v_flex()
            .w_full()
            .mt(px(45.))
            .pt(px(25.))
            .border_t_1()
            .border_color(palette.line)
            .child(
                div()
                    .id(title)
                    .test_support()
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(format!("{title} {count}"))
                    .h_flex()
                    .gap_2()
                    .text_size(px(15.))
                    .font_weight(crate::fonts::weight(600))
                    .child(title)
                    .child(
                        div()
                            .text_color(palette.muted)
                            .tabular()
                            .child(count.to_string()),
                    ),
            )
            .child(footnote(palette, note))
    }

    /// 공지 속 날짜 and the calendar's editable todo suggestion.
    pub(super) fn dates(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let rows = self.dates.iter().map(|date| {
            let when = if date.end_day.is_some() {
                notice_date_span(date, self.clock)
            } else {
                clock::archive_date(Some(&date.day), None)
            };
            let name = if date.label.is_empty() {
                &date.title
            } else {
                &date.label
            };
            let calendar = self.enabled.contains(&rhythm_core::extensions::CALENDAR);
            let mark_text = notice_date_mark(date, self.clock);
            let day = Link::Day(date.day.clone());
            let id = ("reader-date-when", date.ordinal as u64);
            let when_text = if date.end_day.is_none() && self.link_is_reachable(&day) {
                Button::new(id)
                    .link()
                    .xsmall()
                    .label(when.clone())
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ReaderEvent::Link(day.clone()));
                    }))
                    .into_any_element()
            } else {
                div()
                    .text_size(px(11.))
                    .text_color(palette.secondary)
                    .tabular()
                    .child(when.clone())
                    .into_any_element()
            };
            row(palette)
                .id(("reader-date", date.ordinal as u64))
                .test_support()
                .role(Role::ListItem)
                .aria_label(format!("{mark_text} {name}, {when}"))
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(
                            div()
                                .h_flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .child(mark(palette, mark_text))
                                .child(div().min_w_0().child(name.clone())),
                        )
                        .child(when_text),
                )
                .when(calendar, |row| {
                    let prefill = notice_date_todo(date);
                    row.child(
                        Button::new(("calendar-add-date", date.ordinal as u64))
                            .small()
                            .compact()
                            .ghost()
                            .label("할 일로 추가")
                            .accessibility_label(format!("{name} 할 일로 추가"))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(ReaderEvent::Calendar(prefill.clone()));
                            })),
                    )
                })
        });
        Self::section(
            palette,
            "공지 속 날짜",
            self.dates.len(),
            "본문에 적힌 날짜 표기를 찾았습니다. 연도가 없으면 게시일을 기준으로 정하니 원문에서 날짜와 의미를 확인하세요.",
        )
        .children(rows)
    }

    pub(super) fn similar(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let rows = self.similar.iter().map(|notice| {
            let id = notice.document_id;
            let line = format!(
                "{} · {}",
                notice.source_name,
                clock::archive_date(Some(&notice.published_at), None)
            );
            row(palette)
                .id(("reader-similar-row", id as u64))
                .role(Role::ListItem)
                .aria_label(format!(
                    "{}, {line}{}",
                    notice.title,
                    if notice.duplicate {
                        " · 같은 공지"
                    } else {
                        ""
                    }
                ))
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(div().text_size(px(12.)).child(notice.title.clone()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(line)
                                .when(notice.duplicate, |this| this.child(" · 같은 공지")),
                        ),
                )
                .child({
                    let focus = self.similar_focus.get(id, cx);
                    Preview::new(
                        ("reader-similar-preview", id as u64),
                        Subject::Notice(id),
                        self.clock,
                        &focus,
                        Button::new(("reader-similar", id as usize))
                            .track_focus(&focus)
                            .link()
                            .role(Role::Button)
                            .label("읽기")
                            .accessibility_label(format!("{} 읽기", notice.title))
                            .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                                cx.emit(ReaderEvent::Open(id))
                            })),
                    )
                    .flex_shrink_0()
                })
        });
        Self::section(
            palette,
            "비슷한 공지",
            self.similar.len(),
            "분류에 쓰는 임베딩을 최근 공지와 비교했습니다. 제목과 본문의 날짜·시간·숫자가 모두 같을 때만 같은 공지로 표시합니다.",
        )
        .children(rows)
    }

    pub(super) fn body(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> AnyElement {
        let palette = theme::palette(cx);
        if detail.summary_only {
            let enabled = self.source_on();
            let state: AnyElement = if self.body.busy {
                status(
                    "reader-body-loading",
                    palette,
                    "학교 사이트에서 본문을 가져오는 중입니다…",
                )
                .into_any_element()
            } else if let Some(error) = &self.body.error {
                div()
                    .v_flex()
                    .items_start()
                    .gap_2()
                    .child(danger(
                        "reader-body-error",
                        palette,
                        format!("본문을 가져오지 못했습니다. {error}"),
                    ))
                    .child(
                        Button::new("reader-body-retry")
                            .label("다시 시도")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.fetch_body(cx)),
                            ),
                    )
                    .into_any_element()
            } else if !self.latest() {
                footnote(palette, "이 버전은 공지 요약만 보관되어 있습니다.").into_any_element()
            } else if detail.removed {
                footnote(
                    palette,
                    "학교 사이트에서 삭제되어 본문을 가져올 수 없습니다.",
                )
                .into_any_element()
            } else if !enabled {
                footnote(
                    palette,
                    "본문을 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
                )
                .into_any_element()
            } else {
                div().into_any_element()
            };
            return div()
                .id("reader-summary")
                .test_support()
                .role(Role::Region)
                .aria_label("공지 요약")
                .v_flex()
                .gap_2()
                .when(!detail.body_text.is_empty(), |this| {
                    this.child(self.plain(&format!("요약 · {}", detail.body_text), cx))
                })
                .child(state)
                .into_any_element();
        }
        if detail.body_html.is_empty() && detail.body_text.is_empty() {
            // A status line in the body's own size.
            return a11y::live_status(
                "reader-unsupported",
                "본문 미지원 · 이 공지의 본문은 로컬에 보관되지 않았습니다. 학교 원문을 열어 확인해 주세요.",
            )
            .text_size(px(14.))
            .into_any_element();
        }
        if self.document.blocks.is_empty() {
            return self.plain(&detail.body_text, cx).into_any_element();
        }
        let resources = &detail.resources;
        let image =
            |order: u64, url: &str, alt: &str| self.image(order, url, alt, resources, palette);
        let body = Body {
            palette,
            colors: colors(palette),
            on_link: self.link_handler(cx),
            image: &image,
            order: Cell::new(0),
            tables: &self.tables,
        };
        div()
            .id("reader-body")
            .test_support()
            .role(Role::Region)
            .aria_label(BODY_LABEL)
            .track_focus(&self.body_focus)
            .focus_visible(|body| a11y::focus_ring(body, palette.accent))
            .on_key_down(cx.listener(Self::body_key))
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(body.blocks(&self.document.blocks, 0))
            .into_any_element()
    }

    /// ArrowLeft and ArrowRight scroll each wide table in view sideways
    /// while the region itself has focus. While it or a
    /// link inside it has focus, the arrow, page, Home, End and Space keys
    /// scroll the page, as a browser scrolls it from a focused link (Enter
    /// stays the link's).
    fn body_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let on_region = self.body_focus.is_focused(window);
        if !on_region && !self.body_focus.contains_focused(window, cx) {
            return;
        }
        let stroke = &event.keystroke;
        let modifiers = stroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || modifiers.function {
            return;
        }
        let scrolled = match stroke.key.as_str() {
            "left" | "right" if on_region && !modifiers.shift => {
                let step = if stroke.key == "left" { 80. } else { -80. };
                // A table out of sight keeps its place for when it shows.
                let view = self.page_scroll.bounds();
                let mut moved = false;
                for scroll in self.tables.borrow().values() {
                    if !scroll.bounds().intersects(&view) {
                        continue;
                    }
                    let offset = scroll.offset();
                    let max = f32::from(scroll.max_offset().x);
                    let x = (f32::from(offset.x) + step).clamp(-max, 0.);
                    if x != f32::from(offset.x) {
                        scroll.set_offset(point(px(x), offset.y));
                        moved = true;
                    }
                }
                moved
            }
            key => {
                let offset = self.page_scroll.offset();
                let Some(y) = page_offset(
                    key,
                    modifiers.shift,
                    f32::from(offset.y),
                    f32::from(self.page_scroll.max_offset().y),
                    f32::from(self.page_scroll.bounds().size.height),
                ) else {
                    return;
                };
                if y != f32::from(offset.y) {
                    self.page_scroll.set_offset(point(offset.x, px(y)));
                }
                // The page's own key, even at its end.
                true
            }
        };
        if scrolled {
            cx.stop_propagation();
            window.prevent_default();
            cx.notify();
        }
    }

    /// Text without HTML (a feed excerpt, or a PDF notice's text), with its
    /// line breaks.
    fn plain(&self, text: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = theme::palette(cx);
        let inline = rhythm_core::archive::reader::Inline {
            text: text.to_owned(),
            runs: Vec::new(),
        };
        div()
            .w_full()
            .text_size(px(14.))
            .line_height(px(28.))
            .child(text::RichText::new(
                "reader-plain",
                text::Display::of(&inline),
                0,
                colors(palette),
                self.link_handler(cx),
            ))
    }

    fn link_handler(&self, cx: &mut Context<Self>) -> text::OnLink {
        let reader = cx.entity().downgrade();
        Rc::new(move |url, _, cx| {
            let url = url.to_owned();
            let _ = reader.update(cx, |this, cx| this.open_link(&url, cx));
        })
    }

    pub(super) fn image(
        &self,
        order: u64,
        url: &str,
        alt: &str,
        resources: &[ResourceRecord],
        palette: &Palette,
    ) -> AnyElement {
        let resource = image_resource(url, resources);
        // GPUI's img takes no text alternative, so the wrapper carries the
        // role and name when the archived alt text describes the image.
        if let Some(picture) = resource.and_then(|r| self.pictures.get(&r.id)) {
            return inline_image_node(order, alt)
                .w(px(picture.width))
                .max_w_full()
                .aspect_ratio(picture.width / picture.height)
                .my(px(6.))
                .child(img(ImageSource::Render(picture.image.clone())).size_full())
                .into_any_element();
        }
        let file = resource
            .map(|r| r.filename.as_str())
            .filter(|name| !name.is_empty());
        let name = if !alt.is_empty() {
            alt
        } else {
            file.unwrap_or("로컬 파일 없음")
        };
        let placeholder = format!("[이미지: {name} · 첨부 자료에서 상태 확인]");
        div()
            .id(("reader-image", order as usize))
            .test_support()
            .role(Role::Image)
            .aria_label(placeholder.clone())
            .p(px(14.))
            .border_1()
            .border_dashed()
            .border_color(palette.line)
            .text_color(palette.secondary)
            .text_size(px(12.))
            .line_height(relative(1.6))
            .child(placeholder)
            .into_any_element()
    }

    pub(super) fn resources(&self, detail: &DocumentDetail, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let enabled = self.source_on();
        let rows = detail.resources.iter().map(|resource| {
            let id = resource.id;
            let name = if !resource.filename.is_empty() {
                resource.filename.clone()
            } else if resource.kind == "image" {
                "본문 이미지".into()
            } else {
                "첨부 파일".into()
            };
            let local_error = self.file_errors.get(&id);
            let state = if local_error.is_some() {
                "로컬 자료 확인 필요"
            } else {
                resource_status(&resource.status)
            };
            let mut line = format!("{state} · {}", archive_size(resource.bytes));
            if let Some(mime) = &resource.mime {
                line.push_str(&format!(" · {mime}"));
            }
            let error = local_error.cloned().or_else(|| resource.error.clone());
            let mut label = format!("{name}, {line}");
            if let Some(error) = &error {
                label.push_str(&format!(", {error}"));
            }
            row(palette)
                .id(("reader-resource", id as u64))
                .test_support()
                .role(Role::ListItem)
                .aria_label(label)
                .child(
                    div()
                        .v_flex()
                        .items_start()
                        .min_w_0()
                        .gap(px(7.))
                        .child(div().text_size(px(12.)).child(name.clone()))
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(line),
                        )
                        .when_some(error, |this, error| {
                            this.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(palette.danger)
                                    .child(error),
                            )
                        })
                        // Folded until asked for.
                        .when_some(resource.sha256.clone(), |this, sha| {
                            let shown = self.hashes_shown.contains(&id);
                            this.child(
                                Button::new(("reader-hash", id as usize))
                                    .text()
                                    .text_size(px(11.))
                                    .text_color(palette.secondary)
                                    .label(if shown {
                                        "▾ 무결성 정보"
                                    } else {
                                        "▸ 무결성 정보"
                                    })
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if !this.hashes_shown.remove(&id) {
                                            this.hashes_shown.insert(id);
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(shown, |this| {
                                this.child(
                                    a11y::label("reader-hash-value", format!("SHA-256 {sha}"))
                                        .text_size(px(11.))
                                        .text_color(palette.secondary),
                                )
                            })
                        }),
                )
                .child(
                    div()
                        .h_flex()
                        .flex_shrink_0()
                        .gap_2()
                        .when(resource.status == "downloaded", |this| {
                            this.child(
                                Button::new(("reader-reveal", id as usize))
                                    .link()
                                    .role(Role::Button)
                                    .label(if local_error.is_some() {
                                        "로컬 파일 다시 확인"
                                    } else {
                                        "저장 폴더에서 보기"
                                    })
                                    .child(icon(Name::External).size(px(14.)))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.reveal(id, cx)
                                    })),
                            )
                        })
                        .child(
                            Button::new(("reader-retry", id as usize))
                                .link()
                                .role(Role::Button)
                                .label(if self.retrying {
                                    "자료 다운로드 중…"
                                } else {
                                    "다시 내려받기"
                                })
                                .accessibility_label(format!("{name} 다시 내려받기"))
                                .disabled(!enabled || self.retrying || self.files.busy)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.retry(id, cx)
                                })),
                        ),
                )
        });
        Self::section(
            palette,
            "첨부 자료 및 이미지",
            detail.resources.len(),
            "저장된 파일은 폴더에서 직접 확인할 수 있습니다. 파일은 자동으로 실행되지 않습니다.",
        )
        .when(self.files.busy, |this| {
            this.child(status(
                "reader-files-loading",
                palette,
                "학교 사이트에서 이미지와 첨부 파일을 내려받는 중입니다…",
            ))
        })
        .when_some(
            self.files.error.clone().filter(|_| !self.files.busy),
            |this, error| {
                this.child(danger(
                    "reader-files-error",
                    palette,
                    format!("자료를 내려받지 못했습니다. {error}"),
                ))
            },
        )
        .children(rows)
        .when(!enabled, |this| {
            this.child(footnote(
                palette,
                "자료를 추가로 받으려면 설정 → 확장 기능에서 이 공지의 정보원을 켜 주세요.",
            ))
        })
    }

    fn footer(&self, detail: &DocumentDetail, cx: &App) -> Div {
        let palette = theme::palette(cx);
        let kept = detail
            .revisions
            .iter()
            .find(|revision| revision.id == detail.revision_id)
            .map(|revision| revision.collected_at.as_str());
        div()
            .v_flex()
            .gap(px(6.))
            .mt(px(28.))
            .text_size(px(11.))
            .text_color(palette.secondary)
            .child(a11y::label(
                "reader-collected",
                format!(
                    "처음 수집: {}",
                    clock::archive_date(Some(&detail.item.collected_at), Some(self.clock))
                ),
            ))
            .child(a11y::label(
                "reader-kept",
                format!(
                    "이 버전 보관: {}",
                    clock::archive_date(kept, Some(self.clock))
                ),
            ))
    }
}

/// A stored body drawn as the notice reader draws one, for the mail reader
/// (#586): `document`'s blocks, or `text` with its line breaks when the
/// document is empty. Links open only through `on_link`, on the user's own
/// click or Enter; an image block draws nothing, since mail keeps none.
pub(crate) fn stored_body(
    document: &rhythm_core::archive::reader::Document,
    text: &str,
    tables: &std::cell::RefCell<HashMap<u64, ScrollHandle>>,
    on_link: text::OnLink,
    palette: &Palette,
) -> AnyElement {
    if document.blocks.is_empty() {
        let inline = rhythm_core::archive::reader::Inline {
            text: text.to_owned(),
            runs: Vec::new(),
        };
        return text::RichText::new(
            "reader-plain",
            text::Display::of(&inline),
            0,
            colors(palette),
            on_link,
        )
        .into_any_element();
    }
    let image = |_: u64, _: &str, _: &str| div().into_any_element();
    Body {
        palette,
        colors: colors(palette),
        on_link,
        image: &image,
        order: Cell::new(0),
        tables,
    }
    .blocks(&document.blocks, 0)
    .into_any_element()
}

pub(super) fn colors(palette: &Palette) -> Colors {
    Colors {
        link: palette.accent.into(),
        code_bg: palette.soft.into(),
        selection: palette.soft.into(),
        focus: palette.accent.into(),
    }
}

/// The body region's accessible name.
const BODY_LABEL: &str = "공지 본문 · 넓은 표는 좌우로 이동할 수 있습니다";

/// Where a vertical scroll key moves the page from `offset` (0 at the top,
/// negative downwards, down to `-max`) in a view `view` high: a line of
/// 40px for the arrows, a view less 40px of overlap for Page Up, Page Down
/// and Space (Shift-Space goes up), the ends for Home and End. `None` for
/// other keys.
fn page_offset(key: &str, shift: bool, offset: f32, max: f32, view: f32) -> Option<f32> {
    const LINE: f32 = 40.;
    let page = (view - LINE).max(LINE);
    let target = match (key, shift) {
        ("up", false) => offset + LINE,
        ("down", false) => offset - LINE,
        ("pageup", false) | ("space", true) => offset + page,
        ("pagedown", false) | ("space", false) => offset - page,
        ("home", false) => 0.,
        ("end", false) => -max,
        _ => return None,
    };
    Some(target.clamp(-max, 0.))
}

const INTEREST_QUESTION: &str = "이 공지가 도움이 되었나요?";

/// `.reader-actions`
fn actions_row() -> Div {
    div()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(12.))
        .mt(px(24.))
        .mb(px(18.))
}

/// One entry of a section below the body (`.resource-row`).
pub(super) fn row(palette: &Palette) -> Div {
    div()
        .h_flex()
        .justify_between()
        .items_start()
        .gap(px(20.))
        .py(px(18.))
        .border_b_1()
        .border_color(palette.line)
}

/// The kind and time before a notice date (`.ai-mark`).
pub(super) fn mark(palette: &Palette, text: String) -> Div {
    div()
        .flex_shrink_0()
        .px(px(4.))
        .border_1()
        .border_color(palette.line_strong)
        .rounded(px(4.))
        .text_size(px(11.))
        .font_weight(crate::fonts::weight(600))
        .line_height(px(16.))
        .text_color(palette.secondary)
        .tabular()
        .child(text)
}

/// A loading line, announced when it appears.
pub(super) fn status(id: &'static str, palette: &Palette, text: &'static str) -> a11y::Live {
    a11y::live_status(id, text)
        .pb(px(25.))
        .text_size(px(12.))
        .text_color(palette.secondary)
}

/// An error, announced at once.
fn danger(id: &'static str, palette: &Palette, text: String) -> a11y::Live {
    a11y::alert(id, text)
        .py(px(10.))
        .text_size(px(12.))
        .line_height(relative(1.8))
        .text_color(palette.danger)
}

fn footnote(palette: &Palette, text: impl Into<SharedString>) -> a11y::Node {
    a11y::text_node(
        div()
            .mt(px(12.))
            .text_size(px(11.5))
            .line_height(relative(1.7))
            .text_color(palette.muted),
        text,
    )
}

impl Render for NoticeReader {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused {
            self.focused = true;
            window.focus(&self.focus, cx);
        }
        // Drawn in this frame along with the version just loaded.
        if self.detail.is_some() && std::mem::take(&mut self.focus_title) {
            a11y::focus(&self.title_focus, window, cx);
        }
        if let Some((from, trashed)) = self.trash_moved.take() {
            if from.unmoved(window, cx) {
                let target = if trashed {
                    &self.restore_focus
                } else {
                    &self.trash_focus
                };
                a11y::focus(target, window, cx);
            }
        }
        self.sync_revision_select(window, cx);
        self.similar_focus.prune(window);
        let palette = theme::palette(cx);
        let detail = self.detail.clone();
        let show_dates = self.latest() && !self.dates.is_empty();
        let show_similar = self.ai_on() && !self.similar.is_empty();
        // Every part is scrolled into view as keyboard focus reaches it.
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &CloseReader, _, cx| cx.emit(ReaderEvent::Close)))
            .v_flex()
            .w_full()
            .child(a11y::reveal(
                "reader-back-unit",
                div()
                    .h_flex()
                    .mb(px(10.))
                    .child(
                        Button::new("reader-back")
                            .link()
                            .role(Role::Button)
                            .label("← 목록으로 돌아가기")
                            .on_click(
                                cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(ReaderEvent::Close)),
                            ),
                    )
                    .child(
                        div()
                            .ml(px(15.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child("Esc"),
                    ),
            ))
            .when_some(self.error.clone(), |this, error| {
                this.section("reader-error", danger("reader-error", palette, error))
            })
            .when_some(self.feedback.clone(), |this, feedback| {
                this.section(
                    "reader-cached",
                    a11y::live_status("reader-feedback", feedback)
                        .my(px(8.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when(self.loading, |this| {
                this.section(
                    "reader-loading",
                    status("reader-loading", palette, "로컬 공지를 불러오는 중입니다…"),
                )
            })
            .when_some(detail, |this, detail| {
                // Every part is a unit that keyboard focus scrolls into
                // view; the body's links are units of their own (`text.rs`).
                this.child(a11y::reveal("reader-header-unit", self.header(&detail, cx)))
                    .section("reader-body", self.body(&detail, cx))
                    .when(!detail.resources.is_empty(), |this| {
                        this.child(a11y::reveal(
                            "reader-resources-unit",
                            self.resources(&detail, cx),
                        ))
                    })
                    .when(show_dates, |this| {
                        this.child(a11y::reveal("reader-dates-unit", self.dates(cx)))
                    })
                    .when(show_similar, |this| {
                        this.child(a11y::reveal("reader-similar-unit", self.similar(cx)))
                    })
                    .child(a11y::reveal("reader-footer-unit", self.footer(&detail, cx)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::page_offset;

    // A page scrolled 500px down a 2000px range, in a 600px view.
    pub(super) fn at(key: &str, shift: bool) -> Option<f32> {
        page_offset(key, shift, -500., 2000., 600.)
    }

    #[test]
    fn arrows_move_a_line_and_page_keys_a_view_less_a_line() {
        assert_eq!(at("down", false), Some(-540.));
        assert_eq!(at("up", false), Some(-460.));
        assert_eq!(at("pagedown", false), Some(-1060.));
        assert_eq!(at("space", false), Some(-1060.));
        assert_eq!(at("pageup", false), Some(0.));
        assert_eq!(at("space", true), Some(0.));
    }

    #[test]
    fn home_and_end_go_to_the_ends_and_nothing_goes_past_them() {
        assert_eq!(at("home", false), Some(0.));
        assert_eq!(at("end", false), Some(-2000.));
        assert_eq!(
            page_offset("down", false, -1990., 2000., 600.),
            Some(-2000.)
        );
        assert_eq!(page_offset("up", false, 0., 2000., 600.), Some(0.));
    }

    #[test]
    fn other_keys_and_shifted_ones_are_not_the_pages() {
        assert_eq!(at("left", false), None);
        assert_eq!(at("down", true), None);
        assert_eq!(at("tab", false), None);
    }
}
