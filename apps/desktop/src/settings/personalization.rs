//! 개인화 (#351), ported from `PersonalizationSettings.svelte` and
//! `InterestChips.svelte`: 프로필, 관심 분야 (the 추천 주제 picker in
//! `interest_picker.rs`, the 관심 and 관심 없음 chips with their quick-add
//! fields, and 학습됨), 행동으로 배우기 and 개인화 초기화. A
//! [`PersonalizationPane`] loads on its own, as the Svelte component does.
//! `compact` (the setup flow's) shows only the profile and the explicit
//! interests.
//!
//! Every write returns the whole snapshot; the save notice goes to the
//! window ([`PaneEvent::Notice`]). A reset also clears the legacy
//! `settings.interests`, so the window rereads its settings snapshot on
//! [`PaneEvent::ResetEnded`].

use super::{
    enter_guard::{EnterGuard, Step},
    interest_picker::{self, Entering, Picks, Toggle},
    widgets::{group_heading, group_title, segmented, Group, Hint, Row, Segment},
};
use crate::a11y::RevealExt as _;
use crate::{
    a11y,
    backend::Backend,
    dialog, fonts,
    reader::archive_error,
    theme::{self, radius, Palette},
};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputEvent, InputState},
        popover::Popover,
        switch::Switch,
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::storage::personalization::{
    PersonalInterest, PersonalInterestInput, PersonalizationProfile, PersonalizationSnapshot,
};

/// `action`'s notice.
const SAVED: &str = "개인화 설정을 저장했습니다.";
const RESETTING: &str = "개인화 데이터를 초기화하는 중입니다.";
const LOADING: &str = "개인화 정보를 불러오는 중입니다…";
const INTERESTS_HINT: &str = "추천 순서에만 쓰이고 이 기기에만 저장됩니다. 주제를 눌러 별칭과 우선순위를 바꿀 수 있습니다. 학습된 관심사는 저장하거나 관심 표시한 공지가 쌓이면 생깁니다.";
const LEARNING_HINT: &str = "관심 표시와 저장만 학습합니다. 읽기와 검색은 학습하지 않습니다.";
const RESET_WARNING: &str = "개인화 프로필, 관심사, 학습된 기억, 공지별 피드백을 모두 지울까요? 되돌릴 수 없습니다.\n\n보관한 공지, 읽음·저장 상태, 공지 분류는 남습니다.";
const ALIASES_INVALID: &str = "별칭은 12개까지, 각 80자 이내로 입력해 주세요.";
const ALIAS_PLACEHOLDER: &str = "한국어·영어 표현을 쉼표로 구분";

const MAX_ALIASES: usize = 12;
/// An interest name or alias, and the quick-add field (`maxlength="80"`).
const MAX_TERM: usize = 80;
/// The 별칭 field (`maxlength="240"`).
const MAX_ALIAS_FIELD: usize = 240;
/// The priority a quick-added or picked interest gets.
const DEFAULT_PRIORITY: u8 = 3;

const POSITIVE: &str = "positive";
const NEGATIVE: &str = "negative";
const LEARNED: &str = "learned";
const EXPLICIT: &str = "explicit";

/// The 관심 and 관심 없음 rows, in order; each has a quick-add field.
const DIRECTIONS: [(&str, &str); 2] = [(POSITIVE, "관심"), (NEGATIVE, "관심 없음")];

/// The profile fields: label, placeholder and `maxlength`.
const PROFILE_FIELDS: [(&str, &str, usize); 3] = [
    ("대학교", "대학교", 100),
    ("학과", "학과", 100),
    ("학업 단계", "학업 단계 (예: 학부 3학년)", 60),
];

const PRIORITIES: [Segment<u8>; 5] = [
    Segment {
        value: 1,
        label: "1",
        icon: None,
    },
    Segment {
        value: 2,
        label: "2",
        icon: None,
    },
    Segment {
        value: 3,
        label: "3",
        icon: None,
    },
    Segment {
        value: 4,
        label: "4",
        icon: None,
    },
    Segment {
        value: 5,
        label: "5",
        icon: None,
    },
];

const POLARITIES: [Segment<&str>; 2] = [
    Segment {
        value: POSITIVE,
        label: "관심",
        icon: None,
    },
    Segment {
        value: NEGATIVE,
        label: "관심 없음",
        icon: None,
    },
];

/// `parsedAliases`: split on commas, semicolons (ASCII and full-width) and
/// line breaks, trimmed, empty ones dropped.
fn parse_aliases(text: &str) -> Vec<String> {
    text.split([',', '，', ';', '；', '\n'])
        .map(str::trim)
        .filter(|alias| !alias.is_empty())
        .map(str::to_owned)
        .collect()
}

/// `invalidAliases`: more than 12, or one longer than 80 characters.
fn aliases_invalid(aliases: &[String]) -> bool {
    aliases.len() > MAX_ALIASES || aliases.iter().any(|alias| alias.chars().count() > MAX_TERM)
}

