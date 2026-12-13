//! Hover previews (#589): a small card that a link pointing elsewhere (a
//! calendar entry, the week pane, similar notices, notification history)
//! shows over the page, so the item can be checked without leaving it.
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
//! dates through `archive().document`/`document_dates` (plain reads, no
//! write or fetch), a task from the page's own copy. It never opens the
//! reader, marks a notice read or starts a fetch.

use crate::{
    a11y,
    backend::Backend,
    clock::{self, ClockFormat},
    fonts,
    motion::{self, Enter, EnterExt as _},
    reader::notice_date_time,
    tasks,
    theme::{self, radius, text, text::Tabular as _, Palette},
};
use gpui_kit::{
    base::ElementExt as _,
    component::{ActiveTheme as _, StyledExt as _},
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::{
    archive::model::DocumentItem,
    storage::{cybercampus::CybercampusTask, notice_dates::NoticeDate},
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
}

impl Subject {
    pub(crate) fn task(task: &CybercampusTask) -> Self {
        Self::Task(Rc::new(task.clone()))
    }
}

/// What a card shows: a kicker (the board or course), the title, one meta
/// line and an optional excerpt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Card {
    pub(crate) kicker: String,
    pub(crate) title: String,
    pub(crate) details: Vec<String>,
    pub(crate) excerpt: Option<String>,
}

impl Card {
    /// A notice's title, board, publication date, its deadline when it has
    /// one, and its stored excerpt. Read and saved state stay off the card.
    pub(crate) fn notice(item: &DocumentItem, dates: &[NoticeDate], clock: ClockFormat) -> Self {
        let mut details = vec![clock::archive_date(Some(&item.published_at), None)];
        let today = clock::local_now().date().to_string();
        details.extend(deadline(dates, &today).map(|date| deadline_text(date, clock)));
        let excerpt = item.snippet.trim();
        Self {
            kicker: item.source_name.clone(),
            title: item.title.clone(),
            details,
            excerpt: (!excerpt.is_empty()).then(|| excerpt.to_owned()),
        }
    }

    /// A task's course, kind and title, deadline (and late deadline) and
    /// submission state, as the 과제·마감 page words them.
    pub(crate) fn task(task: &CybercampusTask, clock: ClockFormat) -> Self {
        let title = if task.label.is_empty() {
            task.title.clone()
        } else {
            format!("{} {}", task.label, task.title)
        };
        let mut details = vec![task.due_at.as_deref().map_or_else(
            || "마감 정보 없음".to_owned(),
            |due| format!("마감 {}", tasks::when(due, clock)),
        )];
        if let Some(late) = &task.late_due_at {
            details.push(format!("지각 제출 {}까지", tasks::when(late, clock)));
        }
        details.push(tasks::progress(task, clock));
        Self {
            kicker: task.course_name.clone(),
            title,
            details,
            excerpt: None,
        }
    }

    /// The card's accessible name: everything it shows but the excerpt.
    pub(crate) fn label(&self) -> String {
        format!(
            "{}, {} · {}",
            self.title,
            self.kicker,
            self.details.join(" · ")
        )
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
            .child(
                text::LABEL
                    .apply(div())
                    .text_color(palette.secondary)
                    .truncate()
                    .child(self.kicker.clone()),
            )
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
            .child(
                text::META
                    .apply(div())
                    .text_color(palette.secondary)
                    .tabular()
                    .whitespace_normal()
                    .child(self.details.join(" · ")),
            )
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

fn deadline_text(date: &NoticeDate, clock: ClockFormat) -> String {
    let day = clock::archive_date(Some(&date.day), None);
    match &date.time {
        Some(time) => format!("마감 {day} {}", notice_date_time(time, clock)),
        None => format!("마감 {day}"),
    }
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
            let card = match subject {
                Subject::Task(task) => Card::task(&task, clock),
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
                    Card::notice(&item, &dates, clock)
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
        let card = Card::task(&task, TwentyFour);
        assert_eq!(
            card.label(),
            "과제 보고서, 자료구조 · 마감 11월 29일 (일) 20:00 · 지각 제출 12월 1일 (화) 18:00까지 · 제출 기록 없음"
        );
        let card = Card::task(
            &CybercampusTask {
                late_due_at: None,
                due_at: None,
                ..task
            },
            Twelve,
        );
        assert_eq!(card.details, ["마감 정보 없음", "제출 기록 없음"]);
    }
}
