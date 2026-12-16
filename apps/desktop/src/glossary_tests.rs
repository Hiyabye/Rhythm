//! The words the app must not show (#742, user decision D1). `docs/DESIGN.md`
//! "Words" holds the glossary; this test keeps the "Instead of" column out
//! of every Korean string literal in the app and in core, whose errors and
//! extension names reach the screen as they are.

use std::path::{Path, PathBuf};

/// The banned words, each with the word that replaces it. Only words that
/// are wrong wherever they appear in Korean UI text: 보관 alone stays legal
/// (보관함, 보관 편지함), so only its compounds for the whole archive are
/// listed.
const BANNED: &[(&str, &str)] = &[
    ("보관된 공지", "받은 공지"),
    ("보관한 공지", "받은 공지"),
    ("보관한 본문", "받은 본문"),
    ("로컬", "이 기기"),
    ("보관함에서 해제", "저장 해제"),
    ("정보원", "게시판, or 받아 볼 소식 for the extension group"),
    ("게시판 분류", "말머리"),
    ("eClass", "사이버캠퍼스"),
    ("Studium", "열람실"),
    ("미조회", "아직 확인하지 않음"),
    ("관심 분야", "관심사"),
    ("관심 주제", "관심사"),
    ("피드백", "관심 표시"),
    ("해야 할 일", "남은 과제"),
    ("캘린더에 추가", "할 일로 추가"),
    ("다운로드", "내려받기"),
    ("새로고침", "지금 받기, or 다시 확인 for a local reread"),
    ("가져오기", "지금 받기"),
    ("마지막으로 받은 때", "마지막 확인"),
    ("보관 이력", "수정 기록"),
    ("수정 이력", "수정 기록"),
    ("다시 불러오기", "다시 시도"),
    ("일시정지", "일시 중지"),
    ("피드", "공지 or 새 공지 (the 공지 피드 group is 공지 받기)"),
    ("수집", "받은 때 or 가져오는 중"),
    ("임베딩", "removed"),
    ("무결성", "파일 확인 정보, or removed"),
    ("아직 가져온 적", "아직 받지 않음"),
    ("아직 가져오지 않음", "아직 받지 않음"),
    ("개인화", "관심사 (the pane's name)"),
];

/// Literals that may keep a banned word: (path suffix, word, why). Every
/// entry must still match, so a fixed string drops its entry. AI › 고급 may
/// add an entry for a technical word such as 임베딩 (it holds none today).
const ALLOWED: &[(&str, &str, &str)] = &[
    (
        "crates/core/src/storage/archive/mod.rs",
        "보관된 공지",
        "the agent CLI's not-found message, pinned by its exact-JSON test, which stays as it is",
    ),
    (
        "crates/core/src/storage/archive/sources.rs",
        "가져오기",
        "an SQL statement that writes a stored value",
    ),
    (
        "crates/core/src/backup/models.rs",
        "무결성",
        "an SQL statement that writes a stored value",
    ),
    (
        "crates/core/src/intelligence/evaluation.rs",
        "수집",
        "the synthetic evaluation set's description, never shown",
    ),
];

/// Every production `.rs` file under `dir`: test files and test folders
/// are left out, and so is each file's trailing `#[cfg(test)] mod`.
fn sources(dir: &Path, found: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).expect("reads the source folder") {
        let path = entry.expect("reads a source entry").path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if path.is_dir() {
            if !matches!(name, "ui_test" | "tests") {
                sources(&path, found);
            }
        } else if name.ends_with(".rs")
            && !matches!(name, "tests.rs" | "ui_test.rs")
            && !name.ends_with("_tests.rs")
        {
            let text = std::fs::read_to_string(&path).expect("reads a source file");
            found.push((path, without_tests(&text).to_owned()));
        }
    }
}

/// `text` up to its inline test module, if it has one.
fn without_tests(text: &str) -> &str {
    let mut offset = 0;
    let mut lines = text.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        if line.trim() == "#[cfg(test)]"
            && lines
                .peek()
                .is_some_and(|next| next.starts_with("mod ") && next.trim_end().ends_with('{'))
        {
            return &text[..offset];
        }
        offset += line.len();
    }
    text
}

