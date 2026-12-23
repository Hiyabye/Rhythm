//! How a list page draws: the search field, filters and chips, the feed
//! banner, the heading with its actions and the pagination (the rows are in
//! `rows.rs`).

use super::{
    format::{self, count, group_scope, scope_group, PAGE_SIZE},
    ArchiveList, ListEvent, Sort,
};
use crate::theme::text::Tabular as _;
use crate::{
    a11y,
    icon::{icon, Name},
    motion::{self, EnterExt as _, FlipExt as _},
    nav::{Page, Pane},
    states::{self, empty_state, error_line, footnote, loading_status},
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        checkbox::Checkbox,
        input::Input,
        select::Select,
        Selectable as _, Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{archive::model::SourceInfo, extensions};

impl ArchiveList {
    fn search_form(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let semantic = self.result.semantic && self.effective_sort() == Sort::Relevance;
        div()
            .v_flex()
            .child(
                // `.search-form.archive-search`
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(15.))
                    .mt(px(8.))
                    .px(px(20.))
                    .py(px(10.))
                    .border_1()
                    .border_color(palette.line)
                    .rounded(px(6.))
                    .bg(palette.field)
                    .text_color(palette.secondary)
                    .child(icon(Name::Search).size(px(21.)))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search)
                                .appearance(false)
                                .cleanable(true)
                                .aria_label("받은 공지 검색"),
                        ),
                    )
                    .child(
                        Button::new("search-submit")
                            .link()
                            .role(Role::Button)
                            .label("검색")
                            .disabled(
                                self.loading
                                    || self.read_failed
                                    || self.read_busy
                                    || self.trash_busy,
                            )
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx))),
                    ),
            )
            // How search works is the page title's ⓘ; only meaning matches
            // that took part in this list are said here.
            .when(semantic, |form| {
                form.child(footnote(
                    "관련도순에서는 이 기기의 분류 모델로 뜻이 비슷한 공지도 함께 찾습니다.",
                    palette,
                ))
            })
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let show_filters = !self.loaded || !self.result.items.is_empty() || self.filtered();
        let board = self.page == Page::Inbox
            && !self.source.is_empty()
            && scope_group(&self.source).is_none();
        let bar = div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .when(show_filters && !board, |bar| {
                bar.child(
                    div().w(px(180.)).child(
                        Select::new(&self.scope_filter.state)
                            .small()
                            .w_full()
                            .menu_width(px(300.))
                            .placeholder("모든 게시판")
                            .search_placeholder("게시판 찾기")
                            .cleanable(true)
                            .accessibility_label("게시판"),
                    ),
                )
            })
            .when(show_filters, |bar| {
                bar.child(
                    div().w(px(140.)).child(
                        Select::new(&self.category_filter.state)
                            .small()
                            .w_full()
                            .menu_width(px(240.))
                            .placeholder("모든 말머리")
                            .cleanable(true)
                            .accessibility_label("말머리"),
                    ),
                )
            })
            .when(show_filters && self.page != Page::Opportunities, |bar| {
                bar.child(
                    div().w(px(120.)).child(
                        Select::new(&self.sort_filter.state)
                            .small()
                            .w_full()
                            .accessibility_label("정렬"),
                    ),
                )
            })
            .when(show_filters && self.page == Page::Inbox, |bar| {
                bar.child(chip(
                    "unread-only",
                    "읽지 않음".into(),
                    self.unread,
                    String::new(),
                    cx,
                    |this, _, cx| {
                        this.unread = !this.unread;
                        this.offset = 0;
                        this.fetch(cx);
                    },
                ))
            })
            .when(
                self.page == Page::Opportunities && (show_filters || self.include_closed),
                |bar| {
                    bar.child(
                        Checkbox::new("include-closed")
                            .label("마감 지난 공지도 보기")
                            .checked(self.include_closed)
                            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                                this.include_closed = *checked;
                                this.offset = 0;
                                this.fetch(cx);
                            })),
                    )
                },
            )
            .child(self.list_heading(cx));
        div()
            .v_flex()
            .gap(px(10.))
            .mt(px(4.))
            .mb(px(12.))
            .children(self.board_chips(cx))
            .child(bar)
            .children(self.ai_chips(cx))
    }

    /// A group feed, or one of its boards, offers chips for the group's
    /// subscribed boards (받은 소식 only).
    fn board_chips(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.page != Page::Inbox {
            return None;
        }
        let group_id = scope_group(&self.source).map(str::to_owned).or_else(|| {
            self.sources
                .iter()
                .find(|item| item.definition.id == self.source)
                .and_then(|item| item.definition.group.clone())
        })?;
        let group = self.groups.iter().find(|group| group.id == group_id)?;
        let boards: Vec<&SourceInfo> = self
            .sources
            .iter()
            .filter(|item| {
                item.definition.group.as_deref() == Some(group.id.as_str())
                    && ((item.definition.supported && item.subscribed)
                        || item.definition.id == self.source)
            })
            .collect();
        if boards.len() < 2 {
            return None;
        }
        let all = group_scope(&group.id);
        let mut chips = vec![chip(
            "board-chip-all",
            "전체".into(),
            self.source == all,
            all.clone(),
            cx,
            |this, scope, cx| this.choose_scope(scope, cx),
        )];
        for (index, board) in boards.into_iter().enumerate() {
            chips.push(chip(
                ("board-chip", index),
                board.definition.name.clone().into(),
                self.source == board.definition.id,
                board.definition.id.clone(),
                cx,
                |this, scope, cx| this.choose_scope(scope, cx),
            ));
        }
        Some(div().h_flex().flex_wrap().gap(px(4.)).children(chips))
    }

    fn ai_chips(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let counts = self
            .result
            .ai_categories
            .as_ref()
            .filter(|_| self.ai_on())?;
        // Empty categories are left out, except the one chosen.
        let rows: Vec<_> = counts
            .counts
            .iter()
            .filter(|row| row.count > 0 || row.category == self.ai_category)
            .collect();
        if rows.is_empty() && self.ai_category.is_empty() {
            return None;
        }
        let palette = theme::palette(cx);
        let mut chips = vec![chip(
            "ai-chip-all",
            "전체".into(),
            self.ai_category.is_empty(),
            String::new(),
            cx,
            |this, value, cx| this.choose_ai_category(value, cx),
        )];
        for (index, row) in rows.into_iter().enumerate() {
            chips.push(chip(
                ("ai-chip", index),
                format!("{} {}", row.category, count(row.count)).into(),
                self.ai_category == row.category,
                row.category.clone(),
                cx,
                |this, value, cx| this.choose_ai_category(value, cx),
            ));
        }
        Some(
            div()
                .id("ai-chips")
                .role(Role::Group)
                .aria_label("AI 분류")
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .mr(px(6.))
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .child("AI 분류"),
                )
                .children(chips),
        )
    }

    /// What the feed banner says, while 받은 소식 must say something about
    /// the feed: whether it is an error, its title and its detail.
    fn feed_state(&self) -> Option<(bool, String, &'static str)> {
        if self.page != Page::Inbox || !self.enabled.contains(&extensions::NOTICES) {
            return None;
        }
        let feed = self.feed.as_ref().filter(|feed| {
            !feed.running && (feed.result.as_deref() == Some("update_required") || feed.stale)
        })?;
        let when = crate::clock::archive_date(feed.generated_at.as_deref(), Some(self.clock));
        Some(match feed.result.as_deref() {
            Some("update_required") => (
                true,
                "새 공지를 받으려면 앱을 업데이트해 주세요".to_owned(),
                "받은 공지는 그대로 볼 수 있습니다.",
            ),
            Some("offline") => (
                false,
                format!("{when} 기준 공지입니다"),
                "인터넷에 연결되지 않아 새 공지를 받지 못했습니다. 연결되면 자동으로 받습니다.",
            ),
            _ => (
                false,
                format!("{when} 이후 새 공지가 들어오지 않았습니다"),
                "받은 공지는 그대로 볼 수 있고, 새 공지가 생기면 자동으로 받습니다.",
            ),
        })
    }

    fn feed_banner(
        &self,
        (error, title, detail): &(bool, String, &'static str),
        cx: &mut Context<Self>,
    ) -> a11y::Node {
        let (error, title, detail) = (*error, title.clone(), *detail);
        let palette = theme::palette(cx);
        // `.banner` (`role="status"`): named but silent. It is the feed's
        // standing state, and accesskit_macos announces a live node each
        // time the list mounts again (after the reader, on every visit).
        div()
            .id("feed-banner")
            .test_support()
            .role(Role::Status)
            .aria_label(format!("{title}. {detail}"))
            .h_flex()
            .items_start()
            .gap(px(10.))
            .px(px(14.))
            .py(px(11.))
            .border_1()
            .rounded(radius::PANEL)
            .text_size(px(13.))
            .line_height(relative(1.6))
            .map(|this| match error {
                true => this.border_color(palette.danger).text_color(palette.danger),
                false => this.border_color(palette.line).bg(palette.pane),
            })
            .child(
                icon(Name::Info)
                    .size(px(20.))
                    .mt(px(2.))
                    .flex_shrink_0()
                    .text_color(if error {
                        palette.danger
                    } else {
                        palette.accent
                    }),
            )
            .child(
                div()
                    .v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().font_weight(crate::fonts::weight(600)).child(title))
                    .child(
                        div()
                            .mt(px(1.))
                            .text_color(if error {
                                palette.danger
                            } else {
                                palette.secondary
                            })
                            .child(detail),
                    ),
            )
            .child(
                Button::new("feed-status")
                    .link()
                    .role(Role::Button)
                    .label("게시판 설정 열기")
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                        cx.emit(ListEvent::Settings(Pane::Boards))
                    })),
            )
    }

    fn list_heading(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let has_rows = !self.result.items.is_empty();
        let can_empty = self.page == Page::Trash && (self.trashed > 0 || self.result.total > 0);
        let heading = format::heading(self.page, &self.query);
        let total = self.loaded.then(|| count(self.result.total));
        let label = total
            .as_ref()
            .map_or_else(|| heading.to_owned(), |n| format!("{heading} {n}"));
        div()
            .h_flex()
            .ml_auto()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .id("list-heading")
                    .test_support()
                    .track_focus(&self.heading_focus)
                    .focus_visible(|node| a11y::focus_ring(node, palette.accent))
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(label)
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    .tabular()
                    .children(total.map(|n| format!("{n}개"))),
            )
            .when(has_rows, |this| {
                this.child(
                    Button::new("list-select")
                        .link()
                        .role(Role::Button)
                        .label(if self.selecting {
                            "선택 끝내기"
                        } else {
                            "선택"
                        })
                        .toggled(self.selecting)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.selecting {
                                this.stop_selecting();
                            } else {
                                this.selecting = true;
                            }
                            cx.notify();
                        })),
                )
            })
            .when(
                self.page != Page::Trash && has_rows && !self.selecting,
                |this| {
                    this.child(
                        Button::new("mark-all-read")
                            .link()
                            .role(Role::Button)
                            .label("모두 읽음으로 표시")
                            .disabled(self.loading || self.read_failed || self.read_busy)
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.mark_read(None, cx)),
                            ),
                    )
                },
            )
            .when(can_empty, |this| {
                this.child(
                    Button::new("trash-empty")
                        .link()
                        .role(Role::Button)
                        .when(!self.trash_busy, |this| this.text_color(palette.danger))
                        .label("휴지통 비우기")
                        .disabled(self.trash_busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.delete_permanently(None, window, cx)
                        })),
                )
            })
    }

    fn bulk_bar(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let all = self
            .result
            .items
            .iter()
            .all(|item| self.chosen.contains(&item.id));
        let none = self.chosen.is_empty();
        // Also while a finished removal waits for its rows to be read.
        let disabled = none
            || self.trash_busy
            || self.bulk_ending
            || self.read_busy
            || self.loading
            || self.read_failed;
        let chosen = || self.chosen.iter().copied().collect::<Vec<_>>();
        // `.bulk-bar`
        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(10.))
            .py(px(10.))
            .border_b_1()
            .border_color(palette.line)
            .text_size(px(12.))
            .child(
                Checkbox::new("choose-all")
                    .label("이 페이지 전체 선택")
                    .checked(all)
                    .indeterminate(!none && !all)
                    .on_click(cx.listener(move |this, _: &bool, _, cx| {
                        if all {
                            this.chosen.clear();
                        } else {
                            this.chosen = this.result.items.iter().map(|item| item.id).collect();
                        }
                        cx.notify();
                    })),
            )
            // Changes only as the user picks rows, so it is announced.
            .child(
                a11y::live_status("bulk-count", format!("{}개 선택", self.chosen.len()))
                    .text_color(palette.secondary),
            )
            .map(|this| {
                if self.page == Page::Trash {
                    let ids = chosen();
                    let purge = chosen();
                    this.child(
                        Button::new("bulk-restore")
                            .small()
                            .outline()
                            .label("복원")
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.move_to_trash(ids.clone(), false, window, cx)
                            })),
                    )
                    .child(
                        Button::new("bulk-purge")
                            .small()
                            .outline()
                            .when(!disabled, |this| this.text_color(palette.danger))
                            .label("영구 삭제")
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.delete_permanently(Some(purge.clone()), window, cx)
                            })),
                    )
                } else {
                    let read_ids = chosen();
                    let ids = chosen();
                    this.child(
                        Button::new("bulk-read")
                            .small()
                            .outline()
                            .label("읽음으로 표시")
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.mark_read(Some(read_ids.clone()), cx)
                            })),
                    )
                    .child(
                        Button::new("bulk-trash")
                            .small()
                            .outline()
                            .icon(icon(Name::Trash))
                            .label("휴지통으로 이동")
                            .disabled(disabled)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.move_to_trash(ids.clone(), true, window, cx)
                            })),
                    )
                }
            })
    }

    fn pagination(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let total = self.result.total;
        let first = u64::from(self.offset) + 1;
        let last = (u64::from(self.offset) + u64::from(PAGE_SIZE)).min(total);
        // `.archive-pagination`
        div()
            .h_flex()
            .justify_center()
            .items_center()
            .gap(px(22.))
            .my(px(28.))
            .text_size(px(12.))
            .text_color(palette.secondary)
            .child(
                Button::new("page-previous")
                    .small()
                    .outline()
                    .label("이전")
                    .disabled(self.offset == 0 || self.loading)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.paginate(-1, window, cx)
                    })),
            )
            .child(a11y::label("page-range", format!("{first}–{last} / {total}")).tabular())
            .child(
                Button::new("page-next")
                    .small()
                    .outline()
                    .label("다음")
                    .disabled(last >= total || self.loading)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.paginate(1, window, cx)
                        }),
                    ),
            )
    }

    fn empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let filtered = self.filtered();
        // That every word must occur explains an empty result only when the
        // query alone narrowed the list.
        let all_terms = !self.narrowed() && self.query.split_whitespace().nth(1).is_some();
        let (title, detail) =
            format::empty_text(self.page, filtered, all_terms, self.include_closed);
        let glyph = match self.page {
            Page::Trash => Name::Trash,
            Page::Bookmark => Name::Bookmark,
            Page::Search => Name::Search,
            Page::Opportunities => Name::Opportunities,
            _ => Name::Inbox,
        };
        let unread_only = self.unread
            && self.source.is_empty()
            && self.category.is_empty()
            && self.ai_category.is_empty()
            && self.query.is_empty();
        let settings = !filtered && matches!(self.page, Page::Inbox | Page::Search);
        let show_closed = !filtered && self.page == Page::Opportunities && !self.include_closed;
        // The pane that fixes this empty list: subscribing to boards once the
        // notices are on, turning them on before that (#588).
        let pane = if self.enabled.contains(&extensions::NOTICES) {
            Pane::Boards
        } else {
            Pane::Extensions
        };
        empty_state(
            "empty",
            glyph,
            if unread_only {
                "읽지 않은 공지가 없습니다"
            } else {
                title
            },
        )
        .when(!unread_only && !detail.is_empty(), |state| {
            state.line(detail)
        })
        .when(filtered, |state| {
            state.action(
                Button::new("clear-filters")
                    .outline()
                    .label("필터 지우기")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.query.clear();
                        this.search
                            .update(cx, |field, cx| field.set_value("", window, cx));
                        this.unread = false;
                        this.ai_category.clear();
                        this.choose_scope(String::new(), cx);
                        a11y::focus(&this.heading_focus, window, cx);
                    })),
            )
        })
        .when(show_closed, |state| {
            state.action(
                Button::new("show-closed")
                    .outline()
                    .label("마감 지난 공지도 보기")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.include_closed = true;
                        this.fetch(cx);
                        a11y::focus(&this.heading_focus, window, cx);
                    })),
            )
        })
        .when(settings, |this| {
            this.action(
                Button::new("empty-settings")
                    .outline()
                    .label(if pane == Pane::Boards {
                        "게시판 설정 열기"
                    } else {
                        "확장 기능 설정 열기"
                    })
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        cx.emit(ListEvent::Settings(pane))
                    })),
            )
        })
    }

    /// The first read failed, so there is no list to keep showing: the
    /// error takes the empty state's place rather than an empty archive.
    fn load_error(&self, error: String, cx: &mut Context<Self>) -> impl IntoElement {
        empty_state("load-error", Name::Warning, "공지를 불러오지 못했습니다")
            // `.archive-error` (`role="alert"`)
            .error(
                "list-error",
                error,
                states::retry("list-retry")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
    }
}

