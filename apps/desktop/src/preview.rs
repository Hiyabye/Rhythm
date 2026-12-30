//! Hover previews (#589): a small card that a link pointing elsewhere (a
//! calendar entry, the week pane, similar notices, notification history, a
//! board or course link) shows over the page, so the item can be checked
//! without leaving it.
//!
//! The card opens [`OPEN_DELAY`] after the pointer rests on the link, or
//! after keyboard focus reaches it, and closes [`CLOSE_DELAY`] after the
//! pointer leaves both the link and the card; Escape and blur close it at
//! once. gpui-component's `HoverCard` is mouse-only, keeps its open state
//! private (so keyboard focus cannot open it) and drops its content at
//! once (so it cannot fade out), so this draws its own card the way the
//! sidebar's focus tooltip does: anchored to the link and deferred above
//! the page.
//!
//! A preview only reads what is stored: a notice's latest revision and
//! dates through `archive().document`/`document_dates`, a board's unread
//! count and latest notices through `archive().sources`/`query`, a course's
//! unread count and open tasks through `cybercampus().courses`/`tasks`
//! (plain reads, no write or fetch), a task from the page's own copy. It
//! never opens the reader, marks a notice read or starts a fetch.

use crate::{
    a11y,
    archive::organization_label,
    backend::Backend,
    clock::{self, ClockFormat},
    fonts,
    motion::{self, Enter, EnterExt as _},
    sidebar::{count_description, UNREAD},
    tasks,
    theme::{self, radius, text, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::ElementExt as _,
    component::{ActiveTheme as _, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use jiff::Timestamp;
use rhythm_core::{
    archive::model::{ArchiveQuery, DocumentItem, SourceInfo},
    storage::{
        cybercampus::{kst_instant, CybercampusCourse, CybercampusTask},
        notice_dates::NoticeDate,
    },
};
use std::{rc::Rc, time::Duration};

actions!(preview, [ClosePreview]);

/// The key context of every previewed link.
const CONTEXT: &str = "HoverPreview";

/// The reader's inline link titles wait as long (`reader/text.rs`).
pub(crate) const OPEN_DELAY: Duration = Duration::from_millis(500);

/// Time to move the pointer from the link into the card.
pub(crate) const CLOSE_DELAY: Duration = Duration::from_millis(300);

/// The card's width: the design's popover width.
const WIDTH: f32 = 300.;

/// Escape closes an open card. Its context lies inside every other one (the
/// reader's), so it is asked first and passes Escape on when no card is open.
pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", ClosePreview, Some(CONTEXT))]);
}

/// What a link points to.
#[derive(Clone)]
pub(crate) enum Subject {
    /// A stored notice, read when the card is about to open.
    Notice(i64),
    /// A task the page already holds.
    Task(Rc<CybercampusTask>),
    /// A board (its source ID), read when the card is about to open.
    Board(String),
    /// A Cybercampus course (its key and name), read when the card is about
    /// to open.
    Course { key: String, name: String },
}

/// How many notices a board card lists, and at most how many open tasks a
/// course card lists.
const LISTED: usize = 3;

impl Subject {
    pub(crate) fn task(task: &CybercampusTask) -> Self {
        Self::Task(Rc::new(task.clone()))
    }
}

/// What a card shows: a kicker (the board or course; may be empty), the
/// title, one meta line, a short list (a board's notices, a course's tasks)
/// and an optional excerpt (or the note that the list is empty).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) kicker: String,
    pub(crate) title: String,
    pub(crate) details: Vec<String>,
    pub(crate) entries: Vec<Entry>,
    pub(crate) excerpt: Option<String>,
}

/// One item of a card's list: a title and its date or deadline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) title: String,
    pub(crate) when: String,
    /// `when` goes on its own line under the title, which then gets the
    /// card's full width: a task's deadline is too long to share a line. A
    /// notice's short date stays beside its title.
    pub(crate) stacked: bool,
}

