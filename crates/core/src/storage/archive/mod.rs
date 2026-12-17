//! The archive tables: documents, their revisions and user state, and the
//! resources each revision references. Boards and groups are in `sources`,
//! listing and search in `search`, excerpts in `excerpt`.
use super::{trash::NOT_TRASHED, Store, NOW};
use crate::archive::model::*;
use rusqlite::{params, Connection, OptionalExtension, Row};
use sha2::{Digest, Sha256};

pub(super) mod excerpt;
pub(super) mod search;
mod sources;

use excerpt::{excerpt, without_image_placeholders};

/// The error for a notice id that is not in the archive. The agent CLI
/// returns it as it is (its exact-JSON test pins it); the desktop words it
/// with the app's glossary.
pub const NOTICE_MISSING: &str = "보관된 공지를 찾을 수 없습니다.";

macro_rules! item_columns {
    ($snippet:literal) => {
        concat!("d.id,d.source_id,", source_label!(), ",d.title,d.author,d.category,d.published_at,d.collected_at,COALESCE(u.is_read,0),COALESCE(u.saved,0),d.historical,", $snippet, ",CASE WHEN EXISTS(SELECT 1 FROM resources a WHERE a.document_id=d.id AND a.revision_id=(SELECT MAX(r.id) FROM document_revisions r WHERE r.document_id=d.id) AND a.status<>'downloaded') THEN 'missing_resources' ELSE 'archived' END,EXISTS(SELECT 1 FROM trashed_documents t WHERE t.document_id=d.id)")
    };
}
/// The snippet column is the whole body, which `excerpt` narrows around a match.
const ITEM_COLUMNS: &str = item_columns!("d.body_text");
/// Without search terms the excerpt is the body's first 240 characters after
/// `without_image_placeholders`. Twice that, plus one to tell whether the body
/// goes on, leaves room for the placeholders it drops. Avoids loading every
/// full body. Keep the length in step with `PREVIEW_CHARS`.
const ITEM_PREVIEW_COLUMNS: &str = item_columns!("substr(d.body_text,1,481)");
/// The characters of `ITEM_PREVIEW_COLUMNS`' body prefix, without its extra one.
const PREVIEW_CHARS: usize = 480;
const ITEM_FROM: &str = "documents d JOIN sources s ON s.id=d.source_id LEFT JOIN document_state u ON u.document_id=d.id";
const RESOURCE_COLUMNS: &str = "id,url,filename,kind,status,mime,bytes,local_path,sha256,error";

