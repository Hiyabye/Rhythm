//! AI 에이전트 연결 (#585), shown while the `cli` extension is on: the
//! command an agent runs, how the PATH command stands and this install's
//! full command with a copy button, then whether each agent's skill was
//! linked (`cli::skill`). Paths sit in the row's ⓘ; the rows show only their
//! state (#742 B20). Whether the PATH command's folder is on the terminal's
//! PATH is not claimed (`cli::path_command`).

use super::widgets::{group_title, Group, Hint, Row};
use crate::{
    a11y,
    cli::{
        path_command::{State, Status},
        skill::Skill,
    },
    window::MainWindow,
};
use gpui_kit::{
    base::Disableable as _,
    component::{button::Button, Sizable as _, StyledExt as _},
    *,
};

/// Feedback after the full command is copied.
pub(crate) const COPIED: &str = "전체 명령을 복사했습니다.";

/// The pane's one explanation, on the first group's title.
const NOTE: &str = "에이전트는 이 명령으로 할 일, 공지, 일정, 관심사, 메일을 읽기만 합니다. \
Rhythm에서 아무것도 바꾸거나 내보내지 않습니다. Codex에서는 질문에 \"Rhythm\"을 넣어 주세요.";

/// The titles of the pane's two groups.
const COMMANDS: &str = "명령";
const SKILLS: &str = "에이전트 스킬";

/// A skill row's detail line, and whether it reports a problem.
pub(crate) fn skill_detail(skill: &Skill) -> (String, bool) {
    let file = skill
        .file
        .as_ref()
        .map(|file| file.display().to_string())
        .unwrap_or_default();
    match &skill.state {
        State::Installed => ("연결됨".into(), false),
        State::NoAgent => ("설치되지 않음".into(), false),
        State::Taken => (
            format!("{file}에 Rhythm이 만들지 않은 파일이 있어 그대로 두었습니다."),
            true,
        ),
        State::Failed(error) => (format!("스킬을 두지 못했습니다: {error}"), true),
        // A sync for the off state; the pane is hidden then.
        State::Removed => ("스킬을 확인하는 중입니다…".into(), false),
    }
}

/// A skill row's ⓘ: where its file sits, with the state's short reason.
fn skill_hint(skill: &Skill) -> Option<Hint> {
    let file = skill.file.as_ref()?.display().to_string();
    let text: String = match &skill.state {
        State::Installed => "에이전트가 읽는 스킬 파일입니다.".into(),
        State::NoAgent => "이 에이전트의 폴더가 없어 두지 않았습니다.".into(),
        State::Taken => "Rhythm이 만들지 않은 파일이 있어 그대로 두었습니다.".into(),
        State::Failed(_) => "스킬을 두지 못했습니다.".into(),
        State::Removed => "스킬을 확인하는 중입니다…".into(),
    };
    Some(Hint::new(skill.agent, text).code(file))
}

/// The PATH command row's detail line, and whether it reports a problem.
pub(crate) fn command_detail(status: Option<&Status>) -> (String, bool) {
    let Some(status) = status else {
        return ("명령을 확인하는 중입니다…".into(), false);
    };
    let launcher = status
        .launcher
        .as_ref()
        .map(|launcher| launcher.display().to_string())
        .unwrap_or_default();
    match &status.state {
        State::Installed => ("설치됨".into(), false),
        State::Taken => (
            format!(
                "{launcher}에 Rhythm이 만들지 않은 파일이 있어 그대로 두었습니다. 아래 전체 명령을 쓰세요."
            ),
            true,
        ),
        State::Failed(error) => (
            format!("명령을 설치하지 못했습니다: {error} 아래 전체 명령을 쓰세요."),
            true,
        ),
        // A sync for the off state, where the pane is hidden; skills only.
        State::Removed | State::NoAgent => ("명령을 확인하는 중입니다…".into(), false),
    }
}

/// The command row's ⓘ: where the launcher sits, with the state's short
/// reason (whether the folder is on the terminal's PATH stays unclaimed).
fn command_hint(status: Option<&Status>) -> Option<Hint> {
    let status = status?;
    let launcher = status.launcher.as_ref()?.display().to_string();
    let label = format!("{} 명령", status.name);
    let text: String = match &status.state {
        State::Installed if cfg!(windows) => format!(
            "PATH에 추가했습니다. 새로 여는 터미널부터 {} today처럼 쓸 수 있습니다.",
            status.name
        ),
        State::Installed => "이 폴더가 PATH에 없으면 아래 전체 명령을 쓰세요.".into(),
        State::Taken => "Rhythm이 만들지 않은 파일이 있어 그대로 두었습니다.".into(),
        State::Failed(error) => format!("명령을 설치하지 못했습니다: {error}"),
        State::Removed | State::NoAgent => "명령을 확인하는 중입니다…".into(),
    };
    Some(Hint::new(label, text).code(launcher))
}

