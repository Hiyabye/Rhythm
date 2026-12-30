//! The sidebar (#742 D5): the brand row, the 검색 field, the pages in three
//! spacing groups with the boards and courses nested under 받은 소식 as a
//! source list, then the sync line, 휴지통 and 설정 at the bottom
//! (`crate::sidebar` holds what decides its entries). The entries are one
//! tab stop: ↑/↓/Home/End move between them, ←/→ fold and unfold the source
//! list, and Return opens the focused one.

use super::{MainWindow, PageFocus};
use crate::{
    a11y::{self, Press as _},
    archive::group_scope,
    icon::{beat, icon, Name},
    motion::{self, GlideTargetExt as _},
    nav::{self, Page, Pane, Place},
    reader,
    sidebar::{self, Scoped, SyncLine},
    theme::{self, radius, text::Tabular as _, Palette},
};
use gpui_kit::{
    accesskit,
    base::ElementExt as _,
    component::{
        input::{Input, InputEvent, InputState},
        spinner::Spinner,
        tooltip::Tooltip,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::extensions;

/// The 검색 field's accessible name.
pub(crate) const SEARCH_FIELD: &str = "검색";

/// The 받은 소식 entry, the source list's parent.
const INBOX_ENTRY: &str = "nav-Inbox";

/// Whether the source list under 받은 소식 is open; kept while the app runs,
/// across a window reopen.
struct SourceListOpen(bool);

impl Global for SourceListOpen {}

fn source_list_open(cx: &App) -> bool {
    cx.try_global::<SourceListOpen>().is_none_or(|open| open.0)
}

/// What the sync line's slot shows: the archive context that could not be
/// read (its counts may be old), or a read that maintenance refused (a
/// wait, not a failure: it runs again by itself once maintenance ends,
/// #758), else what [`sidebar::sync_line`] says.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum StatusLine {
    ContextFailed(SharedString),
    Maintenance,
    Sync(SyncLine),
}

/// One focusable sidebar entry, before it is drawn.
struct Entry {
    id: SharedString,
    label: SharedString,
    /// The accessible name when it is not the label: a board's carries its
    /// organization.
    name: Option<SharedString>,
    lead: Lead,
    badge: Option<(u64, &'static str)>,
    active: bool,
    action: Action,
    indent: Indent,
    /// 받은 소식's source list: whether it is open.
    disclosure: Option<bool>,
}

/// What pressing an entry does.
#[derive(Clone)]
enum Action {
    Open(Page, String, String),
    /// 검색 in the icon column, with focus in its field.
    Search,
    Settings(Pane),
}

/// How far an entry is set in.
#[derive(Clone, Copy, PartialEq)]
enum Indent {
    Page,
    /// A board or course listed on its own, while 받은 소식 is not shown
    /// (사이버캠퍼스 alone).
    Board,
    /// A board, course or row without boards under 받은 소식.
    Nested,
}

impl Indent {
    fn left(self) -> Pixels {
        match self {
            Self::Page => px(10.),
            Self::Board => px(20.),
            Self::Nested => px(30.),
        }
    }
}

/// What leads an entry: a page's icon, a board's family swatch, or nothing
/// (the row without boards, which ends in →).
#[derive(Clone, Copy)]
enum Lead {
    Icon(Name),
    Swatch(Rgba),
    Arrow,
}

/// The page list, in drawing order.
enum Item {
    Entry(Entry),
    /// An organization sub-label (`.board-organization`), not read: each
    /// board's name carries it. The TA course heading is likewise visual;
    /// its course entries carry "조교 강좌" in their accessible name.
    Organization {
        key: SharedString,
        text: SharedString,
        indent: Indent,
    },
    /// The space between two spacing groups.
    Gap(u8),
}

impl MainWindow {
    /// The sync line's slot, `None` while there is nothing to say.
    pub(super) fn sync_line(&self) -> Option<StatusLine> {
        let errors = [&self.context_error, &self.status_error];
        let mut errors = errors.into_iter().flatten();
        if let Some(error) = errors.clone().find(|error| !reader::is_maintenance(error)) {
            return Some(StatusLine::ContextFailed(error.clone()));
        }
        if errors.next().is_some() {
            return Some(StatusLine::Maintenance);
        }
        let enabled = self.enabled();
        let feed = self
            .feed
            .as_ref()
            .filter(|_| enabled.contains(&extensions::NOTICES));
        sidebar::sync_line(
            self.sync.as_ref(),
            feed,
            &self.sources,
            &enabled,
            self.cybercampus_interval,
            &crate::clock::local_now(),
            self.clock(),
        )
        .map(StatusLine::Sync)
    }

    /// The 검색 field and what Return in it does: 검색 opens with the
    /// query run in its own field, which takes focus, and this field
    /// empties, so the query lives in one place.
    pub(super) fn search_field(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, Subscription) {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder(SEARCH_FIELD));
        let subscription = cx.subscribe_in(
            &field,
            window,
            |this, field, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let query = field.read(cx).value().trim().to_owned();
                    field.update(cx, |field, cx| field.set_value("", window, cx));
                    this.search_for(query, cx);
                }
            },
        );
        (field, subscription)
    }

    /// Opens 검색 with `query` run and focus in its field; on 검색 already,
    /// an open notice closes.
    pub(super) fn search_for(&mut self, query: String, cx: &mut Context<Self>) {
        if !self.reachable(Page::Search) {
            return;
        }
        if self.page != Page::Search {
            self.navigate(Page::Search, String::new(), String::new(), cx);
        } else if self.reader.is_some() {
            self.close_reader(cx);
        }
        self.search_query = Some(query);
        self.focus_to = Some(PageFocus::SearchField);
        cx.notify();
    }

    /// The page list, then the bottom block's entries; the focusable ones
    /// make up the sidebar's keyboard order.
    fn sidebar_items(&self, icon_column: bool, cx: &App) -> (Vec<Item>, Vec<Entry>) {
        let enabled = self.enabled();
        let open_tasks = self.open_task_count();
        let pages = nav::primary(&enabled, self.trashed());
        let inbox_shown = pages.iter().any(|item| item.id == Page::Inbox);
        // Under 받은 소식 while it is open and the sidebar has room; on their
        // own (and in the icon column too) while 받은 소식 is not shown.
        let sources_shown = !inbox_shown || (!icon_column && source_list_open(cx));
        let page_entry = |item: &nav::Item<Page>| {
            let open = (item.id == Page::Inbox).then(|| source_list_open(cx));
            let scoped = !self.scope.is_empty();
            Entry {
                id: format!("nav-{:?}", item.id).into(),
                label: item.label.into(),
                name: None,
                lead: Lead::Icon(page_icon(item.id)),
                badge: sidebar::nav_count(
                    item.id,
                    self.summary.as_ref(),
                    open_tasks,
                    self.mail_unread,
                )
                .map(|value| (value, sidebar::count_label(item.id))),
                // A scoped 받은 소식 marks its board's row, or 받은 소식
                // itself while that row is hidden.
                active: self.page == item.id && (!scoped || !sources_shown),
                action: Action::Open(item.id, String::new(), String::new()),
                indent: Indent::Page,
                disclosure: open.filter(|_| !icon_column),
            }
        };
        let mut items = Vec::new();
        if icon_column && self.reachable(Page::Search) {
            items.push(Item::Entry(Entry {
                id: "nav-search".into(),
                label: SEARCH_FIELD.into(),
                name: None,
                lead: Lead::Icon(Name::Search),
                badge: None,
                active: self.page == Page::Search,
                action: Action::Search,
                indent: Indent::Page,
                disclosure: None,
            }));
        }
        let mut bottom = Vec::new();
        let mut group = None;
        for item in &pages {
            match nav::place(item.id) {
                Place::Bottom => bottom.push(page_entry(item)),
                Place::Group(next) => {
                    if group.is_some_and(|group| group != next) {
                        items.push(Item::Gap(next));
                    }
                    group = Some(next);
                    items.push(Item::Entry(page_entry(item)));
                    let after_inbox =
                        item.id == Page::Inbox || (!inbox_shown && item.id == Page::Today);
                    if after_inbox && sources_shown {
                        let indent = if inbox_shown {
                            Indent::Nested
                        } else {
                            Indent::Board
                        };
                        self.source_items(&enabled, indent, icon_column, &mut items, cx);
                    }
                }
            }
        }
        (items, bottom)
    }

    /// Each enabled source extension's rows: group feeds, then the other
    /// boards under their organization, Cybercampus as its courses once
    /// they are known, or the row that leads to choosing boards.
    fn source_items(
        &self,
        enabled: &[&str],
        indent: Indent,
        icon_column: bool,
        items: &mut Vec<Item>,
        cx: &App,
    ) {
        let palette = theme::palette(cx);
        let courses: Vec<&str> = self
            .courses
            .iter()
            .map(|course| course.name.as_str())
            .collect();
        let scoped = Scoped::of(
            self.page,
            &self.scope,
            &self.scope_category,
            &self.sources,
            &self.groups,
            &courses,
        );
        let row = |id: String, label: String, name, swatch, unread: u64, active, target| {
            Item::Entry(Entry {
                id: id.into(),
                label: label.into(),
                name,
                lead: Lead::Swatch(swatch),
                badge: (unread > 0).then_some((unread, sidebar::UNREAD)),
                active,
                action: target,
                indent,
                disclosure: None,
            })
        };
        for section in sidebar::sections(enabled, &self.sources, &self.groups) {
            for feed in &section.feeds {
                items.push(row(
                    format!("feed-{}", feed.group.id),
                    feed.group.name.clone(),
                    None,
                    palette.family_color(feed.family),
                    feed.unread,
                    scoped.feed() == Some(feed.group.id.as_str()),
                    Action::Open(Page::Inbox, group_scope(&feed.group.id), String::new()),
                ));
            }
            for (organization, boards) in &section.organizations {
                if !icon_column {
                    items.push(Item::Organization {
                        key: format!("organization-{}-{organization}", section.extension).into(),
                        text: organization.to_string().into(),
                        indent,
                    });
                }
                for board in boards {
                    let swatch = palette.family_color(&board.definition.family);
                    if sidebar::is_cybercampus(board) && !self.courses.is_empty() {
                        // Cybercampus is one board; each course is its own
                        // feed (its notices' category). TA courses come after
                        // the courses being taken, under their own heading.
                        let (taken, assistant): (Vec<_>, Vec<_>) =
                            self.courses.iter().partition(|course| !course.assistant);
                        let mut ta_heading = icon_column;
                        for course in taken.into_iter().chain(assistant.iter().copied()) {
                            if course.assistant && !ta_heading {
                                items.push(Item::Organization {
                                    key: "assistant-courses".into(),
                                    text: "조교 강좌".into(),
                                    indent,
                                });
                                ta_heading = true;
                            }
                            items.push(row(
                                format!("course-{}", course.course_key),
                                course.name.clone(),
                                course
                                    .assistant
                                    .then(|| format!("조교 강좌 {}", course.name).into()),
                                swatch,
                                course.unread,
                                scoped.course == Some(course.name.as_str()),
                                Action::Open(
                                    Page::Inbox,
                                    board.definition.id.clone(),
                                    course.name.clone(),
                                ),
                            ));
                        }
                        continue;
                    }
                    items.push(row(
                        format!("board-{}", board.definition.id),
                        board.definition.name.clone(),
                        Some(format!("{organization} {}", board.definition.name).into()),
                        swatch,
                        board.unread,
                        self.page == Page::Inbox && self.scope == board.definition.id,
                        Action::Open(Page::Inbox, board.definition.id.clone(), String::new()),
                    ));
                }
            }
            if !icon_column && section.feeds.is_empty() && section.organizations.is_empty() {
                items.push(Item::Entry(Entry {
                    id: format!("no-boards-{}", section.extension).into(),
                    label: sidebar::no_boards_label(section.pane).into(),
                    name: None,
                    lead: Lead::Arrow,
                    badge: None,
                    active: false,
                    action: Action::Settings(section.pane),
                    indent,
                    disclosure: None,
                }));
            }
        }
    }

    /// One entry (`.source-item`): a page with its icon, or a board, group
    /// feed or course with its family swatch (`.board`), and its count.
    /// `tab_stop` marks the one entry Tab reaches.
    fn source_item(
        &self,
        entry: Entry,
        tab_stop: bool,
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> motion::GlideTarget<a11y::Node> {
        let palette = theme::palette(cx);
        let Entry {
            id,
            label,
            name,
            lead,
            badge,
            active,
            action,
            indent,
            disclosure,
        } = entry;
        let name = name.unwrap_or_else(|| label.clone());
        let description = badge.map(|(value, counted)| sidebar::count_description(counted, value));
        let element_id = ElementId::from(id.clone());
        let focus = self
            .sidebar_focus
            .get(element_id.clone(), cx)
            .tab_stop(tab_stop);
        let quiet = matches!(lead, Lead::Arrow);
        div()
            .id(element_id.clone())
            .test_support()
            .track_focus(&focus)
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_selected(active)
            .when_some(disclosure, |item, open| {
                item.aria_expanded(open)
                    .on_a11y_action(accesskit::Action::Expand, {
                        let view = cx.weak_entity();
                        move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.set_source_list(true, cx));
                        }
                    })
                    .on_a11y_action(accesskit::Action::Collapse, {
                        let view = cx.weak_entity();
                        move |_, _, cx| {
                            let _ = view.update(cx, |this, cx| this.set_source_list(false, cx));
                        }
                    })
            })
            .when_some(
                a11y::current_description(active, description.clone()),
                |item, description| item.aria_description(description),
            )
            .min_h(px(30.))
            .h_flex()
            .items_center()
            .when(icon_column, |item| item.justify_center().py(px(7.)))
            .when(!icon_column, |item| {
                item.gap(px(9.)).py(px(5.)).pl(indent.left()).pr(px(10.))
            })
            .rounded(radius::ROW)
            .cursor_pointer()
            .text_size(px(if quiet { 12. } else { 13. }))
            .when(quiet, |item| item.text_color(palette.secondary))
            // The `SIDEBAR_GLIDE` indicator paints the selected background.
            .when(active, |item| item.font_weight(crate::fonts::weight(600)))
            .when(!active, |item| {
                item.relative()
                    .child(motion::hover_layer("hover", palette.hover, radius::ROW))
            })
            .focus_visible(|item| a11y::focus_ring(item, palette.accent))
            .map(|item| match lead {
                Lead::Icon(name) => item.child(
                    icon(name)
                        .size(px(17.))
                        .flex_shrink_0()
                        .text_color(palette.accent),
                ),
                Lead::Swatch(color) => item.child(
                    div()
                        .mx(px(4.))
                        .size(px(8.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(color),
                ),
                Lead::Arrow => item,
            })
            .when(!icon_column, |item| {
                item.child(
                    div()
                        .id("source-label")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .h_flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            div()
                                .min_w_0()
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(label),
                        )
                        .when(quiet, |label| {
                            label.child(icon(Name::Arrow).size(px(12.)).flex_shrink_0())
                        }),
                )
                .when_some(badge, |item, (value, _)| {
                    item.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .tabular()
                            .child(sidebar::badge_text(value)),
                    )
                })
                .when_some(disclosure, |item, open| {
                    // Mouse only: the keyboard folds with ←/→ and VoiceOver
                    // with its expand and collapse actions.
                    item.child(
                        div()
                            .id("source-list-toggle")
                            .test_support()
                            .flex_shrink_0()
                            .p(px(3.))
                            .text_color(palette.secondary)
                            .child(motion::turning(
                                "source-list-marker",
                                icon(Name::DisclosureClosed).size(px(10.)),
                                open,
                            ))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                this.set_source_list(!open, cx);
                            })),
                    )
                })
            })
            .when(icon_column, |item| {
                let hint = match description {
                    Some(description) => format!("{name} · {description}").into(),
                    None => name,
                };
                item.tooltip({
                    let hint = hint.clone();
                    move |window, cx| sidebar_tooltip(hint.clone(), window, cx)
                })
                .on_prepaint(focus_tooltip(focus, hint))
            })
            .on_press(
                cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.press_entry(action.clone(), cx)
                }),
            )
            .glide_target(SIDEBAR_GLIDE, element_id, active)
    }

    fn press_entry(&mut self, action: Action, cx: &mut Context<Self>) {
        match action {
            Action::Open(page, scope, category) => self.navigate(page, scope, category, cx),
            Action::Search => self.open_search_page(cx),
            Action::Settings(pane) => self.open_settings(pane, cx),
        }
    }

    /// Opens or folds the source list under 받은 소식. Folding it with focus
    /// on one of its rows moves focus to 받은 소식 (`sidebar`).
    fn set_source_list(&mut self, open: bool, cx: &mut Context<Self>) {
        cx.set_global(SourceListOpen(open));
        cx.notify();
    }

    /// The sidebar's keys while one of its entries has focus: ↑/↓ move to
    /// the entry above or below, Home/End to the first or last, → opens the
    /// source list on 받은 소식 and ← folds it (from one of its rows, it
    /// moves to 받은 소식 first). Focus and the tab stop move together.
    fn sidebar_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.modifiers.modified() {
            return;
        }
        let Some(focused) = window.focused(cx) else {
            return;
        };
        let Some(key) = self.sidebar_focus.key_of(&focused) else {
            return;
        };
        let Some(index) = self.sidebar_order.iter().position(|id| *id == key) else {
            return;
        };
        let last = self.sidebar_order.len() - 1;
        let inbox = ElementId::from(SharedString::from(INBOX_ENTRY));
        let open = source_list_open(cx);
        let nested = self.sidebar_nested.contains(&key);
        let target = match keystroke.key.as_str() {
            "up" => index.checked_sub(1),
            "down" => (index < last).then_some(index + 1),
            "home" => Some(0),
            "end" => Some(last),
            "right" if key == inbox && !open && !self.icon_column => {
                self.set_source_list(true, cx);
                None
            }
            "left" if key == inbox && open && !self.icon_column => {
                self.set_source_list(false, cx);
                None
            }
            "left" if nested => self.sidebar_order.iter().position(|id| *id == inbox),
            "right" | "left" if key == inbox => None,
            _ => return,
        };
        cx.stop_propagation();
        window.prevent_default();
        if let Some(target) = target {
            let id = self.sidebar_order[target].clone();
            if let Some(handle) = self.sidebar_focus.find(&id) {
                a11y::focus(&handle, window, cx);
            }
            self.sidebar_roving = Some(id);
            cx.notify();
        }
    }

    pub(super) fn sidebar(
        &mut self,
        width: Pixels,
        icon_column: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = theme::palette(cx);
        let (items, bottom) = self.sidebar_items(icon_column, cx);
        let status = self.sync_line();
        self.last_sync_line = status.clone();
        let search_shown = !icon_column && self.reachable(Page::Search);
        // The keyboard order: every entry, the sync line's link between the
        // page list and the bottom block.
        let status_link = status.as_ref().is_some_and(|status| {
            matches!(
                status,
                StatusLine::ContextFailed(_) | StatusLine::Sync(SyncLine::Attention { .. })
            )
        });
        let mut order: Vec<ElementId> = items
            .iter()
            .filter_map(|item| match item {
                Item::Entry(entry) => Some(ElementId::from(entry.id.clone())),
                _ => None,
            })
            .collect();
        let nested: Vec<ElementId> = items
            .iter()
            .filter_map(|item| match item {
                Item::Entry(entry) if entry.indent == Indent::Nested => {
                    Some(ElementId::from(entry.id.clone()))
                }
                _ => None,
            })
            .collect();
        if status_link {
            order.push(ElementId::from(SharedString::from(STATUS_LINK)));
        }
        order.extend(
            bottom
                .iter()
                .map(|entry| ElementId::from(entry.id.clone()))
                .chain([ElementId::from(SharedString::from(SETTINGS_ENTRY))]),
        );
        let settings = matches!(self.page, Page::Settings(_));
        let active = items
            .iter()
            .filter_map(|item| match item {
                Item::Entry(entry) if entry.active => Some(ElementId::from(entry.id.clone())),
                _ => None,
            })
            .chain(
                bottom
                    .iter()
                    .filter(|entry| entry.active)
                    .map(|entry| ElementId::from(entry.id.clone())),
            )
            .chain(settings.then(|| ElementId::from(SharedString::from(SETTINGS_ENTRY))))
            .next();
        // A focused entry that is no longer drawn (a folded or narrowed-out
        // row, a removed board, the link turning into a running sync) hands
        // focus to 받은 소식 when it was one of its rows, else to the tab
        // stop, so focus stays in the sidebar.
        let inbox = ElementId::from(SharedString::from(INBOX_ENTRY));
        let vanished = window
            .focused(cx)
            .and_then(|focused| self.sidebar_focus.key_of(&focused))
            .filter(|key| !order.contains(key));
        if let Some(key) = &vanished {
            if self.sidebar_nested.contains(key) && order.contains(&inbox) {
                self.sidebar_roving = Some(inbox);
            }
        }
        let tab_stop = self
            .sidebar_roving
            .clone()
            .filter(|id| order.contains(id))
            .or(active)
            .unwrap_or_else(|| order[0].clone());
        // Focused once the entries below have made its handle.
        let refocus = vanished.is_some().then(|| tab_stop.clone());
        self.sidebar_order = order;
        self.sidebar_nested = nested;
        let stop = |id: &SharedString| ElementId::from(id.clone()) == tab_stop;
        let list: Vec<AnyElement> = items
            .into_iter()
            .map(|item| match item {
                Item::Entry(entry) => {
                    let key = entry.id.clone();
                    let tab = stop(&key);
                    a11y::reveal(key, self.source_item(entry, tab, icon_column, cx))
                        .into_any_element()
                }
                Item::Organization { key, text, indent } => a11y::reveal(
                    key,
                    div()
                        .pt(px(6.))
                        .pb(px(1.))
                        .pl(indent.left())
                        .pr(px(10.))
                        .text_size(px(11.))
                        .text_color(palette.muted)
                        .child(text),
                )
                .into_any_element(),
                Item::Gap(group) => div()
                    .id(("sidebar-gap", group as usize))
                    .flex_shrink_0()
                    .h(px(GROUP_GAP))
                    .into_any_element(),
            })
            .collect();
        let bottom: Vec<_> = bottom
            .into_iter()
            .map(|entry| {
                let tab = stop(&entry.id);
                self.source_item(entry, tab, icon_column, cx)
            })
            .collect();
        let settings_page = super::shortcuts::settings_entry(&self.enabled(), cx);
        let settings_entry = self.source_item(
            Entry {
                id: SETTINGS_ENTRY.into(),
                label: "설정".into(),
                name: None,
                lead: Lead::Icon(Name::Settings),
                badge: None,
                active: settings,
                action: Action::Open(settings_page, String::new(), String::new()),
                indent: Indent::Page,
                disclosure: None,
            },
            stop(&SETTINGS_ENTRY.into()),
            icon_column,
            cx,
        );
        let status_tab = stop(&STATUS_LINK.into());
        if let Some(handle) = refocus.and_then(|id| self.sidebar_focus.find(&id)) {
            a11y::focus(&handle, window, cx);
        }
        div()
            .id("sidebar")
            .test_support()
            .role(Role::Navigation)
            .aria_label("주 메뉴")
            .on_key_down(cx.listener(Self::sidebar_key))
            .v_flex()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .p_2()
            .when(icon_column, |sidebar| {
                sidebar.pt(px(16.)).px(px(8.)).pb(px(12.))
            })
            .border_r_1()
            .border_color(palette.line)
            .bg(palette.sidebar)
            // First, so it paints under every entry, 설정 included.
            .child(
                motion::glide(SIDEBAR_GLIDE)
                    .bg(palette.soft)
                    .rounded(radius::ROW),
            )
            .child(
                // `.brand`; the Beat mark is decorative and the icon column
                // hides the word. Wide-only margin puts the mark at 20 px
                // from the top and left.
                div()
                    .h_flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_shrink_0()
                    .pt(px(2.))
                    .when(icon_column, |brand| brand.justify_center().pb(px(14.)))
                    .when(!icon_column, |brand| {
                        brand.mt(px(10.)).ml(px(2.)).px(px(10.)).pb(px(16.))
                    })
                    .text_size(px(14.))
                    .font_weight(crate::fonts::weight(650))
                    .text_color(palette.text_2)
                    .child(beat(palette.accent))
                    .when(!icon_column, |brand| {
                        brand.child(a11y::label("sidebar-brand", "Rhythm"))
                    }),
            )
            .when(search_shown, |sidebar| {
                sidebar.child(
                    div().flex_shrink_0().px(px(2.)).pb(px(10.)).child(
                        Input::new(&self.sidebar_search)
                            .small()
                            .prefix(
                                icon(Name::Search)
                                    .size(px(14.))
                                    .text_color(palette.secondary),
                            )
                            .aria_label(SEARCH_FIELD),
                    ),
                )
            })
            .child(a11y::reveal_scope(
                "sidebar-scope",
                &self.sidebar_scroll,
                div()
                    .id("sidebar-entries")
                    .track_scroll(&self.sidebar_scroll)
                    .v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(1.))
                    .overflow_y_scroll()
                    .children(list),
            ))
            .child(
                // `.sidebar-bottom`
                div()
                    .v_flex()
                    .pt(px(14.))
                    .gap(px(1.))
                    .when_some(status, |this, status| {
                        this.child(self.status_line(status, status_tab, icon_column, palette, cx))
                            .child(div().h(px(3.)))
                    })
                    .children(bottom)
                    .child(settings_entry),
            )
    }

    /// The sync line (`.sync-line`): a running sync with the spinner, else a
    /// link to the pane that shows what failed or how old the last check
    /// is, or to read the archive context again.
    fn status_line(
        &self,
        status: StatusLine,
        tab_stop: bool,
        icon_column: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // `glyph`: the icon beside the text, or alone in the icon column,
        // where every state but a running sync needs one to be seen.
        let (text, description, glyph, link) = match &status {
            StatusLine::ContextFailed(error) => (
                sidebar::CONTEXT_FAILED.to_owned(),
                error.to_string(),
                Some(Name::Warning),
                true,
            ),
            StatusLine::Maintenance => (
                "백업·복원 또는 업데이트 중".to_owned(),
                reader::MAINTENANCE_RETRY.to_owned(),
                icon_column.then_some(Name::Info),
                false,
            ),
            StatusLine::Sync(SyncLine::Running { text, message }) => {
                (text.clone(), message.clone(), None, false)
            }
            StatusLine::Sync(SyncLine::Attention { text, warning, .. }) => (
                text.clone(),
                String::new(),
                match (*warning, icon_column) {
                    (true, _) => Some(Name::Warning),
                    (false, true) => Some(Name::Info),
                    (false, false) => None,
                },
                true,
            ),
        };
        let running = matches!(status, StatusLine::Sync(SyncLine::Running { .. }));
        let maintenance = matches!(status, StatusLine::Maintenance);
        let hint: SharedString = if maintenance {
            reader::MAINTENANCE_RETRY.into()
        } else {
            text.clone().into()
        };
        let line = div()
            .id(STATUS_LINK)
            .test_support()
            .aria_label(text.clone())
            .when(!description.is_empty(), |line| {
                line.aria_description(description.clone())
            })
            .h_flex()
            .items_center()
            .gap(px(6.))
            .min_h(px(22.))
            .rounded(radius::ROW)
            .when(icon_column, |line| line.justify_center())
            .when(!icon_column, |line| line.px(px(10.)))
            .text_size(px(11.))
            .text_color(palette.secondary)
            .when(running, |line| line.child(Spinner::new().xsmall()))
            .when_some(glyph, |line, glyph| {
                line.child(
                    icon(glyph)
                        .size(px(13.))
                        .flex_shrink_0()
                        .text_color(palette.secondary),
                )
            })
            .when(!icon_column, |line| {
                line.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .tabular()
                        .child(text.clone()),
                )
            })
            .when(icon_column || maintenance, |line| {
                let hint = hint.clone();
                line.tooltip(move |window, cx| sidebar_tooltip(hint.clone(), window, cx))
            });
        if !link {
            // Named, but not live: it changes on its own and would flood
            // VoiceOver.
            return line.role(Role::Status).into_any_element();
        }
        let focus = self
            .sidebar_focus
            .get(ElementId::from(SharedString::from(STATUS_LINK)), cx)
            .tab_stop(tab_stop);
        line.track_focus(&focus)
            .when(icon_column, |line| {
                line.on_prepaint(focus_tooltip(focus.clone(), hint))
            })
            .role(Role::Button)
            .cursor_pointer()
            .relative()
            .child(motion::hover_layer("hover", palette.hover, radius::ROW))
            .focus_visible(|line| a11y::focus_ring(line, palette.accent))
            .on_press(
                cx.listener(move |this, _: &ClickEvent, _, cx| match &status {
                    StatusLine::ContextFailed(_) => this.refresh_context(cx),
                    StatusLine::Sync(SyncLine::Attention { pane, .. }) => {
                        this.open_settings(*pane, cx)
                    }
                    StatusLine::Maintenance | StatusLine::Sync(SyncLine::Running { .. }) => {}
                }),
            )
            .into_any_element()
    }
}

