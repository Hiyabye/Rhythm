//! Local drafts and display rules for the Studium page.

#[cfg(test)]
mod tests;

use crate::clock::{self, ClockFormat};
use jiff::Timestamp;
use rhythm_core::{
    notification::permission::Authorization,
    studium::model::{AlertRule, AlertRuleInput, Room, RoomState, RoomStatus, SeatData, Snapshot},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AlertKind {
    Remaining,
    Preferred,
}

impl AlertKind {
    fn key(self) -> &'static str {
        match self {
            Self::Remaining => "remaining",
            Self::Preferred => "preferred",
        }
    }
}

pub(super) const ALERT_KINDS: [(AlertKind, &str); 2] = [
    (AlertKind::Remaining, "빈 좌석 수"),
    (AlertKind::Preferred, "선호 좌석 중 빈자리"),
];

#[derive(Clone, Copy, Default)]
pub(super) struct Reset {
    pub targets: bool,
    pub interval: bool,
    pub favorites: bool,
    pub alert: bool,
    pub search: bool,
}

#[derive(Default)]
pub(super) struct Drafts {
    pub targets: Vec<String>,
    pub interval: String,
    pub interval_editing: bool,
    pub favorites: String,
    pub favorites_editing: bool,
    pub search: String,
    pub alert: AlertDraft,
}

impl Drafts {
    pub fn apply(&mut self, previous_room: Option<&str>, value: &Snapshot, reset: Reset) {
        let room = &value.preferences.view_room;
        if previous_room != Some(room) || reset.favorites {
            self.favorites_editing = false;
        }
        if previous_room != Some(room) || reset.alert {
            self.alert.editing = false;
        }
        if previous_room != Some(room) || reset.search {
            self.search.clear();
        }
        if reset.targets {
            self.targets.clone_from(&value.preferences.room_ids);
        }
        if reset.interval || !self.interval_editing {
            self.reset_interval(value);
        }
        if !self.favorites_editing {
            self.reset_favorites(value);
        }
        if !self.alert.editing {
            self.alert = AlertDraft::saved(saved_alert(value));
        }
    }

    pub fn reset_interval(&mut self, value: &Snapshot) {
        self.interval_editing = false;
        self.interval = value.automatic.interval_minutes.to_string();
    }

    pub fn reset_favorites(&mut self, value: &Snapshot) {
        self.favorites_editing = false;
        self.favorites = join_numbers(saved_favorites(value));
    }

    pub fn targets_dirty(&self, value: &Snapshot) -> bool {
        let saved = &value.preferences.room_ids;
        self.targets.len() != saved.len() || self.targets.iter().any(|id| !saved.contains(id))
    }

    pub fn interval_value(&self) -> Option<u32> {
        whole_number(&self.interval).filter(|minutes| (2..=60).contains(minutes))
    }

    pub fn interval_dirty(&self, value: &Snapshot) -> bool {
        self.interval_value() != Some(value.automatic.interval_minutes)
    }
}

fn whole_number(value: &str) -> Option<u32> {
    // Number inputs accept decimal/exponent spelling if the value is integral.
    let mantissa = value.split(['e', 'E']).next()?;
    if value.starts_with('+') || mantissa.ends_with('.') {
        return None;
    }
    let number = value.parse::<f64>().ok()?;
    (number.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&number))
        .then_some(number as u32)
}

pub(super) struct AlertDraft {
    pub editing: bool,
    pub enabled: bool,
    pub kind: AlertKind,
    pub minimum: String,
}

impl Default for AlertDraft {
    fn default() -> Self {
        Self::saved(None)
    }
}

impl AlertDraft {
    pub fn saved(rule: Option<&AlertRule>) -> Self {
        Self {
            editing: false,
            enabled: rule.is_some_and(|rule| rule.enabled),
            kind: if rule.is_some_and(|rule| rule.kind == "preferred") {
                AlertKind::Preferred
            } else {
                AlertKind::Remaining
            },
            minimum: rule.map_or(1, |rule| rule.minimum).to_string(),
        }
    }

    fn effective_minimum(&self) -> Option<u32> {
        match self.kind {
            AlertKind::Remaining => whole_number(&self.minimum),
            AlertKind::Preferred => Some(1),
        }
    }