impl Render for ArchiveList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_filters(window, cx);
        self.row_focus.prune(window);
        self.source_focus.prune(window);
        self.apply_focus(window, cx);
        // The banner's 14 px below it is padding, so it folds away with it.
        let feed_banner = motion::presence("feed-banner-presence", self.feed_state(), window, cx)
            .map(|shown| {
                shown.reveal(
                    div().pb(px(14.)).child(self.feed_banner(&shown.value, cx)),
                    px(0.),
                )
            });
        let palette = theme::palette(cx);
        let unclassified = self
            .result
            .ai_categories
            .as_ref()
            .filter(|counts| {
                self.ai_on() && !self.ai_category.is_empty() && counts.unclassified > 0
            })
            .map(|counts| counts.unclassified);
        let has_rows = !self.result.items.is_empty();
        let maintenance = motion::presence(
            "list-maintenance-presence",
            self.maintenance_end
                .as_ref()
                .map(|_| crate::reader::MAINTENANCE_RETRY),
            window,
            cx,
        )
        .map(|shown| {
            shown.reveal(
                a11y::live_status("list-maintenance", shown.value)
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    .py(px(8.)),
                px(0.),
            )
        });
        // A failed initial read takes the empty state's place.
        let first_failure = self.read_failed && !self.loaded;
        let first_error = self.error.clone().filter(|_| first_failure);
        let later_error = self.error.clone().filter(|_| !first_failure);
        // Reveal reads focus containment from the previous frame. Keep the
        // unit keys stable when feedback, loading, or the bulk bar comes
        // and goes, so a focused row's unit cannot turn into pagination.
        div()
            .v_flex()
            .w_full()
            .when(self.page == Page::Search, |this| {
                this.child(a11y::reveal("search-unit", self.search_form(cx)))
            })
            .child(a11y::reveal("toolbar-unit", self.toolbar(cx)))
            .children(feed_banner.map(|banner| a11y::reveal("feed-unit", banner)))
            .when_some(unclassified, |this, unclassified| {
                this.child(footnote(
                    format!(
                        "아직 분류되지 않은 공지 {}개는 이 목록에 없습니다.",
                        count(unclassified)
                    ),
                    palette,
                ))
            })
            // The rest of the page's explanation is the page title's ⓘ.
            .when(self.page == Page::Opportunities, |this| {
                this.child(footnote(format::OPPORTUNITIES_CAVEAT, palette))
            })
            .when(self.selecting && has_rows, |this| {
                this.child(a11y::reveal("bulk-unit", self.bulk_bar(cx)))
            })
            .children(maintenance)
            .when_some(later_error, |this, error| {
                // `.archive-error` (`role="alert"`)
                this.child(a11y::reveal(
                    "error-unit",
                    error_line(
                        "list-error",
                        error,
                        Some(
                            states::retry("list-retry").on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)),
                            ),
                        ),
                        palette,
                    ),
                ))
            })
            .children(
                self.feedback
                    .clone()
                    .map(|message| a11y::announce_only("list-feedback", message)),
            )
            .when(self.loading, |this| {
                let status = loading_status("list-loading", "공지를 불러오는 중입니다…", palette);
                // While rows show, a refresh keeps them in place: the
                // status is still announced but takes no room, so a quick
                // local query does not push the rows down for a frame.
                this.child(if has_rows {
                    status.h(px(0.)).overflow_hidden()
                } else {
                    status.pb(px(25.))
                })
            })
            .map(|this| {
                if has_rows {
                    // Rows below a removed or arriving notice move to their
                    // new places, and the pagination with them. The rows'
                    // frame sits inside the page turn's entrance, so the
                    // entrance itself is not a move.
                    // A turned page is a new list: its frame starts afresh.
                    this.child(motion::flip_list(
                        ("list-flip", self.rows_entrance.0),
                        div()
                            .v_flex()
                            .child(a11y::reveal(
                                "rows-unit",
                                div()
                                    .child(motion::flip_list(
                                        "rows-flip",
                                        div().v_flex().children(self.rows(window, cx)),
                                    ))
                                    .enter(
                                        ("rows-turn", self.rows_entrance.0),
                                        self.rows_entrance.1,
                                    ),
                            ))
                            .when(self.result.total > u64::from(PAGE_SIZE), |list| {
                                list.child(
                                    a11y::reveal("pagination-unit", self.pagination(cx))
                                        .flip("pagination-flip"),
                                )
                            }),
                    ))
                } else if let Some(error) = first_error.filter(|_| !self.loading) {
                    this.child(a11y::reveal("empty-unit", self.load_error(error, cx)))
                } else if !self.loading && self.error.is_none() && self.maintenance_end.is_none() {
                    this.child(a11y::reveal("empty-unit", self.empty(cx)))
                } else {
                    this
                }
            })
    }
}

