//! Drawing the 메일 page: the toolbar (search and 새로고침), the folder
//! column, the message list and the reader.

use super::{format, step, Focus, MailEvent, MailPage, Read};
use crate::{
    a11y::{self, Press as _},
    clock, dialog, fonts,
    icon::{icon, Name},
    motion::{self, Enter, EnterExt as _, FlipExt as _, GlideTargetExt as _},
    reader::{archive_error, archive_size, stored_body, OnLink},
    states::{self, empty_state, error_line, footnote, loading_status, section_heading},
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
use rhythm_core::{
    mail::presets,
    storage::mail::{MailAccount, MailMessage, MailMessageItem},
};
use std::rc::Rc;

/// The selection indicator gliding between the folders.
const FOLDER_GLIDE: &str = "mail-folder-glide";
/// The folder column's width beside the list.
const FOLDER_COLUMN: Pixels = px(200.);
/// Below this page width the folder column goes above the list.
const STACKED_WIDTH: Pixels = px(720.);
const LOADING: &str = "메일을 불러오는 중입니다…";
const ATTACHMENT_NOTE: &str = "첨부 파일은 메일 서비스에서 내려받을 수 있습니다.";
/// The attachments heading's ⓘ (DESIGN.md's Title-Only Rule).
const ATTACHMENT_HINT: &str = "Rhythm은 첨부 파일을 받거나 열지 않습니다.";
const HEADERS_ONLY_NOTE: &str =
    "이 메일은 머리글만 저장했습니다. 본문과 첨부 파일은 메일 서비스에서 확인해 주세요.";
const BODY_LABEL: &str = "메일 본문";

/// A reader line whose recipient list can expand in place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecipientLine {
    To,
    Cc,
}

impl RecipientLine {
    fn id(self) -> &'static str {
        match self {
            Self::To => "mail-to",
            Self::Cc => "mail-cc",
        }
    }

    fn toggle_id(self) -> &'static str {
        match self {
            Self::To => "mail-to-toggle",
            Self::Cc => "mail-cc-toggle",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::To => "받는 사람",
            Self::Cc => "참조",
        }
    }
}

impl MailPage {
    /// The service name and fixed webmail page of the account that owns
    /// this message.
    fn webmail(&self, account_id: i64) -> Option<(&'static str, &'static str)> {
        let accounts = self.accounts.as_ref()?.as_ref().ok()?;
        let account = accounts.iter().find(|account| account.id == account_id)?;
        let preset = presets::find(&account.preset)?;
        Some((preset.name, preset.webmail))
    }

