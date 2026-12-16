//! The tray's 열람실 현황 rows and tooltip.

use crate::clock::{self, ClockFormat, KST};
use jiff::Timestamp;
use rhythm_core::studium::model::{RoomStatus, Snapshot};

/// What the tray shows: one row per selected room and the tooltip. Empty
/// rows (Studium off) clear the submenu and leave the tooltip the product name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) rows: Vec<String>,
    pub(crate) tooltip: String,
}

impl Summary {
    pub(crate) fn of(snapshot: Option<&Snapshot>, now: i64, format: ClockFormat) -> Self {
        let rows = snapshot
            .map(|snapshot| summary_rows(snapshot, now, format))
            .unwrap_or_default();
        let tooltip = tray_tooltip(crate::PRODUCT_NAME, &rows);
        Self { rows, tooltip }
    }
}

/// Whether the tray must be replaced: only when the rows or the tooltip
/// change, since replacing the menu closes it while it is open.
pub(crate) fn changed(applied: Option<&Summary>, next: &Summary) -> bool {
    applied != Some(next)
}

/// Per selected room, in catalog order: the count and the source time (with
/// 오래됨 when it is over five minutes old or a minute ahead), or 미조회,
/// 확인 중, 조회 실패, 취소됨.
pub(crate) fn summary_rows(snapshot: &Snapshot, now: i64, format: ClockFormat) -> Vec<String> {
    snapshot
        .preferences
        .room_ids
        .iter()
        .filter_map(|id| {
            let room = snapshot.rooms.iter().find(|room| room.id == id)?;
            let value = snapshot.results.iter().find(|value| &value.room_id == id);
            let status = match value {
                Some(value) if value.status == RoomStatus::Loading => "확인 중".into(),
                Some(value)
                    if matches!(value.status, RoomStatus::Ready | RoomStatus::CountOnly) =>
                {
                    match &value.result {
                        Some(data) => {
                            let source = data.source_time.parse::<Timestamp>().ok();
                            let stale = source.as_ref().is_none_or(|time| {
                                !(-60..=300).contains(&now.saturating_sub(time.as_second()))
                            });
                            let time = source.map_or_else(
                                || "기준 시각 확인 안 됨".into(),
                                |time| seoul_minute(time, format),
                            );
                            format!(
                                "{}빈 {}석 · {time}{}",
                                if stale { "오래됨 · " } else { "" },
                                data.remaining,
                                if value.status == RoomStatus::CountOnly {
                                    " · 번호 확인 안 됨"
                                } else {
                                    ""
                                }
                            )
                        }
                        None => "아직 확인하지 않음".into(),
                    }
                }
                Some(value) if value.status == RoomStatus::Failed => "확인 실패".into(),
                Some(value) if value.status == RoomStatus::Cancelled => "취소됨".into(),
                _ => "아직 확인하지 않음".into(),
            };
            Some(format!("{} · {status}", room.label))
        })
        .collect()
}

/// `11/10 00:00` or `11/10 오전 12:00` in Korean time.
fn seoul_minute(time: Timestamp, format: ClockFormat) -> String {
    let local = KST.to_datetime(time);
    match format {
        ClockFormat::TwentyFour => local.strftime("%m/%d %H:%M").to_string(),
        ClockFormat::Twelve => format!(
            "{} {} {}",
            local.strftime("%m/%d"),
            clock::half(local.time()),
            local.strftime("%I:%M")
        ),
    }
}

