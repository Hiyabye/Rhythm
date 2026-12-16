//! Drawing the 메일 page: the toolbar (search and 새로고침), the folder
//! column, the message list and the reader.

use super::{format, step, Focus, MailEvent, MailPage, Read};
use crate::{
    a11y::{self, Press as _},
    clock, dialog, fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _, GlideTargetExt as _},
    reader::{archive_error, archive_size, stored_body, OnLink},
    theme::{self, radius, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::Input,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::mail::{MailAccount, MailMessage, MailMessageItem};
use std::rc::Rc;

/// The selection indicator gliding between the folders.
const FOLDER_GLIDE: &str = "mail-folder-glide";
/// The folder column's width beside the list.
const FOLDER_COLUMN: Pixels = px(200.);
/// Below this page width the folder column goes above the list.
const STACKED_WIDTH: Pixels = px(720.);
const LOADING: &str = "메일을 불러오는 중입니다…";
const ATTACHMENT_NOTE: &str =
    "첨부 파일은 메일 서비스에서 내려받을 수 있습니다. Rhythm은 첨부 파일을 받거나 열지 않습니다.";
const HEADERS_ONLY_NOTE: &str =
    "이 메일은 머리글만 저장했습니다. 본문과 첨부 파일은 메일 서비스에서 확인해 주세요.";
const BODY_LABEL: &str = "메일 본문";

impl MailPage {
    /// How the list or the reader with entrance `key` enters: a message
    /// drills in from the right, the list it covered comes back from the
    /// left, anything else fades in place.
    fn entrance(&mut self, key: &str) -> Enter {
        let (last, enter) = &self.body;
        if last == key {
            return *enter;
        }
        let reader = |key: &str| key.starts_with("mail-reader-");
        let enter = if reader(key) {
            Enter::fade(motion::DRILL).from(motion::DRILL_SHIFT, 0.)
        } else if reader(last) {
            Enter::fade(motion::DRILL).from(-motion::DRILL_SHIFT, 0.)
        } else {
            Enter::fade(motion::ENTRY_FADE)
        };
        self.body = (key.to_owned(), enter);
        enter
    }

    fn toolbar(&self, accounts: &[MailAccount], cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let searching = self.query.is_some();
        let fetched = format::fetched_line(accounts, self.clock);
        div()
            .h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(
                // `.search-form`, smaller than 검색's.
                div()
                    .flex_1()
                    .min_w(px(240.))
                    .h_flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(6.))
                    .border_1()
                    .border_color(palette.line)
                    .rounded(px(6.))
                    .bg(palette.field)
                    .text_color(palette.secondary)
                    .child(icon(Name::Search).size(px(17.)))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search)
                                .appearance(false)
                                .small()
                                .aria_label("메일 검색"),
                        ),
                    )
                    .child(
                        Button::new("mail-search-submit")
                            .link()
                            .role(Role::Button)
                            .label("검색")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.submit_search(cx)),
                            ),
                    )
                    .when(searching, |form| {
                        form.child(
                            Button::new("mail-search-clear")
                                .link()
                                .role(Role::Button)
                                .label("검색 지우기")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.clear_search(window, cx)
                                })),
                        )
                    }),
            )
            .children(fetched.map(|line| {
                a11y::label("mail-fetched", line)
                    .text_size(px(12.))
                    .text_color(palette.secondary)
                    .tabular()
            }))
            .child(
                Button::new("mail-refresh")
                    .outline()
                    .small()
                    .icon(icon(Name::Refresh).size(px(15.)))
                    .label(if self.syncing {
                        "받는 중…"
                    } else {
                        "새로고침"
                    })
                    .accessibility_label("새로고침")
                    .loading(self.syncing)
                    .disabled(self.syncing)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
    }

    /// The accounts with their listed folders (`role="navigation"`).
    fn folders(&self, accounts: &[MailAccount], cx: &mut Context<Self>) -> a11y::Node {
        let palette = theme::palette(cx);
        let order = self.folder_order();
        let mut index = 0;
        div()
            .id("mail-folders")
            .test_support()
            .role(Role::Navigation)
            .aria_label("메일함")
            .v_flex()
            .gap(px(14.))
            .child(
                motion::glide(FOLDER_GLIDE)
                    .bg(palette.soft)
                    .rounded(radius::ROW),
            )
            .children(accounts.iter().map(|account| {
                let folders = format::listed(account);
                let rows: Vec<_> = folders
                    .into_iter()
                    .map(|folder| {
                        let at = index;
                        index += 1;
                        let id = folder.id;
                        let name = format::folder_name(folder);
                        let selected = self.query.is_none() && self.folder == Some(id);
                        let unread = (folder.unread > 0)
                            .then(|| format!("읽지 않은 메일 {}통", folder.unread));
                        let order = order.clone();
                        div()
                            .id(("mail-folder", id as u64))
                            .test_support()
                            .track_focus(&self.folder_focus.get(id, cx))
                            .role(Role::Button)
                            .aria_label(name.clone())
                            .aria_selected(selected)
                            .when_some(
                                a11y::current_description(selected, unread),
                                |item, about| item.aria_description(about),
                            )
                            .relative()
                            .h_flex()
                            .items_center()
                            .gap(px(8.))
                            .min_h(px(30.))
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(radius::ROW)
                            .cursor_pointer()
                            .text_size(px(13.))
                            .when(selected, |item| item.font_weight(fonts::weight(600)))
                            .when(!selected, |item| {
                                item.child(motion::hover_layer("hover", palette.hover, radius::ROW))
                            })
                            .focus_visible(|item| a11y::focus_ring(item, palette.accent))
                            .child(div().flex_1().min_w_0().truncate().child(name))
                            .when(folder.unread > 0, |item| {
                                item.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette.accent)
                                        .font_weight(fonts::weight(650))
                                        .tabular()
                                        .child(folder.unread.to_string()),
                                )
                            })
                            .on_press(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.choose_folder(id, cx);
                                this.folder_focus.get(id, cx).focus(window, cx);
                            }))
                            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                                let Some(key) = plain_key(event) else {
                                    return;
                                };
                                let target = match key {
                                    // The rows are a search's, not this folder's.
                                    "right" if this.query.is_some() => None,
                                    "right" => Some(Focus::FirstRow),
                                    key => step(&order, id, key).map(Focus::Folder),
                                };
                                if let Some(target) = target {
                                    cx.stop_propagation();
                                    this.focus_to = Some(target);
                                    cx.notify();
                                }
                            }))
                            .glide_target(FOLDER_GLIDE, at, selected)
                    })
                    .collect();
                div()
                    .v_flex()
                    .gap(px(2.))
                    .child(
                        a11y::heading(
                            ("mail-account", account.id as u64),
                            2,
                            account.address.clone(),
                        )
                        .px(px(10.))
                        .pb(px(4.))
                        .text_size(px(12.))
                        .font_weight(fonts::weight(650))
                        .text_color(palette.secondary)
                        .truncate(),
                    )
                    .children(rows)
                    .when(format::listed(account).is_empty(), |column| {
                        column.child(
                            a11y::label(
                                ("mail-account-empty", account.id as u64),
                                "아직 받은 메일함이 없습니다. 새로고침을 눌러 주세요.",
                            )
                            .px(px(10.))
                            .text_size(px(12.))
                            .text_color(palette.muted),
                        )
                    })
            }))
    }

    fn heading_text(&self, accounts: &[MailAccount]) -> String {
        if let Some(query) = &self.query {
            return format!("‘{query}’ 검색 결과");
        }
        accounts
            .iter()
            .flat_map(|account| account.folders.iter())
            .find(|folder| Some(folder.id) == self.folder)
            .map_or_else(|| "메일".into(), format::folder_name)
    }

    /// The list's heading, focusable but never a tab stop.
    fn list_heading(&self, accounts: &[MailAccount], cx: &mut Context<Self>) -> a11y::Node {
        let palette = theme::palette(cx);
        let title = self.heading_text(accounts);
        let count = (!self.list.loading).then_some(self.list.items.len());
        let label = match count {
            Some(count) if self.list.more || self.list.capped => {
                format!("{title}, {count}통 이상")
            }
            Some(count) => format!("{title}, {count}통"),
            None => title.clone(),
        };
        div()
            .id("mail-list-heading")
            .test_support()
            .track_focus(&self.heading_focus)
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(label)
            .pb(px(6.))
            .text_size(px(14.))
            .font_weight(fonts::weight(650))
            .focus_visible(|heading| a11y::focus_ring(heading, palette.accent))
            .child(title)
    }

    fn list(&mut self, accounts: &[MailAccount], cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        let order: Vec<i64> = self.list.items.iter().map(|item| item.id).collect();
        let rows: Vec<AnyElement> = self
            .list
            .items
            .iter()
            .map(|item| {
                a11y::reveal(
                    ("mail-unit", item.id as u64),
                    self.row(item, &order, &palette, cx),
                )
                .flip(("mail-flip", item.id as u64))
                .into_any_element()
            })
            .collect();
        let empty = rows.is_empty() && !self.list.loading && self.error.is_none();
        let (empty_title, empty_text) = if self.query.is_some() {
            (
                "검색 결과가 없습니다",
                "띄어 쓴 검색어는 모두 들어 있는 메일을 찾습니다. 검색어는 외부로 보내지 않습니다.",
            )
        } else {
            (
                "이 메일함에 받은 메일이 없습니다",
                "최근 90일 동안 받은 메일만 이 기기에 보관합니다. 새로고침을 누르면 새 메일을 받아 옵니다.",
            )
        };
        div()
            .v_flex()
            .min_w_0()
            .child(a11y::reveal(
                "mail-heading-unit",
                self.list_heading(accounts, cx),
            ))
            .when(self.list.capped && !self.list.loading, |list| {
                list.child(
                    a11y::label(
                        "mail-search-capped",
                        format!(
                            "최근 {}통만 보여 줍니다. 검색어를 더 자세히 입력해 주세요.",
                            self.list.items.len()
                        ),
                    )
                    .pb(px(6.))
                    .text_size(px(12.))
                    .text_color(palette.secondary),
                )
            })
            .when(self.list.loading && rows.is_empty(), |list| {
                list.child(
                    a11y::live_status("mail-list-loading", LOADING)
                        .py(px(10.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .when(!rows.is_empty(), |list| {
                list.child(motion::flip_list(
                    SharedString::from(format!("mail-rows-{}", self.list_key())),
                    div()
                        .id("mail-messages")
                        .test_support()
                        .role(Role::List)
                        .aria_label("메일 목록")
                        .v_flex()
                        .children(rows),
                ))
            })
            .when(self.list.more, |list| {
                list.child(
                    a11y::reveal(
                        "mail-more-unit",
                        div().h_flex().justify_center().my(px(20.)).child(
                            Button::new("mail-more")
                                .small()
                                .outline()
                                .label("더 보기")
                                .loading(self.list.loading)
                                .disabled(self.list.loading || self.list.reloading)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.load_list(Read::More, cx)
                                })),
                        ),
                    )
                    .flip("mail-more-flip"),
                )
            })
            .when(empty, |list| {
                list.child(a11y::reveal(
                    "mail-empty-unit",
                    empty_state(
                        if self.query.is_some() {
                            Name::Search
                        } else {
                            Name::Mail
                        },
                        empty_title,
                        empty_text,
                        None,
                        &palette,
                    ),
                ))
            })
    }

    fn row(
        &self,
        item: &MailMessageItem,
        order: &[i64],
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let unread = !item.seen;
        let order = order.to_vec();
        let group = SharedString::from(format!("mail-row-{id}"));
        div()
            .id(("mail-row", id as u64))
            .role(Role::ListItem)
            .group(group.clone())
            .relative()
            .border_b_1()
            .border_color(palette.line)
            .rounded(radius::PANEL)
            .child(motion::hover_layer("hover", palette.hover, radius::PANEL).group(group))
            .child(
                div()
                    .id(("mail-open", id as u64))
                    .test_support()
                    .track_focus(&self.row_focus.get(id, cx))
                    .role(Role::Button)
                    .aria_label(format::row_label(item))
                    .aria_description(format::row_description(item, self.clock))
                    .v_flex()
                    .gap(px(3.))
                    .pl(px(22.))
                    .pr(px(14.))
                    .py(px(10.))
                    .rounded(radius::PANEL)
                    .cursor_pointer()
                    .focus_visible(|row| a11y::focus_ring(row, palette.accent))
                    .on_press(
                        cx.listener(move |this, _: &ClickEvent, _, cx| this.open_message(id, cx)),
                    )
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        let Some(key) = plain_key(event) else {
                            return;
                        };
                        let target = match key {
                            "left" => this
                                .folder
                                .filter(|_| this.query.is_none())
                                .map(Focus::Folder),
                            key => step(&order, id, key).map(Focus::Row),
                        };
                        if let Some(target) = target {
                            cx.stop_propagation();
                            this.focus_to = Some(target);
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .relative()
                            .h_flex()
                            .items_baseline()
                            .gap(px(10.))
                            .text_size(px(14.))
                            .line_height(relative(1.5))
                            .child(
                                // The unread dot, as an archive row marks one.
                                div()
                                    .absolute()
                                    .left(px(-14.))
                                    .top(px(8.))
                                    .size(px(7.))
                                    .rounded_full()
                                    .when(unread, |dot| dot.bg(palette.accent)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(fonts::weight(if unread { 650 } else { 500 }))
                                    .text_color(if unread { palette.text } else { palette.text_2 })
                                    .child(format::sender(&item.from).to_owned()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(12.))
                                    .text_color(palette.secondary)
                                    .tabular()
                                    .child(format::list_date(&item.received_at, self.clock)),
                            ),
                    )
                    .child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .line_height(relative(1.5))
                            .text_color(if unread { palette.text } else { palette.text_2 })
                            .when(item.has_attachments, |line| {
                                line.child(
                                    icon(Name::Attachment)
                                        .size(px(14.))
                                        .flex_shrink_0()
                                        .text_color(palette.secondary),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(format::subject(item).to_owned()),
                            ),
                    )
                    .when(item.too_large, |row| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .child(format::HEADERS_ONLY_MARK),
                        )
                    })
                    .when(!item.snippet.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(12.))
                                .line_height(relative(1.6))
                                .text_color(palette.secondary)
                                .truncate()
                                .child(item.snippet.clone()),
                        )
                    }),
            )
    }

    fn link_handler(&self, cx: &mut Context<Self>) -> OnLink {
        let page = cx.entity().downgrade();
        Rc::new(move |url, _, cx| {
            let url = url.to_owned();
            let _ = page.update(cx, |this, cx| {
                if let Err(error) = dialog::open_original(&url, cx) {
                    this.error = Some(archive_error(&error));
                    cx.notify();
                }
            });
        })
    }

    fn reader(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = *theme::palette(cx);
        let back = Button::new("mail-back")
            .track_focus(&self.back_focus)
            .ghost()
            .small()
            .label("목록으로 돌아가기")
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_message(cx);
            }));
        let Some((message, document)) = self.open.as_ref().and_then(|open| open.message.as_ref())
        else {
            return div()
                .id("mail-reader")
                .v_flex()
                .gap(px(12.))
                .items_start()
                .child(back)
                .child(
                    a11y::live_status("mail-reader-loading", LOADING)
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
                .into_any_element();
        };
        let item = &message.item;
        let line = |id: &'static str, label: &'static str, value: String| {
            let text = format!("{label} {value}");
            div()
                .id(id)
                .test_support()
                .role(Role::Label)
                .aria_value(text)
                .h_flex()
                .gap(px(8.))
                .text_size(px(12.))
                .line_height(relative(1.6))
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(64.))
                        .text_color(palette.secondary)
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(value))
        };
        // The time the list shows and sorts by (#742).
        let date = item.received_at.as_str();
        div()
            .id("mail-reader")
            .v_flex()
            .gap(px(14.))
            .child(div().h_flex().child(back))
            .child(
                div()
                    .id("mail-subject")
                    .test_support()
                    .track_focus(&self.reader_focus)
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(format::subject(item).to_owned())
                    .text_size(px(20.))
                    .line_height(relative(1.4))
                    .font_weight(fonts::weight(650))
                    .focus_visible(|heading| a11y::focus_ring(heading, palette.accent))
                    .child(format::subject(item).to_owned()),
            )
            .child(
                div()
                    .v_flex()
                    .gap(px(2.))
                    .pb(px(12.))
                    .border_b_1()
                    .border_color(palette.line)
                    .child(line("mail-from", "보낸 사람", item.from.clone()))
                    .when(!message.to.is_empty(), |lines| {
                        lines.child(line("mail-to", "받는 사람", message.to.clone()))
                    })
                    .child(line(
                        "mail-date",
                        "날짜",
                        clock::archive_date(Some(date), Some(self.clock)),
                    )),
            )
            .when(item.too_large, |reader| {
                reader.child(note("mail-large-note", HEADERS_ONLY_NOTE, &palette))
            })
            .when(!item.too_large, |reader| {
                reader.child(
                    div()
                        .id("mail-body")
                        .test_support()
                        .role(Role::Region)
                        .aria_label(BODY_LABEL)
                        .w_full()
                        .text_size(px(14.))
                        .line_height(px(28.))
                        .child(stored_body(
                            document,
                            &message.body_text,
                            &self.tables,
                            self.link_handler(cx),
                            &palette,
                        )),
                )
            })
            .when(!message.attachments.is_empty(), |reader| {
                reader.child(attachments(message, &palette))
            })
            .into_any_element()
    }

    /// The page when no account has been added: what to do and a way there.
    fn no_accounts(&self, cx: &mut Context<Self>) -> Div {
        let palette = *theme::palette(cx);
        empty_state(
            Name::Mail,
            "추가한 메일 계정이 없습니다",
            "설정 › 메일에서 네이버, 다음, Gmail, 서강대학교 메일 계정을 추가하면 이 기기에서 읽을 수 있습니다.",
            Some(
                Button::new("mail-settings")
                    .outline()
                    .label("메일 설정 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MailEvent::Settings)))
                    .into_any_element(),
            ),
            &palette,
        )
    }
}