fn item_row(row: &Row<'_>) -> rusqlite::Result<DocumentItem> {
    Ok(DocumentItem {
        id: row.get(0)?,
        source_id: row.get(1)?,
        source_name: row.get(2)?,
        title: row.get(3)?,
        author: row.get(4)?,
        category: row.get(5)?,
        published_at: row.get(6)?,
        collected_at: row.get(7)?,
        is_read: row.get(8)?,
        saved: row.get(9)?,
        historical: row.get(10)?,
        snippet: row.get(11)?,
        content_status: row.get(12)?,
        trashed: row.get(13)?,
    })
}
fn resource_row(row: &Row<'_>) -> rusqlite::Result<ResourceRecord> {
    Ok(ResourceRecord {
        id: row.get(0)?,
        url: row.get(1)?,
        filename: row.get(2)?,
        kind: row.get(3)?,
        status: row.get(4)?,
        mime: row.get(5)?,
        bytes: row.get::<_, Option<i64>>(6)?.map(|bytes| bytes as u64),
        local_path: row.get(7)?,
        sha256: row.get(8)?,
        error: row.get(9)?,
    })
}
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
pub(super) fn public_url(value: &str) -> bool {
    web_url(value, false)
}
pub(super) fn web_url(value: &str, allow_http: bool) -> bool {
    value.len() <= 8192
        && url::Url::parse(value).is_ok_and(|url| {
            (url.scheme() == "https" || (allow_http && url.scheme() == "http"))
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
}
fn require_changed(changed: usize) -> Result<(), String> {
    if changed == 0 {
        Err("보관된 항목을 찾을 수 없습니다.".into())
    } else {
        Ok(())
    }
}
/// The bounds a fetched article must stay within before it is archived.
pub(super) fn check_article(source_id: &str, article: &ArticleInput) -> Result<(), String> {
    let empty_body = article.body_text.trim().is_empty() && article.body_html.trim().is_empty();
    let invalid_unsupported_body = article.unsupported_body
        && (!crate::archive::parser::metadata_only_allowed(source_id)
            || !empty_body
            || article.resources.iter().any(|r| r.kind == "image"));
    if !valid_id(&article.external_id)
        || article.title.trim().is_empty()
        || article.title.len() > 16_384
        || article.original.len() > 8 * 1024 * 1024
        || article.body_html.len() > 8 * 1024 * 1024
        || article.body_text.len() > 8 * 1024 * 1024
        || !public_url(&article.canonical_url)
        || article.published_at.trim().is_empty()
        || article.resources.len() > 256
        || invalid_unsupported_body
        || (empty_body && article.resources.is_empty() && !article.unsupported_body)
    {
        return Err("공지의 식별자, 본문 또는 크기를 확인해 주세요.".into());
    }
    article.resources.iter().try_for_each(check_resource)
}
/// A resource reference fit to store. Retaining a safe reference is not
/// permission to fetch it: the transport separately enforces HTTPS and exact
/// approved hosts.
pub(super) fn valid_reference(url: &str, filename: &str) -> bool {
    web_url(url, true) && filename.len() <= 4096
}
fn check_resource(resource: &ResourceInput) -> Result<(), String> {
    if valid_reference(&resource.url, &resource.filename)
        && ["image", "attachment"].contains(&resource.kind.as_str())
    {
        Ok(())
    } else {
        Err("첨부 자료의 주소나 종류를 확인해 주세요.".into())
    }
}
/// Adds a reference to a revision. Bytes already downloaded for the same URL
/// and role are reused; image and attachment access have different validation
/// limits. This avoids a download, not a remote-byte recheck: local access
/// still verifies integrity.
pub(super) fn insert_resource(
    connection: &Connection,
    document_id: i64,
    revision_id: i64,
    url: &str,
    filename: &str,
    kind: &str,
) -> Result<(), String> {
    connection
        .execute(
            "INSERT OR IGNORE INTO resources(document_id,revision_id,url,filename,kind) VALUES(?1,?2,?3,?4,?5)",
            params![document_id, revision_id, url, filename, kind],
        )
        .map_err(|e| e.to_string())?;
    connection
        .execute(
            "UPDATE resources SET (status,mime,bytes,local_path,sha256,error)=(SELECT status,mime,bytes,local_path,sha256,NULL FROM resources prior WHERE prior.document_id=?1 AND prior.url=?3 AND prior.kind=?4 AND prior.status='downloaded' AND prior.revision_id<>?2 ORDER BY prior.id DESC LIMIT 1) WHERE document_id=?1 AND revision_id=?2 AND url=?3 AND status<>'downloaded' AND EXISTS(SELECT 1 FROM resources prior WHERE prior.document_id=?1 AND prior.url=?3 AND prior.kind=?4 AND prior.status='downloaded' AND prior.revision_id<>?2)",
            params![document_id, revision_id, url, kind],
        )
        .map_err(|e| e.to_string())?;
    Ok(())
}
/// The given resource files that no remaining row uses. Files are
/// content-addressed, so another notice may still use one.
pub(super) fn unused_files(
    connection: &Connection,
    paths: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut seen = std::collections::HashSet::new();
    let mut orphaned = Vec::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        let used: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM resources WHERE local_path=?1)",
                [&path],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !used {
            orphaned.push(path);
        }
    }
    Ok(orphaned)
}

