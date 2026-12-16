//! AI 에이전트 연결 (#585), shown while the `cli` extension is on: the
//! command an agent runs, how the PATH command stands and this install's
//! full command with a copy button, then where the agent skill went for each
//! agent (`cli::skill`). Whether the PATH command's folder is on the
//! terminal's PATH is not claimed (`cli::path_command`).

use super::widgets::{group_title, Group, Row};
use crate::states::footnote;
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

const NOTE: &str =
    "AI 에이전트는 이 명령으로 이 기기의 할 일, 공지, 일정, 관심사, 메일을 JSON으로 \
읽습니다. Rhythm에서 아무것도 바꾸거나 내보내지 않습니다. 쓸 수 있는 명령: today, tasks, \
calendar --from 날짜 --to 날짜, notices, notice 번호, interests, meals, mails, mail 번호.";

/// The title of the skill rows' group.
const SKILLS: &str = "에이전트 스킬";

/// What the skill rows add to [`NOTE`], for the command `name`.
fn skill_note(name: &str) -> String {
    format!(
        "스킬은 에이전트에게 이 명령을 쓰는 법을 알려 줍니다. Codex에서는 \"Rhythm에서 이번 주 마감 \
알려 줘\"처럼 질문에 Rhythm을 넣어 주세요. Claude Code나 Codex를 나중에 설치했다면 Rhythm을 다시 \
실행하세요. 다른 에이전트에는 {name} skill이 출력하는 내용을 스킬로 넣으면 됩니다."
    )
}

/// A skill row's detail line, and whether it reports a problem.
pub(crate) fn skill_detail(skill: &Skill) -> (String, bool) {
    let file = skill
        .file
        .as_ref()
        .map(|file| file.display().to_string())
        .unwrap_or_default();
    match &skill.state {
        State::Installed => (format!("{file}에 두었습니다."), false),
        State::NoAgent => (
            format!("{}를 찾지 못해 두지 않았습니다.", skill.agent),
            false,
        ),
        State::Taken => (
            format!("{file}에 Rhythm이 만들지 않은 파일이 있어 그대로 두었습니다."),
            true,
        ),
        State::Failed(error) => (format!("스킬을 두지 못했습니다: {error}"), true),
        // A sync for the off state; the pane is hidden then.
        State::Removed => ("스킬을 확인하는 중입니다…".into(), false),
    }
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
        State::Installed if cfg!(windows) => (
            format!(
                "{launcher}에 두고 그 폴더를 PATH에 추가했습니다. 새로 여는 터미널부터 {} today처럼 쓸 수 있습니다.",
                status.name
            ),
            false,
        ),
        State::Installed => (
            format!(
                "{launcher}에 두었습니다. 이 폴더가 PATH에 없으면 아래 전체 명령을 쓰세요."
            ),
            false,
        ),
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

impl MainWindow {
    pub(crate) fn agent(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.cli_command.as_ref();
        let name = status.map_or("rhythm", |status| status.name.as_str());
        let (detail, problem) = command_detail(status);
        let command = Row::new(format!("{name} 명령"));
        let command = if problem {
            command.error_detail(detail)
        } else {
            command.detail(detail)
        };
        let direct = status.and_then(|status| status.direct.clone());
        let full = Row::new("전체 명령")
            .detail(
                direct
                    .clone()
                    .unwrap_or_else(|| "확인하는 중입니다…".into()),
            )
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
                    let row = Row::new(skill.agent);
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
            .child(a11y::reveal(
                "agent-command",
                Group::new("agent-command").row(command).row(full),
            ))
            .child(footnote(NOTE, crate::theme::palette(cx)))
            .child(group_title(SKILLS, None))
            .child(a11y::reveal(
                "agent-skill",
                Group::new("agent-skill").rows(skills),
            ))
            .child(footnote(skill_note(name), crate::theme::palette(cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::{command_detail, skill_detail, State, Status, NOTE};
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

    /// Every command of the CLI's usage text is in the note; `skill` is left
    /// to the skill rows' note.
    #[test]
    fn the_note_lists_every_command_of_the_cli() {
        let usage = crate::cli::USAGE
            .strip_prefix("쓸 수 있는 명령: ")
            .expect("usage prefix");
        let listed: Vec<&str> = NOTE
            .split_once("쓸 수 있는 명령: ")
            .expect("note prefix")
            .1
            .trim_end_matches('.')
            .split(", ")
            .filter_map(|entry| entry.split(' ').next())
            .collect();
        for command in usage
            .split(", ")
            .filter_map(|entry| entry.split(' ').next())
        {
            if command != "skill" {
                assert!(listed.contains(&command), "{command} is not in the note");
            }
        }
    }

    #[test]
    fn problems_are_reported_and_point_to_the_full_command() {
        assert!(!command_detail(None).1);
        let (installed, problem) = command_detail(Some(&status(State::Installed)));
        assert!(!problem);
        assert!(
            installed.starts_with("/home/a/.local/bin/rhythm에 두"),
            "{installed}"
        );
        for state in [State::Taken, State::Failed("권한이 없습니다.".into())] {
            let (detail, problem) = command_detail(Some(&status(state)));
            assert!(problem);
            assert!(detail.ends_with("아래 전체 명령을 쓰세요."), "{detail}");
        }
    }

    #[test]
    fn skill_rows_say_where_the_skill_went_or_why_not() {
        let skill = |state| Skill {
            agent: "Codex",
            file: Some(PathBuf::from("/home/a/.codex/skills/rhythm/SKILL.md")),
            state,
        };
        assert_eq!(
            skill_detail(&skill(State::Installed)),
            (
                "/home/a/.codex/skills/rhythm/SKILL.md에 두었습니다.".into(),
                false
            )
        );
        assert_eq!(
            skill_detail(&skill(State::NoAgent)),
            ("Codex를 찾지 못해 두지 않았습니다.".into(), false)
        );
        for state in [State::Taken, State::Failed("권한이 없습니다.".into())] {
            assert!(skill_detail(&skill(state)).1);
        }
    }
}