impl Card {
    /// A notice's title, board, publication date, its deadline when it has
    /// one, and its stored excerpt. Read and saved state stay off the card.
    pub(crate) fn notice(
        item: &DocumentItem,
        dates: &[NoticeDate],
        now: Timestamp,
        clock: ClockFormat,
    ) -> Self {
        let mut details = vec![clock::archive_date(Some(&item.published_at), None)];
        let today = clock::KST.to_datetime(now).date().to_string();
        details.extend(
            deadline(dates, &today).map(|date| match clock::day(&date.day) {
                Some(day) => clock::deadline(day, date.time.as_deref(), now, clock).text,
                None => format!("마감 {}", clock::archive_date(Some(&date.day), Some(clock))),
            }),
        );
        let excerpt = item.snippet.trim();
        Self {
            kicker: item.source_name.clone(),
            title: item.title.clone(),
            details,
            entries: Vec::new(),
            excerpt: (!excerpt.is_empty()).then(|| excerpt.to_owned()),
        }
    }

    /// A board's name under its organization, its unread count and its
    /// latest notices with their publication dates.
    pub(crate) fn board(board: &SourceInfo, latest: &[DocumentItem]) -> Self {
        let entries: Vec<_> = latest
            .iter()
            .take(LISTED)
            .map(|item| Entry {
                title: item.title.clone(),
                when: clock::archive_date(Some(&item.published_at), None),
                stacked: false,
            })
            .collect();
        Self {
            kicker: organization_label(&board.definition.organization).to_owned(),
            title: board.definition.name.clone(),
            details: vec![count_description(UNREAD, board.unread)],
            excerpt: entries
                .is_empty()
                .then(|| "아직 가져온 공지가 없습니다.".to_owned()),
            entries,
        }
    }

    /// A course's name, the unread notices of its board (when the course is
    /// still listed) and its next open tasks with their deadlines, as the
    /// 과제·마감 page words them. A task whose deadline passed at `now` is
    /// open only until its late deadline, so that is the one it names.
    pub(crate) fn course(
        name: &str,
        course: Option<&CybercampusCourse>,
        open: &[&CybercampusTask],
        now: Timestamp,
        clock: ClockFormat,
    ) -> Self {
        let entries: Vec<_> = open
            .iter()
            .take(LISTED)
            .map(|task| {
                let passed = task
                    .due_at
                    .as_deref()
                    .and_then(kst_instant)
                    .is_some_and(|due| due < now);
                let when = match (task.due_at.as_deref(), task.late_due_at.as_deref()) {
                    (Some(_), Some(late)) if passed => {
                        format!("지각 제출 {}까지", tasks::when(late, clock))
                    }
                    (Some(due), _) => task_deadline(due, now, clock),
                    (None, _) => "마감 정보 없음".to_owned(),
                };
                Entry {
                    title: task_title(task),
                    when,
                    stacked: true,
                }
            })
            .collect();
        Self {
            kicker: "사이버캠퍼스".to_owned(),
            title: name.to_owned(),
            details: course
                .map(|course| count_description(UNREAD, course.unread))
                .into_iter()
                .collect(),
            excerpt: entries
                .is_empty()
                .then(|| "남은 과제가 없습니다.".to_owned()),
            entries,
        }
    }

    /// A task's course, kind and title, deadline (and late deadline) and
    /// submission state, as the 과제·마감 page words them.
    pub(crate) fn task(task: &CybercampusTask, now: Timestamp, clock: ClockFormat) -> Self {
        let title = task_title(task);
        let mut details = vec![task.due_at.as_deref().map_or_else(
            || "마감 정보 없음".to_owned(),
            |due| task_deadline(due, now, clock),
        )];
        if let Some(late) = &task.late_due_at {
            details.push(format!("지각 제출 {}까지", tasks::when(late, clock)));
        }
        details.push(tasks::progress(task, clock));
        Self {
            kicker: task.course_name.clone(),
            title,
            details,
            entries: Vec::new(),
            excerpt: None,
        }
    }

