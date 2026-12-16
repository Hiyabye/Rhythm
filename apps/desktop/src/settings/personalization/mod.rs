//! 개인화 (#351) includes 프로필, 관심 분야 (the 추천 주제 picker in
//! `interest_picker.rs`, the 관심 and 관심 없음 chips with their quick-add
//! fields, and 학습됨), 행동으로 배우기 and 개인화 초기화. A
//! [`PersonalizationPane`] loads on its own.
//! `compact` (the setup flow's) shows only the profile and the explicit
//! interests.
//!
//! Every write returns the whole snapshot; the save notice goes to the
//! window ([`PaneEvent::Notice`]).

use super::{
    enter_guard::{EnterGuard, Step},
    interest_picker::{self, Entering, Picks, Toggle},
};
use crate::{a11y, backend::Backend, dialog, reader::archive_error};
use gpui_kit::{
    component::input::{InputEvent, InputState},
    *,
};
use model::{
    aliases_invalid, clears_quick_add, closes_editor, confirm_failed, delete_warning,
    interest_input, parse_aliases, same_profile, within, ALIAS_PLACEHOLDER, DEFAULT_PRIORITY,
    DIRECTIONS, MAX_ALIAS_FIELD, MAX_TERM, NEGATIVE, POSITIVE, PROFILE_FIELDS, RESET_DETAIL,
    RESET_QUESTION, SAVED,
};
use rhythm_core::storage::personalization::{
    PersonalInterest, PersonalInterestInput, PersonalizationProfile, PersonalizationSnapshot,
};

mod model;
#[cfg(test)]
mod tests;
mod view;

pub(crate) enum PaneEvent {
    /// The window's save notice: a finished write, or `None` when a new one
    /// starts.
    Notice(Option<SharedString>),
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

    /// Enter in a "+ 추가" field.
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

    /// The editor's 저장.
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
                    // Focus goes back to its chip, unless the user has moved
                    // on.
                    if this.may_refocus(&from, window, cx) {
                        let chip = this.chip_focus.get(id, cx);
                        a11y::focus(&chip, window, cx);
                    }
                }
            },
        );
    }

    /// The editor's 삭제, after the confirmation.
    fn remove(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(interest) = self.interest(id) else {
            return;
        };
        let (question, detail) = delete_warning(interest);
        let answer = dialog::confirm_with_error(
            &question,
            detail,
            "삭제",
            dialog::Kind::Destructive,
            window,
            cx,
        );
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

    /// After the confirmation, the reset; then the
    /// drafts clear, the editor closes and the profile fields refill.
    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialog::confirm_with_error(
            RESET_QUESTION,
            RESET_DETAIL,
            "초기화",
            dialog::Kind::Destructive,
            window,
            cx,
        );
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
}
