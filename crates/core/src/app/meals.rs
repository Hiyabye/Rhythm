//! The 식단 page of the `meals` extension (#318).

use super::App;
use crate::{extensions::MEALS, storage};

pub struct Meals<'a>(pub(super) &'a App);

impl Meals<'_> {
    /// The dormitory menu's current and next week. Menu weeks come only from
    /// the feed; this starts no network work.
    pub async fn weeks(&self) -> Result<storage::meals::Meals, String> {
        self.0
            .with_extension(MEALS, |s| {
                // Menu weeks are Korean dates; the page opens on today there.
                let today = crate::time::KST
                    .to_datetime(jiff::Timestamp::now())
                    .date()
                    .to_string();
                s.meal_weeks(&today)
            })
            .await
    }
}
