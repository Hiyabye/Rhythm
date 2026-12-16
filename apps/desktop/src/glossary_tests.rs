//! The words the app must not show (#742, user decision D1). `docs/DESIGN.md`
//! "Words" holds the glossary; this test keeps the "Instead of" column out
//! of every Korean string literal in the app and in core, whose errors and
//! extension names reach the screen as they are.

use std::path::{Path, PathBuf};

/// The banned words, each with the word that replaces it. Only words that
/// are wrong wherever they appear in Korean UI text: 보관 alone stays legal
/// (보관함, 보관 편지함), so only its compounds for the whole archive are
/// listed, and 가져오기 and 수집 only in phrases about fetching notices (a
/// local import may be 백업 파일 가져오기, a privacy note may say 사용 정보
/// 수집).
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
    ("가져오기 중단", "받기 중단"),
    ("가져오기 오류", "받기 오류"),
    ("이전 가져오기", "이전 받기"),
    ("사이버캠퍼스 가져오기", "지금 받기"),
    ("마지막으로 받은 때", "마지막 확인"),
    ("보관 이력", "수정 기록"),
    ("수정 이력", "수정 기록"),
    ("다시 불러오기", "다시 시도"),
    ("일시정지", "일시 중지"),
    ("피드", "공지 or 새 공지 (the 공지 피드 group is 공지 받기)"),
    ("수집 중", "가져오는 중"),
    ("처음 수집", "처음 받은 때"),
    ("마지막 수집", "마지막으로 가져온 때"),
    ("수집 정책", "robots.txt 정책"),
    ("수집을 중단", "받기를 중단"),
    ("임베딩", "removed"),
    ("무결성", "파일 확인 정보, or removed"),
    ("아직 가져온 적", "아직 받지 않음"),
    ("아직 가져오지 않음", "아직 받지 않음"),
    ("개인화", "관심사 (the pane's name)"),
];

/// Exact literals that may keep a banned word: (path suffix, literal, how
/// many times the file holds it, why). The counts must match, so a new
/// string in the same file is still checked and a fixed one drops its
/// entry. AI › 고급 may add an entry for a technical word such as 임베딩 (it
/// holds none today).
const ALLOWED: &[(&str, &str, usize, &str)] = &[
    (
        "crates/core/src/storage/archive/mod.rs",
        "보관된 공지를 찾을 수 없습니다.",
        1,
        "the agent CLI's not-found message, pinned by its exact-JSON test; \
         the desktop rewords it (`reader::archive_error`)",
    ),
    (
        "crates/core/src/storage/archive/sources.rs",
        "UPDATE sources SET status='interrupted',last_error='이전 가져오기가 중단되었습니다. \
         이어서 가져올 수 있습니다.' WHERE status='running'",
        1,
        "an SQL statement that writes a stored value",
    ),
    (
        "crates/core/src/backup/models.rs",
        "UPDATE ai_models SET status='missing',error='해당 모델 파일이 없거나 무결성 확인에 \
         실패했습니다. 다시 설치해 주세요.' WHERE id=?1",
        1,
        "an SQL statement that writes a stored value",
    ),
    (
        "apps/desktop/src/tasks.rs",
        "해야 할 일",
        1,
        "the open list's element ID from before #742",
    ),
    (
        "apps/desktop/src/settings/personalization/view.rs",
        "관심 분야",
        2,
        "the interests heading's and its hint's element IDs from before #742",
    ),
    (
        "apps/desktop/src/settings/personalization/view.rs",
        "개인화 초기화",
        1,
        "the reset row's element ID from before #742",
    ),
    (
        "apps/desktop/src/settings/data.rs",
        "로컬 데이터",
        3,
        "the data row's and its hint's element IDs from before #742",
    ),
    (
        "apps/desktop/src/settings/feed.rs",
        "공지 피드",
        1,
        "the 공지 받기 hint's element IDs from before #742",
    ),
    (
        "apps/desktop/src/setup/view.rs",
        "사이버캠퍼스 가져오기",
        2,
        "the setup import row's and its hint's element IDs from before #742",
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
/// byte and raw strings, skipping (nested) comments and char literals. A
/// plain string keeps its escapes as written, and its `\`-newline
/// continuations with the next line's leading spaces folded away, as Rust
/// reads them.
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
            // Block comments nest in Rust.
            let mut depth = 0;
            while i < chars.len() {
                if at(i, "/*") {
                    depth += 1;
                    i += 2;
                } else if at(i, "*/") {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    line += usize::from(chars[i] == '\n');
                    i += 1;
                }
            }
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
            i = past_char_literal(&chars, i);
        } else if c == '"' {
            let start = line;
            let mut body = String::new();
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' && chars.get(i + 1) == Some(&'\n') {
                    // A line continuation: Rust drops the break and the
                    // next line's leading whitespace.
                    line += 1;
                    i += 2;
                    while i < chars.len() && chars[i].is_whitespace() {
                        line += usize::from(chars[i] == '\n');
                        i += 1;
                    }
                    continue;
                }
                if chars[i] == '\\' {
                    body.push(chars[i]);
                    i += 1;
                }
                line += usize::from(chars[i] == '\n');
                body.push(chars[i]);
                i += 1;
            }
            found.push((start, body));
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

