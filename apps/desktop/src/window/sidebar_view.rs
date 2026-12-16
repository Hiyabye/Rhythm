//! The sidebar: the pages, each source extension's boards, the sync line
//! and 설정 (`crate::sidebar` holds what decides its entries).

use super::MainWindow;
use crate::{
    a11y::{self, Press as _},
    archive::{count, group_scope},
    icon::{beat, icon, Name},
    motion::{self, GlideTargetExt as _},
    nav::{self, Page},
    sidebar::{self, Scoped},
    theme::{self, radius, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::ElementExt as _,
    component::{spinner::Spinner, tooltip::Tooltip, Sizable as _, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::extensions;

impl MainWindow {
    /// The sidebar's status line: what the job is doing, else the last
    /// check of the subscribed boards (`true` while a job runs).
    pub(super) fn sync_line(&self) -> Option<(bool, String)> {
        if let Some(sync) = self.sync.as_ref().filter(|sync| sync.running) {
            let detail = match sync.active.as_slice() {
                [one] if one.page > 0 => format!(" · {}쪽", one.page),
                [_, _, ..] => format!(" · 게시판 {}개", sync.active.len()),
                _ => String::new(),
            };
            return Some((true, format!("{}{detail}", sync.message)));
        }
        let feed_checked = self
            .feed
            .as_ref()
            .filter(|_| self.enabled().contains(&extensions::NOTICES))
            .and_then(|feed| feed.checked_at.as_deref());
        if let Some(checked) = sidebar::last_checked(&self.sources, feed_checked) {
            let label = sidebar::checked_label(checked, &crate::clock::local_now(), self.clock());
            return Some((false, format!("마지막 확인 {label}")));
        }
        sidebar::boards(&self.sources)
            .next()
            .map(|_| (false, "아직 받지 않음".to_owned()))
    }

    /// One sidebar entry (`.source-item`): a page with its icon, or a board,
    /// group feed or course with its family swatch (`.board`), and its count.
    #[allow(clippy::too_many_arguments)]
    fn source_item(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        lead: Lead,
        badge: Option<(u64, &'static str)>,
        active: bool,
        target: (Page, String, String),
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> motion::GlideTarget<a11y::Node> {
        let palette = theme::palette(cx);
        let board = matches!(lead, Lead::Swatch(..));
        let label = label.into();
        let name = match lead {
            Lead::Swatch(_, Some(organization)) => format!("{organization} {label}").into(),
            _ => label.clone(),
        };
        let description = badge.map(|(value, counted)| sidebar::count_description(counted, value));
        let id = id.into();
        let focus = self.sidebar_focus.get(id.clone(), cx);
        div()
            .id(id.clone())
            .test_support()
            .track_focus(&focus)
            .role(Role::Button)
            .aria_label(name.clone())
            .aria_selected(active)
            .when_some(
                a11y::current_description(active, description.clone()),
                |item, description| item.aria_description(description),
            )
            .min_h(px(30.))
            .h_flex()
            .items_center()
            .when(icon_column, |item| item.justify_center().py(px(7.)))
            .when(!icon_column, |item| {
                item.gap(px(9.))
                    .py(px(5.))
                    .pl(px(if board { 20. } else { 10. }))
                    .pr(px(10.))
            })
            .rounded(radius::ROW)
            .cursor_pointer()
            .text_size(px(13.))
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
                Lead::Swatch(color, _) => item.child(
                    div()
                        .mx(px(4.))
                        .size(px(8.))
                        .flex_shrink_0()
                        .rounded(px(2.))
                        .bg(color),
                ),
            })
            .when(!icon_column, |item| {
                item.child(
                    div()
                        .id("source-label")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .when_some(badge, |item, (value, _)| {
                    item.child(
                        div()
                            .text_size(px(12.))
                            .text_color(palette.secondary)
                            .tabular()
                            .child(count(value)),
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
                .on_prepaint(move |bounds, window, cx| {
                    if window.is_window_active()
                        && focus.is_focused(window)
                        && window.last_input_was_keyboard()
                        && !bounds.intersect(&window.content_mask().bounds).is_empty()
                    {
                        // The hover tooltip is mouse-only. Anchor the same
                        // tooltip to the focused row and draw above the page.
                        let mut tooltip = anchored()
                            .attach(bounds, Anchor::TopRight)
                            .snap_to_window()
                            .child(sidebar_tooltip(hint, window, cx))
                            .into_any_element();
                        tooltip.layout_as_root(
                            size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                            window,
                            cx,
                        );
                        window.defer_draw(tooltip, point(px(0.), px(0.)), 0, None);
                    }
                })
            })
            .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                let (page, scope, category) = target.clone();
                this.navigate(page, scope, category, cx)
            }))
            .glide_target(SIDEBAR_GLIDE, id, active)
    }

    pub(super) fn sidebar(
        &self,
        width: Pixels,
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = self.enabled();
        let palette = theme::palette(cx);
        let open_tasks = {
            let now = crate::clock::utc_now();
            self.tasks.iter().filter(|task| task.open(now)).count() as u64
        };
        let mut entries: Vec<_> = nav::primary(&enabled, self.trashed())
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                a11y::reveal(
                    item.label,
                    self.source_item(
                        ("nav", index),
                        item.label,
                        Lead::Icon(page_icon(item.id)),
                        sidebar::nav_count(item.id, self.summary.as_ref(), open_tasks)
                            .map(|value| (value, sidebar::count_label(item.id))),
                        self.page == item.id && self.scope.is_empty(),
                        (item.id, String::new(), String::new()),
                        icon_column,
                        cx,
                    ),
                )
            })
            .collect();
        entries.extend(self.board_entries(&enabled, palette, icon_column, cx));
        let settings = matches!(self.page, Page::Settings(_));
        div()
            .id("sidebar")
            .test_support()
            .role(Role::Navigation)
            .aria_label("주 메뉴")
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
                    .children(entries),
            ))
            .child(
                // `.sidebar-bottom`
                div()
                    .v_flex()
                    .pt(px(14.))
                    .gap(px(4.))
                    .when_some(self.sync_line(), |this, (running, line)| {
                        // `.sync-line`: named, but not live; it changes
                        // on its own and would flood VoiceOver.
                        this.child(
                            div()
                                .id("sync-line")
                                .test_support()
                                .role(Role::Status)
                                .aria_label(line.clone())
                                .h_flex()
                                .items_center()
                                .gap(px(6.))
                                .min_h(px(18.))
                                .when(icon_column, |line| line.justify_center())
                                .when(!icon_column, |line| line.px(px(10.)))
                                .text_size(px(11.))
                                .text_color(palette.secondary)
                                .when(running, |this| this.child(Spinner::new().xsmall()))
                                .when(!icon_column, |status| {
                                    status.child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .tabular()
                                            .child(line),
                                    )
                                }),
                        )
                    })
                    .child(self.source_item(
                        "nav-settings",
                        "설정",
                        Lead::Icon(Name::Settings),
                        None,
                        settings,
                        (
                            super::shortcuts::settings_entry(&enabled, cx),
                            String::new(),
                            String::new(),
                        ),
                        icon_column,
                        cx,
                    )),
            )
    }

    /// Each enabled source extension's section shows group feeds, then the
    /// other boards under their
    /// organization, Cybercampus as its courses once they are known.
    fn board_entries(
        &self,
        enabled: &[&str],
        palette: &Palette,
        icon_column: bool,
        cx: &mut Context<Self>,
    ) -> Vec<a11y::Reveal> {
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
        let mut entries = Vec::new();
        for section in sidebar::sections(enabled, &self.sources, &self.groups) {
            let name = self
                .snapshot
                .iter()
                .flat_map(|snapshot| &snapshot.extensions)
                .find(|extension| extension.id == section.extension)
                .map_or(section.extension, |extension| extension.display_name);
            // `.source-group-heading`, a heading so VoiceOver can jump
            // between sections.
            if !icon_column {
                entries.push(a11y::reveal(
                    format!("group-{}", section.extension),
                    a11y::heading(
                        SharedString::from(format!("group-{}", section.extension)),
                        2,
                        name.to_owned(),
                    )
                    .mt(px(18.))
                    .mb(px(4.))
                    .mx(px(10.))
                    .text_size(px(11.))
                    .font_weight(crate::fonts::weight(600))
                    .text_color(palette.secondary),
                ));
            }
            for feed in &section.feeds {
                entries.push(a11y::reveal(
                    format!("feed-{}", feed.group.id),
                    self.source_item(
                        SharedString::from(format!("feed-{}", feed.group.id)),
                        feed.group.name.clone(),
                        Lead::Swatch(palette.family_color(feed.family), None),
                        (feed.unread > 0).then_some((feed.unread, sidebar::UNREAD)),
                        scoped.feed() == Some(feed.group.id.as_str()),
                        (Page::Inbox, group_scope(&feed.group.id), String::new()),
                        icon_column,
                        cx,
                    ),
                ));
            }
            for (organization, boards) in &section.organizations {
                // An organization named like its section (사이버캠퍼스) would
                // only repeat the heading.
                if !icon_column && *organization != name {
                    // `.board-organization`, not read (`aria-hidden`): each
                    // board's name carries it.
                    entries.push(a11y::reveal(
                        format!("organization-{}-{organization}", section.extension),
                        div()
                            .pt(px(6.))
                            .pb(px(1.))
                            .pl(px(20.))
                            .pr(px(10.))
                            .text_size(px(11.))
                            .text_color(palette.muted)
                            .child(organization.to_string()),
                    ));
                }
                for board in boards {
                    let swatch = palette.family_color(&board.definition.family);
                    if sidebar::is_cybercampus(board) && !self.courses.is_empty() {
                        // Cybercampus is one board; each course is its own
                        // feed (its notices' category).
                        for course in &self.courses {
                            entries.push(a11y::reveal(
                                format!("course-{}", course.course_key),
                                self.source_item(
                                    SharedString::from(format!("course-{}", course.course_key)),
                                    course.name.clone(),
                                    Lead::Swatch(swatch, None),
                                    (course.unread > 0).then_some((course.unread, sidebar::UNREAD)),
                                    scoped.course == Some(course.name.as_str()),
                                    (
                                        Page::Inbox,
                                        board.definition.id.clone(),
                                        course.name.clone(),
                                    ),
                                    icon_column,
                                    cx,
                                ),
                            ));
                        }
                        continue;
                    }
                    entries.push(a11y::reveal(
                        format!("board-{}", board.definition.id),
                        self.source_item(
                            SharedString::from(format!("board-{}", board.definition.id)),
                            board.definition.name.clone(),
                            Lead::Swatch(swatch, Some(organization)),
                            (board.unread > 0).then_some((board.unread, sidebar::UNREAD)),
                            self.page == Page::Inbox && self.scope == board.definition.id,
                            (Page::Inbox, board.definition.id.clone(), String::new()),
                            icon_column,
                            cx,
                        ),
                    ));
                }
            }
            if !icon_column && section.feeds.is_empty() && section.organizations.is_empty() {
                let pane = section.pane;
                entries.push(a11y::reveal(
                    format!("no-boards-{}", section.extension),
                    div()
                        .id(SharedString::from(format!(
                            "no-boards-{}",
                            section.extension
                        )))
                        .test_support()
                        .tab_index(0)
                        .role(Role::Button)
                        .aria_label("구독한 게시판 없음 · 설정")
                        .min_h(px(30.))
                        .h_flex()
                        .items_center()
                        .px(px(10.))
                        .rounded(radius::ROW)
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(palette.secondary)
                        .relative()
                        .child(motion::hover_layer("hover", palette.hover, radius::ROW))
                        .focus_visible(|item| a11y::focus_ring(item, palette.accent))
                        .child("구독한 게시판 없음 · 설정")
                        .on_press(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_settings(pane, cx)
                        })),
                ));
            }
        }
        entries
    }
}

/// The selection indicator gliding between sidebar entries.
const SIDEBAR_GLIDE: &str = "sidebar-glide";

/// What leads a sidebar entry: a page's icon or a board's family swatch.
#[derive(Clone, Copy)]
enum Lead<'a> {
    Icon(Name),
    Swatch(Rgba, Option<&'a str>),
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
        Page::Studium => Name::Boards,
        Page::Meals => Name::Meals,
        Page::Trash => Name::Trash,
        Page::Settings(_) => Name::Settings,
    }
}