/// Drops the local model's vectors and classifications of a revision whose
/// body was filled in place, so classification recomputes them from the body.
pub(super) fn drop_local_vectors(
    connection: &Connection,
    document_id: i64,
    revision_id: i64,
) -> Result<(), String> {
    for table in ["notice_classifications", "notice_embeddings"] {
        connection
            .execute(
                &format!("DELETE FROM {table} WHERE document_id=?1 AND revision_id=?2"),
                params![document_id, revision_id],
            )
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}
pub(super) fn meaningful_hash(article: &ArticleInput) -> Result<String, String> {
    let resources: Vec<_> = article
        .resources
        .iter()
        .map(|r| (&r.url, &r.filename, &r.kind))
        .collect();
    let encoded = serde_json::to_vec(&(
        &article.canonical_url,
        &article.title,
        &article.author,
        &article.category,
        &article.published_at,
        &article.body_html,
        &article.body_text,
        resources,
    ))
    .map_err(|e| e.to_string())?;
    Ok(crate::sha256_hex(Sha256::digest(encoded)))
}

impl Store {
    /// Documents of a source whose current revision has a file to (re)download,
    /// newest first. Terminal states (unsupported, too large) are not retried,
    /// and a notice in 휴지통 spends no download budget.
    pub fn documents_missing_resources(&self, source: &str) -> Result<Vec<i64>, String> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT d.id FROM documents d WHERE d.source_id=?1 AND {NOT_TRASHED} AND EXISTS(
                    SELECT 1 FROM resources r WHERE r.document_id=d.id
                      AND r.revision_id=(SELECT MAX(id) FROM document_revisions WHERE document_id=d.id)
                      AND r.status IN ('pending','failed'))
                 ORDER BY d.published_at DESC,d.id DESC"
            ))
            .map_err(|e| e.to_string())?;
        let ids = statement
            .query_map([source], |row| row.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        ids
    }
    pub fn resource_source(&self, id: i64) -> Result<String, String> {
        self.connection
            .query_row(
                "SELECT d.source_id FROM resources r JOIN documents d ON d.id=r.document_id WHERE r.id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| "첨부 자료를 찾을 수 없습니다.".into())
    }
    pub fn document_id(&self, source: &str, external: &str) -> Result<Option<i64>, String> {
        self.connection
            .query_row(
                "SELECT id FROM documents WHERE source_id=?1 AND external_id=?2",
                params![source, external],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    pub fn latest_original(&self, document_id: i64) -> Result<String, String> {
        self.connection
            .query_row(
                "SELECT original FROM document_revisions
                 WHERE document_id=?1 ORDER BY id DESC LIMIT 1",
                [document_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    /// Adds references the latest revision lacks because an earlier parser did
    /// not recognize them in the same stored response. Existing rows keep their state.
    pub fn attach_resources(
        &self,
        document_id: i64,
        resources: &[ResourceInput],
    ) -> Result<(), String> {
        for resource in resources {
            check_resource(resource)?;
            self.connection
                .execute(
                    "INSERT OR IGNORE INTO resources(document_id,revision_id,url,filename,kind)
                     VALUES(?1,(SELECT MAX(id) FROM document_revisions WHERE document_id=?1),?2,?3,?4)",
                    params![document_id, resource.url, resource.filename, resource.kind],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// The newest downloaded copy of a document's attachment at this URL.
    pub fn downloaded_attachment(
        &self,
        document_id: i64,
        url: &str,
    ) -> Result<Option<i64>, String> {
        self.connection
            .query_row(
                "SELECT id FROM resources WHERE document_id=?1 AND url=?2
                   AND kind='attachment' AND status='downloaded' ORDER BY id DESC LIMIT 1",
                params![document_id, url],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    /// Fills the empty body of the latest revision in place with text derived
    /// from its own attachments. The response did not change, so this is no new
    /// revision: freshness and change notices stay as they were, and the hash
    /// matches a later fetch of the same response. Title-only embeddings of that
    /// revision are dropped so classification recomputes them. Returns false,
    /// changing nothing, when the latest revision already has a body; the
    /// caller then archives the text as a new revision instead.
    pub fn fill_body(&self, document_id: i64, article: &ArticleInput) -> Result<bool, String> {
        if article.body_text.trim().is_empty()
            || article.body_html.len() > 8 * 1024 * 1024
            || article.body_text.len() > 8 * 1024 * 1024
        {
            return Err("공지의 식별자, 본문 또는 크기를 확인해 주세요.".into());
        }
        let hash = meaningful_hash(article)?;
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let revision: Option<i64> = transaction
            .query_row(
                "SELECT r.id FROM document_revisions r
                 WHERE r.id=(SELECT MAX(id) FROM document_revisions WHERE document_id=?1)
                   AND r.body_html='' AND r.body_text=''",
                [document_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(revision) = revision else {
            return Ok(false);
        };
        // `body_hash` stays the empty body's, as the collector, which never
        // reads the PDF, describes this revision.
        transaction
            .execute(
                "UPDATE document_revisions SET body_html=?2,body_text=?3,content_hash=?4 WHERE id=?1",
                params![revision, article.body_html, article.body_text, hash],
            )
            .map_err(|e| e.to_string())?;
        require_changed(
            transaction
                .execute(
                    "UPDATE documents SET body_html=?2,body_text=?3,content_hash=?4 WHERE id=?1",
                    params![document_id, article.body_html, article.body_text, hash],
                )
                .map_err(|e| e.to_string())?,
        )?;
        drop_local_vectors(&transaction, document_id, revision)?;
        super::notice_dates::extract(&transaction, document_id)?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok(true)
    }
    /// The source and listing identity a document was archived under.
    pub fn document_entry(&self, document_id: i64) -> Result<(String, ListingEntry), String> {
        self.connection
            .query_row(
                "SELECT source_id,external_id,canonical_url FROM documents WHERE id=?1",
                [document_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        ListingEntry {
                            external_id: row.get(1)?,
                            url: row.get(2)?,
                            pinned: false,
                            modified_at: None,
                            title: None,
                        },
                    ))
                },
            )
            .map_err(|_| "보관된 항목을 찾을 수 없습니다.".into())
    }
    pub fn resource_document(&self, resource_id: i64) -> Result<i64, String> {
        self.connection
            .query_row(
                "SELECT document_id FROM resources WHERE id=?1",
                [resource_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    /// True when the archived notice already carries the listing's own change
    /// timestamp. A sitemap-backed family uses this to skip a request instead of
    /// revalidating every article on each incremental run.
    pub fn listing_unchanged(
        &self,
        source: &str,
        external: &str,
        modified_at: &str,
    ) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT modified_at FROM documents WHERE source_id=?1 AND external_id=?2",
                params![source, external],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(|stored| stored.flatten().is_some_and(|value| value == modified_at))
            .map_err(|e| e.to_string())
    }
    pub fn upsert_article(
        &self,
        source_id: &str,
        article: &ArticleInput,
        historical: bool,
    ) -> Result<(i64, bool), String> {
        if !self.source(source_id)?.definition.supported {
            return Err("공지의 식별자, 본문 또는 크기를 확인해 주세요.".into());
        }
        check_article(source_id, article)?;
        let hash = meaningful_hash(article)?;
        if self.notice_deleted(source_id, &article.external_id)? {
            return Err("영구 삭제한 공지라 다시 보관하지 않습니다.".into());
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let existing: Option<(i64, String)> = transaction
            .query_row(
                "SELECT id,content_hash FROM documents WHERE source_id=?1 AND external_id=?2",
                params![source_id, article.external_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        if let Some((id, old_hash)) = &existing {
            if *old_hash == hash {
                transaction.execute(&format!("UPDATE documents SET checked_at={NOW},etag=?2,last_modified=?3,modified_at=?4 WHERE id=?1"),params![id,article.etag,article.last_modified,article.modified_at]).map_err(|e|e.to_string())?;
                transaction.commit().map_err(|e| e.to_string())?;
                return Ok((*id, false));
            }
        }
        transaction.execute(&format!("INSERT INTO documents(source_id,external_id,canonical_url,title,author,category,published_at,modified_at,body_html,body_text,content_hash,etag,last_modified,historical) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) ON CONFLICT(source_id,external_id) DO UPDATE SET canonical_url=excluded.canonical_url,title=excluded.title,author=excluded.author,category=excluded.category,published_at=excluded.published_at,modified_at=excluded.modified_at,body_html=excluded.body_html,body_text=excluded.body_text,content_hash=excluded.content_hash,etag=excluded.etag,last_modified=excluded.last_modified,checked_at={NOW}"),params![source_id,article.external_id,article.canonical_url,article.title,article.author,article.category,article.published_at,article.modified_at,article.body_html,article.body_text,hash,article.etag,article.last_modified,historical]).map_err(|e|e.to_string())?;
        let id: i64 = transaction
            .query_row(
                "SELECT id FROM documents WHERE source_id=?1 AND external_id=?2",
                params![source_id, article.external_id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        transaction.execute("INSERT INTO document_revisions(document_id,canonical_url,title,author,category,published_at,modified_at,original,body_html,body_text,content_hash,body_hash) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",params![id,article.canonical_url,article.title,article.author,article.category,article.published_at,article.modified_at,article.original,article.body_html,article.body_text,hash,rhythm_feed::body_hash(&article.body_text)]).map_err(|e|e.to_string())?;
        let revision_id = transaction.last_insert_rowid();
        if existing.is_some() {
            transaction
                .execute(
                    "UPDATE documents SET last_revision_at=(
                        SELECT collected_at FROM document_revisions WHERE id=?2
                     ) WHERE id=?1",
                    params![id, revision_id],
                )
                .map_err(|e| e.to_string())?;
        }
        transaction
            .execute(
                "INSERT OR IGNORE INTO document_state(document_id) VALUES(?1)",
                [id],
            )
            .map_err(|e| e.to_string())?;
        for resource in &article.resources {
            insert_resource(
                &transaction,
                id,
                revision_id,
                &resource.url,
                &resource.filename,
                &resource.kind,
            )?;
        }
        super::notice_dates::extract(&transaction, id)?;
        transaction.commit().map_err(|e| e.to_string())?;
        Ok((id, true))
    }
    pub fn document(&self, id: i64, revision_id: Option<i64>) -> Result<DocumentDetail, String> {
        let mut item = self
            .connection
            .query_row(
                &format!("SELECT {ITEM_PREVIEW_COLUMNS} FROM {ITEM_FROM} WHERE d.id=?1"),
                [id],
                item_row,
            )
            .map_err(|_| NOTICE_MISSING.to_string())?;
        let mut statement=self.connection.prepare("SELECT id,collected_at,content_hash FROM document_revisions WHERE document_id=?1 ORDER BY id DESC").map_err(|e|e.to_string())?;
        let revisions = statement
            .query_map([id], |r| {
                Ok(RevisionInfo {
                    id: r.get(0)?,
                    collected_at: r.get(1)?,
                    content_hash: r.get(2)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let selected = revision_id
            .or_else(|| revisions.first().map(|r| r.id))
            .ok_or("보관된 버전을 찾을 수 없습니다.")?;
        // A feed revision without an original holds only the feed's excerpt.
        let (canonical_url,body_html,body_text,summary_only): (String, String, String, bool)=self.connection.query_row("SELECT canonical_url,body_html,body_text,title,author,category,published_at,original='' AND revision_hash IS NOT NULL FROM document_revisions WHERE id=?1 AND document_id=?2",params![selected,id],|r| {
            item.title=r.get(3)?; item.author=r.get(4)?; item.category=r.get(5)?; item.published_at=r.get(6)?;
            Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(7)?))
        }).map_err(|_|"이 공지에 해당하는 보관 버전을 찾을 수 없습니다.".to_string())?;
        let mut resource_statement=self.connection.prepare(&format!("SELECT {RESOURCE_COLUMNS} FROM resources WHERE document_id=?1 AND revision_id=?2 ORDER BY id")).map_err(|e|e.to_string())?;
        let resources = resource_statement
            .query_map(params![id, selected], resource_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        item.content_status = if resources.iter().all(|r| r.status == "downloaded") {
            "archived"
        } else {
            "missing_resources"
        }
        .into();
        item.snippet = excerpt(&body_text, &[], false);
        // Before its body is fetched the reader shows this text as the summary.
        let body_text = if summary_only {
            without_image_placeholders(&body_text).into_owned()
        } else {
            body_text
        };
        let removed = self
            .connection
            .query_row(
                "SELECT removed_at IS NOT NULL FROM documents WHERE id=?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        Ok(DocumentDetail {
            item,
            canonical_url,
            body_html,
            body_text,
            summary_only,
            removed,
            revision_id: selected,
            revisions,
            resources,
        })
    }
    pub fn set_document_state(
        &self,
        id: i64,
        is_read: Option<bool>,
        saved: Option<bool>,
    ) -> Result<(), String> {
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let was_saved = if saved.is_some() {
            tx.query_row(
                "SELECT saved FROM document_state WHERE document_id=?1",
                [id],
                |row| row.get::<_, bool>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .ok_or("보관된 항목을 찾을 수 없습니다.")?
        } else {
            false
        };
        let saved_changed = saved.is_some_and(|value| value != was_saved);
        let activity_sequence = if saved_changed {
            Some(super::personalization::next_activity_sequence(&tx)?)
        } else {
            None
        };
        require_changed(
            tx.execute(
                &format!(
                    "UPDATE document_state SET
                     is_read=COALESCE(?2,is_read),
                     saved=COALESCE(?3,saved),
                     read_at=CASE WHEN ?2 THEN {NOW} WHEN ?2=0 THEN NULL ELSE read_at END,
                     saved_at=CASE WHEN ?3=1 AND saved=0 THEN {NOW}
                                   WHEN ?3=0 THEN NULL ELSE saved_at END
                     WHERE document_id=?1"
                ),
                params![id, is_read, saved],
            )
            .map_err(|e| e.to_string())?,
        )?;
        if saved == Some(false) {
            tx.execute(
                "DELETE FROM personalization_evidence WHERE document_id=?1 AND kind='saved'",
                [id],
            )
            .map_err(|e| e.to_string())?;
        } else if saved == Some(true) && !was_saved {
            let learning_enabled: bool = tx
                .query_row(
                    "SELECT learning_enabled FROM personalization_profile WHERE id=1",
                    [],
                    |row| row.get(0),
                )
                .map_err(|e| e.to_string())?;
            if learning_enabled {
                let (title, category): (String, Option<String>) = tx
                    .query_row(
                        "SELECT title,category FROM documents WHERE id=?1",
                        [id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .map_err(|e| e.to_string())?;
                let sequence = activity_sequence
                    .ok_or_else(|| "저장 활동 순서를 확인할 수 없습니다.".to_string())?;
                super::personalization::insert_evidence(
                    &tx,
                    id,
                    "saved",
                    sequence,
                    &title,
                    category.as_deref(),
                )?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        if saved_changed {
            self.recompute_learned()?;
        }
        Ok(())
    }
    pub fn resource(&self, id: i64) -> Result<ResourceRecord, String> {
        self.connection
            .query_row(
                &format!("SELECT {RESOURCE_COLUMNS} FROM resources WHERE id=?1"),
                [id],
                resource_row,
            )
            .map_err(|_| "보관된 첨부 자료를 찾을 수 없습니다.".into())
    }
    pub fn pending_resources(&self, document_id: i64) -> Result<Vec<ResourceRecord>, String> {
        let mut statement=self.connection.prepare(&format!("SELECT {RESOURCE_COLUMNS} FROM resources WHERE document_id=?1 AND revision_id=(SELECT MAX(id) FROM document_revisions WHERE document_id=?1) AND status<>'downloaded' ORDER BY id")).map_err(|e|e.to_string())?;
        let result = statement
            .query_map([document_id], resource_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        result
    }
    /// Inserts one resource row for deterministic tests, outside the sync path.
    #[cfg(any(test, feature = "test-support"))]
    pub fn add_resource_for_test(
        &self,
        document_id: i64,
        revision_id: i64,
        url: &str,
        filename: &str,
        kind: &str,
    ) -> Result<i64, String> {
        self.connection
            .execute(
                "INSERT INTO resources(document_id,revision_id,url,filename,kind) VALUES(?1,?2,?3,?4,?5)",
                params![document_id, revision_id, url, filename, kind],
            )
            .map_err(|e| e.to_string())?;
        Ok(self.connection.last_insert_rowid())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn resource_result(
        &self,
        id: i64,
        status: &str,
        mime: Option<&str>,
        bytes: Option<u64>,
        local_path: Option<&str>,
        hash: Option<&str>,
        error: Option<&str>,
    ) -> Result<(), String> {
        if ![
            "pending",
            "downloaded",
            "failed",
            "too_large",
            "unsupported",
        ]
        .contains(&status)
            || bytes.is_some_and(|n| n > i64::MAX as u64)
            || (status == "downloaded" && (local_path.is_none() || hash.is_none()))
            || local_path.is_some_and(|path| {
                path.is_empty()
                    || path.contains(['\\', ':'])
                    || std::path::Path::new(path).is_absolute()
                    || std::path::Path::new(path)
                        .components()
                        .any(|component| !matches!(component, std::path::Component::Normal(_)))
            })
        {
            return Err("첨부 자료의 저장 상태나 경로를 확인해 주세요.".into());
        }
        require_changed(self.connection.execute("UPDATE resources SET status=?2,mime=?3,bytes=?4,local_path=?5,sha256=?6,error=?7 WHERE id=?1",params![id,status,mime,bytes.map(|value|value as i64),local_path,hash,error]).map_err(|e|e.to_string())?)
    }
}