/// DESIGN.md's `chip-pressed`: the background and text of a pressed chip,
/// the soft fill with accent text in both themes (the ghost button's own
/// selected tint barely shows in dark).
fn chip_pressed(palette: &Palette) -> (Rgba, Rgba) {
    (palette.soft, palette.accent)
}

/// A board or AI-category chip (`.chip` with `aria-pressed`).
fn chip(
    id: impl Into<ElementId>,
    label: SharedString,
    pressed: bool,
    value: String,
    cx: &mut Context<ArchiveList>,
    choose: impl Fn(&mut ArchiveList, String, &mut Context<ArchiveList>) + 'static,
) -> Button {
    let (fill, text) = chip_pressed(theme::palette(cx));
    Button::new(id)
        .small()
        .ghost()
        .label(label)
        .selected(pressed)
        .when(pressed, |this| this.bg(fill).text_color(text))
        .toggled(pressed)
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| choose(this, value.clone(), cx)))
}

#[cfg(test)]
mod tests {
    // Not `super::*`, which brings GPUI's `test` attribute.
    use super::{chip_pressed, Sort};
    use crate::{
        nav::Page,
        theme,
        ui_test::{Harness, Start},
    };
    use gpui_kit::{
        test::{TestQueryExt as _, TestWindowExt as _},
        Role,
    };
    use rhythm_core::extensions;