    /// The card's accessible name: everything it shows but the excerpt.
    pub(crate) fn label(&self) -> String {
        let mut label = self.title.clone();
        if !self.kicker.is_empty() {
            label = format!("{label}, {}", self.kicker);
        }
        let parts = self.details.iter().cloned().chain(
            self.entries
                .iter()
                .map(|entry| format!("{} {}", entry.title, entry.when)),
        );
        for part in parts {
            label = format!("{label} · {part}");
        }
        label
    }

    fn render(&self, id: ElementId, palette: &Palette, dark: bool) -> a11y::Node {
        div()
            .id(id)
            .test_support()
            .role(Role::Tooltip)
            .aria_label(self.label())
            .when_some(self.excerpt.clone(), |card, excerpt| {
                card.aria_description(excerpt)
            })
            .occlude()
            .w(px(WIDTH))
            .v_flex()
            .gap(px(4.))
            .px(px(14.))
            .py(px(12.))
            .bg(palette.surface)
            .border_1()
            .border_color(palette.line_strong)
            .rounded(radius::CARD)
            .shadow(vec![BoxShadow::new(
                px(0.),
                px(10.),
                hsla(0., 0., 0., if dark { 0.45 } else { 0.14 }),
            )
            .blur_radius(px(32.))])
            .font_family(fonts::FAMILY)
            .font_features(text::features())
            .text_color(palette.text_2)
            .when(!self.kicker.is_empty(), |card| {
                card.child(
                    text::LABEL
                        .apply(div())
                        .text_color(palette.secondary)
                        .truncate()
                        .child(self.kicker.clone()),
                )
            })
            .child(
                text::TITLE
                    .apply(div())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.text)
                    .whitespace_normal()
                    .line_clamp(3)
                    .text_ellipsis()
                    .child(self.title.clone()),
            )
            .when(!self.details.is_empty(), |card| {
                card.child(
                    text::META
                        .apply(div())
                        .text_color(palette.secondary)
                        .tabular()
                        .whitespace_normal()
                        .child(self.details.join(" · ")),
                )
            })
            .when(!self.entries.is_empty(), |card| {
                card.child(
                    div().v_flex().mt(px(4.)).gap(px(4.)).children(
                        self.entries
                            .iter()
                            .enumerate()
                            .map(|(index, entry)| entry.render(index, palette)),
                    ),
                )
            })
            .when_some(self.excerpt.clone(), |card, excerpt| {
                card.child(
                    text::META
                        .apply(div())
                        .mt(px(4.))
                        .whitespace_normal()
                        .line_clamp(3)
                        .text_ellipsis()
                        .child(excerpt),
                )
            })
    }
}

impl Entry {
    fn render(&self, index: usize, palette: &Palette) -> a11y::Node {
        let title = div()
            .id(("preview-entry-title", index))
            .test_support()
            .min_w_0()
            .text_color(palette.text)
            .truncate()
            .child(self.title.clone());
        let when = div()
            .id(("preview-entry-when", index))
            .test_support()
            .text_color(palette.secondary)
            .tabular()
            .child(self.when.clone());
        let row = text::META.apply(div().id(("preview-entry", index)).test_support());
        if self.stacked {
            row.v_flex().child(title).child(when.whitespace_normal())
        } else {
            row.h_flex()
                .items_baseline()
                .gap(px(8.))
                .child(title.flex_1())
                .child(when.flex_shrink_0())
        }
    }
}

/// The deadline a notice card names: the first one from `today` on, else
/// the last one that passed.
fn deadline<'a>(dates: &'a [NoticeDate], today: &str) -> Option<&'a NoticeDate> {
    let mut deadlines: Vec<_> = dates
        .iter()
        .filter(|date| date.kind == "deadline")
        .collect();
    deadlines.sort_by(|a, b| (&a.day, &a.time).cmp(&(&b.day, &b.time)));
    deadlines
        .iter()
        .find(|date| date.day.as_str() >= today)
        .or(deadlines.last())
        .copied()
}