/// The index after the char literal (`'x'`, `'"'`, `'\''`, `'\\'`,
/// `'\x41'`, `'\u{AC00}'`) or lifetime that opens at `i`.
fn past_char_literal(chars: &[char], i: usize) -> usize {
    if chars.get(i + 1) == Some(&'\\') {
        let end = match chars.get(i + 2) {
            Some('u') => {
                let mut j = i + 3;
                while j < chars.len() && chars[j] != '}' {
                    j += 1;
                }
                j + 1
            }
            Some('x') => i + 5,
            _ => i + 3,
        };
        if chars.get(end) == Some(&'\'') {
            return end + 1;
        }
        return i + 1;
    }
    if chars.get(i + 2) == Some(&'\'') {
        return i + 3;
    }
    // A lifetime or a label.
    i + 1
}

fn korean(text: &str) -> bool {
    text.chars().any(|c| ('가'..='힣').contains(&c))
}

/// `path:line [word]` for each banned word in a Korean literal of `text`;
/// an allowed literal counts toward its entry in `seen` instead.
fn violations(path: &str, text: &str, seen: &mut [usize]) -> Vec<String> {
    let mut found = Vec::new();
    for (line, literal) in literals(text) {
        if !korean(&literal) {
            continue;
        }
        let banned: Vec<_> = BANNED
            .iter()
            .filter(|(word, _)| literal.contains(word))
            .collect();
        if banned.is_empty() {
            continue;
        }
        let allowed = ALLOWED
            .iter()
            .position(|(suffix, exact, _, _)| path.ends_with(suffix) && literal == *exact);
        match allowed {
            Some(index) => seen[index] += 1,
            None => found.extend(
                banned
                    .iter()
                    .map(|(word, instead)| format!("{path}:{line} [{word} → {instead}] {literal}")),
            ),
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
    let mut seen = vec![0; ALLOWED.len()];
    let found: Vec<_> = files
        .iter()
        .flat_map(|(path, text)| {
            let path = path.to_string_lossy().replace('\\', "/");
            violations(&path, text, &mut seen)
        })
        .collect();
    assert!(found.is_empty(), "banned words:\n{}", found.join("\n"));
    let off: Vec<_> = ALLOWED
        .iter()
        .zip(&seen)
        .filter(|((_, _, count, _), seen)| count != *seen)
        .map(|((path, literal, count, _), seen)| {
            format!("{path} {literal:?}: expected {count}, found {seen}")
        })
        .collect();
    assert!(off.is_empty(), "allow-list counts differ: {off:?}");
}

#[test]
fn the_scan_reads_literals_and_skips_comments_and_tests() {
    let source = r####"
// "로컬" in a comment
/* "피드" in a block /* nested "로컬" */ still "피드" */
let a = '"';
let b = "받은 공지 \"따옴표\" 로컬";
let c = r#"원시 "피드" 문자열"#;
fn f<'a>(x: &'a str) {}
let d = ['\'','"', '\\', '\x41', '\u{AC00}'];
let e = "이어지는 \
         로컬 문자열";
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
            (9, "이어지는 로컬 문자열".to_owned()),
        ]
    );
    let mut seen = vec![0; ALLOWED.len()];
    let hits = violations("apps/desktop/src/x.rs", source, &mut seen);
    assert_eq!(hits.len(), 3, "{hits:?}");
    assert!(hits[0].starts_with("apps/desktop/src/x.rs:5 [로컬"));
    assert!(hits[1].starts_with("apps/desktop/src/x.rs:6 [피드"));
    assert!(hits[2].starts_with("apps/desktop/src/x.rs:9 [로컬"));
}

#[test]
fn only_the_fetch_phrases_are_banned() {
    let mut seen = vec![0; ALLOWED.len()];
    let mut check = |literal: &str| violations("x.rs", &format!("let s = {literal:?};"), &mut seen);
    for fine in [
        "보관함",
        "보관 편지함으로 옮겼습니다",
        "백업 파일 가져오기",
        "사용 정보 수집은 하지 않습니다.",
        "강좌의 공지를 가져옵니다.",
        // An English literal may name a word in passing.
        "Studium seats",
    ] {
        assert!(check(fine).is_empty(), "{fine}");
    }
    for banned in ["가져오기 중단", "수집 중", "보관한 공지는 남습니다."] {
        assert_eq!(check(banned).len(), 1, "{banned}");
    }
}

#[test]
fn an_allowed_literal_covers_only_itself() {
    let path = "crates/core/src/backup/models.rs";
    let index = ALLOWED
        .iter()
        .position(|(suffix, ..)| *suffix == path)
        .unwrap();
    let mut seen = vec![0; ALLOWED.len()];
    let source = format!(
        "let a = {:?};\nlet b = \"무결성 검사를 시작했습니다.\";",
        ALLOWED[index].1
    );
    let hits = violations(path, &source, &mut seen);
    assert_eq!(seen[index], 1);
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert!(hits[0].starts_with(&format!("{path}:2 [무결성")));
}