/// The selection indicator gliding between sidebar entries.
const SIDEBAR_GLIDE: &str = "sidebar-glide";

/// The 설정 entry and the sync line's link, by element id.
const SETTINGS_ENTRY: &str = "nav-settings";
const STATUS_LINK: &str = "sync-line";

/// The space between the page list's groups.
const GROUP_GAP: f32 = 12.;

/// Shows an icon-column entry's tooltip while the entry has keyboard focus
/// in the active window: the hover tooltip is mouse-only, so the same
/// tooltip is anchored to the focused entry and drawn above the page.
fn focus_tooltip(
    focus: FocusHandle,
    hint: SharedString,
) -> impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static {
    move |bounds, window, cx| {
        if window.is_window_active()
            && focus.is_focused(window)
            && window.last_input_was_keyboard()
            && !bounds.intersect(&window.content_mask().bounds).is_empty()
        {
            let mut tooltip = anchored()
                .attach(bounds, Anchor::TopRight)
                .snap_to_window()
                .child(sidebar_tooltip(hint.clone(), window, cx))
                .into_any_element();
            tooltip.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            window.defer_draw(tooltip, point(px(0.), px(0.)), 0, None);
        }
    }
}

fn sidebar_tooltip(hint: SharedString, window: &mut Window, cx: &mut App) -> AnyView {
    Tooltip::element(move |_, _| a11y::label("sidebar-tooltip", hint.clone()))
        .max_w(px(360.))
        .build(window, cx)
}