impl MainWindow {
    pub(crate) fn agent(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.cli_command.as_ref();
        let name = status.map_or("rhythm", |status| status.name.as_str());
        let (detail, problem) = command_detail(status);
        let label = format!("{name} 명령");
        let mut command = Row::new(label);
        if let Some(hint) = command_hint(status) {
            command = command.hint(hint);
        }
        let command = if problem {
            command.error_detail(detail)
        } else {
            command.detail(detail)
        };
        let direct = status.and_then(|status| status.direct.clone());
        let full = match direct.clone() {
            Some(command) => Row::new("전체 명령").mono_detail(command),
            None => Row::new("전체 명령").detail("확인하는 중입니다…"),
        }
        .control(
            Button::new("cli-copy")
                .small()
                .label("복사")
                .accessibility_label("전체 명령 복사")
                .disabled(direct.is_none())
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if let Some(direct) = &direct {
                        cx.write_to_clipboard(ClipboardItem::new_string(direct.clone()));
                        this.announce(COPIED, cx);
                    }
                })),
        );
        let skills: Vec<Row> = match status {
            Some(status) => status
                .skills
                .iter()
                .map(|skill| {
                    let (detail, problem) = skill_detail(skill);
                    let mut row = Row::new(skill.agent);
                    if let Some(hint) = skill_hint(skill) {
                        row = row.hint(hint);
                    }
                    if problem {
                        row.error_detail(detail)
                    } else {
                        row.detail(detail)
                    }
                })
                .collect(),
            None => vec![Row::new("스킬").detail("스킬을 확인하는 중입니다…")],
        };
        div()
            .v_flex()
            .child(group_title(COMMANDS, Some(Hint::new(COMMANDS, NOTE))))
            .child(a11y::reveal(
                "agent-command",
                Group::new("agent-command").row(command).row(full),
            ))
            .child(group_title(SKILLS, None))
            .child(a11y::reveal(
                "agent-skill",
                Group::new("agent-skill").rows(skills),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::{command_detail, command_hint, skill_detail, skill_hint, State, Status, NOTE};
    use crate::cli::skill::Skill;
    use std::path::PathBuf;

    fn status(state: State) -> Status {
        Status {
            state,
            name: "rhythm".into(),
            launcher: Some(PathBuf::from("/home/a/.local/bin/rhythm")),
            direct: Some("'/opt/Rhythm.AppImage' cli".into()),
            skills: Vec::new(),
        }
    }

    /// The pane's one ⓘ says the read-only promise and how Codex reaches
    /// Rhythm, without a command reference (the skill teaches the agent the
    /// commands; its test parses `cli/skill.rs`'s table).
    #[test]
    fn the_group_hint_carries_the_read_only_promise_without_a_command_list() {
        assert!(NOTE.contains("읽기만 합니다"));
        assert!(NOTE.contains("아무것도 바꾸거나 내보내지 않습니다"));
        assert!(NOTE.contains("\"Rhythm\""));
        assert!(!NOTE.contains("today"), "{NOTE}");
        assert!(!NOTE.contains("tasks"), "{NOTE}");
        assert!(!NOTE.contains("--from"), "{NOTE}");
    }

    #[test]
    fn problems_are_reported_and_point_to_the_full_command() {
        assert_eq!(
            command_detail(None),
            ("명령을 확인하는 중입니다…".into(), false)
        );
        assert_eq!(
            command_detail(Some(&status(State::Installed))),
            ("설치됨".into(), false)
        );
        // The path is in the row's ⓘ, not its state line.
        let installed = status(State::Installed);
        assert!(command_hint(Some(&installed)).is_some());
        for state in [State::Taken, State::Failed("권한이 없습니다.".into())] {
            let (detail, problem) = command_detail(Some(&status(state)));
            assert!(problem);
            assert!(detail.ends_with("아래 전체 명령을 쓰세요."), "{detail}");
        }
    }

    #[test]
    fn skill_rows_say_whether_each_agent_is_connected_or_why_not() {
        let skill = |state| Skill {
            agent: "Codex",
            file: Some(PathBuf::from("/home/a/.codex/skills/rhythm/SKILL.md")),
            state,
        };
        assert_eq!(
            skill_detail(&skill(State::Installed)),
            ("연결됨".into(), false)
        );
        assert_eq!(
            skill_detail(&skill(State::NoAgent)),
            ("설치되지 않음".into(), false)
        );
        let taken = skill_detail(&skill(State::Taken));
        assert!(taken.1);
        assert!(taken.0.contains("그대로 두었습니다."), "{}", taken.0);
        assert!(skill_hint(&skill(State::Installed)).is_some());
        for state in [State::Taken, State::Failed("권한이 없습니다.".into())] {
            assert!(skill_detail(&skill(state)).1);
        }
    }
}