    pub fn dirty(&self, rule: Option<&AlertRule>) -> bool {
        let saved = Self::saved(rule);
        self.enabled != saved.enabled
            || self.kind != saved.kind
            || self.effective_minimum() != whole_number(&saved.minimum)
    }

    pub fn input(&self, capacity: u32, favorites: &[u32]) -> Option<AlertRuleInput> {
        let minimum = self.effective_minimum()?;
        if !(1..=capacity).contains(&minimum)
            || (self.enabled && self.kind == AlertKind::Preferred && favorites.is_empty())
        {
            return None;
        }
        Some(AlertRuleInput {
            minimum,
            enabled: self.enabled,
            kind: self.kind.key().into(),
        })
    }
}

/// The rooms chosen as targets, in the catalog's order.
pub(super) fn selected(value: &Snapshot) -> impl Iterator<Item = &Room> {
    value
        .rooms
        .iter()
        .filter(|room| value.preferences.room_ids.iter().any(|id| id == room.id))
}

pub(super) fn saved_favorites(value: &Snapshot) -> &[u32] {
    value
        .favorites
        .get(&value.preferences.view_room)
        .map_or(&[], Vec::as_slice)
}

pub(super) fn saved_alert(value: &Snapshot) -> Option<&AlertRule> {
    value.alert_rules.get(&value.preferences.view_room)
}

pub(super) fn saved_alert_label(rule: Option<&AlertRule>) -> String {
    match rule.filter(|rule| rule.enabled) {
        Some(rule) if rule.kind == "preferred" => "켜짐 · 선호 좌석 중 빈자리".into(),
        Some(rule) => format!("켜짐 · 빈 좌석 {}석 이상", rule.minimum),
        None => "꺼짐".into(),
    }
}

fn digits(value: &str) -> Option<u32> {
    value
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| value.parse().ok())
        .flatten()
}

fn js_whitespace(ch: char) -> bool {
    (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}'
}

pub(super) fn parse_favorites(value: &str, capacity: u32) -> Result<Vec<u32>, String> {
    let value = value.trim_matches(js_whitespace);
    if value.is_empty() {
        return Ok(Vec::new());
    }
    // Repeated separators inside the string count as one, but a leading or
    // trailing comma makes an invalid empty part.
    let invalid =
        || format!("1부터 {capacity} 사이의 좌석 번호를 쉼표나 공백으로 구분해 입력해 주세요.");
    if value.starts_with(',') || value.ends_with(',') {
        return Err(invalid());
    }
    let mut numbers = value
        .split(|ch| ch == ',' || js_whitespace(ch))
        .filter(|part| !part.is_empty())
        .map(|part| digits(part).filter(|number| (1..=capacity).contains(number)))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(invalid)?;
    numbers.sort_unstable();
    if numbers.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err("같은 좌석 번호는 한 번만 입력해 주세요.".into());
    }
    Ok(numbers)
}

/// The 선호 좌석 번호 draft with `number` added or removed, or `None`
/// while the draft does not parse (its own error then shows).
pub(super) fn toggle_favorite(draft: &str, number: u32, capacity: u32) -> Option<String> {
    let mut numbers = parse_favorites(draft, capacity).ok()?;
    match numbers.binary_search(&number) {
        Ok(index) => {
            numbers.remove(index);
        }
        Err(index) => numbers.insert(index, number),
    }
    Some(join_numbers(&numbers))
}

