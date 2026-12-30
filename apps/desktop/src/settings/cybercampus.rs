//! The eClass login form under the Cybercampus board tiles.

use super::{
    boards::SourcesPane,
    enter_guard::{EnterGuard, Step},
    password_paste,
    widgets::{detail, Group, Hint, Row},
};
use crate::states::error_line;
use crate::{a11y::RevealExt as _, backend::Backend, reader::archive_error, theme};
use gpui_kit::{
    base::Disableable as _,
    component::{
        button::{Button, ButtonVariants as _},
        input::{Input, InputContentType, InputEvent, InputState},
        Sizable as _, StyledExt as _,
    },
    prelude::FluentBuilder as _,
    *,
};
use rhythm_core::archive::cybercampus::Status;

const TITLE: &str = "사이버캠퍼스 로그인";
const HINT: &str = "학번과 SAINT 비밀번호로 이번 학기 강좌의 공지와 과제·마감을 가져옵니다. 비밀번호는 운영체제 보안 저장소에만 저장하고 백업에는 넣지 않습니다. 제출이나 게시는 하지 않지만, 받은 공지는 사이버캠퍼스에 읽은 것으로 기록됩니다.";
const HANGUL_ERROR: &str = "비밀번호에 한글이 들어 있습니다. 영문 입력으로 바꿔 입력해 주세요.";
const SAVED: &str = "로그인 정보를 저장했습니다. 지금 받기를 누르면 강의 공지를 가져옵니다.";
const FORGOTTEN: &str = "로그인 정보를 삭제했습니다. 받은 공지와 과제는 남습니다.";

fn saved_id(status: Option<&Status>) -> Option<&str> {
    status?.id.as_deref().filter(|id| !id.is_empty())
}

fn status_detail(status: Option<&Status>) -> Option<(String, bool)> {
    let status = status?;
    if status.rejected {
        return Some((
            "사이버캠퍼스가 로그인을 거부했습니다. 비밀번호를 확인하고 다시 저장해 주세요.".into(),
            true,
        ));
    }
    let text = match saved_id(Some(status)) {
        Some(id) if !status.courses.is_empty() => {
            format!("{id} 계정 저장됨 · 강좌 {}개", status.courses.len())
        }
        Some(id) => format!("{id} 계정 저장됨"),
        None => "저장된 로그인 없음".into(),
    };
    Some((text, false))
}

/// The synced courses, only while a login is saved: an earlier login's
/// courses stay stored after it is deleted, and listed under "저장된 로그인
/// 없음" they read as a contradiction.
fn course_names(status: Option<&Status>) -> Option<String> {
    let status = status.filter(|status| saved_id(Some(status)).is_some())?;
    (!status.courses.is_empty()).then(|| {
        status
            .courses
            .iter()
            .map(|course| course.name.as_str())
            .collect::<Vec<_>>()
            .join(" · ")
    })
}

fn save_label(busy: bool, saved: bool) -> &'static str {
    if busy {
        "확인하는 중…"
    } else if saved {
        "다시 저장"
    } else {
        "확인 후 저장"
    }
}

fn contains_hangul(mut chars: impl Iterator<Item = char>) -> bool {
    chars.any(|ch| {
        matches!(
            ch,
            '\u{1100}'..='\u{11ff}'
                | '\u{3130}'..='\u{318f}'
                | '\u{a960}'..='\u{a97f}'
                | '\u{ac00}'..='\u{d7a3}'
                | '\u{d7b0}'..='\u{d7ff}'
        )
    })
}

struct Validity {
    hangul: bool,
    submittable: bool,
}

fn validity(busy: bool, locked: bool, id: &str, password: impl Iterator<Item = char>) -> Validity {
    let mut password = password.peekable();
    let nonempty = password.peek().is_some();
    let hangul = contains_hangul(password);
    Validity {
        hangul,
        submittable: !busy && !locked && !id.trim().is_empty() && nonempty && !hangul,
    }
}

pub(super) struct LoginEvent {
    pub(super) notice: Option<SharedString>,
    /// A successful save subscribes 강의 공지 again (#742 D6), so the
    /// board manager rereads its boards and the sidebar.
    pub(super) saved: bool,
}

