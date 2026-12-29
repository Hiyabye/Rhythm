//! Boards and their settings groups: catalog refresh, subscriptions, the
//! effective subscription under groups, collection progress and skipped notices.
use super::super::{feed::state::FAILING_AFTER, is_sha256_hex, Store, NOW};
use super::{public_url, require_changed, valid_id};
use crate::archive::model::*;
use rusqlite::{params, Row};

const SOURCE_COLUMNS: &str = "id,name,organization,description,url,family,supported,subscribed,selected,group_id,last_attempt,last_success,last_error,next_page,history_complete,status,discovered,archived,failed,(SELECT COUNT(*) FROM skipped_articles k WHERE k.source_id=sources.id),(SELECT extension_id FROM source_extensions se WHERE se.source_id=sources.id),(SELECT COUNT(*) FROM documents d LEFT JOIN document_state u ON u.document_id=d.id WHERE d.source_id=sources.id AND COALESCE(u.is_read,0)=0 AND NOT EXISTS(SELECT 1 FROM trashed_documents trash WHERE trash.document_id=d.id)),\
EXISTS(SELECT 1 FROM feed_boards b WHERE b.source_id=sources.id),\
(SELECT last_success_at FROM feed_boards b WHERE b.source_id=sources.id),\
(SELECT consecutive_failures FROM feed_boards b WHERE b.source_id=sources.id),\
(SELECT history_complete FROM feed_boards b WHERE b.source_id=sources.id)";

/// `off`: every group that is off itself or lies under a group that is off.
const GROUPS_OFF: &str = "off(id) AS (SELECT id FROM source_groups WHERE enabled=0
    UNION SELECT g.id FROM source_groups g JOIN off ON g.parent_id=off.id)";

/// Recomputes the effective subscription of the grouped boards under `root`
/// (all grouped boards when `None`) and returns the ids that changed. Boards
/// without a group keep `subscribed` as written by `subscribe`.
fn reconcile_groups(
    connection: &rusqlite::Connection,
    root: Option<&str>,
) -> Result<Vec<String>, String> {
    let scope = "scope(id) AS (SELECT id FROM source_groups WHERE ?1 IS NULL OR id=?1
        UNION SELECT g.id FROM source_groups g JOIN scope ON g.parent_id=scope.id)";
    let effective = "(selected=1 AND supported=1 AND group_id NOT IN (SELECT id FROM off))";
    let mut statement = connection
        .prepare(&format!(
            "WITH RECURSIVE {GROUPS_OFF}, {scope}
             SELECT id FROM sources WHERE group_id IN (SELECT id FROM scope) AND subscribed<>{effective}"
        ))
        .map_err(|e| e.to_string())?;
    let changed = statement
        .query_map([root], |r| r.get::<_, String>(0))
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    connection
        .execute(
            &format!(
                "WITH RECURSIVE {GROUPS_OFF}, {scope}
                 UPDATE sources SET subscribed={effective} WHERE group_id IN (SELECT id FROM scope)"
            ),
            [root],
        )
        .map_err(|e| e.to_string())?;
    Ok(changed)
}

fn source_row(row: &Row<'_>) -> rusqlite::Result<SourceInfo> {
    Ok(SourceInfo {
        definition: SourceDefinition {
            id: row.get(0)?,
            name: row.get(1)?,
            organization: row.get(2)?,
            description: row.get(3)?,
            url: row.get(4)?,
            family: row.get(5)?,
            supported: row.get(6)?,
            group: row.get(9)?,
        },
        subscribed: row.get(7)?,
        selected: row.get(8)?,
        last_attempt: row.get(10)?,
        last_success: row.get(11)?,
        last_error: row.get(12)?,
        next_page: row.get(13)?,
        history_complete: row.get(14)?,
        status: row.get(15)?,
        discovered: row.get::<_, i64>(16)? as u64,
        archived: row.get::<_, i64>(17)? as u64,
        failed: row.get::<_, i64>(18)? as u64,
        skipped_count: row.get::<_, i64>(19)? as u64,
        skipped: Vec::new(),
        extension: row.get(20)?,
        unread: row.get::<_, i64>(21)? as u64,
        feed: if row.get(22)? {
            let consecutive_failures = row.get(24)?;
            Some(FeedBoardHealth {
                last_success_at: row.get(23)?,
                consecutive_failures,
                failing: consecutive_failures >= FAILING_AFTER,
                history_complete: row.get(25)?,
            })
        } else {
            None
        },
    })
}
/// Bounds the notices listed per source; the count covers all of them.
const SKIPPED_LISTED: i64 = 20;

