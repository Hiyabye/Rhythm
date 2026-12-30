//! Drawing the window: the sidebar, the page column with its header and
//! banners, the body's entrance, and the skip link.

use super::{close, MainWindow};
use crate::{
    a11y::{self, Press as _, RevealExt as _},
    archive::organization_label,
    motion::{self, Enter, EnterExt as _},
    nav::{self, Page, Pane},
    reader::{self, CloseReader, ReaderEvent},
    settings::widgets::Hint,
    sidebar::{self, Scoped},
    theme::{self, spacing, text, text::Tabular as _, Palette},
};
use gpui_kit::{component::StyledExt as _, prelude::FluentBuilder as _, *};
use rhythm_core::extensions;

const SKIP_LINK: &str = "본문으로 건너뛰기";

/// The gap between the parts of the page column (`gap_4`).
const PAGE_GAP: Pixels = px(16.);

impl MainWindow {
    /// How the body with entrance `key` enters. Opening a notice (or a
    /// related one from the reader) drills in from the right; closing the
    /// reader brings the page it covered back from the left; any other
    /// swap, a change of page included, fades in place. Kept per key, so a
    /// running entrance never changes course.
    pub(super) fn entrance(&mut self, key: &str) -> Enter {
        let (last, under, enter) = &self.body;
        if last == key {
            return *enter;
        }
        let reader = |key: &str| key.starts_with("reader-");
        let enter = if reader(key) {
            Enter::fade(motion::DRILL).from(motion::DRILL_SHIFT, 0.)
        } else if reader(last) && *under == self.page {
            Enter::fade(motion::DRILL).from(-motion::DRILL_SHIFT, 0.)
        } else {
            Enter::fade(motion::ENTRY_FADE)
        };
        self.body = (key.to_owned(), self.page, enter);
        enter
    }

    /// What 받은 소식 is scoped to, if anything.
    fn scoped(&self) -> Scoped<'_> {
        let courses: Vec<&str> = self
            .courses
            .iter()
            .map(|course| course.name.as_str())
            .collect();
        Scoped::of(
            self.page,
            &self.scope,
            &self.scope_category,
            &self.sources,
            &self.groups,
            &courses,
        )
    }

    /// The page's name: the scoped course, group or board on 받은 소식, else
    /// the page's heading.
    fn page_title(&self) -> String {
        let scoped = self.scoped();
        scoped
            .course
            .or(scoped.group.map(|group| organization_label(&group.name)))
            .or(scoped.board.map(|board| board.definition.name.as_str()))
            .unwrap_or_else(|| nav::heading(self.page))
            .to_owned()
    }

    /// The window title (#742 D5): the page's name (the settings pane's on
    /// 설정) and the product; the product alone while setup shows or
    /// nothing has loaded.
    pub(super) fn window_title(&self) -> String {
        if self.setup.is_some() || self.snapshot.is_none() {
            return crate::PRODUCT_NAME.to_owned();
        }
        format!("{} — {}", self.page_title(), crate::PRODUCT_NAME)
    }

    /// The page title with the page's ⓘ explanation, and below it the scope
    /// of 받은 소식 or 오늘's date (`.page-header`).
    pub(super) fn header(&self, cx: &mut Context<Self>) -> Div {
        let palette = theme::palette(cx);
        let scoped = self.scoped();
        let title = self.page_title();
        let hint =
            page_hint(self.page).map(|text| Hint::new(nav::heading(self.page), text).leading());
        let subtitle = if scoped.group.is_some() {
            // The source the group belongs to, by its extension's name.
            let source = self
                .snapshot
                .iter()
                .flat_map(|snapshot| &snapshot.extensions)
                .find(|extension| extension.id == extensions::NOTICES)
                .map_or("서강대학교 공지", |extension| extension.display_name);
            Some(format!("{source} · 받은 소식"))
        } else if let Some(board) = scoped.board {
            Some(format!(
                "{} · 받은 소식",
                organization_label(&board.definition.organization)
            ))
        } else if self.page == Page::Today {
            // Only the date (#588).
            Some(sidebar::header_date(crate::clock::local_now().date()))
        } else {
            None
        };
        div()
            .v_flex()
            .map(|header| {
                let title = text::DISPLAY.apply(a11y::heading("page-title", 1, title));
                match hint {
                    // The ⓘ sits right after the title's words.
                    Some(hint) => header.child(
                        div()
                            .h_flex()
                            .items_center()
                            .gap(px(4.))
                            .child(title)
                            .child(hint),
                    ),
                    None => header.child(title),
                }
            })
            .when_some(subtitle, |this, subtitle| {
                this.child(
                    div()
                        .id("page-subtitle")
                        .test_support()
                        .role(Role::Label)
                        .aria_value(subtitle.clone())
                        .mt(px(3.))
                        .text_size(px(13.))
                        .text_color(palette.secondary)
                        .tabular()
                        .child(subtitle),
                )
            })
    }
}