impl EventEmitter<LoginEvent> for LoginForm {}

/// The app owns the mutation gate across settings and setup form mounts.
#[derive(Clone, Copy, Default)]
pub(super) struct LoginMutation {
    pending: bool,
    generation: u64,
}

impl Global for LoginMutation {}

impl LoginMutation {
    fn current(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }

    pub(super) fn pending(cx: &App) -> bool {
        Self::current(cx).pending
    }

    fn begin(&mut self) {
        self.pending = true;
        self.generation += 1;
    }

    fn settle(&mut self) {
        self.pending = false;
    }

    /// A read starts only while idle and keeps this value to check its result.
    fn status_generation(self) -> Option<u64> {
        (!self.pending).then_some(self.generation)
    }
}

pub(super) struct LoginForm {
    sources: WeakEntity<SourcesPane>,
    id: Entity<InputState>,
    password: Entity<InputState>,
    enter: [EnterGuard; 2],
    status: Option<Status>,
    mutation_error: Option<SharedString>,
    read_error: Option<SharedString>,
    _subscriptions: [Subscription; 5],
}

impl LoginForm {
    /// What the password field holds: a masked field exposes no value to
    /// the accessibility tree, so the view tests read it here.
    #[cfg(test)]
    pub(super) fn password_for_test(&self, cx: &App) -> String {
        self.password.read(cx).text().to_string()
    }

    pub(super) fn new(
        sources: &Entity<SourcesPane>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = cx.new(|cx| InputState::new(window, cx).placeholder("학번"));
        let password = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("비밀번호")
                .masked(true)
        });
        let inputs = [&id, &password];
        let [id_events, password_events] = [0, 1].map(|index| {
            cx.subscribe_in(
                inputs[index],
                window,
                move |this, _, event: &InputEvent, window, cx| match this.enter[index].event(event)
                {
                    Step::AwaitFrame => {
                        let form = cx.entity().downgrade();
                        window.on_next_frame(move |_, cx| {
                            let _ = form.update(cx, |this, _| this.enter[index].frame());
                        });
                        cx.notify();
                    }
                    Step::Submit => this.save(window, cx),
                    Step::Redraw | Step::Nothing => {}
                },
            )
        });
        // Marked text notifies the input without emitting Change.
        let password_changed = cx.observe(&password, |_, _, cx| cx.notify());
        let mut this = Self {
            sources: sources.downgrade(),
            id,
            password,
            enter: Default::default(),
            status: None,
            mutation_error: None,
            read_error: None,
            _subscriptions: [
                id_events,
                password_events,
                password_changed,
                cx.observe(sources, |_, _, cx| cx.notify()),
                cx.observe_global::<LoginMutation>(|this, cx| {
                    this.load(cx);
                    cx.notify();
                }),
            ],
        };
        this.load(cx);
        this
    }

    /// Whether a login is saved, as last read; false until the first read.
    pub(super) fn saved(&self) -> bool {
        saved_id(self.status.as_ref()).is_some()
    }

    fn locked(&self, cx: &App) -> bool {
        self.sources
            .upgrade()
            .is_none_or(|sources| sources.read(cx).locked(cx))
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(request) = LoginMutation::current(cx).status_generation() else {
            return;
        };
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.cybercampus().status().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if LoginMutation::current(cx).status_generation() != Some(request) {
                    return;
                }
                this.read_error = match result {
                    Ok(status) => {
                        this.status = Some(status);
                        None
                    }
                    Err(reason) => Some(archive_error(&reason).into()),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn begin(&mut self, cx: &mut Context<Self>) {
        cx.default_global::<LoginMutation>().begin();
        self.mutation_error = None;
        self.read_error = None;
        cx.emit(LoginEvent {
            notice: None,
            saved: false,
        });
        cx.notify();
    }

    fn finish(
        &mut self,
        result: Result<Status, String>,
        notice: &'static str,
        saved: bool,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(status) => {
                self.status = Some(status);
                cx.emit(LoginEvent {
                    notice: Some(notice.into()),
                    saved,
                });
            }
            Err(reason) => self.mutation_error = Some(archive_error(&reason).into()),
        }
        cx.notify();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.id.read(cx).value();
        let password = self.password.read(cx).text();
        if !validity(
            LoginMutation::pending(cx),
            self.locked(cx),
            &id,
            password.chars(),
        )
        .submittable
        {
            return;
        }
        let password = password.to_string();
        self.password
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.begin(cx);
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.cybercampus().save_login(id.trim(), &password).await });
        let window = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            cx.update(|cx| {
                cx.global_mut::<LoginMutation>().settle();
                let _ = window.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |this, cx| {
                        if result.is_ok() {
                            this.id
                                .update(cx, |field, cx| field.set_value("", window, cx));
                        }
                        this.finish(result, SAVED, true, cx);
                    });
                });
            });
        })
        .detach();
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        if LoginMutation::pending(cx) || self.locked(cx) || saved_id(self.status.as_ref()).is_none()
        {
            return;
        }
        self.begin(cx);
        let task = cx
            .global::<Backend>()
            .run(|app| async move { app.cybercampus().forget_login().await });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            cx.update(|cx| {
                cx.global_mut::<LoginMutation>().settle();
                let _ = this.update(cx, |this, cx| this.finish(result, FORGOTTEN, false, cx));
            });
        })
        .detach();
    }
}

