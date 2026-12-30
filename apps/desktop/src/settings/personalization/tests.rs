// Not `super::*`, which brings GPUI's `test` attribute.
use super::model::{
    aliases_invalid, chip_name, clears_quick_add, closes_editor, confirm_failed, delete_warning,
    department_choices, parse_aliases, study_level_choices, within, DIRECTIONS, NONE_CHOICE,
    POLARITIES, PRIORITIES, RESET_DETAIL, RESET_QUESTION, STUDY_LEVELS,
};
use super::PersonalInterest;
use crate::settings::widgets::Choice;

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
}

#[test]
fn delete_and_reset_ask_with_their_warnings() {
    assert_eq!(
        delete_warning(&interest("장학금", "explicit")),
        (
            "관심사 '장학금'을(를) 삭제할까요?".to_owned(),
            "추천에 더 이상 쓰지 않습니다. 받은 공지는 남습니다."
        )
    );
    assert_eq!(
        delete_warning(&interest("해커톤", "learned")),
        (
            "학습된 관심사 '해커톤'을(를) 삭제할까요?".to_owned(),
            "지난 기록만으로는 다시 생기지 않습니다. 받은 공지와 관심 표시는 남습니다."
        )
    );
    assert_eq!(RESET_QUESTION, "관심사 데이터를 초기화할까요?");
    assert_eq!(
        RESET_DETAIL,
        "프로필, 관심사, 학습된 기억, 공지별 관심 표시를 모두 지웁니다. 되돌릴 수 없습니다.\n\n받은 공지, 읽음·저장 상태, 공지 분류는 남습니다."
    );
    let failed = confirm_failed("channel closed", "삭제하지");
    assert!(failed.ends_with(" 확인 창을 열지 못해 삭제하지 않았습니다."));
    assert!(
        confirm_failed("x", "초기화하지").ends_with(" 확인 창을 열지 못해 초기화하지 않았습니다.")
    );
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

fn titles(choices: &[Choice<String>]) -> Vec<(String, String)> {
    use gpui_kit::component::searchable_list::SearchableListItem as _;
    choices
        .iter()
        .map(|choice| (choice.value().to_string(), choice.title().to_string()))
        .collect()
}

#[test]
fn the_department_picker_offers_the_catalog_and_keeps_a_stored_custom_value() {
    let choices = titles(&department_choices(""));
    assert_eq!(
        choices[0],
        ("".to_owned(), NONE_CHOICE.to_owned()),
        "선택 안 함 comes first"
    );
    assert!(choices
        .iter()
        .any(|(value, title)| value == "전자공학과" && title == "전자공학과"));
    assert!(!choices.iter().any(|(value, _)| value == "대학교"));
    // A stored free-text value that matches no choice is shown as its own.
    let custom = titles(&department_choices("컴퓨터공학과"));
    assert_eq!(
        custom
            .last()
            .map(|(value, title)| (value.as_str(), title.as_str())),
        Some(("컴퓨터공학과", "컴퓨터공학과"))
    );
    // A value that matches a choice is offered once.
    let matching = titles(&department_choices("전자공학과"));
    assert_eq!(
        matching
            .iter()
            .filter(|(value, _)| value == "전자공학과")
            .count(),
        1
    );
}

#[test]
fn the_study_level_picker_offers_the_years_graduate_school_and_none() {
    let choices = titles(&study_level_choices(""));
    assert_eq!(
        choices,
        [
            ("학부 1학년".to_owned(), "학부 1학년".to_owned()),
            ("학부 2학년".to_owned(), "학부 2학년".to_owned()),
            ("학부 3학년".to_owned(), "학부 3학년".to_owned()),
            ("학부 4학년".to_owned(), "학부 4학년".to_owned()),
            ("대학원".to_owned(), "대학원".to_owned()),
            ("".to_owned(), NONE_CHOICE.to_owned()),
        ]
    );
    assert_eq!(
        STUDY_LEVELS,
        [
            "학부 1학년",
            "학부 2학년",
            "학부 3학년",
            "학부 4학년",
            "대학원"
        ]
    );
    let custom = titles(&study_level_choices("학부 5학년"));
    assert_eq!(
        custom[custom.len() - 2],
        ("학부 5학년".to_owned(), "학부 5학년".to_owned())
    );
    assert_eq!(
        custom.last(),
        Some(&("".to_owned(), NONE_CHOICE.to_owned()))
    );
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