pub(super) fn favorites_dirty(parsed: &Result<Vec<u32>, String>, saved: &[u32]) -> bool {
    parsed.as_ref().map_or(true, |numbers| numbers != saved)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Search {
    Empty,
    Invalid,
    Number(u32),
}

impl Search {
    pub fn parse(value: &str, capacity: u32) -> Self {
        let value = value.trim_matches(js_whitespace);
        if value.is_empty() {
            return Self::Empty;
        }
        match digits(value).filter(|number| (1..=capacity).contains(number)) {
            Some(number) => Self::Number(number),
            None => Self::Invalid,
        }
    }
}

pub(super) fn join_numbers(numbers: &[u32]) -> String {
    let numbers: Vec<_> = numbers.iter().map(u32::to_string).collect();
    numbers.join(", ")
}

pub(super) fn stale(source: &str, now: Timestamp) -> bool {
    source.parse::<Timestamp>().map_or(true, |source| {
        !(-60_000..=300_000).contains(&(now.as_millisecond() - source.as_millisecond()))
    })
}

/// The one freshness line for a source time: how long ago the seat server
/// stamped it (`방금 전 기준`, `2분 전 기준`, `3시간 전 기준`), marked
/// 오래된 정보 once it is `stale`; a time over a minute ahead says the PC
/// clock disagrees. The absolute time goes in the tooltip and the name
/// ([`seoul_clock`]).
pub(super) fn freshness(source: &str, now: Timestamp) -> String {
    let Ok(at) = source.parse::<Timestamp>() else {
        return "오래된 정보 · 기준 시각 확인 안 됨".into();
    };
    let age = now.as_millisecond() - at.as_millisecond();
    if age < -60_000 {
        return "PC 시계와 맞지 않는 정보".into();
    }
    let seconds = age.max(0) / 1000;
    let line = match seconds {
        ..60 => "방금 전 기준".into(),
        60..3_600 => format!("{}분 전 기준", seconds / 60),
        3_600..86_400 => format!("{}시간 전 기준", seconds / 3_600),
        _ => format!("{}일 전 기준", seconds / 86_400),
    };
    if stale(source, now) {
        format!("오래된 정보 · {line}")
    } else {
        line
    }
}

/// The freshness line's tooltip and the end of its name: the source time in
/// Korean time, `12. 15. 오후 3:55:37 한국시간`, or 확인할 수 없음.
pub(super) fn seoul_clock(value: Option<&str>, format: ClockFormat) -> String {
    let Some(at) = value.and_then(|at| at.parse::<Timestamp>().ok()) else {
        return "확인할 수 없음".into();
    };
    let seoul = clock::KST.to_datetime(at);
    format!(
        "{} {} 한국시간",
        seoul.strftime("%-m. %-d."),
        clock::time(seoul.time(), true, format)
    )
}

pub(super) fn seoul_time(value: Option<&str>, format: ClockFormat) -> String {
    let Some(at) = value.and_then(|at| at.parse::<Timestamp>().ok()) else {
        return "확인할 수 없음".into();
    };
    let seoul = clock::KST.to_datetime(at);
    format!(
        "{} {}",
        seoul.strftime("%Y/%-m/%-d"),
        clock::time(seoul.time(), true, format)
    )
}

pub(super) fn studium_state_label(value: Option<&RoomState>) -> String {
    let remaining = || {
        value
            .and_then(|room| room.result.as_ref())
            .map_or_else(|| "—".into(), |data| data.remaining.to_string())
    };
    match value.map(|room| room.status) {
        Some(RoomStatus::Ready) => {
            if value
                .and_then(|room| room.result.as_ref())
                .is_some_and(|data| data.remaining == 0)
            {
                "빈 좌석 없음".into()
            } else {
                format!("빈 좌석 {}석", remaining())
            }
        }
        Some(RoomStatus::CountOnly) => format!("빈 좌석 {}석 · 번호 확인 안 됨", remaining()),
        Some(RoomStatus::Loading) => "확인 중".into(),
        Some(RoomStatus::Failed) => "확인 실패".into(),
        Some(RoomStatus::Cancelled) => "확인 취소됨".into(),
        None | Some(RoomStatus::NotChecked) => "아직 확인하지 않음".into(),
    }
}

pub(super) fn automatic_status(value: &Snapshot, format: ClockFormat) -> String {
    let automatic = &value.automatic;
    if !automatic.active {
        return if automatic.error.is_some() {
            "자동 확인이 중단되었습니다."
        } else {
            "자동 확인이 꺼져 있습니다."
        }
        .into();
    }
    if value.running {
        return format!(
            "자동 확인이 켜져 있습니다. 진행 중인 확인이 끝나면 {}분 뒤에 다음 확인을 시작합니다.",
            automatic.interval_minutes
        );
    }
    match automatic.next_check_at.as_deref() {
        Some(at) => format!("다음 자동 확인: {}", seoul_time(Some(at), format)),
        None => "자동 확인을 준비하고 있습니다.".into(),
    }
}

pub(super) fn cycle_status(value: &Snapshot, notice: &str) -> String {
    if value.running {
        return "선택한 열람실을 확인하고 있습니다.".into();
    }
    if !notice.is_empty() {
        return notice.into();
    }
    if value
        .results
        .iter()
        .all(|room| room.status == RoomStatus::NotChecked)
    {
        return "지금 확인을 누르면 저장한 열람실을 한 번 확인합니다.".into();
    }
    let counts: Vec<_> = [
        (RoomStatus::Ready, "수와 번호 확인"),
        (RoomStatus::CountOnly, "수만 확인"),
        (RoomStatus::Failed, "확인 실패"),
        (RoomStatus::Cancelled, "확인 취소"),
        (RoomStatus::NotChecked, "아직 확인하지 않음"),
    ]
    .into_iter()
    .filter_map(|(status, label)| {
        let count = value
            .results
            .iter()
            .filter(|room| room.status == status)
            .count();
        (count > 0).then(|| format!("{label} {count}곳"))
    })
    .collect();
    format!("열람실 확인이 끝났습니다. {}.", counts.join(", "))
}

pub(super) fn notification_policy_status(
    proactive: bool,
    notifications_enabled: Option<bool>,
    authorization: Authorization,
) -> &'static str {
    if !proactive {
        return "알림·백그라운드 확장 기능이 꺼져 있어 좌석 알림을 보내지 않습니다.";
    }
    match notifications_enabled {
        None => return "전체 알림 설정을 확인하지 못했습니다.",
        Some(false) => return "전체 운영체제 알림이 꺼져 있어 좌석 알림을 보내지 않습니다.",
        Some(true) => {}
    }
    match authorization {
        Authorization::Authorized | Authorization::Provisional | Authorization::Ephemeral =>
            "운영체제 알림 권한이 허용되어 있습니다.",
        Authorization::Denied => "운영체제 알림 권한이 거부되어 있습니다. 알림 설정에서 허용해 주세요.",
        Authorization::NotDetermined => "운영체제 알림 권한을 아직 허용하지 않았습니다. 알림 설정에서 직접 권한을 확인해 주세요.",
        Authorization::Unavailable => "이 환경에서는 운영체제 알림을 사용할 수 없습니다.",
        Authorization::Unknown => "운영체제 알림 권한을 확인할 수 없습니다.",
    }
}