    const NOTE: &str = "검색어는 없지만 뜻이 비슷한 공지";
    const FOOTNOTE: &str = "관련도순에서는 이 기기의 분류 모델로 뜻이 비슷한 공지도 함께 찾습니다.";

    /// A notice found only by meaning (#356): no model
    /// runs here, so the list is handed the page a semantic search returns.
    #[gpui_kit::test]
    async fn meaning_only_results_are_marked_while_relevance_order_shows_them(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        const NOTICES: [&str; 2] = ["장학금 신청 안내", "교내 근로 모집"];
        let harness = Harness::open(
            cx,
            Start {
                page: Page::Search,
                extensions: &[extensions::NOTICES, extensions::SEARCH],
                notices: &NOTICES,
                ..Start::default()
            },
        )
        .await;
        let row = |title: &str| format!("{title} 읽지 않음");
        harness
            .until(cx, |window, _| {
                window.try_find_by_label(&row(NOTICES[1])).is_some()
            })
            .await;
        let view = harness.view.upgrade().expect("the main window is open");
        let list = harness.read(cx, |_, cx| view.read(cx).archive_list().unwrap().clone());
        let footnote = |window: &gpui_kit::Window| {
            window
                .find_all_by_role(Role::Label)
                .iter()
                .any(|node| node.value().is_some_and(|text| text.ends_with(FOOTNOTE)))
        };
        harness.read(cx, |window, cx| {
            assert!(!footnote(window));
            list.update(cx, |list, cx| {
                // Relevance applies to a submitted query only.
                list.query = "장학".into();
                let meaning = list
                    .result
                    .items
                    .iter()
                    .find(|item| item.title == NOTICES[1])
                    .expect("the listed notice")
                    .id;
                list.result.semantic = true;
                list.result.meaning_only = vec![meaning];
                cx.notify();
            });
        });
        harness.read(cx, |window, _| {
            let about = |title: &str| {
                window
                    .find_by_label(&row(title))
                    .description()
                    .unwrap_or_default()
                    .to_owned()
            };
            assert!(about(NOTICES[1]).contains(NOTE), "{}", about(NOTICES[1]));
            assert!(!about(NOTICES[0]).contains(NOTE));
            assert!(
                footnote(window),
                "relevance order says it searches by meaning"
            );
        });
        // Date order is text-only: the footnote goes.
        harness.read(cx, |_, cx| {
            list.update(cx, |list, cx| {
                list.sort = Sort::Newest;
                cx.notify();
            })
        });
        harness.read(cx, |window, _| assert!(!footnote(window)));
        drop((list, view));
        harness.finish(cx).await;
    }

