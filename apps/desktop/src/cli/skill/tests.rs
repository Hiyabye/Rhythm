use super::*;

/// A home folder of the test's own.
struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rhythm-skill-{}-{case}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn skill(&self, agent: &str) -> PathBuf {
        self.0.join(agent).join("skills/rhythm-validation/SKILL.md")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const DIRECT: &str = "'/opt/Rhythm/rhythm' cli";

fn states(skills: &[Skill]) -> Vec<(&str, State)> {
    skills
        .iter()
        .map(|skill| (skill.agent, skill.state.clone()))
        .collect()
}

#[test]
fn the_skill_names_the_command_and_its_fallback() {
    let skill = text("rhythm-validation", Some(DIRECT), false);
    let mut lines = skill.lines();
    assert_eq!(lines.next(), Some("---"));
    assert_eq!(lines.next(), Some("name: rhythm-validation"));
    let description = lines
        .next()
        .and_then(|line| line.strip_prefix("description: "))
        .expect("the description follows the name");
    // Agents read only these two keys (Codex refuses others), the
    // description as a plain YAML scalar of at most 1024 characters.
    assert_eq!(lines.next(), Some("---"));
    assert!(description.chars().count() <= 1024, "{description}");
    assert!(!description.contains(": ") && !description.contains(" #"));
    assert!(description.contains("`rhythm-validation`"));
    assert!(skill.contains(
        "Run `rhythm-validation <command>` in a shell. If `rhythm-validation` is not found, \
run `'/opt/Rhythm/rhythm' cli <command>` instead.\n"
    ));
    assert!(!skill.contains("{{"), "{skill}");
    // Whatever line ends the checkout gave the template.
    assert!(!skill.contains('\r'));
    assert!(!skill.contains(&marker()));
    // Without this install's path there is no fallback.
    let bare = text("rhythm", None, false);
    assert!(bare.contains("Run `rhythm <command>` in a shell.\n"));
}

/// Every command the CLI takes is in the skill, and the skill names no
/// command the CLI refuses.
#[test]
fn the_skill_lists_every_command_of_the_cli() {
    let skill = text("rhythm", None, false);
    let listed: Vec<&str> = skill
        .lines()
        .filter_map(|line| line.strip_prefix("| `"))
        .filter_map(|line| line.split(['`', ' ']).next())
        .collect();
    assert_eq!(
        listed,
        [
            "today",
            "tasks",
            "calendar",
            "notices",
            "notice",
            "interests",
            "meals",
            "mails",
            "mail"
        ]
    );
    for command in listed {
        let words: Vec<String> = match command {
            "calendar" => vec![
                command.into(),
                "--from".into(),
                "2026-12-01".into(),
                "--to".into(),
                "2026-12-02".into(),
            ],
            "notice" | "mail" => vec![command.into(), "1".into()],
            _ => vec![command.into()],
        };
        assert!(crate::cli::parse(&words).is_ok(), "{command}");
    }
}

#[test]
fn the_installed_skill_carries_the_marker_after_its_frontmatter() {
    let skill = text("rhythm", Some(DIRECT), true);
    let frontmatter_end = skill.match_indices("---\n").nth(1).unwrap().0 + 4;
    assert!(
        skill[frontmatter_end..].starts_with(&format!("<!-- {} -->\n# Rhythm\n", marker())),
        "{skill}"
    );
    assert_eq!(
        skill.replacen(&format!("<!-- {} -->\n", marker()), "", 1),
        text("rhythm", Some(DIRECT), false)
    );
}

/// Only agents whose folder is there get the skill; switching off removes
/// it and its folder, but never the agent's own folders.
#[test]
fn sync_writes_only_for_installed_agents_and_removes_on_off() {
    let home = Scratch::new("sync");
    fs::create_dir(home.0.join(".claude")).unwrap();
    let on = sync(Some(&home.0), "rhythm-validation", Some(DIRECT), true);
    assert_eq!(
        states(&on),
        [("Claude Code", State::Installed), ("Codex", State::NoAgent)]
    );
    assert_eq!(on[0].file.as_deref(), Some(home.skill(".claude").as_path()));
    assert_eq!(
        fs::read_to_string(home.skill(".claude")).unwrap(),
        text("rhythm-validation", Some(DIRECT), true)
    );
    assert!(
        !home.0.join(".codex").exists(),
        "no agent folder is created"
    );

    // Codex installed later: the next sync adds it; a moved app rewrites both.
    fs::create_dir(home.0.join(".codex")).unwrap();
    let moved = "'/new/rhythm' cli";
    let again = sync(Some(&home.0), "rhythm-validation", Some(moved), true);
    assert_eq!(
        states(&again),
        [
            ("Claude Code", State::Installed),
            ("Codex", State::Installed)
        ]
    );
    for agent in [".claude", ".codex"] {
        assert!(fs::read_to_string(home.skill(agent))
            .unwrap()
            .contains(moved));
    }

    let off = sync(Some(&home.0), "rhythm-validation", Some(moved), false);
    assert_eq!(
        states(&off),
        [("Claude Code", State::Removed), ("Codex", State::Removed)]
    );
    for agent in [".claude", ".codex"] {
        assert!(!home.skill(agent).parent().unwrap().exists());
        assert!(home.0.join(agent).join("skills").is_dir());
    }
}

#[test]
fn only_rhythms_own_skill_is_replaced_or_removed() {
    let home = Scratch::new("own");
    fs::create_dir(home.0.join(".claude")).unwrap();
    let file = home.skill(".claude");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    // A copy the user made from `rhythm cli skill` has no marker.
    let copy = text("rhythm-validation", None, false);
    fs::write(&file, &copy).unwrap();
    fs::write(file.with_file_name("notes.md"), "mine").unwrap();
    let on = sync(Some(&home.0), "rhythm-validation", Some(DIRECT), true);
    assert_eq!(on[0].state, State::Taken);
    let off = sync(Some(&home.0), "rhythm-validation", Some(DIRECT), false);
    assert_eq!(off[0].state, State::Removed);
    assert_eq!(fs::read_to_string(&file).unwrap(), copy);

    // Rhythm's own file goes, but a folder with other files stays.
    fs::remove_file(&file).unwrap();
    sync(Some(&home.0), "rhythm-validation", Some(DIRECT), true);
    assert!(owned(&fs::read(&file).unwrap()));
    sync(Some(&home.0), "rhythm-validation", Some(DIRECT), false);
    assert!(!file.exists());
    assert_eq!(
        fs::read_to_string(file.with_file_name("notes.md")).unwrap(),
        "mine"
    );
}

#[test]
fn a_skill_that_cannot_be_written_is_reported() {
    let home = Scratch::new("blocked");
    fs::create_dir(home.0.join(".claude")).unwrap();
    // The skills folder's place is taken by a file.
    fs::write(home.0.join(".claude/skills"), "").unwrap();
    let on = sync(Some(&home.0), "rhythm-validation", None, true);
    assert!(matches!(on[0].state, State::Failed(_)), "{:?}", on[0]);
    let none = sync(None, "rhythm-validation", None, true);
    assert!(none
        .iter()
        .all(|skill| skill.file.is_none() && matches!(skill.state, State::Failed(_))));
}

/// Tests never write the user's `~/.claude` or `~/.codex`.
#[test]
fn tests_keep_the_skill_in_a_home_of_their_own() {
    let home = home().unwrap();
    assert!(home.starts_with(std::env::temp_dir()), "{home:?}");
}

fn owned(contents: &[u8]) -> bool {
    String::from_utf8_lossy(contents).contains(&marker())
}