impl Store {
    pub fn catalog(&self, definitions: &[SourceDefinition]) -> Result<Vec<SourceInfo>, String> {
        // Each source belongs to the extension of its family.
        for extension in [crate::extensions::NOTICES, crate::extensions::CYBERCAMPUS] {
            let owned: Vec<_> = definitions
                .iter()
                .filter(|d| crate::extensions::owner(&d.family) == extension)
                .cloned()
                .collect();
            self.catalog_for_extension(extension, &owned)?;
        }
        self.sources()
    }
    pub fn catalog_for_extension(
        &self,
        extension_id: &str,
        definitions: &[SourceDefinition],
    ) -> Result<Vec<SourceInfo>, String> {
        if !valid_id(extension_id) {
            return Err("확장 기능의 게시판 정의를 확인해 주세요.".into());
        }
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        for (position, group) in crate::archive::groups().iter().enumerate() {
            transaction
                .execute(
                    "INSERT INTO source_groups(id,name,parent_id,position) VALUES(?1,?2,?3,?4)
                     ON CONFLICT(id) DO UPDATE SET name=excluded.name,parent_id=excluded.parent_id,position=excluded.position",
                    params![group.id, group.name, group.parent, position as i64],
                )
                .map_err(|e| e.to_string())?;
        }
        for definition in definitions {
            if !valid_id(&definition.id)
                || definition.name.trim().is_empty()
                || !public_url(&definition.url)
            {
                return Err("게시판 정의를 확인해 주세요.".into());
            }
            transaction.execute("INSERT INTO sources(id,name,organization,description,url,family,supported,group_id) VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(id) DO UPDATE SET name=excluded.name,organization=excluded.organization,description=excluded.description,url=excluded.url,family=excluded.family,supported=excluded.supported,group_id=excluded.group_id",params![definition.id,definition.name,definition.organization,definition.description,definition.url,definition.family,definition.supported,definition.group]).map_err(|e|e.to_string())?;
            transaction
                .execute(
                    "INSERT INTO source_extensions(source_id,extension_id) VALUES(?1,?2)
                 ON CONFLICT(source_id) DO UPDATE SET extension_id=excluded.extension_id",
                    params![definition.id, extension_id],
                )
                .map_err(|e| e.to_string())?;
        }
        reconcile_groups(&transaction, None)?;
        transaction.commit().map_err(|e| e.to_string())?;
        self.sources()
    }
    pub fn source_groups(&self) -> Result<Vec<SourceGroup>, String> {
        let mut statement = self
            .connection
            .prepare("SELECT id,name,parent_id,enabled FROM source_groups ORDER BY position,id")
            .map_err(|e| e.to_string())?;
        let groups = statement
            .query_map([], |row| {
                Ok(SourceGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    parent: row.get(2)?,
                    enabled: row.get(3)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        groups
    }
    /// Turns a settings group on or off and returns the boards whose effective
    /// subscription changed, so the caller can stop or join their collection.
    pub fn set_source_group(&self, id: &str, enabled: bool) -> Result<Vec<SourceInfo>, String> {
        let transaction = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        let changed = transaction
            .execute(
                "UPDATE source_groups SET enabled=?2 WHERE id=?1",
                params![id, enabled],
            )
            .map_err(|e| e.to_string())?;
        if changed == 0 {
            return Err("게시판 그룹을 찾을 수 없습니다.".into());
        }
        let changed = reconcile_groups(&transaction, Some(id))?;
        transaction.commit().map_err(|e| e.to_string())?;
        changed.iter().map(|id| self.source(id)).collect()
    }
    pub(super) fn source_group(&self, id: &str) -> Result<(), String> {
        self.connection
            .query_row("SELECT 1 FROM source_groups WHERE id=?1", [id], |_| Ok(()))
            .map_err(|_| "게시판 그룹을 찾을 수 없습니다.".into())
    }
    pub fn sources(&self) -> Result<Vec<SourceInfo>, String> {
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {SOURCE_COLUMNS} FROM sources ORDER BY organization,name,id"
            ))
            .map_err(|e| e.to_string())?;
        let result = statement
            .query_map([], source_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        let mut sources = result?;
        for source in sources.iter_mut().filter(|s| s.skipped_count > 0) {
            source.skipped = self.skipped_articles(&source.definition.id, SKIPPED_LISTED)?;
        }
        Ok(sources)
    }
    fn skipped_articles(&self, source: &str, limit: i64) -> Result<Vec<SkippedArticle>, String> {
        let mut statement = self
            .connection
            .prepare(
                "SELECT k.external_id,k.url,k.reason,k.skipped_at,EXISTS(
                    SELECT 1 FROM documents d WHERE d.source_id=k.source_id AND d.external_id=k.external_id),
                   k.title
                 FROM skipped_articles k WHERE k.source_id=?1
                 ORDER BY k.skipped_at DESC,k.external_id LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![source, limit], |row| {
                Ok(SkippedArticle {
                    external_id: row.get(0)?,
                    url: row.get(1)?,
                    reason: row.get(2)?,
                    skipped_at: row.get(3)?,
                    archived: row.get(4)?,
                    title: row.get(5)?,
                })
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string());
        rows
    }
    /// Records a notice whose response was rejected for its content. A repeated
    /// rejection keeps the first skip time and the original historical marking.
    pub fn record_skipped(
        &self,
        source: &str,
        entry: &ListingEntry,
        historical: bool,
        reason: &str,
        response_sha256: &str,
    ) -> Result<(), String> {
        if !self.source(source)?.definition.supported
            || !valid_id(&entry.external_id)
            || !public_url(&entry.url)
            || reason.trim().is_empty()
            || reason.len() > 1024
            || !is_sha256_hex(response_sha256)
        {
            return Err("가져오지 못한 공지 정보를 확인해 주세요.".into());
        }
        let title = entry.title.as_deref().unwrap_or_default().trim();
        if title.chars().count() > 512 {
            return Err("가져오지 못한 공지 정보를 확인해 주세요.".into());
        }
        self.connection
            .execute(
                "INSERT INTO skipped_articles(source_id,external_id,url,historical,reason,response_sha256,title)
                 VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(source_id,external_id) DO UPDATE SET
                   url=excluded.url,reason=excluded.reason,response_sha256=excluded.response_sha256,
                   title=excluded.title",
                params![
                    source,
                    entry.external_id,
                    entry.url,
                    historical,
                    reason,
                    response_sha256,
                    title
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// Whether the notice was recorded as skipped with this very fingerprint.
    pub fn skipped_unchanged(
        &self,
        source: &str,
        external: &str,
        sha256: &str,
    ) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM skipped_articles
                   WHERE source_id=?1 AND external_id=?2 AND response_sha256=?3)",
                params![source, external, sha256],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())
    }
    pub fn clear_skipped(&self, source: &str, external: &str) -> Result<(), String> {
        self.connection
            .execute(
                "DELETE FROM skipped_articles WHERE source_id=?1 AND external_id=?2",
                params![source, external],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn source(&self, id: &str) -> Result<SourceInfo, String> {
        self.connection
            .query_row(
                &format!("SELECT {SOURCE_COLUMNS} FROM sources WHERE id=?1"),
                [id],
                source_row,
            )
            .map_err(|_| "등록된 게시판을 찾을 수 없습니다.".into())
    }
    /// Whether the extension that owns a source is on. A source that no
    /// extension maps never syncs.
    pub fn source_extension_enabled(&self, id: &str) -> Result<bool, String> {
        self.connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM source_extensions se
                   JOIN extension_preferences ep ON ep.extension_id=se.extension_id
                   WHERE se.source_id=?1 AND ep.enabled=1)",
                [id],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())
    }
    pub fn subscribe(&self, id: &str, subscribed: bool) -> Result<(), String> {
        let source = self.source(id)?;
        if subscribed && !source.definition.supported {
            return Err("아직 지원하지 않는 게시판입니다.".into());
        }
        let off: bool = self
            .connection
            .query_row(
                &format!(
                    "WITH RECURSIVE {GROUPS_OFF} SELECT EXISTS(SELECT 1 FROM off WHERE id=?1)"
                ),
                [&source.definition.group],
                |r| r.get(0),
            )
            .map_err(|e| e.to_string())?;
        if off {
            return Err("상위 그룹을 먼저 켜 주세요.".into());
        }
        self.connection
            .execute(
                "UPDATE sources SET selected=?2,subscribed=?2 WHERE id=?1",
                params![id, subscribed],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub fn source_progress(
        &self,
        id: &str,
        status: SourceStatus,
        next_page: u32,
        history_complete: bool,
        discovered: u64,
        archived: u64,
        failed: u64,
        error: Option<&str>,
        success: bool,
    ) -> Result<(), String> {
        if next_page == 0
            || [discovered, archived, failed]
                .iter()
                .any(|n| *n > i64::MAX as u64)
        {
            return Err("동기화 진행 상태를 확인해 주세요.".into());
        }
        require_changed(self.connection.execute(&format!("UPDATE sources SET status=?2,next_page=?3,history_complete=?4,discovered=?5,archived=?6,failed=?7,last_error=?8,last_attempt=CASE WHEN ?2='running' AND status<>'running' THEN {NOW} ELSE last_attempt END,previous_success=CASE WHEN ?9 THEN last_success ELSE previous_success END,last_success=CASE WHEN ?9 THEN {NOW} ELSE last_success END WHERE id=?1"),params![id,status,next_page,history_complete,discovered as i64,archived as i64,failed as i64,error,success]).map_err(|e|e.to_string())?)
    }
    pub fn reset_interrupted(&self) -> Result<(), String> {
        self.connection.execute("UPDATE sources SET status='interrupted',last_error='이전 가져오기가 중단되었습니다. 이어서 가져올 수 있습니다.' WHERE status='running'",[]).map_err(|e|e.to_string())?;
        Ok(())
    }
}