/// A task's title after its kind, as the 과제·마감 page shows them.
fn task_title(task: &CybercampusTask) -> String {
    if task.label.is_empty() {
        task.title.clone()
    } else {
        format!("{} {}", task.label, task.title)
    }
}

/// A task deadline in the shared wording (`clock::deadline`); an unreadable
/// value stays as it came.
fn task_deadline(due: &str, now: Timestamp, clock: ClockFormat) -> String {
    let Some(day) = due.get(..10).and_then(clock::day) else {
        return due.to_owned();
    };
    clock::deadline(day, due.get(11..16), now, clock).text
}

/// A previewed link: wraps `trigger` (which keeps its own click and key
/// handling) and shows its card. `focus` is the handle the trigger tracks.
/// Style it as the trigger's slot (`flex_1` in a row, say): the wrapper is
/// the element its parent lays out.
#[derive(IntoElement)]
pub(crate) struct Preview {
    id: ElementId,
    subject: Subject,
    clock: ClockFormat,
    focus: FocusHandle,
    trigger: AnyElement,
    style: StyleRefinement,
}

impl Preview {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        subject: Subject,
        clock: ClockFormat,
        focus: &FocusHandle,
        trigger: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            subject,
            clock,
            focus: focus.clone(),
            trigger: trigger.into_any_element(),
            style: StyleRefinement::default(),
        }
    }
}

impl Styled for Preview {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

/// One preview's state, kept while its link is drawn.
#[derive(Default)]
struct State {
    over_trigger: bool,
    over_card: bool,
    /// Keyboard focus is on the link, as of the last frame.
    keyboard: bool,
    /// The open card; `None` while closed or still waiting.
    card: Option<Card>,
    /// The pending open or close.
    timer: Option<Task<()>>,
}

impl State {
    fn wanted(&self) -> bool {
        self.over_trigger || self.over_card || self.keyboard
    }

