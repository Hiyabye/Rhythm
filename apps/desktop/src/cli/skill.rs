//! The agent skill: a `SKILL.md` that tells Claude Code and Codex what the
//! agent CLI answers and how to call it, so they find Rhythm on their own.
//! It follows the `cli` switch with the PATH command (`path_command::sync`):
//! written while the extension is on (user decision, 2026-12-15: switching it
//! on is the consent), removed when it is off, and rewritten at every launch
//! so its fallback command follows a moved app.
//!
//! It goes only into the folder of an agent that is already there (`~/.claude`
//! or `~/.codex`), never creating one, as `skills/<command>/SKILL.md`, so a
//! validation build writes `rhythm-validation` and never touches the
//! production skill. Codex also reads `~/.agents/skills`; writing both would
//! list the skill twice, so Codex gets only `~/.codex/skills`, where its own
//! skill installer puts skills. `CLAUDE_CONFIG_DIR` and `CODEX_HOME` are not
//! read: a GUI app does not see the shell's environment. Only a file carrying
//! the launcher's marker is replaced or removed. `rhythm cli skill` prints the
//! same text without the marker, for an agent Rhythm does not install into.

use super::path_command::{found, marker, write, Found, State};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// The skill's text, with `{{name}}`, `{{marker}}` and `{{fallback}}` to fill.
const TEMPLATE: &str = include_str!("skill/SKILL.md");

/// The agents Rhythm installs the skill for: the name settings show, and the
/// agent's folder in the home folder.
const AGENTS: [(&str, &str); 2] = [("Claude Code", ".claude"), ("Codex", ".codex")];

/// One agent's skill after a sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Skill {
    pub(crate) agent: &'static str,
    /// The skill file, `None` without a home folder.
    pub(crate) file: Option<PathBuf>,
    pub(crate) state: State,
}

/// The skill for the command `name`, with this install's own command
/// `direct` as a fallback. `owned` adds the marker that lets Rhythm replace
/// or remove the file later.
pub(super) fn text(name: &str, direct: Option<&str>, owned: bool) -> String {
    let marker = if owned {
        format!("<!-- {} -->\n", marker())
    } else {
        String::new()
    };
    let fallback = direct
        .map(|direct| format!(" If `{name}` is not found, run `{direct} <command>` instead."))
        .unwrap_or_default();
    // A Windows checkout may give the template CRLF line ends; the skill
    // always has LF. The fallback last: a path never gets a placeholder
    // filled in.
    TEMPLATE
        .replace("\r\n", "\n")
        .replace("{{marker}}\n", &marker)
        .replace("{{name}}", name)
        .replace("{{fallback}}", &fallback)
}

/// The home folder the agents' folders are in. Tests use their own, where no
/// agent is installed, never the user's.
pub(super) fn home() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(super::path_command::test_folder().join("home"));
    }
    let home = PathBuf::from(std::env::var_os(if cfg!(windows) {
        "USERPROFILE"
    } else {
        "HOME"
    })?);
    home.is_absolute().then_some(home)
}

/// Writes the skill for every agent that has a folder in `home` when
/// `enabled`, otherwise removes Rhythm's own. Never fails: a problem is the
/// returned state.
pub(super) fn sync(
    home: Option<&Path>,
    name: &str,
    direct: Option<&str>,
    enabled: bool,
) -> Vec<Skill> {
    let contents = text(name, direct, true);
    AGENTS
        .iter()
        .map(|&(agent, folder)| {
            let Some(home) = home else {
                return Skill {
                    agent,
                    file: None,
                    state: State::Failed("홈 폴더를 찾지 못했습니다.".into()),
                };
            };
            let root = home.join(folder);
            let file = root.join("skills").join(name).join("SKILL.md");
            let state = if !enabled {
                remove(&file)
            } else if !root.is_dir() {
                State::NoAgent
            } else {
                install(&file, &contents)
            };
            Skill {
                agent,
                file: Some(file),
                state,
            }
        })
        .collect()
}

fn install(file: &Path, contents: &str) -> State {
    let written = match found(file) {
        Err(error) => Err(error),
        Ok(Found::Other) => return State::Taken,
        Ok(Found::Ours(current)) if current == contents.as_bytes() => Ok(()),
        Ok(Found::Nothing | Found::Ours(_)) => write(file, contents, false),
    };
    match written {
        Ok(()) => State::Installed,
        Err(error) => State::Failed(format!("스킬을 쓰지 못했습니다: {error}")),
    }
}

/// Removes Rhythm's skill file and then its folder, if nothing else is in it.
fn remove(file: &Path) -> State {
    match found(file) {
        Ok(Found::Ours(_)) => match fs::remove_file(file) {
            Ok(()) => {
                if let Some(folder) = file.parent() {
                    let _ = fs::remove_dir(folder);
                }
                State::Removed
            }
            Err(error) => State::Failed(format!("스킬을 지우지 못했습니다: {error}")),
        },
        Ok(Found::Nothing | Found::Other) => State::Removed,
        Err(error) => State::Failed(format!("스킬을 확인하지 못했습니다: {error}")),
    }
}

#[cfg(test)]
mod tests;