/// A key pressed without modifiers, for the list's arrow keys.
fn plain_key(event: &KeyDownEvent) -> Option<&str> {
    let modifiers = event.keystroke.modifiers;
    let held = modifiers.control
        || modifiers.alt
        || modifiers.shift
        || modifiers.platform
        || modifiers.function;
    (!held).then_some(event.keystroke.key.as_str())
}

fn note(id: &'static str, text: &'static str, palette: &Palette) -> a11y::Node {
    div()
        .id(id)
        .test_support()
        .role(Role::Note)
        .aria_label(text)
        .px(px(14.))
        .py(px(10.))
        .rounded(radius::ROW)
        .bg(palette.soft)
        .text_size(px(13.))
        .line_height(relative(1.6))
        .text_color(palette.text_2)
        .child(text)
}

/// The message's files: name and size only, never fetched or opened.
fn attachments(message: &MailMessage, palette: &Palette) -> Div {
    let count = message.attachments.len();
    div()
        .v_flex()
        .gap(px(8.))
        .pt(px(12.))
        .border_t_1()
        .border_color(palette.line)
        .child(
            a11y::heading("mail-attachments-title", 3, format!("첨부 파일 {count}개"))
                .text_size(px(13.))
                .font_weight(fonts::weight(650)),
        )
        .child(
            div()
                .id("mail-attachments")
                .test_support()
                .role(Role::List)
                .aria_label("첨부 파일")
                .v_flex()
                .gap(px(4.))
                .children(message.attachments.iter().enumerate().map(|(index, file)| {
                    let size = archive_size(Some(file.size));
                    div()
                        .id(("mail-attachment", index))
                        .test_support()
                        .role(Role::ListItem)
                        .aria_label(format!("{} · {size}", file.name))
                        .aria_position_in_set(index + 1)
                        .aria_size_of_set(count)
                        .h_flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(13.))
                        .child(
                            icon(Name::Attachment)
                                .size(px(14.))
                                .flex_shrink_0()
                                .text_color(palette.secondary),
                        )
                        .child(div().min_w_0().truncate().child(file.name.clone()))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(12.))
                                .text_color(palette.secondary)
                                .tabular()
                                .child(size),
                        )
                })),
        )
        .child(a11y::text_node(
            div()
                .text_size(px(11.5))
                .line_height(relative(1.7))
                .text_color(palette.muted),
            ATTACHMENT_NOTE,
        ))
}