/// Whether `text` fits an HTML `maxlength`, which counts UTF-16 units.
fn within(text: &str, max: usize) -> bool {
    text.encode_utf16().count() <= max
}

/// `removeInterest`'s question.
fn delete_warning(interest: &PersonalInterest) -> String {
    if interest.origin == LEARNED {
        format!(
            "학습된 관심사 '{}'을(를) 삭제할까요?\n\n지난 기록만으로는 다시 생기지 않습니다. 보관한 공지와 피드백은 남습니다.",
            interest.name
        )
    } else {
        format!(
            "관심사 '{}'을(를) 삭제할까요? 추천에 더 이상 쓰지 않습니다. 보관한 공지는 남습니다.",
            interest.name
        )
    }
}

/// The error when a confirmation could not open; `undone` says what did
/// not happen.
fn confirm_failed(reason: &str, undone: &str) -> String {
    format!(
        "{} 확인 창을 열지 못해 {undone} 않았습니다.",
        archive_error(reason)
    )
}

/// A chip's accessible name: `<name> <row or 학습된 관심사> 수정`.
fn chip_name(interest: &PersonalInterest, row: &str) -> String {
    let kind = if interest.origin == LEARNED {
        "학습된 관심사"
    } else {
        row
    };
    format!("{} {kind} 수정", interest.name)
}

/// After a quick add, the field clears only if it still holds what was
/// submitted, so text typed while the save ran stays.
fn clears_quick_add(current: &str, submitted: &str) -> bool {
    current.trim() == submitted
}

/// After a save, the editor closes only if nothing in it changed while the
/// save ran (`interestDraftRevision`).
fn closes_editor(revision_at_save: u64, revision_now: u64) -> bool {
    revision_at_save == revision_now
}

/// After a profile save, the fields take the saved (normalized) profile
/// only if they still hold what was sent.
fn same_profile(a: &PersonalizationProfile, b: &PersonalizationProfile) -> bool {
    a.university == b.university && a.department == b.department && a.study_level == b.study_level
}

fn interest_input(
    id: Option<i64>,
    name: String,
    aliases: Vec<String>,
    priority: u8,
    polarity: &str,
) -> PersonalInterestInput {
    PersonalInterestInput {
        id,
        name,
        aliases,
        priority,
        polarity: polarity.to_owned(),
    }
}

pub(crate) enum PaneEvent {
    /// The window's save notice: a finished write, or `None` when a new one
    /// starts.
    Notice(Option<SharedString>),
    /// A reset ended; `reset` says whether it succeeded. While one runs the
    /// window holds its whole-settings saves ([`PersonalizationPane::resetting`]).
    ResetEnded { reset: bool },
}

impl EventEmitter<PaneEvent> for PersonalizationPane {}

enum Write {
    Profile(PersonalizationProfile),
    Interest(PersonalInterestInput),
    Remove(i64),
    Learning(bool),
    Reset,
}

/// A "+ 추가" field.
struct QuickAdd {
    input: Entity<InputState>,
    enter: EnterGuard,
}

/// The open chip editor.
struct Editor {
    id: i64,
    name: Entity<InputState>,
    aliases: Entity<InputState>,
    priority: u8,
    polarity: &'static str,
    _subscriptions: [Subscription; 2],
}

pub(crate) struct PersonalizationPane {
    compact: bool,
    loading: bool,
    /// A write is running; others wait.
    busy: bool,
    reset_pending: bool,
    error: Option<SharedString>,
    data: Option<PersonalizationSnapshot>,
    /// 대학교, 학과, 학업 단계.
    profile: [Entity<InputState>; 3],
    /// One per [`DIRECTIONS`] row.
    quick: [QuickAdd; 2],
    editor: Option<Editor>,
    /// The delete confirmation (or the delete it confirmed) is running: the
    /// editor popover hides, keeping its draft, since a popover paints above
    /// the dialog and a press in the dialog would dismiss it.
    confirming: bool,
    /// Bumped by opening the editor and by every edit in it.
    revision: u64,
    entering: Entering,
    /// The chips (their editor's trigger), 관심 분야's heading and
    /// 초기화: focus goes back to the chip whose editor saved, to the
    /// heading when the chip was deleted, and stays on 초기화 after a
    /// reset, never in a 「+ 추가」 field.
    chip_focus: a11y::Handles<i64>,
    interests_heading: FocusHandle,
    reset_focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}