/// The string literals in Rust source, with their 1-based line: plain,
/// byte and raw strings, skipping comments and char literals.
fn literals(text: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let (mut i, mut line) = (0, 1);
    let at = |i: usize, s: &str| {
        s.chars()
            .enumerate()
            .all(|(k, c)| chars.get(i + k) == Some(&c))
    };
    while i < chars.len() {
        let c = chars[i];
        let word_before = i > 0 && (chars[i - 1].is_alphanumeric() || chars[i - 1] == '_');
        if c == '\n' {
            line += 1;
            i += 1;
        } else if at(i, "//") {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if at(i, "/*") {
            i += 2;
            while i < chars.len() && !at(i, "*/") {
                line += usize::from(chars[i] == '\n');
                i += 1;
            }
            i += 2;
        } else if let Some((start, hashes)) = raw_start(&chars, i).filter(|_| !word_before) {
            let close: String = std::iter::once('"')
                .chain(std::iter::repeat_n('#', hashes))
                .collect();
            let mut end = start + hashes + 1;
            while end < chars.len() && !at(end, &close) {
                end += 1;
            }
            let body: String = chars[start + hashes + 1..end].iter().collect();
            found.push((line, body.clone()));
            line += body.matches('\n').count();
            i = end + close.chars().count();
        } else if c == '\'' {
            // A char literal ('x', '\n', '\u{..}', '"'), or a lifetime.
            if chars.get(i + 1) == Some(&'\\') {
                i += 2;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if chars.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
        } else if c == '"' {
            let mut body = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    body.push(chars[i]);
                    i += 1;
                }
                body.push(chars[i]);
                i += 1;
            }
            found.push((line, body.clone()));
            line += body.matches('\n').count();
            i += 1;
        } else {
            i += 1;
        }
    }
    found
}

/// Where a raw string opening at `i` (`r"`, `r#"`, `br"`, …) has its
/// hashes, and how many.
fn raw_start(chars: &[char], i: usize) -> Option<(usize, usize)> {
    let start = match (chars.get(i), chars.get(i + 1)) {
        (Some('r'), _) => i + 1,
        (Some('b'), Some('r')) => i + 2,
        _ => return None,
    };
    let hashes = chars[start..].iter().take_while(|&&c| c == '#').count();
    (chars.get(start + hashes) == Some(&'"')).then_some((start, hashes))
}

fn korean(text: &str) -> bool {
    text.chars().any(|c| ('가'..='힣').contains(&c))
}

/// `path:line [word]` for each banned word in a Korean literal of `text`.
fn violations(path: &str, text: &str, used: &mut [bool]) -> Vec<String> {
    let mut found = Vec::new();
    for (line, literal) in literals(text) {
        if !korean(&literal) {
            continue;
        }
        for (word, instead) in BANNED {
            if !literal.contains(word) {
                continue;
            }
            let allowed = ALLOWED
                .iter()
                .position(|(suffix, allowed, _)| path.ends_with(suffix) && allowed == word);
            match allowed {
                Some(index) => used[index] = true,
                None => found.push(format!("{path}:{line} [{word} → {instead}] {literal}")),
            }
        }
    }
    found
}

#[test]
fn no_korean_string_uses_a_banned_word() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    sources(&app.join("src"), &mut files);
    let app_files = files.len();
    sources(&app.join("../../crates/core/src"), &mut files);
    assert!(
        app_files > 50 && files.len() > app_files + 50,
        "found the sources"
    );
    let mut used = vec![false; ALLOWED.len()];
    let found: Vec<_> = files
        .iter()
        .flat_map(|(path, text)| {
            let path = path.to_string_lossy().replace('\\', "/");
            violations(&path, text, &mut used)
        })
        .collect();
    assert!(found.is_empty(), "banned words:\n{}", found.join("\n"));
    let stale: Vec<_> = ALLOWED
        .iter()
        .zip(&used)
        .filter(|(_, used)| !**used)
        .map(|((path, word, _), _)| format!("{path} [{word}]"))
        .collect();
    assert!(
        stale.is_empty(),
        "allow-list entries no longer needed: {stale:?}"
    );
}

#[test]
fn the_scan_reads_literals_and_skips_comments_and_tests() {
    let source = r####"
// "로컬" in a comment
/* "피드" in a block */
let a = '"';
let b = "받은 공지 \"따옴표\" 로컬";
let c = r#"원시 "피드" 문자열"#;
fn f<'a>(x: &'a str) {}
#[cfg(test)]
mod tests {
    const T: &str = "정보원";
}
"####;
    let source = without_tests(source);
    let found: Vec<_> = literals(source);
    assert_eq!(
        found,
        [
            (5, r#"받은 공지 \"따옴표\" 로컬"#.to_owned()),
            (6, r#"원시 "피드" 문자열"#.to_owned()),
        ]
    );
    let mut used = vec![false; ALLOWED.len()];
    let hits = violations("apps/desktop/src/x.rs", source, &mut used);
    assert_eq!(hits.len(), 2, "{hits:?}");
    assert!(hits[0].starts_with("apps/desktop/src/x.rs:5 [로컬"));
    assert!(hits[1].starts_with("apps/desktop/src/x.rs:6 [피드"));
    // An English literal may name a word in passing.
    assert!(violations("x.rs", r#"let s = "Studium seats";"#, &mut used).is_empty());
}