/// `.empty-state`: an icon, a heading, its explanation and an optional
/// button.
fn empty_state(
    name: Name,
    title: &'static str,
    text: &'static str,
    button: Option<AnyElement>,
    palette: &Palette,
) -> Div {
    div()
        .v_flex()
        .items_center()
        .justify_center()
        .px(px(24.))
        .pt(px(60.))
        .pb(px(80.))
        .child(
            icon(name)
                .size(px(30.))
                .mb(px(16.))
                .text_color(palette.secondary),
        )
        .child(
            a11y::heading("mail-empty-title", 2, title)
                .mb(px(8.))
                .text_size(px(17.))
                .font_weight(fonts::weight(600)),
        )
        .child(
            a11y::label("mail-empty-text", text)
                .max_w(px(380.))
                .text_center()
                .text_size(px(13.))
                .line_height(relative(1.7))
                .text_color(palette.secondary),
        )
        .children(button.map(|button| div().mt(px(23.)).child(button)))
}

impl Render for MailPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_page(window, cx)
    }
}

impl MailPage {
    fn render_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let palette = *theme::palette(cx);
        if std::mem::take(&mut self.clear_field) {
            self.search
                .update(cx, |field, cx| field.set_value("", window, cx));
        }
        if self.open.is_none() {
            self.row_focus.prune(window);
        }
        self.folder_focus.prune(window);
        // The sync's result grows in and folds away with the rows below it.
        let errors: Vec<String> = self
            .sync_errors
            .iter()
            .map(|(_, line)| line.clone())
            .collect();
        let result = (self.sync_notice.clone(), errors);
        let shown = (result.0.is_some() || !result.1.is_empty()).then_some(result);
        let sync = motion::presence("mail-sync-presence", shown, window, cx).map(|shown| {
            let (notice, errors) = shown.value.clone();
            shown.reveal(
                div()
                    .v_flex()
                    .pb(px(4.))
                    .when_some(notice, |lines, notice| {
                        lines.child(
                            a11y::live_status("mail-sync-result", notice)
                                .text_size(px(12.))
                                .line_height(relative(1.6))
                                .text_color(palette.secondary),
                        )
                    })
                    .children(errors.into_iter().enumerate().map(|(index, error)| {
                        a11y::alert(("mail-sync-error", index), error)
                            .text_size(px(12.))
                            .line_height(relative(1.6))
                            .text_color(palette.danger)
                    })),
                px(0.),
            )
        });
        let error =
            motion::presence("mail-error-presence", self.error.clone(), window, cx).map(|shown| {
                shown.reveal(
                    div().pb(px(4.)).child(
                        a11y::alert("mail-error", shown.value.clone())
                            .text_size(px(12.))
                            .line_height(relative(1.8))
                            .text_color(palette.danger),
                    ),
                    px(0.),
                )
            });
        let accounts = match &self.accounts {
            None => {
                return div()
                    .child(
                        a11y::live_status("mail-loading", LOADING)
                            .text_size(px(12.))
                            .text_color(palette.secondary),
                    )
                    .into_any_element();
            }
            Some(Err(failure)) => {
                return div()
                    .child(a11y::alert("mail-error", failure.clone()).text_color(palette.danger))
                    .into_any_element();
            }
            Some(Ok(accounts)) if accounts.is_empty() => {
                return div()
                    .child(a11y::reveal("mail-no-accounts", self.no_accounts(cx)))
                    .into_any_element();
            }
            Some(Ok(accounts)) => accounts.clone(),
        };
        let key = match &self.open {
            Some(open) => format!("mail-reader-{}", open.id),
            None => format!("mail-list-{}", self.list_key()),
        };
        let entrance = self.entrance(&key);
        let main = if self.open.is_some() {
            self.reader(cx)
        } else {
            self.list(&accounts, cx).into_any_element()
        };
        let stacked = window.viewport_size().width < STACKED_WIDTH;
        let folders = self.folders(&accounts, cx);
        self.apply_focus(window, cx);
        let reading = self.open.is_some();
        div()
            .id("mail-page")
            .v_flex()
            .gap(px(14.))
            // Escape leaves the reader from anywhere on the page (the
            // toolbar included), also while the message loads.
            .when(reading, |page| {
                page.on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.close_message(cx);
                    }
                }))
            })
            .child(a11y::reveal(
                "mail-toolbar-unit",
                self.toolbar(&accounts, cx),
            ))
            .children(sync.map(|sync| a11y::reveal("mail-sync-unit", sync)))
            .children(error.map(|error| a11y::reveal("mail-error-unit", error)))
            .child(
                div()
                    .map(|layout| {
                        if stacked {
                            layout.v_flex().gap(px(18.))
                        } else {
                            layout.h_flex().items_start().gap(px(24.))
                        }
                    })
                    .child(
                        div()
                            .when(!stacked, |column| column.w(FOLDER_COLUMN).flex_shrink_0())
                            .child(a11y::reveal("mail-folders-unit", folders)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().child(main).enter(SharedString::from(key), entrance)),
                    ),
            )
            .into_any_element()
    }
}