    /// Opens after the delay, reading the card's data then; gives up if
    /// nothing wants it by the time the data is there.
    fn schedule_open(
        &mut self,
        subject: Subject,
        clock: ClockFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(OPEN_DELAY).await;
            let now = clock::utc_now();
            let card = match subject {
                Subject::Task(task) => Card::task(&task, now, clock),
                Subject::Notice(id) => {
                    let Ok(read) = cx.update(|_, cx| {
                        cx.global::<Backend>().run(move |app| async move {
                            let archive = app.archive();
                            let item = archive.document(id, None).await?.item;
                            let dates = archive.document_dates(id).await.unwrap_or_default();
                            Ok((item, dates))
                        })
                    }) else {
                        return;
                    };
                    // A notice that cannot be read (gone, a storage error)
                    // shows no card; the link itself says what failed.
                    let Ok((item, dates)) = read.await else {
                        return;
                    };
                    Card::notice(&item, &dates, now, clock)
                }
                Subject::Board(id) => {
                    let Ok(read) = cx.update(|_, cx| {
                        cx.global::<Backend>().run(move |app| async move {
                            let archive = app.archive();
                            let board = archive
                                .sources()
                                .await?
                                .into_iter()
                                .find(|board| board.definition.id == id)
                                .ok_or_else(|| "게시판을 찾지 못했습니다.".to_owned())?;
                            // The board page's own scope: subscribed, outside 휴지통.
                            let latest = archive
                                .query(ArchiveQuery {
                                    source_id: Some(board.definition.id.clone()),
                                    subscribed_only: true,
                                    limit: Some(LISTED as u32),
                                    ..ArchiveQuery::default()
                                })
                                .await?
                                .items;
                            Ok((board, latest))
                        })
                    }) else {
                        return;
                    };
                    let Ok((board, latest)) = read.await else {
                        return;
                    };
                    Card::board(&board, &latest)
                }
                Subject::Course { key, name } => {
                    let Ok(read) = cx.update(|_, cx| {
                        cx.global::<Backend>().run(move |app| async move {
                            let cybercampus = app.cybercampus();
                            Ok((cybercampus.courses().await?, cybercampus.tasks().await?))
                        })
                    }) else {
                        return;
                    };
                    let Ok((courses, all)) = read.await else {
                        return;
                    };
                    let course = courses.iter().find(|course| course.course_key == key);
                    let own: Vec<_> = all
                        .into_iter()
                        .filter(|task| task.course_key == key)
                        .collect();
                    let (open, _) = tasks::split(&own, now);
                    Card::course(&name, course, &open, now, clock)
                }
            };
            let _ = this.update(cx, |state, cx| {
                if state.wanted() {
                    state.card = Some(card);
                    cx.notify();
                }
            });
        }));
    }

    fn schedule_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.card.is_none() {
            self.timer = None;
            return;
        }
        self.timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(CLOSE_DELAY).await;
            let _ = this.update(cx, |state, cx| {
                if !state.wanted() {
                    state.close(cx);
                }
            });
        }));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.timer = None;
        self.over_card = false;
        if self.card.take().is_some() {
            cx.notify();
        }
    }

    fn hover_trigger(
        &mut self,
        over: bool,
        subject: Subject,
        clock: ClockFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.over_trigger = over;
        if over {
            if self.card.is_none() {
                self.schedule_open(subject, clock, window, cx);
            } else {
                self.timer = None;
            }
        } else if !self.wanted() {
            self.schedule_close(window, cx);
        }
    }

    fn hover_card(&mut self, over: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A card fading out cannot be held: it stops reporting the pointer
        // once it is gone, so it would hold every later card open.
        self.over_card = over && self.card.is_some();
        if over {
            if self.card.is_some() {
                self.timer = None;
            }
        } else if !self.wanted() {
            self.schedule_close(window, cx);
        }
    }

    /// Follows keyboard focus as each frame finds it: arriving starts the
    /// delay, leaving (blur) closes the card unless the pointer holds it.
    fn follow_keyboard(
        &mut self,
        keyboard: bool,
        subject: &Subject,
        clock: ClockFormat,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if keyboard == self.keyboard {
            return;
        }
        self.keyboard = keyboard;
        if keyboard {
            if self.card.is_none() {
                self.schedule_open(subject.clone(), clock, window, cx);
            }
        } else if !self.wanted() {
            self.close(cx);
        }
    }

    /// Escape: closes an open card, or else passes the key on (the reader's
    /// Escape, say) after dropping a pending open.
    fn escape(&mut self, cx: &mut Context<Self>) {
        let open = self.card.is_some();
        self.close(cx);
        if !open {
            cx.propagate();
        }
    }
}

