//! Korean D-day wording and ordering shared by the 디데이 page and 오늘.

use jiff::civil::Date;
use rhythm_core::storage::dday::Countdown;

const WEEKDAYS: [&str; 7] = ["일", "월", "화", "수", "목", "금", "토"];

/// One countdown as the page or 오늘 shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct View {
    pub(crate) id: i64,
    pub(crate) title: String,
    pub(crate) target_day: String,
    pub(crate) target_label: String,
    pub(crate) badge: String,
}

pub(crate) fn target_label(day: Date) -> String {
    format!(
        "{}년 {}월 {}일 ({})",
        day.year(),
        day.month(),
        day.day(),
        WEEKDAYS[day.weekday().to_sunday_zero_offset() as usize]
    )
}

/// `D-day` on the target date, `D-N` before it and `D+N` after it.
pub(crate) fn badge(days: i64) -> String {
    match days {
        0 => "D-day".into(),
        days if days > 0 => format!("D-{days}"),
        days => format!("D+{}", -days),
    }
}

/// Upcoming countdowns first, nearest first; passed ones after, most recent
/// first. Rows on the same day keep their creation order.
pub(crate) fn views(entries: &[Countdown], today: Date) -> Vec<View> {
    let mut rows: Vec<(i64, View)> = entries
        .iter()
        .map(|entry| {
            let day = crate::clock::day(&entry.target_day);
            match day {
                Some(day) => {
                    let days = i64::from((day - today).get_days());
                    (
                        if days >= 0 {
                            days
                        } else {
                            i64::MAX / 2 + -days
                        },
                        View {
                            id: entry.id,
                            title: entry.title.clone(),
                            target_day: entry.target_day.clone(),
                            target_label: target_label(day),
                            badge: badge(days),
                        },
                    )
                }
                None => (
                    i64::MAX,
                    View {
                        id: entry.id,
                        title: entry.title.clone(),
                        target_day: entry.target_day.clone(),
                        target_label: entry.target_day.clone(),
                        badge: "날짜 확인 필요".into(),
                    },
                ),
            }
        })
        .collect();
    rows.sort_by_key(|(order, view)| (*order, view.id));
    rows.into_iter().map(|(_, view)| view).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::civil::date;

    fn entry(id: i64, title: &str, target_day: &str) -> Countdown {
        Countdown {
            id,
            title: title.into(),
            target_day: target_day.into(),
        }
    }

    #[test]
    fn dday_wording_changes_at_the_target_date() {
        let today = date(2026, 12, 30);
        let one = views(&[entry(1, "시험", "2026-12-31")], today);
        assert_eq!(one[0].badge, "D-1");
        assert_eq!(one[0].target_label, "2026년 12월 31일 (목)");
        let zero = views(&[entry(1, "시험", "2026-12-30")], today);
        assert_eq!(zero[0].badge, "D-day");
        let past = views(&[entry(1, "시험", "2026-12-29")], today);
        assert_eq!(past[0].badge, "D+1");
        assert_eq!(past[0].target_label, "2026년 12월 29일 (화)");
        assert_eq!(badge(0), "D-day");
        assert_eq!(badge(365), "D-365");
        assert_eq!(badge(-365), "D+365");
    }

    #[test]
    fn midnight_moves_the_value_without_changing_the_stored_day() {
        let entry = entry(7, "신청 마감", "2027-01-15");
        assert_eq!(
            views(std::slice::from_ref(&entry), date(2027, 1, 14))[0].badge,
            "D-1"
        );
        assert_eq!(
            views(std::slice::from_ref(&entry), date(2027, 1, 15))[0].badge,
            "D-day"
        );
        assert_eq!(
            views(std::slice::from_ref(&entry), date(2027, 1, 16))[0].badge,
            "D+1"
        );
        assert_eq!(
            views(&[entry], date(2027, 1, 16))[0].target_label,
            "2027년 1월 15일 (금)"
        );
    }

    #[test]
    fn upcoming_comes_nearest_first_and_passed_most_recent_first() {
        let today = date(2026, 12, 30);
        let entries = [
            entry(1, "지난주", "2026-12-20"),
            entry(2, "어제", "2026-12-29"),
            entry(3, "오늘", "2026-12-30"),
            entry(4, "내일", "2026-12-31"),
            entry(5, "다음 달", "2027-01-10"),
            entry(6, "내일 둘째", "2026-12-31"),
        ];
        let ordered: Vec<_> = views(&entries, today)
            .into_iter()
            .map(|view| (view.id, view.badge))
            .collect();
        assert_eq!(
            ordered,
            [
                (3, "D-day".into()),
                (4, "D-1".into()),
                (6, "D-1".into()),
                (5, "D-11".into()),
                (2, "D+1".into()),
                (1, "D+10".into()),
            ]
        );
    }

    #[test]
    fn year_boundary_and_leap_day_are_counted_in_whole_days() {
        let today = date(2026, 12, 31);
        let views = views(
            &[
                entry(1, "새해", "2027-01-01"),
                entry(2, "윤년", "2028-02-29"),
            ],
            today,
        );
        assert_eq!(views[0].badge, "D-1");
        assert_eq!(views[1].badge, "D-425");
    }

    #[test]
    fn an_unreadable_stored_day_stays_visible_without_panicking() {
        let views = views(&[entry(1, "망가진 날", "not-a-day")], date(2026, 12, 30));
        assert_eq!(views[0].target_label, "not-a-day");
        assert_eq!(views[0].badge, "날짜 확인 필요");
    }
}
