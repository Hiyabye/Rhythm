//! Seeding through the feed's own apply paths, for the desktop view tests
//! (#353): feed notices, meal weeks, and sync outcomes are stored the way
//! a sync stores them, with no network.
use super::{article_revision_hash, FeedResult, Store};
use crate::archive::model::ArticleInput;
use rhythm_feed::{
    manifest::{EmbeddingInfo, Snapshot},
    record::{BodyState, Classification, Entry, Notice, Record, Removal},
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
        let canonical_url = match crate::archive::parser::main_board(source_id) {
            Some(board) => crate::archive::parser::main_canonical(board, external_id).into(),
            None => format!("https://www.sogang.ac.kr/ko/detail/{external_id}"),
        };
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
            .ok_or("받은 공지를 저장하지 못했습니다.")?;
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

    /// Mirrors classified notices with their bodies already cached, as if
    /// they had been opened offline after a sync. Applies a full snapshot
    /// that replaces earlier feed notices.
    pub fn cached_feed_notices_for_test(
        &self,
        notices: &[(&str, ArticleInput, &str)],
    ) -> Result<Vec<i64>, String> {
        let mut entries = Vec::with_capacity(notices.len() * 2);
        for (source, article, category) in notices {
            let revision_hash = article_revision_hash(article);
            let seen_at = format!("{}T09:00:00.000Z", article.published_at);
            entries.push(Entry {
                seq: entries.len() as u64 + 1,
                record: Some(Record::Notice(Box::new(Notice {
                    source_id: (*source).into(),
                    external_id: article.external_id.clone(),
                    revision_hash: revision_hash.clone(),
                    canonical_url: article.canonical_url.clone(),
                    title: article.title.clone(),
                    author: article.author.clone(),
                    category: article.category.clone(),
                    published_at: article.published_at.clone(),
                    modified_at: None,
                    body_state: BodyState::Normal,
                    excerpt: article.body_text.clone(),
                    body_hash: None,
                    resources: Vec::new(),
                    dates: Vec::new(),
                    dates_version: 1,
                    historical: false,
                    first_seen_at: seen_at.clone(),
                    revised_at: seen_at,
                }))),
            });
            entries.push(Entry {
                seq: entries.len() as u64 + 1,
                record: Some(Record::Classification(Classification {
                    source_id: (*source).into(),
                    external_id: article.external_id.clone(),
                    revision_hash,
                    scope: format!("{}#test", crate::storage::intelligence::FEED_MODEL),
                    category: (*category).into(),
                    score: 0.75,
                    margin: 0.125,
                    low_confidence: false,
                })),
            });
        }
        self.feed_apply_snapshot(entries.len() as u64, &entries, &[])?;
        notices
            .iter()
            .map(|(source, article, _)| {
                let id = self
                    .document_id(source, &article.external_id)?
                    .ok_or("받은 공지를 저장하지 못했습니다.")?;
                self.fill_feed_body(id, article, true)?;
                // The revision insert defaults to SQLite's wall clock. Keep
                // the reader's archive timestamp fixed to the fixture's date.
                self.connection
                    .execute(
                        "UPDATE document_revisions
                         SET collected_at=(SELECT collected_at FROM documents WHERE id=?1)
                         WHERE document_id=?1",
                        [id],
                    )
                    .map_err(|error| error.to_string())?;
                Ok(id)
            })
            .collect()
    }

    /// Mirrors a menu week through a full snapshot that replaces earlier feed
    /// state. Use only one snapshot helper in a seed (`meal_week_for_test`,
    /// `feed_notice_for_test` or `cached_feed_notices_for_test`).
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
        self.feed_status_with_boards_for_test(generated_at, result, &[])
    }

    /// The same with board health in the accepted manifest, for the failing
    /// board list and the warning marks of a view test: each board is its
    /// source id, last success time, consecutive failures and whether its
    /// history is complete.
    pub fn feed_status_with_boards_for_test(
        &self,
        generated_at: &str,
        result: FeedResult,
        boards: &[(&str, Option<&str>, u32, bool)],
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
            boards: boards
                .iter()
                .map(
                    |(source_id, last_success_at, consecutive_failures, history_complete)| {
                        rhythm_feed::manifest::BoardHealth {
                            source_id: (*source_id).into(),
                            last_success_at: last_success_at.map(Into::into),
                            consecutive_failures: *consecutive_failures,
                            history_complete: *history_complete,
                        }
                    },
                )
                .collect(),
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