pub(super) fn favorite_availability(
    favorites: &[u32],
    result: Option<&SeatData>,
    now: Timestamp,
) -> String {
    if favorites.is_empty() {
        return "선호 좌석을 저장하면 확인된 빈 번호를 ★로 강조합니다.".into();
    }
    let Some(data) = result else {
        return "이번 확인에서 선호 좌석의 빈자리 여부를 알지 못했습니다.".into();
    };
    let Some(numbers) = &data.seat_numbers else {
        return "번호를 확인하지 못해 선호 좌석의 빈자리 여부를 알 수 없습니다.".into();
    };
    let available: Vec<_> = numbers
        .iter()
        .copied()
        .filter(|number| favorites.contains(number))
        .collect();
    if stale(&data.source_time, now) {
        let label = if available.is_empty() {
            "없음".into()
        } else {
            format!("{}번", join_numbers(&available))
        };
        format!("이전 확인 기준 빈 선호 좌석: {label}. 현재 빈자리 여부는 확인되지 않았습니다.")
    } else if available.is_empty() {
        "이번 확인에서 빈 선호 좌석이 없습니다.".into()
    } else {
        format!("이번 확인에서 빈 선호 좌석: {}번", join_numbers(&available))
    }
}

pub(super) fn seat_number_line(
    data: &SeatData,
    favorites: &[u32],
    search: Search,
) -> (String, Option<usize>) {
    let Some(numbers) = &data.seat_numbers else {
        return ("확인할 수 없음 · 빈 좌석 수만 확인됨".into(), None);
    };
    if search == Search::Invalid {
        return ("검색 번호를 확인해 주세요.".into(), None);
    }
    let filtered: Vec<_> = numbers
        .iter()
        .filter(|&&number| search == Search::Empty || search == Search::Number(number))
        .map(|number| {
            if favorites.contains(number) {
                format!("★ {number}")
            } else {
                number.to_string()
            }
        })
        .collect();
    let count = (search != Search::Empty).then_some(filtered.len());
    let line = if !filtered.is_empty() {
        format!("{}번", filtered.join(", "))
    } else if data.remaining == 0 {
        "빈 좌석 없음".into()
    } else {
        "검색한 번호가 빈 좌석 목록에 없습니다.".into()
    };
    (line, count)
}