/// `<product> · <first row>[ 외 N개 열람실]`, cut to 120 UTF-16 units (the
/// Windows tooltip limit is 128).
pub(crate) fn tray_tooltip(product: &str, rows: &[String]) -> String {
    let Some(first) = rows.first() else {
        return product.into();
    };
    let more = if rows.len() > 1 {
        format!(" 외 {}개 열람실", rows.len() - 1)
    } else {
        String::new()
    };
    format!("{product} · {first}{more}")
        .chars()
        .scan(0_usize, |count, character| {
            *count += character.len_utf16();
            (*count <= 120).then_some(character)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rhythm_core::studium::{
        model::{AutomaticStatus, Preferences, RoomState, SeatData},
        parser, rooms,
    };

    /// Every catalog room selected, one per state.
    fn fixture() -> Snapshot {
        let catalog = rooms::all();
        let statuses = [
            RoomStatus::Ready,
            RoomStatus::Ready,
            RoomStatus::CountOnly,
            RoomStatus::Failed,
            RoomStatus::Loading,
            RoomStatus::NotChecked,
            RoomStatus::Cancelled,
        ];
        Snapshot {
            preferences: Preferences {
                room_ids: catalog.iter().map(|room| room.id.to_owned()).collect(),
                view_room: "5".into(),
            },
            results: catalog
                .iter()
                .zip(statuses)
                .map(|(room, status)| RoomState {
                    room_id: room.id.into(),
                    status,
                    error: None,
                    checked_at: Some("2026-11-09T15:00:01Z".into()),
                    result: matches!(status, RoomStatus::Ready | RoomStatus::CountOnly).then(
                        || SeatData {
                            total: room.capacity,
                            used: room.capacity,
                            remaining: 0,
                            source_time: "2026-11-09T15:00:00Z".into(),
                            seat_numbers: (status == RoomStatus::Ready).then(Vec::new),
                            source_url: room.url(),
                            layout: None,
                            layout_error: None,
                        },
                    ),
                })
                .collect(),
            rooms: catalog,
            job_id: Some(42),
            running: true,
            automatic: AutomaticStatus {
                active: false,
                interval_minutes: 5,
                next_check_at: None,
                error: None,
            },
            favorites: Default::default(),
            alert_rules: Default::default(),
            alert_error: None,
        }
    }

    fn at(time: &str) -> i64 {
        parser::timestamp_seconds(time).unwrap()
    }

    #[test]
    fn rows_keep_catalog_order_a_verified_zero_and_every_unknown_state() {
        let rows = summary_rows(
            &fixture(),
            at("2026-11-09T15:00:00Z"),
            ClockFormat::TwentyFour,
        );
        assert_eq!(
            rows,
            [
                "로욜라 인벤툼 I · 빈 0석 · 11/10 00:00",
                "로욜라 인벤툼 II · 빈 0석 · 11/10 00:00",
                "K관 열람실 · 빈 0석 · 11/10 00:00 · 번호 확인 안 됨",
                "PA관 열람실 · 확인 실패",
                "J관 일반열람실 · 확인 중",
                "J관 노트북전용실 · 아직 확인하지 않음",
                "MA관 열람실 · 취소됨",
            ]
        );
    }

    #[test]
    fn unselected_rooms_and_a_result_without_data_are_left_out_or_unknown() {
        let mut snapshot = fixture();
        snapshot.preferences.room_ids = vec!["11".into(), "5".into()];
        snapshot.results[1].result = None;
        let rows = summary_rows(&snapshot, at("2026-11-09T15:00:00Z"), ClockFormat::Twelve);
        assert_eq!(
            rows,
            [
                "PA관 열람실 · 확인 실패",
                "로욜라 인벤툼 II · 아직 확인하지 않음"
            ]
        );
    }

    #[test]
    fn stale_rows_keep_the_source_time_instead_of_the_receive_time() {
        let snapshot = fixture();
        let rows = summary_rows(
            &snapshot,
            at("2026-11-09T15:05:01Z"),
            ClockFormat::TwentyFour,
        );
        assert_eq!(rows[0], "로욜라 인벤툼 I · 오래됨 · 빈 0석 · 11/10 00:00");
        assert_eq!(
            rows[2],
            "K관 열람실 · 오래됨 · 빈 0석 · 11/10 00:00 · 번호 확인 안 됨"
        );
        // Five minutes old is still fresh; more than a minute ahead is not.
        let fresh = summary_rows(
            &snapshot,
            at("2026-11-09T15:05:00Z"),
            ClockFormat::TwentyFour,
        );
        assert!(!fresh[0].contains("오래됨"));
        let ahead = summary_rows(
            &snapshot,
            at("2026-11-09T14:58:59Z"),
            ClockFormat::TwentyFour,
        );
        assert!(ahead[0].contains("오래됨"));
        let mut unreadable = snapshot;
        unreadable.results[0].result.as_mut().unwrap().source_time = "어제".into();
        assert_eq!(
            summary_rows(
                &unreadable,
                at("2026-11-09T15:00:00Z"),
                ClockFormat::TwentyFour
            )[0],
            "로욜라 인벤툼 I · 오래됨 · 빈 0석 · 기준 시각 확인 안 됨"
        );
    }

    #[test]
    fn source_times_follow_the_clock_setting_at_korean_midnight_and_noon() {
        let mut snapshot = fixture();
        let midnight = at("2026-11-09T15:00:00Z");
        assert_eq!(
            summary_rows(&snapshot, midnight, ClockFormat::Twelve)[0],
            "로욜라 인벤툼 I · 빈 0석 · 11/10 오전 12:00"
        );
        assert_eq!(
            summary_rows(&snapshot, midnight, ClockFormat::TwentyFour)[0],
            "로욜라 인벤툼 I · 빈 0석 · 11/10 00:00"
        );
        snapshot.results[0].result.as_mut().unwrap().source_time = "2026-11-09T03:00:00Z".into();
        let noon = at("2026-11-09T03:00:00Z");
        assert_eq!(
            summary_rows(&snapshot, noon, ClockFormat::Twelve)[0],
            "로욜라 인벤툼 I · 빈 0석 · 11/09 오후 12:00"
        );
        assert_eq!(
            summary_rows(&snapshot, noon, ClockFormat::TwentyFour)[0],
            "로욜라 인벤툼 I · 빈 0석 · 11/09 12:00"
        );
    }

    #[test]
    fn source_times_keep_a_padded_twelve_hour_hour() {
        let mut snapshot = fixture();
        snapshot.results[0].result.as_mut().unwrap().source_time = "2026-12-31T15:05:59.9Z".into();
        let now = at("2026-12-31T15:06:00Z");
        assert_eq!(
            summary_rows(&snapshot, now, ClockFormat::Twelve)[0],
            "로욜라 인벤툼 I · 빈 0석 · 01/01 오전 12:05"
        );
        snapshot.results[0].result.as_mut().unwrap().source_time =
            "2026-12-31T00:05:00+00:00".into();
        let now = at("2026-12-31T00:06:00Z");
        assert_eq!(
            summary_rows(&snapshot, now, ClockFormat::Twelve)[0],
            "로욜라 인벤툼 I · 빈 0석 · 12/31 오전 09:05"
        );
        assert_eq!(
            summary_rows(&snapshot, now, ClockFormat::TwentyFour)[0],
            "로욜라 인벤툼 I · 빈 0석 · 12/31 09:05"
        );
    }

    #[test]
    fn the_tooltip_names_the_first_room_and_is_bounded_in_utf16() {
        assert_eq!(tray_tooltip("Rhythm", &[]), "Rhythm");
        assert_eq!(tray_tooltip("Rhythm Validation", &[]), "Rhythm Validation");
        assert_eq!(
            tray_tooltip(
                "Rhythm Validation",
                &["PA관 열람실 · 아직 확인하지 않음".into()]
            ),
            "Rhythm Validation · PA관 열람실 · 아직 확인하지 않음"
        );
        assert_eq!(
            tray_tooltip("Rhythm", &["PA관 열람실 · 아직 확인하지 않음".into()]),
            "Rhythm · PA관 열람실 · 아직 확인하지 않음"
        );
        assert_eq!(
            tray_tooltip(
                "Rhythm",
                &[
                    "PA관 열람실 · 아직 확인하지 않음".into(),
                    "K관 열람실 · 확인 중".into()
                ]
            ),
            "Rhythm · PA관 열람실 · 아직 확인하지 않음 외 1개 열람실"
        );
        let rows = vec!["열람실😀".repeat(50); 7];
        let tooltip = tray_tooltip("Rhythm", &rows);
        assert!(tooltip.encode_utf16().count() <= 120);
        assert!(tooltip.encode_utf16().count() >= 119);
        assert!(tooltip.starts_with("Rhythm · 열람실😀"));
    }

    #[test]
    fn studium_off_clears_the_rows_and_resets_the_tooltip() {
        assert_eq!(
            Summary::of(None, 0, ClockFormat::Twelve),
            Summary {
                rows: Vec::new(),
                tooltip: crate::PRODUCT_NAME.into()
            }
        );
    }

    #[test]
    fn the_tray_is_replaced_only_when_rows_or_the_tooltip_change() {
        let snapshot = fixture();
        let now = at("2026-11-09T15:00:00Z");
        let first = Summary::of(Some(&snapshot), now, ClockFormat::TwentyFour);
        assert!(changed(None, &first));
        assert!(!changed(
            Some(&first),
            &Summary::of(Some(&snapshot), now + 30, ClockFormat::TwentyFour)
        ));
        // Ageing past five minutes adds 오래됨; the clock setting changes the time.
        assert!(changed(
            Some(&first),
            &Summary::of(Some(&snapshot), now + 301, ClockFormat::TwentyFour)
        ));
        assert!(changed(
            Some(&first),
            &Summary::of(Some(&snapshot), now, ClockFormat::Twelve)
        ));
        assert!(changed(
            Some(&first),
            &Summary::of(None, now, ClockFormat::TwentyFour)
        ));
    }
}