impl PersonalizationPane {
    pub(crate) fn new(compact: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let profile = PROFILE_FIELDS.map(|(_, placeholder, max)| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .validate(move |text, _| within(text, max))
            })
        });
        let quick = DIRECTIONS.map(|_| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("+ 추가")
                    .validate(|text, _| within(text, MAX_TERM))
            })
        });
        let subscriptions = quick
            .iter()
            .enumerate()
            .map(|(index, input)| {
                cx.subscribe_in(
                    input,
                    window,
                    move |this, _, event: &InputEvent, window, cx| {
                        match this.quick[index].enter.event(event) {
                            Step::AwaitFrame => {
                                let pane = cx.entity().downgrade();
                                window.on_next_frame(move |_, cx| {
                                    let _ =
                                        pane.update(cx, |this, _| this.quick[index].enter.frame());
                                });
                            }
                            Step::Submit => this.add_interest(index, window, cx),
                            // The field widens while focused.
                            Step::Redraw => cx.notify(),
                            Step::Nothing => {}
                        }
                    },
                )
            })
            .collect();
        let mut this = Self {
            compact,
            loading: true,
            busy: false,
            reset_pending: false,
            error: None,
            data: None,
            profile,
            quick: quick.map(|input| QuickAdd {
                input,
                enter: EnterGuard::default(),
            }),
            editor: None,
            confirming: false,
            revision: 0,
            entering: Entering::default(),
            chip_focus: a11y::Handles::default(),
            interests_heading: cx.focus_handle(),
            reset_focus: cx.focus_handle(),
            _subscriptions: subscriptions,
        };
        this.load(window, cx);
        this
    }

    /// Whether a reset is running.
    pub(crate) fn resetting(&self) -> bool {
        self.reset_pending
    }

    /// Whether focus may move after a write the user started at `from`:
    /// it has stayed put, or it sits in an empty 「+ 추가」 field, which is
    /// where a closing chip editor hands it (the next tab stop after the
    /// chips). A field holding text, an IME composition included (its
    /// marked text is part of the value), is the user's and keeps focus.
    fn may_refocus(&self, from: &a11y::Opener, window: &Window, cx: &App) -> bool {
        from.unmoved(window, cx)
            || self.quick.iter().any(|quick| {
                let input = quick.input.read(cx);
                input.focus_handle(cx).is_focused(window) && input.value().is_empty()
            })
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.loading = true;
        self.error = None;
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.personalization().snapshot().await });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                match result {
                    Ok(snapshot) => {
                        this.set_profile(&snapshot.profile, window, cx);
                        this.data = Some(snapshot);
                    }
                    Err(error) => this.error = Some(archive_error(&error).into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_profile(
        &mut self,
        profile: &PersonalizationProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let values = [
            &profile.university,
            &profile.department,
            &profile.study_level,
        ];
        for ((input, value), (_, _, max)) in self.profile.iter().zip(values).zip(PROFILE_FIELDS) {
            // `set_value` checks the validator, which would refuse (and so
            // later erase) a stored value longer than the typing limit;
            // core allows more. The limit holds for typing only.
            input.update(cx, |input, cx| {
                input.set_validator(|_, _| true, cx);
                input.set_value(value.clone(), window, cx);
                input.set_validator(move |text, _| within(text, max), cx);
            });
        }
    }

    fn profile_values(&self, cx: &App) -> PersonalizationProfile {
        let [university, department, study_level] = self
            .profile
            .each_ref()
            .map(|input| input.read(cx).value().to_string());
        PersonalizationProfile {
            university,
            department,
            study_level,
        }
    }

    fn interest(&self, id: i64) -> Option<&PersonalInterest> {
        self.data
            .as_ref()?
            .interests
            .iter()
            .find(|interest| interest.id == id)
    }

    /// `action`: one write at a time; on success the snapshot replaces the
    /// shown one and the notice goes out. `done` runs either way, with
    /// whether it succeeded. Returns false when another write is running.
    fn write(
        &mut self,
        write: Write,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.error = None;
        cx.emit(PaneEvent::Notice(None));
        cx.notify();
        let task = cx.global::<Backend>().run(move |app| async move {
            let personalization = app.personalization();
            match write {
                Write::Profile(profile) => personalization.save_profile(profile).await,
                Write::Interest(interest) => personalization.save_interest(interest).await,
                Write::Remove(id) => personalization.remove_interest(id).await,
                Write::Learning(enabled) => personalization.set_learning(enabled).await,
                Write::Reset => personalization.reset().await,
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                let saved = match result {
                    Ok(snapshot) => {
                        // An editor whose interest is gone has nothing to edit.
                        if let Some(editor) = &this.editor {
                            if !snapshot.interests.iter().any(|i| i.id == editor.id) {
                                this.editor = None;
                            }
                        }
                        this.data = Some(snapshot);
                        cx.emit(PaneEvent::Notice(Some(SAVED.into())));
                        true
                    }
                    Err(error) => {
                        this.error = Some(archive_error(&error).into());
                        false
                    }
                };
                done(this, saved, window, cx);
                cx.notify();
            });
        })
        .detach();
        true
    }

    fn save_profile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = self.profile_values(cx);
        self.write(
            Write::Profile(sent.clone()),
            window,
            cx,
            move |this, saved, window, cx| {
                let Some(stored) = this.data.as_ref().map(|data| data.profile.clone()) else {
                    return;
                };
                if saved && same_profile(&this.profile_values(cx), &sent) {
                    this.set_profile(&stored, window, cx);
                }
            },
        );
    }

    /// `addInterest`: Enter in a "+ 추가" field.
    fn add_interest(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.quick[index].input.read(cx).value().trim().to_owned();
        if value.is_empty() {
            return;
        }
        let interest = interest_input(
            None,
            value.clone(),
            Vec::new(),
            DEFAULT_PRIORITY,
            DIRECTIONS[index].0,
        );
        self.write(
            Write::Interest(interest),
            window,
            cx,
            move |this, saved, window, cx| {
                let input = this.quick[index].input.clone();
                if saved && clears_quick_add(&input.read(cx).value(), &value) {
                    input.update(cx, |input, cx| input.set_value("", window, cx));
                }
            },
        );
    }

    /// A picker chip toggles without a confirmation: pressing it again
    /// brings the interest back (the editor's 삭제 keeps its confirmation).
    fn toggle_pick(&mut self, label: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(data) = &self.data else {
            return;
        };
        let toggle = interest_picker::toggle(&Picks::new(&data.interests), label, self.busy);
        match toggle {
            Some(Toggle::Add(label)) => {
                let interest = interest_input(
                    None,
                    label.to_owned(),
                    Vec::new(),
                    DEFAULT_PRIORITY,
                    POSITIVE,
                );
                self.write(Write::Interest(interest), window, cx, |_, _, _, _| {});
            }
            Some(Toggle::Remove(id)) => {
                self.write(Write::Remove(id), window, cx, move |this, removed, _, _| {
                    if removed {
                        this.close_editor(id);
                    }
                });
            }
            None => {}
        }
    }

    /// Opens the editor of a chip with its stored values.
    fn edit(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        // The chips are disabled during a reset, but the popover opens on
        // its own trigger press; without an editor it closes again.
        if self.reset_pending {
            return;
        }
        let Some(interest) = self.interest(id).cloned() else {
            return;
        };
        self.revision += 1;
        let name = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(interest.name.clone())
                .validate(|text, _| within(text, MAX_TERM))
        });
        let aliases = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(ALIAS_PLACEHOLDER)
                .default_value(interest.aliases.join(", "))
                .validate(|text, _| within(text, MAX_ALIAS_FIELD))
        });
        let changed =
            |this: &mut Self, _: Entity<InputState>, event: &InputEvent, cx: &mut Context<Self>| {
                if matches!(event, InputEvent::Change) {
                    this.revision += 1;
                    cx.notify();
                }
            };
        let subscriptions = [
            cx.subscribe(&name, changed),
            cx.subscribe(&aliases, changed),
        ];
        name.update(cx, |name, cx| name.focus(window, cx));
        let polarity = if interest.polarity == NEGATIVE {
            NEGATIVE
        } else {
            POSITIVE
        };
        self.editor = Some(Editor {
            id,
            name,
            aliases,
            priority: interest.priority.clamp(1, 5),
            polarity,
            _subscriptions: subscriptions,
        });
    }

    fn close_editor(&mut self, id: i64) {
        if self.editor.as_ref().is_some_and(|editor| editor.id == id) {
            self.editor = None;
        }
    }

    /// `saveInterest`: the editor's 저장.
    fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            return;
        };
        let name = editor.name.read(cx).value().trim().to_owned();
        let aliases = parse_aliases(&editor.aliases.read(cx).value());
        if name.is_empty() || aliases_invalid(&aliases) {
            return;
        }
        let (id, revision) = (editor.id, self.revision);
        let interest = interest_input(Some(id), name, aliases, editor.priority, editor.polarity);
        let from = a11y::Opener::record(window, cx);
        self.write(
            Write::Interest(interest),
            window,
            cx,
            move |this, saved, window, cx| {
                if saved && closes_editor(revision, this.revision) {
                    this.close_editor(id);
                    // As the WebView's popover hands focus back to its chip,
                    // unless the user has moved on.
                    if this.may_refocus(&from, window, cx) {
                        let chip = this.chip_focus.get(id, cx);
                        a11y::focus(&chip, window, cx);
                    }
                }
            },
        );
    }

    /// `removeInterest`: the editor's 삭제, after the confirmation.
    fn remove(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(interest) = self.interest(id) else {
            return;
        };
        let answer = dialog::confirm_with_error(&delete_warning(interest), "삭제", window, cx);
        self.confirming = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // 취소 or a failed dialog shows the editor again.
                this.confirming = false;
                match answer {
                    // Only 삭제 answers yes; the editor stays hidden until the
                    // delete ends, then closes, or shows again if it failed.
                    Ok(true) => {
                        let from = a11y::Opener::record(window, cx);
                        this.confirming = this.write(
                            Write::Remove(id),
                            window,
                            cx,
                            move |this, removed, window, cx| {
                                this.confirming = false;
                                if removed {
                                    this.close_editor(id);
                                    // The chip is gone: its section's heading.
                                    if this.may_refocus(&from, window, cx) {
                                        let heading = this.interests_heading.clone();
                                        a11y::focus(&heading, window, cx);
                                    }
                                }
                            },
                        );
                    }
                    Ok(false) => {}
                    Err(error) => {
                        this.error = Some(confirm_failed(&error.to_string(), "삭제하지").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `resetPersonalization`: after the confirmation, the reset; then the
    /// drafts clear, the editor closes and the profile fields refill.
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialog::confirm_with_error(RESET_WARNING, "초기화", window, cx);
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(true) if !this.reset_pending => {
                        this.reset_pending = true;
                        let from = a11y::Opener::record(window, cx);
                        let started =
                            this.write(Write::Reset, window, cx, move |this, reset, window, cx| {
                                this.reset_pending = false;
                                cx.emit(PaneEvent::ResetEnded { reset });
                                if !reset {
                                    return;
                                }
                                for quick in &this.quick {
                                    quick
                                        .input
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                }
                                this.editor = None;
                                if let Some(profile) =
                                    this.data.as_ref().map(|data| data.profile.clone())
                                {
                                    this.set_profile(&profile, window, cx);
                                }
                                if this.may_refocus(&from, window, cx) {
                                    let reset = this.reset_focus.clone();
                                    a11y::focus(&reset, window, cx);
                                }
                            });
                        if !started {
                            this.reset_pending = false;
                        }
                    }
                    Ok(_) => {}
                    Err(error) => {
                        this.error = Some(confirm_failed(&error.to_string(), "초기화하지").into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn profile_group(&self, palette: &Palette, cx: &mut Context<Self>) -> Group {
        let fields = self.profile.iter().zip(PROFILE_FIELDS).enumerate().map(
            |(index, (input, (label, _, _)))| {
                let mut field = div().min_w(px(120.)).child(
                    Input::new(input)
                        .small()
                        .w_full()
                        .aria_label(label)
                        .disabled(self.reset_pending),
                );
                // `.profile-row input`: flex 1, the study level 1.4.
                field.style().flex_grow = Some(if index == 2 { 1.4 } else { 1. });
                field.style().flex_shrink = Some(1.);
                field.style().flex_basis = Some(px(0.).into());
                field
            },
        );
        Group::new("personalization-profile").row(
            div()
                .h_flex()
                .flex_wrap()
                .items_center()
                .gap(px(10.))
                .min_h(px(46.))
                .px(px(14.))
                .py(px(8.))
                .text_color(palette.text)
                .children(fields)
                .child(
                    Button::new("profile-save")
                        .outline()
                        .small()
                        .label("저장")
                        .accessibility_label("프로필 저장")
                        .disabled(self.busy)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.save_profile(window, cx)
                        })),
                ),
        )
    }

    /// One interest chip (`.interest-chip`) and its editor popover.
    fn interest_chip(
        &self,
        interest: &PersonalInterest,
        row: &str,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = interest.id;
        let learned = interest.origin == LEARNED;
        let editor = self.editor.as_ref().filter(|editor| editor.id == id);
        let trigger = Button::new(("interest", id as usize))
            .track_focus(&self.chip_focus.get(id, cx))
            .custom(interest_picker::hover_accent(palette, cx))
            .small()
            .label(interest.name.clone())
            .accessibility_label(chip_name(interest, row))
            .disabled(self.reset_pending)
            .min_h(px(26.))
            .px(px(11.))
            .border_1()
            .rounded(radius::PILL)
            .text_size(px(12.))
            .bg(palette.surface)
            .map(|chip| {
                if editor.is_some() {
                    chip.border_color(palette.accent).text_color(palette.accent)
                } else {
                    chip.border_color(palette.line_strong)
                        .text_color(if learned {
                            palette.text_2
                        } else {
                            palette.text
                        })
                }
            })
            .when(learned, |chip| chip.border_dashed());
        let pane = cx.entity().downgrade();
        let mut popover = Popover::new(("interest-editor", id as usize))
            .anchor(Anchor::TopCenter)
            .w(px(300.))
            .px(px(14.))
            .py(px(12.))
            .bg(palette.surface)
            .border_color(palette.line_strong)
            .rounded(radius::CARD)
            .text_size(px(12.))
            .line_height(relative(1.65))
            .text_color(palette.text_2)
            // Hiding it for the confirmation is no close: `on_open_change`
            // reports only the user's own opening and closing.
            .open(editor.is_some() && !self.confirming)
            .on_open_change(move |open, window, cx| {
                let _ = pane.update(cx, |this, cx| {
                    if *open {
                        this.edit(id, window, cx);
                    } else {
                        this.close_editor(id);
                    }
                    cx.notify();
                });
            })
            .trigger(trigger);
        if let Some(editor) = editor {
            popover = popover
                .track_focus(&editor.name.read(cx).focus_handle(cx))
                .child(self.editor_body(interest, editor, palette, cx));
        }
        div()
            .id(("interest-item", id as usize))
            .role(Role::ListItem)
            .child(popover)
            .into_any_element()
    }

    /// The chip editor: name, aliases, priority, direction, 저장 and 삭제.
    fn editor_body(
        &self,
        interest: &PersonalInterest,
        editor: &Editor,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = interest.id;
        let learned = interest.origin == LEARNED;
        let invalid = aliases_invalid(&parse_aliases(&editor.aliases.read(cx).value()));
        let blank = editor.name.read(cx).value().trim().is_empty();
        let field = |label: &'static str, control: AnyElement| {
            // `.popover-field`
            div()
                .v_flex()
                .gap(px(5.))
                .mt(px(10.))
                .text_color(palette.secondary)
                .child(label)
                .child(control)
        };
        div()
            .v_flex()
            .when(learned, |body| {
                body.child(a11y::text_node(
                    div()
                        .mb(px(4.))
                        .text_size(px(13.))
                        .font_weight(fonts::weight(650))
                        .text_color(palette.text),
                    format!("학습된 관심사 · 근거 {}건", interest.evidence_count),
                ))
                .when_some(interest.evidence_summary.clone(), |body, summary| {
                    body.child(a11y::text_node(div(), summary))
                })
            })
            .child(field(
                "이름",
                Input::new(&editor.name)
                    .small()
                    .aria_label("이름")
                    .into_any_element(),
            ))
            .child(field(
                "별칭",
                Input::new(&editor.aliases)
                    .small()
                    .aria_label("별칭")
                    .into_any_element(),
            ))
            .when(invalid, |body| {
                body.child(
                    a11y::alert("aliases-invalid", ALIASES_INVALID)
                        .pt(px(6.))
                        .text_color(palette.danger),
                )
            })
            .child(field(
                "우선순위",
                div()
                    .h_flex()
                    .child(segmented(
                        "interest-priority",
                        "우선순위",
                        &PRIORITIES,
                        Some(editor.priority),
                        false,
                        cx.listener(|this, priority: &u8, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.priority = *priority;
                                this.revision += 1;
                                cx.notify();
                            }
                        }),
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(field(
                "방향",
                div()
                    .h_flex()
                    .child(segmented(
                        "interest-polarity",
                        "관심 방향",
                        &POLARITIES,
                        Some(editor.polarity),
                        false,
                        cx.listener(|this, polarity: &&'static str, _, cx| {
                            if let Some(editor) = &mut this.editor {
                                editor.polarity = polarity;
                                this.revision += 1;
                                cx.notify();
                            }
                        }),
                        cx,
                    ))
                    .into_any_element(),
            ))
            .child(
                // `.popover-actions`
                div()
                    .h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .mt(px(10.))
                    .child(
                        Button::new("interest-save")
                            .primary()
                            .small()
                            .label(if learned {
                                "직접 입력으로 저장"
                            } else {
                                "저장"
                            })
                            .disabled(self.busy || blank || invalid)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.save_editor(window, cx)
                            })),
                    )
                    .child(
                        Button::new("interest-delete")
                            .ghost()
                            .small()
                            .label("삭제")
                            .text_color(palette.danger)
                            .accessibility_label(format!("{} 삭제", interest.name))
                            .disabled(self.busy)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.remove(id, window, cx)
                            })),
                    ),
            )
    }

    /// A "+ 추가" field (`.chip-input`): dashed, wider while focused.
    fn quick_add(
        &self,
        index: usize,
        row: &str,
        palette: &Palette,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let input = &self.quick[index].input;
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        div()
            .id(("quick-add", index))
            .role(Role::ListItem)
            .child(
                Input::new(input)
                    .small()
                    .aria_label(format!("{row} 주제 추가"))
                    .disabled(self.reset_pending)
                    .w(px(if focused { 160. } else { 96. }))
                    .min_h(px(26.))
                    .rounded(radius::PILL)
                    .text_size(px(12.))
                    .map(|field| {
                        if focused {
                            field.border_color(palette.accent).bg(palette.field)
                        } else {
                            field.border_color(palette.line_strong).border_dashed()
                        }
                    }),
            )
            .into_any_element()
    }

    fn interests_group(
        &self,
        data: &PersonalizationSnapshot,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Group {
        let picker = interest_picker::picker(
            &data.interests,
            &self.entering,
            cx.listener(|this, label: &&'static str, window, cx| {
                this.toggle_pick(label, window, cx)
            }),
            cx,
        );
        let mut group =
            Group::new("personalization-interests").row(chip_row("추천 주제", picker, palette));
        for (index, (polarity, row)) in DIRECTIONS.into_iter().enumerate() {
            let chips: Vec<_> = data
                .interests
                .iter()
                .filter(|interest| interest.origin == EXPLICIT && interest.polarity == polarity)
                .map(|interest| self.interest_chip(interest, row, palette, cx))
                .collect();
            let list = chip_list(row)
                .children(chips)
                .child(self.quick_add(index, row, palette, window, cx));
            group = group.row(chip_row(row, list, palette));
        }
        if !self.compact {
            let learned: Vec<_> = data
                .interests
                .iter()
                .filter(|interest| interest.origin == LEARNED)
                .map(|interest| self.interest_chip(interest, "학습된 관심사", palette, cx))
                .collect();
            let content = if learned.is_empty() {
                // `.chip-empty`
                a11y::text_node(
                    div()
                        .pt(px(3.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                    "아직 없음",
                )
                .into_any_element()
            } else {
                chip_list("학습된 관심사")
                    .children(learned)
                    .into_any_element()
            };
            group = group.row(chip_row("학습됨", content, palette));
        }
        group
    }

    fn learning_group(
        &self,
        data: &PersonalizationSnapshot,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Group {
        Group::new("personalization-learning")
            .row(
                Row::new("행동으로 배우기")
                    .hint(Hint::new("행동으로 배우기", LEARNING_HINT))
                    .control(
                        Switch::new("personalization-learning")
                            .checked(data.learning_enabled)
                            .disabled(self.busy)
                            .accessibility_label("관심사 학습")
                            .on_click(cx.listener(|this, checked: &bool, window, cx| {
                                this.write(Write::Learning(*checked), window, cx, |_, _, _, _| {});
                            })),
                    ),
            )
            .row(
                Row::new("개인화 초기화").control(
                    Button::new("personalization-reset")
                        .track_focus(&self.reset_focus)
                        .outline()
                        .small()
                        .label("초기화")
                        .text_color(palette.danger)
                        .accessibility_label("개인화 데이터 초기화")
                        .disabled(self.busy)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.reset(window, cx)),
                        ),
                ),
            )
    }
}