impl RenderOnce for Preview {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| State::default());
        let keyboard = window.is_window_active()
            && a11y::keyboard_focus_within((self.id.clone(), "keyboard"), &self.focus, window, cx);
        let (subject, clock) = (self.subject, self.clock);
        state.update(cx, |state, cx| {
            state.follow_keyboard(keyboard, &subject, clock, window, cx)
        });
        let card = state.read(cx).card.clone();
        let shown = motion::presence((self.id.clone(), "card"), card, window, cx);
        let palette = theme::palette(cx);
        let mut wrapper = div()
            .id(self.id.clone())
            .key_context(CONTEXT)
            .on_action(
                window.listener_for(&state, |state, _: &ClosePreview, _, cx| state.escape(cx)),
            )
            .on_hover(
                window.listener_for(&state, move |state, over: &bool, window, cx| {
                    state.hover_trigger(*over, subject.clone(), clock, window, cx)
                }),
            )
            .relative()
            .child(self.trigger);
        wrapper.style().refine(&self.style);
        let Some(shown) = shown else {
            return wrapper;
        };
        let card = shown
            .fade_out(
                shown
                    .value
                    .render(
                        ElementId::from("hover-preview"),
                        palette,
                        cx.theme().is_dark(),
                    )
                    .on_hover(
                        window.listener_for(&state, |state, over: &bool, window, cx| {
                            state.hover_card(*over, window, cx)
                        }),
                    ),
            )
            // One key for every opening: GPUI drops the entrance's state
            // once the card is gone for a frame, so the next card fades in
            // again, while a card reopened as it fades out (still drawn)
            // turns back without starting over from nothing.
            .enter("hover-preview-enter", Enter::fade(motion::ENTRY_FADE));
        // Placed once the link has its bounds: under it, above it when
        // there is no room below, and kept inside the window.
        wrapper.on_prepaint(move |bounds, window, cx| {
            if bounds.intersect(&window.content_mask().bounds).is_empty() {
                return;
            }
            let mut card = anchored()
                .attach(bounds, Anchor::BottomLeft)
                .anchor(Anchor::TopLeft)
                .offset(point(px(0.), px(6.)))
                .snap_to_window_with_margin(px(8.))
                .child(card)
                .into_any_element();
            card.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            window.defer_draw(card, point(px(0.), px(0.)), 1, None);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{deadline, Card};
    use crate::clock::ClockFormat::{Twelve, TwentyFour};
    use rhythm_core::storage::{cybercampus::CybercampusTask, notice_dates::NoticeDate};

    fn date(day: &str, time: Option<&str>, kind: &str) -> NoticeDate {
        NoticeDate {
            document_id: 1,
            ordinal: 0,
            title: "공지".into(),
            day: day.into(),
            time: time.map(Into::into),
            end_day: None,
            end_time: None,
            label: String::new(),
            kind: kind.into(),
        }
    }

    #[test]
    fn the_deadline_is_the_next_one_else_the_last_one() {
        let dates = [
            date("2026-12-20", None, "deadline"),
            date("2026-12-14", None, "date"),
            date("2026-12-01", None, "deadline"),
            date("2026-12-16", Some("18:00"), "deadline"),
        ];
        assert_eq!(deadline(&dates, "2026-12-13").unwrap().day, "2026-12-16");
        assert_eq!(deadline(&dates, "2026-12-21").unwrap().day, "2026-12-20");
        assert!(deadline(&dates[1..2], "2026-12-13").is_none());
    }

    #[test]
    fn a_task_card_names_its_course_deadlines_and_state() {
        let task = CybercampusTask {
            course_key: "c".into(),
            course_name: "자료구조".into(),
            category: "report".into(),
            item_id: "1".into(),
            label: "과제".into(),
            title: "보고서".into(),
            week: None,
            opens_at: None,
            due_at: Some("2026-11-29T20:00".into()),
            late_due_at: Some("2026-12-01T18:00".into()),
            status: None,
            submitted_at: None,
            pending: false,
            updated_at: String::new(),
        };
        let now = "2026-11-29T03:00:00Z".parse().unwrap();
        let card = Card::task(&task, now, TwentyFour);
        assert_eq!(
            card.label(),
            "과제 보고서, 자료구조 · 오늘 마감 20:00 · 지각 제출 12월 1일 (화) 18:00까지 · 제출 기록 없음"
        );
        let card = Card::task(
            &CybercampusTask {
                late_due_at: None,
                due_at: None,
                ..task
            },
            now,
            Twelve,
        );
        assert_eq!(card.details, ["마감 정보 없음", "제출 기록 없음"]);
    }

    #[test]
    fn a_course_no_longer_listed_shows_no_unread_count() {
        let card = Card::course(
            "자료구조",
            None,
            &[],
            jiff::Timestamp::UNIX_EPOCH,
            TwentyFour,
        );
        assert_eq!(card.label(), "자료구조, 사이버캠퍼스");
        assert_eq!(card.excerpt.as_deref(), Some("남은 과제가 없습니다."));
    }
}
