//! 개인화's texts, limits and options, and the decisions it makes without
//! drawing: alias parsing, warnings, chip names and when an editor closes.

use crate::reader::archive_error;
use crate::settings::widgets::{Choice, Segment};
use rhythm_core::storage::personalization::{PersonalInterest, PersonalInterestInput};

/// `action`'s notice.
pub(super) const SAVED: &str = "관심사 설정을 저장했습니다.";
pub(super) const RESETTING: &str = "관심사 데이터를 초기화하는 중입니다.";
pub(super) const LOADING: &str = "관심사 정보를 불러오는 중입니다…";
pub(super) const INTERESTS_HINT: &str = "추천 순서에만 쓰이고 이 기기에만 저장됩니다. 주제를 눌러 별칭과 우선순위를 바꿀 수 있습니다. 학습된 관심사는 저장하거나 관심 표시한 공지가 쌓이면 생깁니다.";
pub(super) const LEARNING_HINT: &str =
    "관심 표시와 저장만 학습합니다. 읽기와 검색은 학습하지 않습니다.";
pub(super) const RESET_QUESTION: &str = "관심사 데이터를 초기화할까요?";
pub(super) const RESET_DETAIL: &str = "프로필, 관심사, 학습된 기억, 공지별 관심 표시를 모두 지웁니다. 되돌릴 수 없습니다.\n\n받은 공지, 읽음·저장 상태, 공지 분류는 남습니다.";
pub(super) const ALIASES_INVALID: &str = "별칭은 12개까지, 각 80자 이내로 입력해 주세요.";
pub(super) const ALIAS_PLACEHOLDER: &str = "한국어·영어 표현을 쉼표로 구분";

const MAX_ALIASES: usize = 12;
/// An interest name or alias, and the quick-add field (`maxlength="80"`).
pub(super) const MAX_TERM: usize = 80;
/// The 별칭 field (`maxlength="240"`).
pub(super) const MAX_ALIAS_FIELD: usize = 240;
/// The priority a quick-added or picked interest gets.
pub(super) const DEFAULT_PRIORITY: u8 = 3;

pub(super) const POSITIVE: &str = "positive";
pub(super) const NEGATIVE: &str = "negative";
pub(super) const LEARNED: &str = "learned";
pub(super) const EXPLICIT: &str = "explicit";

/// The 관심 and 관심 없음 rows, in order; each has a quick-add field.
pub(super) const DIRECTIONS: [(&str, &str); 2] = [(POSITIVE, "관심"), (NEGATIVE, "관심 없음")];

/// The quick-add fields' accessible names, in [`DIRECTIONS`] order.
pub(super) const QUICK_ADD_LABELS: [&str; 2] = ["관심사 추가", "보고 싶지 않은 주제 추가"];

/// The empty choice of the profile pickers.
pub(super) const NONE_CHOICE: &str = "선택 안 함";

/// The 학업 단계 choices, in display order (`선택 안 함` comes after them).
pub(super) const STUDY_LEVELS: [&str; 5] = [
    "학부 1학년",
    "학부 2학년",
    "학부 3학년",
    "학부 4학년",
    "대학원",
];

fn choice(value: String) -> Choice<String> {
    let title = if value.is_empty() {
        NONE_CHOICE.to_owned()
    } else {
        value.clone()
    };
    Choice::owned(value, title)
}

fn with_custom(mut values: Vec<String>, saved: &str) -> Vec<String> {
    if !saved.is_empty() && !values.iter().any(|value| value == saved) {
        values.push(saved.to_owned());
    }
    values
}

/// The 학과 choices: 선택 안 함, then the catalog's department names, then a
/// stored free-text value that matches none of them as its own choice.
pub(super) fn department_choices(saved: &str) -> Vec<Choice<String>> {
    let mut values = vec![String::new()];
    for name in rhythm_core::archive::catalog::profile_departments() {
        if !values.contains(&name) {
            values.push(name);
        }
    }
    with_custom(values, saved).into_iter().map(choice).collect()
}

/// The 학업 단계 choices: the undergraduate years and 대학원, then a stored
/// value that matches none of them, then 선택 안 함.
pub(super) fn study_level_choices(saved: &str) -> Vec<Choice<String>> {
    let values = STUDY_LEVELS
        .iter()
        .map(|level| (*level).to_owned())
        .collect();
    let mut values = with_custom(values, saved);
    values.push(String::new());
    values.into_iter().map(choice).collect()
}

pub(super) const PRIORITIES: [Segment<u8>; 5] = [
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

pub(super) const POLARITIES: [Segment<&str>; 2] = [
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

/// Split on commas, semicolons (ASCII and full-width) and
/// line breaks, trimmed, empty ones dropped.
pub(super) fn parse_aliases(text: &str) -> Vec<String> {
    text.split([',', '，', ';', '；', '\n'])
        .map(str::trim)
        .filter(|alias| !alias.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether there are more than 12, or one longer than 80 characters.
pub(super) fn aliases_invalid(aliases: &[String]) -> bool {
    aliases.len() > MAX_ALIASES || aliases.iter().any(|alias| alias.chars().count() > MAX_TERM)
}

/// Whether `text` fits an HTML `maxlength`, which counts UTF-16 units.
pub(super) fn within(text: &str, max: usize) -> bool {
    text.encode_utf16().count() <= max
}

/// The question before an interest is deleted, and its detail.
pub(super) fn delete_warning(interest: &PersonalInterest) -> (String, &'static str) {
    if interest.origin == LEARNED {
        (
            format!("학습된 관심사 '{}'을(를) 삭제할까요?", interest.name),
            "지난 기록만으로는 다시 생기지 않습니다. 받은 공지와 관심 표시는 남습니다.",
        )
    } else {
        (
            format!("관심사 '{}'을(를) 삭제할까요?", interest.name),
            "추천에 더 이상 쓰지 않습니다. 받은 공지는 남습니다.",
        )
    }
}

/// The error when a confirmation could not open; `undone` says what did
/// not happen.
pub(super) fn confirm_failed(reason: &str, undone: &str) -> String {
    format!(
        "{} 확인 창을 열지 못해 {undone} 않았습니다.",
        archive_error(reason)
    )
}

/// A chip's accessible name: `<name> <row or 학습된 관심사> 수정`.
pub(super) fn chip_name(interest: &PersonalInterest, row: &str) -> String {
    let kind = if interest.origin == LEARNED {
        "학습된 관심사"
    } else {
        row
    };
    format!("{} {kind} 수정", interest.name)
}

/// After a quick add, the field clears only if it still holds what was
/// submitted, so text typed while the save ran stays.
pub(super) fn clears_quick_add(current: &str, submitted: &str) -> bool {
    current.trim() == submitted
}

/// After a save, the editor closes only if nothing in it changed while the
/// save ran.
pub(super) fn closes_editor(revision_at_save: u64, revision_now: u64) -> bool {
    revision_at_save == revision_now
}

pub(super) fn interest_input(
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