    /// A query of several words that found nothing says every word must
    /// occur only when nothing else narrowed the list; with a filter too,
    /// the line points at both.
    #[gpui_kit::test]
    async fn the_all_terms_line_shows_only_when_the_query_alone_narrows(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        let harness = Harness::open(
            cx,
            Start {
                page: Page::Search,
                extensions: &[extensions::NOTICES, extensions::SEARCH],
                notices: &["장학금 신청 안내"],
                ..Start::default()
            },
        )
        .await;
        harness
            .until(cx, |window, _| {
                window
                    .try_find_by_label("장학금 신청 안내 읽지 않음")
                    .is_some()
            })
            .await;
        let view = harness.view.upgrade().expect("the main window is open");
        let list = harness.read(cx, |_, cx| view.read(cx).archive_list().unwrap().clone());
        let line = |window: &mut gpui_kit::Window| {
            window
                .try_find("empty-text")
                .and_then(|line| line.label().or(line.value()).map(str::to_owned))
        };
        // The seeded notice's board, as the 게시판 select would set it.
        let board = harness.core(async |app| {
            app.archive()
                .sources()
                .await?
                .into_iter()
                .find(|source| source.subscribed)
                .map(|source| source.definition.id)
                .ok_or_else(|| "the seeded board is subscribed".to_owned())
        });
        let search = |source: &str, cx: &mut gpui_kit::TestAppContext| {
            let source = source.to_owned();
            harness.read(cx, |_, cx| {
                list.update(cx, |list, cx| {
                    list.query = "장학금 등록금".into();
                    list.source = source;
                    list.offset = 0;
                    list.fetch(cx);
                })
            });
        };
        search(&board, cx);
        harness
            .until(cx, |window, _| {
                line(window).as_deref() == Some("검색어나 필터를 바꿔 보세요.")
            })
            .await;
        search("", cx);
        harness
            .until(cx, |window, _| {
                line(window).as_deref() == Some("띄어 쓴 검색어는 모두 포함된 공지만 찾습니다.")
            })
            .await;
        drop((list, view));
        harness.finish(cx).await;
    }

    /// WCAG contrast of two opaque colors.
    fn contrast(a: gpui_kit::Rgba, b: gpui_kit::Rgba) -> f32 {
        let luminance = |color: gpui_kit::Rgba| {
            let linear = |c: f32| {
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * linear(color.r) + 0.7152 * linear(color.g) + 0.0722 * linear(color.b)
        };
        let (light, dark) = {
            let (a, b) = (luminance(a), luminance(b));
            (a.max(b), a.min(b))
        };
        (light + 0.05) / (dark + 0.05)
    }

    /// A pressed chip is DESIGN.md's `chip-pressed` in both themes: the soft
    /// fill and accent text, legible as the design requires.
    #[test]
    fn a_pressed_chip_takes_the_chip_pressed_colors_in_both_themes() {
        for palette in [&theme::LIGHT, &theme::DARK] {
            let (fill, text) = chip_pressed(palette);
            assert!(fill == palette.soft && text == palette.accent);
            assert!(contrast(text, fill) >= 4.5, "{}", contrast(text, fill));
        }
    }
}