fn page_icon(page: Page) -> Name {
    match page {
        Page::Today => Name::Today,
        Page::Inbox => Name::Inbox,
        Page::Search => Name::Search,
        Page::Bookmark => Name::Bookmark,
        Page::Opportunities => Name::Opportunities,
        Page::Tasks => Name::Tasks,
        Page::Mail => Name::Mail,
        Page::Calendar => Name::Calendar,
        Page::Dday => Name::Dday,
        Page::Studium => Name::Seat,
        Page::Meals => Name::Meals,
        Page::Trash => Name::Trash,
        Page::Settings(_) => Name::Settings,
    }
}

#[cfg(test)]
mod tests {
    use super::page_icon;
    use crate::{
        nav::{Page, Pane, SETTINGS_PANES},
        settings::pane_icon,
    };

    #[test]
    fn every_page_has_its_own_icon() {
        let pages = [
            Page::Today,
            Page::Inbox,
            Page::Search,
            Page::Bookmark,
            Page::Opportunities,
            Page::Tasks,
            Page::Mail,
            Page::Calendar,
            Page::Dday,
            Page::Studium,
            Page::Meals,
            Page::Trash,
            Page::Settings(Pane::Extensions),
        ];
        let icons: Vec<_> = pages.iter().map(|page| page_icon(*page)).collect();
        for (index, icon) in icons.iter().enumerate() {
            assert!(
                !icons[..index].contains(icon),
                "{:?} shares its icon",
                pages[index]
            );
        }
        // A settings pane borrows no other feature's sidebar icon (메일's
        // page and pane are one feature).
        for pane in SETTINGS_PANES.iter().map(|item| item.id) {
            let icon = pane_icon(pane);
            let page = pages.iter().find(|page| page_icon(**page) == icon);
            assert!(
                page.is_none() || matches!(pane, Pane::Mail | Pane::Studium),
                "{pane:?} shares its icon with {page:?}"
            );
        }
    }
}
