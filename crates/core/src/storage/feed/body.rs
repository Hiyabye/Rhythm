//! Filling an opened feed notice's body from the school (#177): the article
//! replaces the feed's excerpt in the same revision.
use super::super::{
    archive::{check_article, drop_local_vectors, insert_resource, meaningful_hash, unused_files},
    notice_dates, Store, NOTICE_MISSING,
};
use crate::archive::model::{ArticleInput, ListingEntry, ResourceRecord};
use rhythm_feed::Revision;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

/// The feed's `revision_hash` of a fetched article, as the collector computes it.
pub fn article_revision_hash(article: &ArticleInput) -> String {
    let resources: Vec<(&str, &str, &str)> = article
        .resources
        .iter()
        .map(|r| (r.url.as_str(), r.filename.as_str(), r.kind.as_str()))
        .collect();
    rhythm_feed::revision_hash(&Revision {
        canonical_url: &article.canonical_url,
        title: &article.title,
        author: article.author.as_deref(),
        category: article.category.as_deref(),
        published_at: &article.published_at,
        body_text: &article.body_text,
        resources: &resources,
    })
}

/// What filling an opened notice's body changed.
#[derive(Debug, Default, PartialEq)]
pub struct Filled {
    /// The school's text is not the revision the feed described.
    pub revised: bool,
    /// Resource files no remaining notice uses, as in `Applied`.
    pub orphaned: Vec<String>,
}

impl Store {
    /// The source and listing identity of a notice whose body has not been
    /// fetched yet, or `None` when there is nothing to fetch: the body is
    /// here, or the source deleted the notice.
    pub fn pending_body(&self, document_id: i64) -> Result<Option<(String, ListingEntry)>, String> {
        let pending: Option<bool> = self
            .connection
            .query_row(
                "SELECT body_pending=1 AND removed_at IS NULL FROM documents WHERE id=?1",
                [document_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match pending {
            None => Err(NOTICE_MISSING.into()),
            Some(false) => Ok(None),
            Some(true) => self.document_entry(document_id).map(Some),
        }
    }

    /// The source, listing identity and not yet attempted (`pending`)
    /// resources of an opened notice's latest revision, or `None` when there
    /// is nothing to download: the body has not arrived (its fetch brings
    /// the final references), the source deleted the notice, or every file
    /// was tried. Failed files wait for an explicit retry.
    pub fn pending_downloads(
        &self,
        document_id: i64,
    ) -> Result<Option<(String, ListingEntry, Vec<ResourceRecord>)>, String> {
        let ready: Option<bool> = self
            .connection
            .query_row(
                "SELECT body_pending=0 AND removed_at IS NULL FROM documents WHERE id=?1",
                [document_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        match ready {
            None => return Err(NOTICE_MISSING.into()),
            Some(false) => return Ok(None),
            Some(true) => {}
        }
        let pending: Vec<ResourceRecord> = self
            .pending_resources(document_id)?
            .into_iter()
            .filter(|r| r.status == "pending")
            .collect();
        if pending.is_empty() {
            return Ok(None);
        }
        let (source, entry) = self.document_entry(document_id)?;
        Ok(Some((source, entry, pending)))
    }

    /// Fills the latest revision of an opened feed notice in place with the
    /// article fetched from the school (#177). It stays the same revision,
    /// so freshness and notifications are unchanged. With `compare` the
    /// article's `revision_hash` decides whether the school's text is the
    /// revision the feed described; without it (a PDF-viewer notice, whose
    /// body is the PDF's text) the feed's `revision_hash` and `body_hash` are
    /// kept, so its next revision compares with what the collector saw. A
    /// revised text takes its own hashes, so the feed's later record of that
    /// revision keeps this body. Nothing changes when the body arrived
    /// meanwhile (another open) or the notice left the feed.
    pub fn fill_feed_body(
        &self,
        document_id: i64,
        article: &ArticleInput,
        compare: bool,
    ) -> Result<Filled, String> {
        let (source_id, entry) = self.document_entry(document_id)?;
        check_article(&source_id, article)?;
        if article.external_id != entry.external_id {
            return Err("공지의 식별자, 본문 또는 크기를 확인해 주세요.".into());
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let current: Option<String> = transaction
            .query_row(
                "SELECT revision_hash FROM documents WHERE id=?1 AND body_pending=1 AND removed_at IS NULL",
                [document_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(current) = current else {
            return Ok(Filled::default());
        };
        let fetched = article_revision_hash(article);
        let revised = compare && fetched != current;
        let revision_hash = if revised { fetched } else { current };
        let content_hash = meaningful_hash(article)?;
        let revision: i64 = transaction
            .query_row(
                "SELECT MAX(id) FROM document_revisions WHERE document_id=?1",
                [document_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "UPDATE document_revisions SET canonical_url=?2,title=?3,author=?4,category=?5,
                   published_at=?6,modified_at=?7,original=?8,body_html=?9,body_text=?10,
                   content_hash=?11,revision_hash=?12,body_hash=COALESCE(?13,body_hash)
                 WHERE id=?1",
                params![
                    revision,
                    article.canonical_url,
                    article.title,
                    article.author,
                    article.category,
                    article.published_at,
                    article.modified_at,
                    article.original,
                    article.body_html,
                    article.body_text,
                    content_hash,
                    revision_hash,
                    compare.then(|| rhythm_feed::body_hash(&article.body_text))
                ],
            )
            .map_err(|e| e.to_string())?;
        transaction
            .execute(
                "UPDATE documents SET canonical_url=?2,title=?3,author=?4,category=?5,published_at=?6,
                   modified_at=?7,body_html=?8,body_text=?9,content_hash=?10,revision_hash=?11,
                   body_state=?12,body_pending=0,etag=?13,last_modified=?14,
                   checked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                 WHERE id=?1",
                params![
                    document_id,
                    article.canonical_url,
                    article.title,
                    article.author,
                    article.category,
                    article.published_at,
                    article.modified_at,
                    article.body_html,
                    article.body_text,
                    content_hash,
                    revision_hash,
                    if article.unsupported_body {
                        "unsupported"
                    } else {
                        "normal"
                    },
                    article.etag,
                    article.last_modified
                ],
            )
            .map_err(|e| e.to_string())?;
        // The revision's references become the fetched ones. Unchanged URLs
        // keep their rows and download state.
        let urls: HashSet<&str> = article.resources.iter().map(|r| r.url.as_str()).collect();
        let stale: Vec<(i64, Option<String>)> = transaction
            .prepare("SELECT id,url,local_path FROM resources WHERE revision_id=?1")
            .and_then(|mut statement| {
                statement
                    .query_map([revision], |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()
            })
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|(_, url, _)| !urls.contains(url.as_str()))
            .map(|(id, _, path)| (id, path))
            .collect();
        let mut filled = Filled {
            revised,
            orphaned: Vec::new(),
        };
        for (id, path) in stale {
            transaction
                .execute("DELETE FROM resources WHERE id=?1", [id])
                .map_err(|e| e.to_string())?;
            filled.orphaned.extend(path);
        }
        for resource in &article.resources {
            insert_resource(
                &transaction,
                document_id,
                revision,
                &resource.url,
                &resource.filename,
                &resource.kind,
            )?;
        }
        // Local vectors of the excerpt are recomputed from the body. The
        // feed's vector stays until the feed describes a newer revision.
        drop_local_vectors(&transaction, document_id, revision)?;
        notice_dates::extract(&transaction, document_id)?;
        filled.orphaned = unused_files(&transaction, std::mem::take(&mut filled.orphaned))?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(filled)
    }
}