impl Render for LoginForm {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = *theme::palette(cx);
        let locked = self.locked(cx);
        let busy = LoginMutation::pending(cx);
        let disabled = locked || busy;
        let validity = validity(
            busy,
            locked,
            &self.id.read(cx).value(),
            self.password.read(cx).text().chars(),
        );
        let saved = self.saved();
        let fields = div()
            .h_flex()
            .items_center()
            .gap(px(8.))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.id)
                        .small()
                        .w_full()
                        .content_type(InputContentType::Username)
                        .aria_label("사이버캠퍼스 아이디(학번)")
                        .disabled(disabled),
                ),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.password)
                        .small()
                        .w_full()
                        .content_type(InputContentType::Password)
                        .aria_label("사이버캠퍼스 비밀번호")
                        .disabled(disabled)
                        .on_paste(password_paste::without_line_breaks(&self.password)),
                ),
            )
            .child(
                Button::new("cybercampus-save")
                    .outline()
                    .small()
                    .label(save_label(busy, saved))
                    .loading(busy)
                    .disabled(!validity.submittable)
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx)),
                    ),
            );
        let row = Row::new(TITLE)
            .hint(Hint::new(TITLE, HINT))
            .stacked()
            .when_some(
                status_detail(self.status.as_ref()),
                |row, (text, rejected)| {
                    if rejected {
                        row.error_detail(text)
                    } else {
                        row.detail(text)
                    }
                },
            )
            .control(fields)
            .when(validity.hangul, |row| {
                row.control(error_line("cybercampus-hangul", HANGUL_ERROR, None, &palette).py_0())
            })
            .when(saved, |row| {
                row.control(
                    div().h_flex().child(
                        Button::new("cybercampus-forget")
                            .link()
                            .role(Role::Button)
                            .label("저장된 로그인 정보 삭제")
                            .disabled(disabled)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.forget(cx))),
                    ),
                )
            })
            .when_some(course_names(self.status.as_ref()), |row, names| {
                row.control(detail(names.into(), false, &palette))
            });
        div()
            .id("cybercampus-login")
            .role(Role::Group)
            .aria_label(TITLE)
            .section(
                "cybercampus-login",
                Group::new("cybercampus-login").row(row).when_some(
                    self.mutation_error.as_ref().or(self.read_error.as_ref()),
                    |group, error| {
                        group.row(
                            error_line("cybercampus-error", error.clone(), None, &palette)
                                .px(px(14.)),
                        )
                    },
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        contains_hangul, course_names, save_label, status_detail, validity, LoginMutation, Status,
    };
    use rhythm_core::storage::cybercampus::CybercampusCourse;

    #[test]
    fn a_remounted_form_waits_for_the_mutation_and_then_reads_a_new_generation() {
        let mut mutation = LoginMutation::default();
        let old_read = mutation.status_generation().unwrap();

        mutation.begin();
        let remounted = mutation;
        assert!(remounted.pending);
        assert_eq!(remounted.status_generation(), None);

        mutation.settle();
        assert!(!mutation.pending);
        let reread = mutation.status_generation().unwrap();
        assert_ne!(reread, old_read);

        mutation.begin();
        mutation.settle();
        assert_ne!(mutation.status_generation(), Some(reread));
    }

    #[test]
    fn detail_follows_the_login_and_course_status() {
        assert_eq!(status_detail(None), None);
        let mut status = Status {
            id: None,
            rejected: false,
            courses: vec![],
        };
        assert_eq!(
            status_detail(Some(&status)),
            Some(("저장된 로그인 없음".into(), false))
        );
        status.id = Some("20260001".into());
        assert_eq!(
            status_detail(Some(&status)),
            Some(("20260001 계정 저장됨".into(), false))
        );
        status.courses.push(CybercampusCourse {
            course_key: "course-1".into(),
            name: "자료구조".into(),
            year: 2026,
            term: "2".into(),
            assistant: false,
            unread: 0,
        });
        assert_eq!(
            status_detail(Some(&status)),
            Some(("20260001 계정 저장됨 · 강좌 1개".into(), false))
        );
        status.rejected = true;
        assert_eq!(
            status_detail(Some(&status)),
            Some((
                "사이버캠퍼스가 로그인을 거부했습니다. 비밀번호를 확인하고 다시 저장해 주세요."
                    .into(),
                true,
            ))
        );
    }

    #[test]
    fn courses_are_listed_only_while_a_login_is_saved() {
        let course = |name: &str| CybercampusCourse {
            course_key: name.into(),
            name: name.into(),
            year: 2026,
            term: "2".into(),
            assistant: false,
            unread: 0,
        };
        let mut status = Status {
            id: None,
            rejected: false,
            courses: vec![course("자료구조"), course("운영체제")],
        };
        assert_eq!(course_names(None), None);
        assert_eq!(course_names(Some(&status)), None);
        status.id = Some(String::new());
        assert_eq!(course_names(Some(&status)), None);
        status.id = Some("20260001".into());
        assert_eq!(
            course_names(Some(&status)).as_deref(),
            Some("자료구조 · 운영체제")
        );
        status.courses.clear();
        assert_eq!(course_names(Some(&status)), None);
    }

    #[test]
    fn button_labels_follow_busy_and_saved_state() {
        assert_eq!(save_label(false, false), "확인 후 저장");
        assert_eq!(save_label(false, true), "다시 저장");
        assert_eq!(save_label(true, false), "확인하는 중…");
        assert_eq!(save_label(true, true), "확인하는 중…");
    }

    #[test]
    fn only_unlocked_complete_forms_without_hangul_submit() {
        let can_submit = |busy, locked, id, password: &str| {
            validity(busy, locked, id, password.chars()).submittable
        };
        assert!(can_submit(false, false, " 20260001 ", "abc!@#123"));
        assert!(can_submit(false, false, "1", " "));
        assert!(!can_submit(true, false, "1", "abc"));
        assert!(!can_submit(false, true, "1", "abc"));
        assert!(!can_submit(false, false, "", "abc"));
        assert!(!can_submit(false, false, " \t", "abc"));
        assert!(!can_submit(false, false, "1", ""));
        for password in ["한글", "ㅎ", "abc한!123"] {
            let state = validity(false, false, "1", password.chars());
            assert!(state.hangul);
            assert!(!state.submittable);
        }
    }

    #[test]
    fn hangul_detection_includes_both_edges_of_each_requested_range() {
        for (start, end) in [
            (0x1100, 0x11ff),
            (0x3130, 0x318f),
            (0xa960, 0xa97f),
            (0xac00, 0xd7a3),
            (0xd7b0, 0xd7ff),
        ] {
            let has_hangul = |code| contains_hangul(char::from_u32(code).into_iter());
            assert!(has_hangul(start));
            assert!(has_hangul(end));
            assert!(!has_hangul(start - 1));
            if char::from_u32(end + 1).is_some() {
                assert!(!has_hangul(end + 1));
            }
        }
    }
}
