//! Seeding through the feed's own apply paths, for the desktop view tests
//! (#353): feed notices, meal weeks, and sync outcomes are stored the way
//! a sync stores them, with no network.
use super::{FeedResult, Store};
use rhythm_feed::{
    manifest::{EmbeddingInfo, Snapshot},
    record::{BodyState, Entry, Notice, Record, Removal},
    FileRef, Manifest, Revision, FORMAT,
};
use std::collections::HashSet;

impl Store {
    /// Mirrors one notice of `source_id` as a first sync does (a snapshot,
    /// which replaces every earlier feed notice): its title and `excerpt`,
    /// its body still at the school, read. With `removed`, the notice is
    /// saved and a later segment removes it, as the feed does for a notice
    /// the school deleted (a saved one stays, marked removed). Returns the
    /// notice's document ID.
    pub fn feed_notice_for_test(
        &self,
        source_id: &str,
        external_id: &str,
        title: &str,
        excerpt: &str,
        removed: bool,
    ) -> Result<i64, String> {
        let canonical_url = format!("https://www.sogang.ac.kr/ko/detail/{external_id}");
        let published_at = "2026-11-20";
        let revised_at = "2026-11-20T01:00:00.000Z";
        let notice = Notice {
            source_id: source_id.into(),
            external_id: external_id.into(),
            revision_hash: rhythm_feed::revision_hash(&Revision {
                canonical_url: &canonical_url,
                title,
                author: None,
                category: None,
                published_at,
                body_text: excerpt,
                resources: &[],
            }),
            canonical_url,
            title: title.into(),
            author: None,
            category: None,
            published_at: published_at.into(),
            modified_at: None,
            body_state: BodyState::Normal,
            excerpt: excerpt.into(),
            body_hash: None,
            resources: Vec::new(),
            dates: Vec::new(),
            dates_version: 1,
            historical: false,
            first_seen_at: revised_at.into(),
            revised_at: revised_at.into(),
        };
        let entry = |seq, record| Entry {
            seq,
            record: Some(record),
        };
        self.feed_apply_snapshot(1, &[entry(1, Record::Notice(Box::new(notice)))], &[])?;
        let id = self
            .document_id(source_id, external_id)?
            .ok_or("피드 공지를 보관하지 못했습니다.")?;
        if removed {
            self.set_document_state(id, None, Some(true))?;
            let removal = Removal {
                source_id: source_id.into(),
                external_id: external_id.into(),
                removed_at: "2026-11-21T01:00:00.000Z".into(),
            };
            self.feed_apply_segment(
                2,
                2,
                &[entry(2, Record::Remove(removal))],
                &[],
                true,
                &HashSet::new(),
            )?;
        }
        Ok(id)
    }

    /// Mirrors a menu week through a full snapshot that replaces earlier feed
    /// state. Use either this helper or `feed_notice_for_test` in a seed.
    pub fn meal_week_for_test(&self, week: rhythm_feed::record::MealWeek) -> Result<(), String> {
        self.feed_apply_snapshot(
            1,
            &[Entry {
                seq: 1,
                record: Some(Record::MealWeek(Box::new(week))),
            }],
            &[],
        )?;
        Ok(())
    }

    /// Records a sync that accepted a manifest generated at `generated_at`
    /// (RFC 3339) and ended with `result`, as the feed sync does.
    pub fn feed_status_for_test(
        &self,
        generated_at: &str,
        result: FeedResult,
    ) -> Result<(), String> {
        let manifest = Manifest {
            format: FORMAT.into(),
            generated_at: generated_at.into(),
            moved_to: None,
            embedding: EmbeddingInfo {
                model: "model".into(),
                scope: "model#test".into(),
                dimensions: 1024,
                canary: None,
            },
            boards: Vec::new(),
            calendars: Vec::new(),
            meals: Vec::new(),
            snapshot: Snapshot {
                through_seq: 1,
                records: FileRef::new("snapshots/1.jsonl.zst".into(), b"x"),
                vectors: None,
            },
            segments: Vec::new(),
        };
        self.feed_accept(&manifest, "https://feed.invalid/")?;
        self.feed_record(result, None)
    }
}
