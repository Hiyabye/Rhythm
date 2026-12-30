//! User-made D-day countdowns (`dday` extension, #785). A countdown is a name
//! and a local calendar date; it never leaves this device and never enters
//! ranking, notifications or any archive query.
use super::Store;
use crate::extensions::DDAY;
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

/// The longest countdown name, in Unicode scalar values.
const MAX_TITLE: usize = 100;
/// How many countdowns one profile stores.
const MAX_COUNTDOWNS: i64 = 200;
const NOT_FOUND: &str = "디데이를 찾을 수 없습니다. 이미 삭제되었을 수 있습니다.";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Countdown {
    pub id: i64,
    pub title: String,
    pub target_day: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CountdownInput {
    pub title: String,
    pub target_day: String,
}

fn countdown(row: &Row<'_>) -> rusqlite::Result<Countdown> {
    Ok(Countdown {
        id: row.get(0)?,
        title: row.get(1)?,
        target_day: row.get(2)?,
    })
}

/// A strict `YYYY-MM-DD` civil date.
fn valid_day(value: &str) -> bool {
    value
        .parse::<jiff::civil::Date>()
        .is_ok_and(|day| day.to_string() == value)
}

fn validated(input: &CountdownInput) -> Result<(String, String), String> {
    let title = input.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return Err(format!(
            "디데이 이름은 1자에서 {MAX_TITLE}자 사이로 입력해 주세요."
        ));
    }
    let target_day = input.target_day.trim();
    if !valid_day(target_day) {
        return Err("디데이 날짜를 확인해 주세요.".into());
    }
    Ok((title.to_owned(), target_day.to_owned()))
}

impl Store {
    fn dday_on(&self) -> Result<(), String> {
        if self.enabled(DDAY)? {
            Ok(())
        } else {
            Err(crate::extensions::off_message(DDAY))
        }
    }

    /// Every countdown, by target date and then creation order.
    pub fn countdowns(&self) -> Result<Vec<Countdown>, String> {
        let mut statement = self
            .connection
            .prepare("SELECT id,title,target_day FROM countdowns ORDER BY target_day, id")
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], countdown)
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| e.to_string())
    }

    pub fn countdown(&self, id: i64) -> Result<Countdown, String> {
        self.connection
            .query_row(
                "SELECT id,title,target_day FROM countdowns WHERE id=?1",
                [id],
                countdown,
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| NOT_FOUND.into())
    }

    pub fn create_countdown(&self, input: &CountdownInput) -> Result<Countdown, String> {
        self.dday_on()?;
        let (title, target_day) = validated(input)?;
        let count: i64 = self
            .connection
            .query_row("SELECT COUNT(*) FROM countdowns", [], |row| row.get(0))
            .map_err(|e| e.to_string())?;
        if count >= MAX_COUNTDOWNS {
            return Err(format!(
                "디데이는 {MAX_COUNTDOWNS}개까지 저장할 수 있습니다. 지난 디데이를 지워 주세요."
            ));
        }
        self.connection
            .execute(
                "INSERT INTO countdowns(title,target_day) VALUES(?1,?2)",
                params![title, target_day],
            )
            .map_err(|e| e.to_string())?;
        self.countdown(self.connection.last_insert_rowid())
    }

    pub fn update_countdown(&self, id: i64, input: &CountdownInput) -> Result<Countdown, String> {
        self.dday_on()?;
        let (title, target_day) = validated(input)?;
        let changed = self
            .connection
            .execute(
                "UPDATE countdowns SET title=?2,target_day=?3,
                   updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id=?1",
                params![id, title, target_day],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err(NOT_FOUND.into());
        }
        self.countdown(id)
    }

    /// Deleting a countdown that is already gone succeeds, so a repeated click
    /// is harmless.
    pub fn delete_countdown(&self, id: i64) -> Result<(), String> {
        self.dday_on()?;
        self.connection
            .execute("DELETE FROM countdowns WHERE id=?1", [id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::Store;

    fn input(title: &str, target_day: &str) -> CountdownInput {
        CountdownInput {
            title: title.into(),
            target_day: target_day.into(),
        }
    }

    #[test]
    fn countdowns_start_off_and_survive_disable_and_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("db");
        let store = Store::open(&path).unwrap();
        assert!(!store.enabled(DDAY).unwrap(), "the countdown starts off");
        assert!(store
            .create_countdown(&input("기말고사", "2027-01-15"))
            .is_err());
        store.set_enabled(DDAY, true).unwrap();
        let created = store
            .create_countdown(&input("  기말고사  ", " 2027-01-15 "))
            .unwrap();
        assert_eq!(created.title, "기말고사");
        assert_eq!(created.target_day, "2027-01-15");

        store.set_enabled(DDAY, false).unwrap();
        assert!(store
            .update_countdown(created.id, &input("바뀐 이름", "2027-01-20"))
            .is_err());
        assert!(store.delete_countdown(created.id).is_err());
        assert_eq!(store.countdowns().unwrap(), std::slice::from_ref(&created));

        store.set_enabled(DDAY, true).unwrap();
        let updated = store
            .update_countdown(created.id, &input("기말고사", "2027-01-20"))
            .unwrap();
        assert_eq!(updated.target_day, "2027-01-20");
        drop(store);

        let reopened = Store::open(&path).unwrap();
        assert!(reopened.enabled(DDAY).unwrap());
        assert_eq!(
            reopened.countdowns().unwrap(),
            std::slice::from_ref(&updated)
        );
        reopened.delete_countdown(updated.id).unwrap();
        reopened.delete_countdown(updated.id).unwrap();
        assert!(reopened.countdowns().unwrap().is_empty());
    }

    #[test]
    fn countdowns_are_ordered_by_target_day_and_then_creation() {
        let (_directory, store) = crate::storage::temp_store();
        store.set_enabled(DDAY, true).unwrap();
        let later = store
            .create_countdown(&input("나중", "2027-03-01"))
            .unwrap();
        let same_first = store
            .create_countdown(&input("같은 날 하나", "2027-01-15"))
            .unwrap();
        let earlier = store
            .create_countdown(&input("더 이른 날", "2026-12-31"))
            .unwrap();
        let same_second = store
            .create_countdown(&input("같은 날 둘", "2027-01-15"))
            .unwrap();
        assert_eq!(
            store.countdowns().unwrap(),
            [earlier, same_first, same_second, later]
        );
    }

    #[test]
    fn countdown_input_is_validated_and_bounded() {
        let (_directory, store) = crate::storage::temp_store();
        store.set_enabled(DDAY, true).unwrap();
        for (title, day) in [
            ("", "2027-01-15"),
            ("   ", "2027-01-15"),
            (&"가".repeat(MAX_TITLE + 1), "2027-01-15"),
            ("시험", "2027-02-30"),
            ("시험", "2027-1-5"),
            ("시험", "not-a-day"),
            ("시험", ""),
        ] {
            assert!(
                store.create_countdown(&input(title, day)).is_err(),
                "{title:?} on {day:?}"
            );
        }
        let longest = "가".repeat(MAX_TITLE);
        assert!(store
            .create_countdown(&input(&longest, "2027-01-15"))
            .is_ok());
        assert_eq!(
            store
                .update_countdown(9_999, &input("없는 디데이", "2027-01-15"))
                .unwrap_err(),
            NOT_FOUND
        );
    }
}