/// A `.chip-row`: the label in a 76 px column, then the chips wrapping.
fn chip_row(label: &'static str, content: impl IntoElement, palette: &Palette) -> Div {
    div()
        .h_flex()
        .items_start()
        .gap(px(10.))
        .px(px(14.))
        .py(px(10.))
        .child(
            a11y::label(label, label)
                .flex_none()
                .w(px(76.))
                .min_h(px(26.))
                .h_flex()
                .items_center()
                .text_size(px(13.))
                .font_weight(fonts::weight(500))
                .text_color(palette.text),
        )
        .child(div().flex_1().min_w_0().h_flex().child(content))
}

/// A `.chip-list`, named for screen readers.
fn chip_list(label: &str) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("chips-{label}")))
        .role(Role::List)
        .aria_label(label.to_owned())
        .flex_1()
        .min_w_0()
        .h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
}

impl Render for PersonalizationPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.chip_focus.prune(window);
        let palette = *theme::palette(cx);
        if let Some(data) = &self.data {
            let rows = Picks::new(&data.interests).rows();
            self.entering
                .update(rows.into_iter().map(|row| row.node.label));
        }
        let body = match self.data.clone() {
            Some(data) => div()
                .v_flex()
                .section("personalization-profile-title", group_title("프로필", None))
                .section("personalization-profile", self.profile_group(&palette, cx))
                .section(
                    "personalization-interests-title",
                    group_heading(
                        "관심 분야",
                        Some(Hint::new("관심 분야", INTERESTS_HINT)),
                        Some(&self.interests_heading),
                    ),
                )
                .section(
                    "personalization-interests",
                    self.interests_group(&data, &palette, window, cx),
                )
                .when(!self.compact, |body| {
                    body.section(
                        "personalization-learning",
                        div()
                            .mt(px(14.))
                            .child(self.learning_group(&data, &palette, cx)),
                    )
                })
                .into_any_element(),
            // `.loading`
            None if self.loading => div()
                .child(
                    a11y::live_status("personalization-loading", LOADING)
                        .pb(px(25.))
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
                .into_any_element(),
            None => div()
                .child(
                    Button::new("personalization-retry")
                        .link()
                        .role(Role::Button)
                        .label("다시 시도")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.load(window, cx);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        };
        div()
            .v_flex()
            // `.archive-error` (`role="alert"`)
            .when_some(self.error.clone(), |pane, error| {
                pane.section(
                    "personalization-error",
                    a11y::alert("personalization-error", error)
                        .py(px(10.))
                        .text_size(px(12.))
                        .line_height(relative(1.8))
                        .text_color(palette.danger),
                )
            })
            .when(self.reset_pending, |pane| {
                pane.section(
                    "personalization-status",
                    a11y::live_status("personalization-status", RESETTING)
                        .text_size(px(12.))
                        .text_color(palette.secondary),
                )
            })
            .section("personalization-body", body)
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`, which brings GPUI's `test` attribute.
    use super::{
        aliases_invalid, chip_name, clears_quick_add, closes_editor, confirm_failed,
        delete_warning, parse_aliases, same_profile, within, PersonalInterest,
        PersonalizationProfile, DIRECTIONS, POLARITIES, PRIORITIES, PROFILE_FIELDS, RESET_WARNING,
    };

    fn interest(name: &str, origin: &str) -> PersonalInterest {
        PersonalInterest {
            id: 1,
            name: name.into(),
            aliases: Vec::new(),
            priority: 3,
            polarity: "positive".into(),
            origin: origin.into(),
            evidence_count: 2,
            evidence_summary: None,
            updated_at: "2026-10-27".into(),
        }
    }

    #[test]
    fn aliases_split_on_commas_semicolons_and_line_breaks() {
        assert_eq!(
            parse_aliases(" AI, 인공지능，머신러닝 ;딥러닝；LLM\n 데이터 ,, ; "),
            ["AI", "인공지능", "머신러닝", "딥러닝", "LLM", "데이터"]
        );
        assert!(parse_aliases("  ,  ").is_empty());
    }

    #[test]
    fn at_most_twelve_aliases_of_eighty_characters() {
        let list = |count: usize| (0..count).map(|i| format!("별칭{i}")).collect::<Vec<_>>();
        assert!(!aliases_invalid(&list(12)));
        assert!(aliases_invalid(&list(13)));
        // Characters, not bytes: 80 Hangul syllables fit, 81 do not.
        assert!(!aliases_invalid(&["가".repeat(80)]));
        assert!(aliases_invalid(&["가".repeat(81)]));
        assert!(aliases_invalid(&parse_aliases(&"a,".repeat(13))));
    }

    #[test]
    fn field_limits_count_utf16_units_as_maxlength_does() {
        assert!(within(&"가".repeat(80), 80));
        assert!(!within(&"가".repeat(81), 80));
        // An emoji is two units.
        assert!(!within(&"😀".repeat(41), 80));
        let limits: Vec<_> = PROFILE_FIELDS.iter().map(|field| field.2).collect();
        assert_eq!(limits, [100, 100, 60]);
    }

    #[test]
    fn delete_and_reset_ask_with_the_webview_texts() {
        assert_eq!(
            delete_warning(&interest("장학금", "explicit")),
            "관심사 '장학금'을(를) 삭제할까요? 추천에 더 이상 쓰지 않습니다. 보관한 공지는 남습니다."
        );
        assert_eq!(
            delete_warning(&interest("해커톤", "learned")),
            "학습된 관심사 '해커톤'을(를) 삭제할까요?\n\n지난 기록만으로는 다시 생기지 않습니다. 보관한 공지와 피드백은 남습니다."
        );
        assert_eq!(
            RESET_WARNING,
            "개인화 프로필, 관심사, 학습된 기억, 공지별 피드백을 모두 지울까요? 되돌릴 수 없습니다.\n\n보관한 공지, 읽음·저장 상태, 공지 분류는 남습니다."
        );
        let failed = confirm_failed("channel closed", "삭제하지");
        assert!(failed.ends_with(" 확인 창을 열지 못해 삭제하지 않았습니다."));
        assert!(confirm_failed("x", "초기화하지")
            .ends_with(" 확인 창을 열지 못해 초기화하지 않았습니다."));
    }

    #[test]
    fn chips_are_named_for_their_row() {
        assert_eq!(
            chip_name(&interest("장학금", "explicit"), "관심"),
            "장학금 관심 수정"
        );
        assert_eq!(
            chip_name(&interest("장학금", "explicit"), "관심 없음"),
            "장학금 관심 없음 수정"
        );
        assert_eq!(
            chip_name(&interest("해커톤", "learned"), "학습된 관심사"),
            "해커톤 학습된 관심사 수정"
        );
    }

    #[test]
    fn a_quick_add_clears_only_what_was_submitted() {
        assert!(clears_quick_add(" 장학금 ", "장학금"));
        assert!(!clears_quick_add("장학금 공모", "장학금"));
        assert!(!clears_quick_add("", "장학금"));
    }

    #[test]
    fn only_an_untouched_editor_closes_after_its_save() {
        assert!(closes_editor(4, 4));
        assert!(!closes_editor(4, 5));
    }

    #[test]
    fn the_profile_refills_only_when_unchanged_since_the_save() {
        let profile = |level: &str| PersonalizationProfile {
            university: "서강대학교".into(),
            department: "컴퓨터공학과".into(),
            study_level: level.into(),
        };
        assert!(same_profile(&profile("학부 3학년"), &profile("학부 3학년")));
        assert!(!same_profile(
            &profile("학부 3학년"),
            &profile("학부 4학년")
        ));
    }

    #[test]
    fn choices_match_the_stored_values() {
        assert_eq!(
            DIRECTIONS,
            [("positive", "관심"), ("negative", "관심 없음")]
        );
        let priorities: Vec<_> = PRIORITIES.iter().map(|s| (s.value, s.label)).collect();
        assert_eq!(
            priorities,
            [(1, "1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")]
        );
        let polarities: Vec<_> = POLARITIES.iter().map(|s| (s.value, s.label)).collect();
        assert_eq!(
            polarities,
            [("positive", "관심"), ("negative", "관심 없음")]
        );
    }
}