/// The explanation behind a page title's ⓘ (DESIGN.md's Title-Only Rule),
/// for the pages that have one; each page module owns its words.
fn page_hint(page: Page) -> Option<&'static str> {
    match page {
        Page::Search | Page::Opportunities | Page::Trash => crate::archive::page_hint(page),
        Page::Tasks => Some(crate::tasks::HINT),
        Page::Meals => Some(crate::meals::HINT),
        Page::Dday => Some(crate::dday::HINT),
        _ => None,
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = self.render_content(window, cx);
        let title = self.window_title();
        if self.title != title {
            window.set_window_title(&title);
            self.title = title.clone();
        }
        crate::decorations::frame(content, title, close, window, cx)
    }
}

impl MainWindow {
    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.page != Page::Settings(Pane::Data) || self.reader.is_some() || self.setup.is_some()
        {
            self.update_pane_open = false;
        }
        if self.snapshot.is_some() {
            // 이동 lists the sidebar's pages.
            let pages = nav::primary(&self.enabled(), self.trashed());
            let search = self.reachable(Page::Search);
            crate::menu::sync(pages, search, super::banners::updater_configured(cx), cx);
        }
        if self.setup.is_some() {
            return self.render_setup(window, cx);
        }
        // Whichever way a pane opened, the 설정 entry reopens it. Not before
        // the settings load: a window opening for ⌘, shows a stand-in pane
        // until then.
        if self.snapshot.is_some() {
            super::shortcuts::remember_pane(self.page, cx);
        }
        self.sync_list(window, cx);
        self.sync_today(window, cx);
        self.sync_tasks_page(cx);
        self.sync_studium(window, cx);
        self.sync_meals(cx);
        self.sync_dday(cx);
        self.sync_mail(window, cx);
        self.sync_proactive(cx);
        self.sync_personalization(window, cx);
        self.sync_ai(cx);
        self.sync_mail_pane(window, cx);
        self.sync_studium_settings(window, cx);
        self.sync_boards(cx);
        self.apply_focus(window, cx);
        let calendar_visible = self.page == Page::Calendar && self.snapshot.is_some();
        let notices = self.enabled().contains(&extensions::NOTICES);
        let reminders_on = self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.proactive.notifications_enabled)
            && self.enabled().contains(&extensions::PROACTIVE);
        let clock = self.clock();
        self.calendar.update(cx, |calendar, cx| {
            calendar.set_visible(calendar_visible, notices, clock, reminders_on, cx);
        });
        let reader = self.reader.as_ref().map(|(reader, _)| reader.clone());
        let list = self.list.as_ref().map(|(list, _)| list.clone());
        let week = self
            .today
            .as_ref()
            .filter(|_| reader.is_none())
            .and_then(|(today, _)| today.update(cx, |today, cx| today.wide_week(window, cx)));
        let body = match (self.page, &reader, list) {
            (_, Some(reader), _) => reader.clone().into_any_element(),
            (_, None, Some(list)) => list.into_any_element(),
            (Page::Today, None, None) => div()
                .children(self.today.as_ref().map(|(today, _)| today.clone()))
                .into_any_element(),
            (Page::Settings(pane), None, None) => {
                self.settings(pane, window, cx).into_any_element()
            }
            (Page::Calendar, None, None) => self.calendar.clone().into_any_element(),
            (Page::Tasks, None, None) => div()
                .children(self.tasks_page.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            (Page::Studium, None, None) => div().children(self.studium.clone()).into_any_element(),
            (Page::Meals, None, None) => div()
                .children(self.meals.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            (Page::Dday, None, None) => div()
                .children(self.dday.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            (Page::Mail, None, None) => div()
                .children(self.mail.as_ref().map(|(page, _)| page.clone()))
                .into_any_element(),
            // `sync_list` has made the list of every list page.
            (
                Page::Inbox | Page::Search | Page::Bookmark | Page::Opportunities | Page::Trash,
                None,
                None,
            ) => div().into_any_element(),
        };
        let key = match (&reader, self.page) {
            (Some(reader), _) => format!("reader-{}", reader.entity_id()),
            // The pane list stays while the pane changes, so its selection
            // can glide; `settings` fades the pane in instead.
            (None, Page::Settings(_)) => "page-settings".into(),
            (None, page) => format!("page-{page:?}"),
        };
        let entrance = self.entrance(&key);
        // Single-column pages share one right edge. 메일 and 캘린더 (two
        // panes), 오늘 and 설정 keep their own layouts.
        let single_column = reader.is_some()
            || matches!(
                self.page,
                Page::Inbox
                    | Page::Search
                    | Page::Bookmark
                    | Page::Opportunities
                    | Page::Trash
                    | Page::Tasks
                    | Page::Meals
                    | Page::Dday
                    | Page::Studium
            );
        self.sidebar_focus.prune(window);
        let save_notice = self.save_notice(window, cx);
        // Banners grow in and fold away; the page column's gap goes with them.
        let error = self
            .error
            .clone()
            .map(|error| (error, self.snapshot.is_none()));
        let error_banner = motion::presence("shell-error-presence", error, window, cx)
            .map(|shown| shown.reveal(self.error_banner(&shown.value, cx), PAGE_GAP));
        let restore_banner = motion::presence(
            "restore-banner-presence",
            Self::restore_detail(cx),
            window,
            cx,
        )
        .map(|shown| shown.reveal(Self::restore_banner(shown.value.clone(), cx), PAGE_GAP));
        let update_banner = motion::presence(
            "update-banner-presence",
            self.update_version(cx),
            window,
            cx,
        )
        .map(|shown| shown.reveal(Self::update_banner(shown.value.clone(), cx), PAGE_GAP));
        let palette = theme::palette(cx);
        let width = window.viewport_size().width;
        let icon_column = width <= spacing::NARROW_WIDTH;
        self.icon_column = icon_column;
        let (sidebar_width, content_x) = if icon_column {
            (spacing::SIDEBAR_ICON, spacing::CONTENT_X_NARROW)
        } else if width <= spacing::COMPACT_WIDTH {
            (spacing::SIDEBAR_COMPACT, spacing::CONTENT_X_COMPACT)
        } else {
            (spacing::SIDEBAR, spacing::CONTENT_X)
        };
        text::BODY
            .apply(div())
            .font_features(text::features())
            .relative()
            .h_flex()
            .size_full()
            .bg(palette.bg)
            .text_color(palette.text)
            .child(self.sidebar(sidebar_width, icon_column, window, cx))
            .child(a11y::reveal_scope(
                "page-scope",
                &self.scroll,
                div()
                    .id("page")
                    .test_support()
                    .role(Role::Main)
                    .track_focus(&self.main_focus)
                    .track_scroll(&self.scroll)
                    .v_flex()
                    .flex_1()
                    // Long text must wrap, not widen the page past the window.
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(content_x)
                    .when(icon_column, |page| page.pt(px(22.)).pb(px(32.)))
                    .when(!icon_column, |page| page.py_6())
                    .gap(PAGE_GAP)
                    // The reader shows the notice's own title instead, and
                    // a settings pane its own title (#742 D7).
                    .when(
                        reader.is_none() && !matches!(self.page, Page::Settings(_)),
                        |page| page.child(a11y::reveal("header-unit", self.header(cx))),
                    )
                    .when_some(error_banner, |page, banner| {
                        page.section("shell-error-unit", banner)
                    })
                    .when_some(restore_banner, |page, banner| {
                        page.section("restore-banner-unit", banner)
                    })
                    .when_some(update_banner, |page, banner| {
                        page.section("update-banner-unit", banner)
                    })
                    // Page swaps animate entry only, so two pages never coexist.
                    .child(
                        div()
                            .when(single_column, |body| body.max_w(spacing::CONTENT_MAX))
                            .child(body)
                            .enter(SharedString::from(key), entrance),
                    ),
            ))
            .children(week)
            .when_some(save_notice, |root, notice| root.child(notice))
            .child(self.skip_link(palette, cx))
            // Escape closes the reader from anywhere in the window; popovers,
            // selects and dialogs bind Escape in deeper contexts (or outside
            // this tree), so they still take it first, and the reader handles
            // it itself while it has focus.
            .when_some(reader, |root, reader| {
                root.key_context(reader::CONTEXT)
                    .on_action(move |_: &CloseReader, _, cx| {
                        reader.update(cx, |_, cx| cx.emit(ReaderEvent::Close));
                    })
            })
            .into_any_element()
    }
}

impl MainWindow {
    /// 「본문으로 건너뛰기」 (`.skip-link`): out of sight above the window
    /// until it has focus, then at the top left. It comes last so it paints
    /// over the sidebar, and its tab stop (`skip_focus`) is the window's
    /// first.
    fn skip_link(&self, palette: &Palette, cx: &mut Context<Self>) -> a11y::Node {
        div()
            .id("skip-link")
            .test_support()
            .track_focus(&self.skip_focus)
            .role(Role::Button)
            .aria_label(SKIP_LINK)
            .absolute()
            .left(px(20.))
            .top(px(-100.))
            .p(px(12.))
            .rounded(px(4.))
            .bg(palette.accent_fill)
            .text_color(palette.accent_text)
            .text_size(px(13.))
            .focus(|link| link.top(px(12.)))
            // Use the accent fill's text color so the focus ring is visible.
            .focus_visible(|link| a11y::focus_ring(link, palette.accent_text))
            .child(SKIP_LINK)
            .on_press(cx.listener(|this, _: &ClickEvent, window, cx| {
                window.focus(&this.main_focus, cx);
            }))
    }

    /// The setup flow replaces the shell and drops its pages and panes.
    fn render_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // The setup flow moves focus to its own step headings.
        self.focus_to = None;
        self.reader_return = None;
        self.reader_generation += 1;
        self.reader_sequence = None;
        self.reader = None;
        self.calendar_origin = None;
        self.notice_action = None;
        self.list = None;
        self.today = None;
        self.tasks_page = None;
        self.studium = None;
        self.studium_settings = None;
        self.meals = None;
        self.mail = None;
        self.proactive = None;
        self.ai = None;
        self.mail_pane = None;
        self.boards = None;
        self.personalization = None;
        let clock = self.clock();
        self.calendar.update(cx, |calendar, cx| {
            calendar.set_visible(false, false, clock, false, cx)
        });
        self.sync_setup(window, cx);
        let body = self.setup_view(window, cx);
        let save_notice = self.save_notice(window, cx);
        div()
            .font_features(text::features())
            .relative()
            .size_full()
            .child(body)
            .when_some(save_notice, |root, notice| root.child(notice))
            .into_any_element()
    }
}