    fn open_webmail(&mut self, url: &'static str, cx: &mut Context<Self>) {
        if let Err(error) = dialog::open_original(url, cx) {
            self.error = Some(archive_error(&error));
            cx.notify();
        }
    }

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
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .border_1()
                    .border_color(palette.line)
                    .rounded(px(6.))
                    .bg(palette.field)
                    .text_color(palette.secondary)
                    .child(
                        Button::new("mail-search-submit")
                            .ghost()
                            .xsmall()
                            .compact()
                            .rounded(px(11.))
                            .text_color(palette.muted)
                            .icon(icon(Name::Search).size(px(16.)))
                            .accessibility_label("검색")
                            .on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| this.submit_search(cx)),
                            ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search)
                                .appearance(false)
                                .small()
                                .aria_label("메일 검색"),
                        ),
                    )
                    .when(searching, |form| {
                        form.child(
                            Button::new("mail-search-clear")
                                .ghost()
                                .xsmall()
                                .compact()
                                .rounded(px(11.))
                                .text_color(palette.muted)
                                .icon(icon(Name::Close).size(px(15.)))
                                .accessibility_label("검색 지우기")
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
                        "지금 받기"
                    })
                    .accessibility_label("지금 받기")
                    .loading(self.syncing)
                    .disabled(self.syncing)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            )
    }

    /// The accounts with their listed folders (`role="navigation"`). The
    /// address heads an account's folders only while there are two or more
    /// accounts to tell apart.
    fn folders(&self, accounts: &[MailAccount], cx: &mut Context<Self>) -> a11y::Node {
        let palette = theme::palette(cx);
        let order = self.folder_order();
        let multiple = accounts.len() > 1;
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
                        let unread_count = format::shown_unread(folder);
                        let unread =
                            (unread_count > 0).then(|| format!("읽지 않은 메일 {unread_count}통"));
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
                            .when(unread_count > 0, |item| {
                                item.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(palette.accent)
                                        .font_weight(fonts::weight(650))
                                        .tabular()
                                        .child(unread_count.to_string()),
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
                    .when(multiple, |column| {
                        column.child(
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
                    })
                    .children(rows)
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
    fn list_heading(&self, accounts: &[MailAccount]) -> Div {
        let title = self.heading_text(accounts);
        let count = (!self.list.loading).then_some(self.list.items.len());
        let label = match count {
            Some(count) if self.list.more || self.list.capped => {
                format!("{title}, {count}통 이상")
            }
            Some(count) => format!("{title}, {count}통"),
            None => title.clone(),
        };
        div().pb(px(6.)).child(
            section_heading("mail-list-heading", title)
                .label(label)
                .focus(&self.heading_focus),
        )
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
                    self.row(item, &order, accounts, &palette, cx),
                )
                .flip(("mail-flip", item.id as u64))
                .into_any_element()
            })
            .collect();
        let empty = rows.is_empty() && !self.list.loading && self.error.is_none();
        // An account that has never synced has nothing yet; one that has
        // may simply hold no mail in this folder. With no folder at all, the
        // state is only "nothing yet" when no account has synced.
        let never_synced = match self.folder {
            None => accounts.iter().all(|account| account.synced_at.is_none()),
            Some(id) => accounts.iter().any(|account| {
                account.synced_at.is_none() && account.folders.iter().any(|folder| folder.id == id)
            }),
        };
        div()
            .v_flex()
            .min_w_0()
            .child(a11y::reveal(
                "mail-heading-unit",
                self.list_heading(accounts),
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
                list.child(loading_status("mail-list-loading", LOADING, &palette).py(px(10.)))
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
                // Only a query of several words that found nothing says
                // that every word must occur; the field's placeholder says
                // it stays local.
                let state = if let Some(query) = &self.query {
                    let state = empty_state("mail-empty", Name::Search, "검색 결과가 없습니다");
                    if query.split_whitespace().nth(1).is_some() {
                        state.line("검색어가 모두 들어 있는 메일이 없습니다.")
                    } else {
                        state
                    }
                } else if never_synced {
                    empty_state("mail-empty", Name::Mail, "아직 받은 메일이 없습니다")
                        .line("지금 받기를 누르면 최근 90일의 메일을 이 기기로 가져옵니다.")
                        .action(self.empty_refresh(cx))
                } else {
                    empty_state("mail-empty", Name::Mail, "이 메일함은 비어 있습니다")
                        .line("최근 90일 동안 받은 메일만 이 기기에 둡니다.")
                        .action(self.empty_refresh(cx))
                };
                list.child(a11y::reveal("mail-empty-unit", state))
            })
    }

    /// The primary 지금 받기 in an empty folder's place: the toolbar's sync,
    /// with a visible name while it runs.
    fn empty_refresh(&self, cx: &mut Context<Self>) -> Button {
        Button::new("mail-empty-refresh")
            .primary()
            .label(if self.syncing {
                "받는 중…"
            } else {
                "지금 받기"
            })
            // The toolbar already has a 지금 받기; this one names where it
            // is, so screen readers can tell the two apart.
            .accessibility_label("메일 지금 받기")
            .loading(self.syncing)
            .disabled(self.syncing)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx)))
    }

    fn row(
        &self,
        item: &MailMessageItem,
        order: &[i64],
        accounts: &[MailAccount],
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = item.id;
        let unread = !format::read(item);
        let order = order.to_vec();
        let group = SharedString::from(format!("mail-row-{id}"));
        // Only a search spreads rows over several folders and accounts.
        let meta = self
            .query
            .as_ref()
            .and_then(|_| format::search_meta(accounts, item));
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
                    .aria_description(format::row_description(item, self.clock, meta.as_deref()))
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
                            .when_some(meta, |line, meta| {
                                // The full folder and service stay in the
                                // row's description if this truncates.
                                line.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(palette.secondary)
                                        .child(meta),
                                )
                            })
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

    fn recipient_line(
        &self,
        target: RecipientLine,
        value: &str,
        expanded: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let label = target.label();
        let recipient_count = format::recipients(value).len();
        let (shown, hidden) = format::recipient_preview(value, expanded);
        let toggle = (recipient_count > format::RECIPIENTS_SHOWN).then(|| {
            let (text, name) = if hidden > 0 {
                (
                    format!("외 {hidden}명"),
                    format!("{label} 외 {hidden}명 더 보기"),
                )
            } else {
                ("접기".to_owned(), format!("{label} 접기"))
            };
            Button::new(target.toggle_id())
                .link()
                .role(Role::Button)
                .text_size(px(12.))
                .label(text)
                .accessibility_label(name)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    match target {
                        RecipientLine::To => this.to_expanded = !this.to_expanded,
                        RecipientLine::Cc => this.cc_expanded = !this.cc_expanded,
                    }
                    cx.notify();
                }))
        });
        div()
            .id(target.id())
            .test_support()
            .role(Role::Label)
            .aria_value(format!("{label} {shown}"))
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
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(6.))
                    .child(div().min_w_0().child(shown))
                    .children(toggle),
            )
    }

    fn reader(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = *theme::palette(cx);
        let back = states::reader_back(
            Button::new("mail-back").track_focus(&self.back_focus),
            cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_message(cx);
            }),
            &palette,
        );
        let Some((message, document)) = self.open.as_ref().and_then(|open| open.message.as_ref())
        else {
            return div()
                .id("mail-reader")
                .v_flex()
                .gap(px(12.))
                .items_start()
                .child(back)
                .child(loading_status("mail-reader-loading", LOADING, &palette))
                .into_any_element();
        };
        let item = &message.item;
        let webmail = self.webmail(item.account_id).map(|(service, url)| {
            let label = format!("{service}에서 열기");
            Button::new("mail-webmail")
                .small()
                .outline()
                .label(label.clone())
                .accessibility_label(label)
                .child(icon(Name::External).size(px(14.)))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.open_webmail(url, cx)),
                )
        });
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
            .child(
                div()
                    .h_flex()
                    .flex_wrap()
                    .justify_between()
                    .items_center()
                    .gap(px(10.))
                    .child(back)
                    .when(
                        self.reader_navigation().is_some() || webmail.is_some(),
                        |reader| {
                            reader.child(
                                div()
                                    .h_flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(10.))
                                    .when_some(
                                        self.reader_navigation(),
                                        |row, (previous, next, busy)| {
                                            row.child(
                                                Button::new("mail-previous")
                                                    .small()
                                                    .outline()
                                                    .label("이전 메일")
                                                    .disabled(!previous || busy)
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _, cx| {
                                                            this.navigate_message(-1, cx)
                                                        },
                                                    )),
                                            )
                                            .child(
                                                Button::new("mail-next")
                                                    .small()
                                                    .outline()
                                                    .label("다음 메일")
                                                    .disabled(!next || busy)
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _, cx| {
                                                            this.navigate_message(1, cx)
                                                        },
                                                    )),
                                            )
                                        },
                                    )
                                    .when_some(webmail, |row, button| row.child(button)),
                            )
                        },
                    ),
            )
            .child(
                states::READER_TITLE
                    .apply(div())
                    .id("mail-subject")
                    .test_support()
                    .track_focus(&self.reader_focus)
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(format::subject(item).to_owned())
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
                        lines.child(self.recipient_line(
                            RecipientLine::To,
                            &message.to,
                            self.to_expanded,
                            &palette,
                            cx,
                        ))
                    })
                    .when(!message.cc.is_empty(), |lines| {
                        lines.child(self.recipient_line(
                            RecipientLine::Cc,
                            &message.cc,
                            self.cc_expanded,
                            &palette,
                            cx,
                        ))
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
    fn no_accounts(&self, cx: &mut Context<Self>) -> impl IntoElement {
        empty_state("mail-empty", Name::Mail, "추가한 메일 계정이 없습니다")
            .line("설정 › 메일에서 네이버, 다음, Gmail, 서강대학교 메일 계정을 추가하면 이 기기에서 읽을 수 있습니다.")
            .action(
                Button::new("mail-settings")
                    .outline()
                    .label("메일 설정 열기")
                    .child(icon(Name::Arrow).size(px(16.)))
                    .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MailEvent::Settings))),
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
            section_heading("mail-attachments-title", "첨부 파일")
                .level(3)
                .count(count.to_string())
                .hint(ATTACHMENT_HINT),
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
                        // Plain text, not a link: Rhythm never fetches or
                        // opens a mail attachment (MAIL-14).
                        .text_color(palette.secondary)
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
        .child(footnote(ATTACHMENT_NOTE, palette).mt_0())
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
        // A failed account's line leads to the pane that can fix it.
        let failed = !self.sync_errors.is_empty();
        let mail_settings = Button::new("mail-sync-settings")
            .outline()
            .small()
            .label("메일 설정 열기")
            .child(icon(Name::Arrow).size(px(15.)))
            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| cx.emit(MailEvent::Settings)));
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
                        error_line(("mail-sync-error", index), error, None, &palette).py_0()
                    }))
                    .when(failed, |lines| {
                        lines.child(div().pt(px(6.)).h_flex().child(mail_settings))
                    }),
                px(0.),
            )
        });
        let error =
            motion::presence("mail-error-presence", self.error.clone(), window, cx).map(|shown| {
                shown.reveal(
                    div().pb(px(4.)).child(
                        error_line("mail-error", shown.value.clone(), None, &palette).py_0(),
                    ),
                    px(0.),
                )
            });
        let accounts = match &self.accounts {
            None => {
                return div()
                    .child(loading_status("mail-loading", LOADING, &palette))
                    .into_any_element();
            }
            Some(Err(failure)) => {
                return div()
                    .child(error_line("mail-error", failure.clone(), None, &palette))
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
