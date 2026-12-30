//! The 디데이 page and the 오늘 countdown summary of the `dday` extension
//! (#785). Every read and write needs the extension on, and the local store
//! is the only place a countdown goes.

use super::App;
use crate::{
    extensions::DDAY,
    storage::dday::{Countdown, CountdownInput},
};

pub struct Dday<'a>(pub(super) &'a App);

impl Dday<'_> {
    /// Every saved countdown, in target-date order.
    pub async fn list(&self) -> Result<Vec<Countdown>, String> {
        self.0.with_extension(DDAY, |s| s.countdowns()).await
    }

    pub async fn create(&self, input: &CountdownInput) -> Result<Countdown, String> {
        let input = input.clone();
        self.0
            .with_extension(DDAY, move |s| s.create_countdown(&input))
            .await
    }

    pub async fn update(&self, id: i64, input: &CountdownInput) -> Result<Countdown, String> {
        let input = input.clone();
        self.0
            .with_extension(DDAY, move |s| s.update_countdown(id, &input))
            .await
    }

    pub async fn delete(&self, id: i64) -> Result<(), String> {
        self.0
            .with_extension(DDAY, move |s| s.delete_countdown(id))
            .await
    }
}
