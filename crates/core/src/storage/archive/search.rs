//! Listing and search over the archive: filters, the date-ordered and
//! relevance-ordered queries, AI category counts, 기회 deadlines and the
//! summary counts.
use super::super::intelligence::{
    cosine, decode_vector, vector_join, CURRENT_CATEGORY, FEED_MODEL, HAS_VECTOR, LATEST_REVISION,
    SIMILARITY_WINDOW, VECTOR_COLUMNS,
};
use super::super::{is_sha256_hex, trash::NOT_TRASHED, Store, NOW};
use super::excerpt::excerpt;
use super::{item_row, ITEM_COLUMNS, ITEM_FROM, ITEM_PREVIEW_COLUMNS, PREVIEW_CHARS};
use crate::archive::model::*;
use rhythm_embed::CATEGORIES;
use rusqlite::{params, params_from_iter, types::Value};

/// The AI categories the 기회 page lists (user decision, #87).
const OPPORTUNITY_CATEGORIES: [&str; 4] =
    ["공모전·대회", "인턴·채용", "교육·프로그램", "행사·활동"];
/// A notice's nearest deadline on or after the bound day, as `day` + `T` +
/// time (an untimed deadline sorts after timed ones on its day).
const NEXT_DEADLINE: &str = "SELECT MIN(n.day||'T'||COALESCE(n.time,'24:00')) FROM notice_dates n WHERE n.document_id=d.id AND n.kind='deadline' AND n.day>=?";

/// The query's side of 휴지통: only trashed notices for 휴지통, none otherwise.
fn trash_scope(query: &ArchiveQuery) -> String {
    match query.trashed {
        true => format!("NOT {NOT_TRASHED}"),
        false => NOT_TRASHED.to_owned(),
    }
}
/// Reciprocal rank fusion constant; 60 is the value from the original paper.
const RRF_K: f64 = 60.0;
/// Text matches fused with semantic hits; later text matches keep text order.
const RANKED_TEXT_HEAD: usize = 200;
/// Semantic hits per search. Measured on the 18 synthetic fixtures with
/// Qwen3-Embedding 0.6B (docs/AI_EVALUATION.md): keeping hits within 0.08 of
/// the best score and above 0.20 kept a relevant notice for every query.
const SEARCH_LIMIT: usize = 20;
const SEARCH_MIN_SCORE: f32 = 0.20;
const SEARCH_MARGIN: f32 = 0.08;

/// Validated whitespace-separated search terms.
pub fn search_terms(query: &str) -> Result<Vec<&str>, String> {
    // SQLite LIKE/FTS treat NUL as a terminator even in bound values.
    if query.contains('\0') {
        return Err("검색어에 사용할 수 없는 문자가 포함되어 있습니다.".into());
    }
    if query.chars().count() > 512 {
        return Err("검색어는 512자 이내로 입력해 주세요.".into());
    }
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.len() > 32 {
        return Err("검색 단어는 32개 이내로 입력해 주세요.".into());
    }
    Ok(terms)
}
/// Trigram FTS needs three characters; shorter terms rely on LIKE alone.
pub(in crate::storage) fn fts_expression(terms: &[&str]) -> Option<String> {
    let indexed: Vec<String> = terms
        .iter()
        .filter(|term| term.chars().count() >= 3)
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect();
    (!indexed.is_empty()).then(|| indexed.join(" AND "))
}
pub(in crate::storage) fn like_pattern(term: &str) -> String {
    format!(
        "%{}%",
        term.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}
/// Text conditions of an unranked query: indexed terms through FTS, every term
/// as a literal match.
fn push_text_filters(terms: &[&str], filters: &mut Vec<String>, values: &mut Vec<Value>) {
    if let Some(expression) = fts_expression(terms) {
        filters
            .push("d.id IN (SELECT rowid FROM documents_fts WHERE documents_fts MATCH ?)".into());
        values.push(expression.into());
    }
    push_like_filters(terms, filters, values);
}
/// LIKE is an exact literal-substring check and handles one/two-character Korean queries.
fn push_like_filters(terms: &[&str], filters: &mut Vec<String>, values: &mut Vec<Value>) {
    for term in terms {
        filters.push("(d.title LIKE ? ESCAPE '\\' OR d.body_text LIKE ? ESCAPE '\\')".into());
        let escaped = like_pattern(term);
        values.push(escaped.clone().into());
        values.push(escaped.into());
    }
}
fn id_list(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

impl Store {
    /// Source, category and state filters; text conditions are added separately.
    fn archive_filters_with(
        &self,
        query: &ArchiveQuery,
        visited: &[i64],
    ) -> Result<(Vec<String>, Vec<Value>), String> {
        let mut filters = vec![trash_scope(query)];
        let mut values: Vec<Value> = Vec::new();
        match (&query.source_id, &query.group_id) {
            (Some(_), Some(_)) => {
                return Err("게시판과 게시판 그룹을 함께 고를 수 없습니다.".into())
            }
            (Some(source), None) => {
                self.source(source)?;
                filters.push("d.source_id=?".into());
                values.push(source.clone().into());
            }
            (None, Some(group)) => {
                self.source_group(group)?;
                filters.push("d.source_id IN (SELECT id FROM sources WHERE group_id=?)".into());
                values.push(group.clone().into());
            }
            (None, None) => {}
        }
        if let Some(category) = &query.category {
            filters.push("d.category=?".into());
            values.push(category.clone().into());
        }
        if let Some(category) = &query.ai_category {
            if !CATEGORIES.contains(&category.as_str()) {
                return Err("AI 분류를 확인해 주세요.".into());
            }
            filters.push(format!("({CURRENT_CATEGORY})=?"));
            values.extend(self.classification_scope()?);
            values.push(category.clone().into());
        }
        if query.opportunities {
            // Like the AI 분류 chips, the page shows AI output only while the extension is on.
            if !self.enabled(crate::extensions::AI)? {
                return Err("AI 분류를 켜야 기회를 볼 수 있습니다.".into());
            }
            if query
                .ai_category
                .as_deref()
                .is_some_and(|category| !OPPORTUNITY_CATEGORIES.contains(&category))
            {
                return Err("AI 분류를 확인해 주세요.".into());
            }
            let marks = vec!["?"; OPPORTUNITY_CATEGORIES.len()].join(",");
            filters.push(format!("({CURRENT_CATEGORY}) IN ({marks})"));
            values.extend(self.classification_scope()?);
            values.extend(OPPORTUNITY_CATEGORIES.map(|category| Value::from(category.to_owned())));
            if !query.include_closed {
                // Closed: every deadline found in the text lies before today.
                // A notice without a deadline stays.
                filters.push("COALESCE((SELECT MAX(n.day) FROM notice_dates n WHERE n.document_id=d.id AND n.kind='deadline'),'9999')>=?".into());
                values.push(local_today().into());
            }
        }
        if query.saved_only {
            filters.push("COALESCE(u.saved,0)=1".into());
        }
        if query.unread_only {
            filters.push(if visited.is_empty() {
                "COALESCE(u.is_read,0)=0".into()
            } else {
                format!(
                    "(COALESCE(u.is_read,0)=0 OR d.id IN ({}))",
                    id_list(visited)
                )
            });
        }
        if query.subscribed_only {
            filters.push("d.source_id IN (SELECT id FROM sources WHERE subscribed=1)".into());
        }
        Ok((filters, values))
    }
    fn archive_filters(&self, query: &ArchiveQuery) -> Result<(Vec<String>, Vec<Value>), String> {
        self.archive_filters_with(query, &[])
    }

    /// Marks the chosen notices or every match as read in one transaction.
    /// Returns only rows whose state changed, for undo.
    pub fn mark_read_batch(
        &self,
        ids: Option<&[i64]>,
        query: &ArchiveQuery,
        semantic: Option<(&str, &[f32])>,
    ) -> Result<Vec<i64>, String> {
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        if query.trashed {
            return Err("휴지통에서는 읽음으로 표시할 수 없습니다.".into());
        }
        let terms = search_terms(&query.query)?;
        let (mut filters, mut values) = self.archive_filters(query)?;
        push_text_filters(&terms, &mut filters, &mut values);
        let semantic_ids = if ids.is_none() && !terms.is_empty() {
            match semantic {
                Some((model, vector)) => self.semantic_ids(query, model, vector, &[])?,
                None => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let selected = if let Some(ids) = ids {
            if ids.is_empty() {
                return Ok(Vec::new());
            }
            format!("d.id IN ({})", id_list(ids))
        } else if semantic_ids.is_empty() {
            filters.join(" AND ")
        } else {
            format!(
                "({}) OR d.id IN ({})",
                filters.join(" AND "),
                id_list(&semantic_ids)
            )
        };
        if ids.is_some() {
            values.clear();
        }
        let sql = format!("SELECT d.id FROM {ITEM_FROM} WHERE ({selected}) AND {NOT_TRASHED} AND COALESCE(u.is_read,0)=0");
        let changed = {
            let mut stmt = tx.prepare(&sql).map_err(|e| e.to_string())?;
            let rows = stmt
                .query_map(params_from_iter(values.iter()), |row| row.get::<_, i64>(0))
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?;
            rows
        };
        {
            let mut statement = tx.prepare(&format!("UPDATE document_state SET is_read=1,read_at={NOW} WHERE document_id=?1 AND is_read=0")).map_err(|e| e.to_string())?;
            for id in &changed {
                statement.execute([id]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())?;
        Ok(changed)
    }

    /// Reverts the read marks from a batch, without touching trashed notices.
    pub fn undo_read_batch(&self, ids: &[i64]) -> Result<(), String> {
        let tx = self
            .connection
            .unchecked_transaction()
            .map_err(|e| e.to_string())?;
        {
            let mut statement = tx.prepare("UPDATE document_state SET is_read=0,read_at=NULL WHERE document_id=?1 AND NOT EXISTS (SELECT 1 FROM trashed_documents WHERE document_id=?1)").map_err(|e| e.to_string())?;
            for id in ids {
                statement.execute([id]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    }

    pub fn archive_query(&self, query: &ArchiveQuery) -> Result<ArchivePage, String> {
        self.archive_query_with(query, &[])
    }

    fn archive_query_with(
        &self,
        query: &ArchiveQuery,
        visited: &[i64],
    ) -> Result<ArchivePage, String> {
        let terms = search_terms(&query.query)?;
        let (mut filters, mut values) = self.archive_filters_with(query, visited)?;
        push_text_filters(&terms, &mut filters, &mut values);
        let condition = filters.join(" AND ");
        let total: u64 = self
            .connection
            .query_row(
                &format!("SELECT COUNT(*) FROM {ITEM_FROM} WHERE {condition}"),
                params_from_iter(values.iter()),
                |r| r.get::<_, i64>(0).map(|count| count as u64),
            )
            .map_err(|e| e.to_string())?;
        let today = local_today();
        let order = if query.opportunities {
            // Display order only: dates never enter ranking or notifications.
            values.push(today.clone().into());
            format!("({NEXT_DEADLINE}) ASC NULLS LAST,d.published_at DESC,d.id DESC")
        } else if query.ascending {
            "d.published_at ASC,d.id ASC".to_owned()
        } else {
            "d.published_at DESC,d.id DESC".to_owned()
        };
        let limit = query.limit.unwrap_or(30).clamp(1, 100);
        let columns = if terms.is_empty() {
            ITEM_PREVIEW_COLUMNS
        } else {
            ITEM_COLUMNS
        };
        let sql = format!(
            "SELECT {columns} FROM {ITEM_FROM} WHERE {condition} ORDER BY {order} LIMIT ? OFFSET ?"
        );
        values.push(i64::from(limit).into());
        values.push(i64::from(query.offset).into());
        let mut statement = self.connection.prepare(&sql).map_err(|e| e.to_string())?;
        let mut items = statement
            .query_map(params_from_iter(values.iter()), item_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        for item in &mut items {
            let cut = terms.is_empty() && item.snippet.chars().count() > PREVIEW_CHARS;
            item.snippet = excerpt(&item.snippet, &terms, cut);
        }
        let deadlines = if query.opportunities {
            self.item_deadlines(&items, &today)?
        } else {
            Vec::new()
        };
        Ok(ArchivePage {
            items,
            total,
            categories: self.archive_categories(query)?,
            meaning_only: Vec::new(),
            semantic: false,
            ai_categories: self.ai_category_counts(query, &terms)?,
            deadlines,
        })
    }
    /// Each item's nearest deadline on or after `today`, else its latest passed one.
    fn item_deadlines(
        &self,
        items: &[DocumentItem],
        today: &str,
    ) -> Result<Vec<ItemDeadline>, String> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let ids = items.iter().map(|item| item.id).collect::<Vec<_>>();
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT document_id,day,time FROM notice_dates WHERE kind='deadline' AND document_id IN ({})
                 ORDER BY document_id,day,COALESCE(time,'24:00')",
                id_list(&ids)
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut chosen = std::collections::HashMap::<i64, ItemDeadline>::new();
        for (document_id, day, time) in rows {
            let closed = day.as_str() < today;
            // Rows ascend, so the first open row is the nearest and a later
            // closed row only replaces an earlier closed one.
            if chosen.get(&document_id).is_some_and(|found| !found.closed) {
                continue;
            }
            chosen.insert(
                document_id,
                ItemDeadline {
                    document_id,
                    day,
                    time,
                    closed,
                },
            );
        }
        Ok(ids.iter().filter_map(|id| chosen.remove(id)).collect())
    }
    /// Notices per AI category under the query's other filters and text terms.
    /// Relevance search may add notices found by meaning; they are not counted.
    fn ai_category_counts(
        &self,
        query: &ArchiveQuery,
        terms: &[&str],
    ) -> Result<Option<AiCategoryCounts>, String> {
        if !self.enabled(crate::extensions::AI)? {
            return Ok(None);
        }
        let unfiltered = ArchiveQuery {
            ai_category: None,
            ..query.clone()
        };
        let (mut filters, filter_values) = self.archive_filters(&unfiltered)?;
        let mut values = self.classification_scope()?;
        values.extend(filter_values);
        push_text_filters(terms, &mut filters, &mut values);
        let mut counts = std::collections::HashMap::<Option<String>, u64>::new();
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT {CURRENT_CATEGORY},COUNT(*) FROM {ITEM_FROM} WHERE {} GROUP BY 1",
                filters.join(" AND ")
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params_from_iter(values.iter()), |row| {
                Ok((row.get(0)?, row.get::<_, i64>(1)? as u64))
            })
            .map_err(|e| e.to_string())?;
        for row in rows {
            let (category, count) = row.map_err(|e| e.to_string())?;
            counts.insert(category, count);
        }
        Ok(Some(AiCategoryCounts {
            counts: CATEGORIES
                .iter()
                .map(|category| AiCategoryCount {
                    category: (*category).to_owned(),
                    count: counts
                        .get(&Some((*category).to_owned()))
                        .copied()
                        .unwrap_or(0),
                })
                .collect(),
            unclassified: counts.get(&None).copied().unwrap_or(0),
        }))
    }
    /// Categories within the query's source or group and on its side of
    /// 휴지통 (so 휴지통 offers the categories of trashed notices); the other
    /// filters are left out.
    fn archive_categories(&self, query: &ArchiveQuery) -> Result<Vec<String>, String> {
        let trash = trash_scope(query);
        let mut categories_statement=self.connection.prepare(&format!("SELECT DISTINCT d.category FROM documents d WHERE d.category IS NOT NULL AND d.category<>'' AND (?1 IS NULL OR d.source_id=?1) AND (?2 IS NULL OR d.source_id IN (SELECT id FROM sources WHERE group_id=?2)) AND {trash} ORDER BY d.category")).map_err(|e|e.to_string())?;
        let categories = categories_statement
            .query_map(params![query.source_id, query.group_id], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(categories)
    }
    /// Text matches in relevance order: title hits first, then FTS bm25 when an
    /// indexed term exists, then newest. `extra` is a trusted SQL condition
    /// built from integer IDs only.
    fn ranked_text_sql(
        &self,
        query: &ArchiveQuery,
        terms: &[&str],
        extra: &str,
        visited: &[i64],
    ) -> Result<(String, Vec<Value>, String, Vec<Value>), String> {
        let mut from = ITEM_FROM.to_string();
        let mut values = Vec::new();
        let fts = fts_expression(terms);
        if let Some(expression) = &fts {
            from.push_str(" JOIN (SELECT rowid AS fts_id,bm25(documents_fts) AS fts_rank FROM documents_fts WHERE documents_fts MATCH ?) f ON f.fts_id=d.id");
            values.push(expression.clone().into());
        }
        let (mut filters, filter_values) = self.archive_filters_with(query, visited)?;
        values.extend(filter_values);
        push_like_filters(terms, &mut filters, &mut values);
        filters.push(extra.to_owned());
        let mut order_values = Vec::new();
        let title_hits = terms
            .iter()
            .map(|term| {
                order_values.push(like_pattern(term).into());
                "(d.title LIKE ? ESCAPE '\\')"
            })
            .collect::<Vec<_>>()
            .join("+");
        let order = format!(
            "{title_hits} DESC,{}d.published_at DESC,d.id DESC",
            if fts.is_some() { "f.fts_rank," } else { "" }
        );
        Ok((
            format!("{from} WHERE {}", filters.join(" AND ")),
            values,
            order,
            order_values,
        ))
    }
    fn ranked_text_ids(
        &self,
        query: &ArchiveQuery,
        terms: &[&str],
        extra: &str,
        limit: usize,
        offset: usize,
        visited: &[i64],
    ) -> Result<Vec<i64>, String> {
        let (source, mut values, order, order_values) =
            self.ranked_text_sql(query, terms, extra, visited)?;
        values.extend(order_values);
        values.push((limit as i64).into());
        values.push((offset as i64).into());
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT d.id FROM {source} ORDER BY {order} LIMIT ? OFFSET ?"
            ))
            .map_err(|e| e.to_string())?;
        let ids = statement
            .query_map(params_from_iter(values.iter()), |row| row.get(0))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(ids)
    }
    /// Latest-revision vectors (the feed's for a feed notice, `model_sha256`'s
    /// for any other) that pass the non-text filters, newest
    /// `SIMILARITY_WINDOW` first, ranked by cosine to the query. A hit is kept
    /// only near the best one (see the constants).
    fn semantic_ids(
        &self,
        query: &ArchiveQuery,
        model_sha256: &str,
        vector: &[f32],
        visited: &[i64],
    ) -> Result<Vec<i64>, String> {
        if !is_sha256_hex(model_sha256) {
            return Err("검색 모델 식별자가 올바르지 않습니다.".into());
        }
        let (filters, filter_values) = self.archive_filters_with(query, visited)?;
        let mut values: Vec<Value> =
            vec![FEED_MODEL.to_owned().into(), model_sha256.to_owned().into()];
        values.extend(filter_values);
        values.push((SIMILARITY_WINDOW as i64).into());
        let mut statement = self
            .connection
            .prepare(&format!(
                "SELECT d.id,{VECTOR_COLUMNS} FROM {ITEM_FROM} {}
                 WHERE {HAS_VECTOR} AND {} ORDER BY d.published_at DESC,d.id DESC LIMIT ?",
                vector_join(LATEST_REVISION),
                filters.join(" AND ")
            ))
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params_from_iter(values.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(2)?,
                    row.get::<_, Vec<u8>>(3)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        // A damaged stored vector only drops that notice from the semantic side.
        let mut scored = rows
            .into_iter()
            .filter_map(|(id, dim, bytes)| {
                let stored = decode_vector(dim, &bytes).ok()?;
                let score = cosine(vector, &stored)?;
                score.is_finite().then_some((id, score))
            })
            .collect::<Vec<_>>();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        let Some(best) = scored.first().map(|(_, score)| *score) else {
            return Ok(Vec::new());
        };
        let floor = SEARCH_MIN_SCORE.max(best - SEARCH_MARGIN);
        Ok(scored
            .into_iter()
            .take_while(|(_, score)| *score >= floor)
            .take(SEARCH_LIMIT)
            .map(|(id, _)| id)
            .collect())
    }
    /// Search results in relevance order. Reciprocal rank fusion merges the
    /// first `RANKED_TEXT_HEAD` text matches with semantic hits when a query
    /// vector is given; later text matches follow in text order, so no text
    /// match is ever dropped. Without a query this is the date-ordered list.
    pub fn archive_ranked_query(
        &self,
        query: &ArchiveQuery,
        semantic: Option<(&str, &[f32])>,
    ) -> Result<ArchivePage, String> {
        self.archive_ranked_query_with(query, semantic, &[])
    }

    pub fn archive_reader_page(
        &self,
        query: &ArchiveQuery,
        semantic: Option<(&str, &[f32])>,
        visited: &[i64],
        ranked: bool,
    ) -> Result<ArchivePage, String> {
        if ranked {
            self.archive_ranked_query_with(query, semantic, visited)
        } else {
            self.archive_query_with(query, visited)
        }
    }

    fn archive_ranked_query_with(
        &self,
        query: &ArchiveQuery,
        semantic: Option<(&str, &[f32])>,
        visited: &[i64],
    ) -> Result<ArchivePage, String> {
        let terms = search_terms(&query.query)?;
        if terms.is_empty() {
            return self.archive_query_with(query, visited);
        }
        let text_head = self.ranked_text_ids(query, &terms, "1=1", RANKED_TEXT_HEAD, 0, visited)?;
        let text_total: u64 = {
            let (source, values, _, _) = self.ranked_text_sql(query, &terms, "1=1", visited)?;
            self.connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM {source}"),
                    params_from_iter(values.iter()),
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| e.to_string())? as u64
        };
        let semantic_hits = match semantic {
            Some((model_sha256, vector)) => {
                self.semantic_ids(query, model_sha256, vector, visited)?
            }
            None => Vec::new(),
        };
        let semantic_text = if semantic_hits.is_empty() {
            Vec::new()
        } else {
            self.ranked_text_ids(
                query,
                &terms,
                &format!("d.id IN ({})", id_list(&semantic_hits)),
                semantic_hits.len(),
                0,
                visited,
            )?
        };
        let mut fused = std::collections::HashMap::<i64, f64>::new();
        for list in [&text_head, &semantic_hits] {
            for (rank, id) in list.iter().enumerate() {
                *fused.entry(*id).or_default() += 1.0 / (RRF_K + rank as f64 + 1.0);
            }
        }
        let mut head = fused.into_iter().collect::<Vec<_>>();
        head.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.0.cmp(&a.0)));
        let head = head.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
        let text_in_head = text_head
            .iter()
            .chain(&semantic_text)
            .collect::<std::collections::HashSet<_>>()
            .len() as u64;
        let total = head.len() as u64 + text_total.saturating_sub(text_in_head);
        let limit = query.limit.unwrap_or(30).clamp(1, 100) as usize;
        let offset = query.offset as usize;
        let mut ids = head
            .iter()
            .skip(offset)
            .take(limit)
            .copied()
            .collect::<Vec<_>>();
        if !head.is_empty() && ids.len() < limit && offset + ids.len() >= head.len() {
            ids.extend(self.ranked_text_ids(
                query,
                &terms,
                &format!("d.id NOT IN ({})", id_list(&head)),
                limit - ids.len(),
                offset + ids.len() - head.len(),
                visited,
            )?);
        }
        let mut items = if ids.is_empty() {
            Vec::new()
        } else {
            let mut statement = self
                .connection
                .prepare(&format!(
                    "SELECT {ITEM_COLUMNS} FROM {ITEM_FROM} WHERE d.id IN ({})",
                    id_list(&ids)
                ))
                .map_err(|e| e.to_string())?;
            let mut found = statement
                .query_map([], item_row)
                .map_err(|e| e.to_string())?
                .map(|item| item.map(|item| (item.id, item)))
                .collect::<Result<std::collections::HashMap<_, _>, _>>()
                .map_err(|e| e.to_string())?;
            ids.iter()
                .filter_map(|id| found.remove(id))
                .collect::<Vec<_>>()
        };
        for item in &mut items {
            item.snippet = excerpt(&item.snippet, &terms, false);
        }
        Ok(ArchivePage {
            items,
            total,
            categories: self.archive_categories(query)?,
            meaning_only: semantic_hits
                .into_iter()
                .filter(|id| !semantic_text.contains(id))
                .collect(),
            semantic: semantic.is_some(),
            ai_categories: self.ai_category_counts(query, &terms)?,
            deadlines: Vec::new(),
        })
    }
    /// `new_since_sync` counts what the latest sync brought: Cybercampus
    /// notices collected since its previous successful run, and feed notices
    /// the collector first saw after the manifest accepted before the latest
    /// one (a feed notice's `collected_at` is that first sighting). The first
    /// feed sync has no previous manifest and counts nothing.
    /// Unread and new counts follow subscriptions like the feed pages;
    /// `unread_all` (검색), the archive and saved counts cover every notice.
    pub fn archive_summary(&self) -> Result<ArchiveSummary, String> {
        const CYBERCAMPUS: &str = crate::archive::catalog::CYBERCAMPUS_SOURCE_ID;
        let due_today = self.opportunities_due_today()?;
        self.connection.query_row(&format!("SELECT COUNT(*),COALESCE(SUM(s.subscribed=1 AND COALESCE(u.is_read,0)=0),0),COALESCE(SUM(COALESCE(u.is_read,0)=0),0),COALESCE(SUM(COALESCE(u.saved,0)=1),0),COALESCE(SUM(s.subscribed=1 AND d.historical=0 AND CASE WHEN d.source_id='{CYBERCAMPUS}' THEN d.collected_at>=COALESCE(s.previous_success,'1970') ELSE d.from_feed=1 AND d.collected_at>COALESCE((SELECT previous_generated_at FROM feed_state WHERE id=1),'9999') END),0),(SELECT COALESCE(SUM(bytes),0) FROM (SELECT MAX(bytes) bytes FROM resources WHERE status='downloaded' GROUP BY local_path)),(SELECT COUNT(*) FROM trashed_documents) FROM documents d JOIN sources s ON s.id=d.source_id LEFT JOIN document_state u ON u.document_id=d.id WHERE {NOT_TRASHED}"),[],|r|Ok(ArchiveSummary {documents:r.get::<_,i64>(0)? as u64,unread:r.get::<_,i64>(1)? as u64,unread_all:r.get::<_,i64>(2)? as u64,saved:r.get::<_,i64>(3)? as u64,new_since_sync:r.get::<_,i64>(4)? as u64,resource_bytes:r.get::<_,i64>(5)? as u64,trashed:r.get::<_,i64>(6)? as u64,due_today})).map_err(|e|e.to_string())
    }
    /// The 기회 rows labelled 오늘 마감: an open opportunity of a subscribed
    /// source with a deadline today. Zero while the AI extension is off,
    /// since the page shows AI output only then.
    fn opportunities_due_today(&self) -> Result<u64, String> {
        if !self.enabled(crate::extensions::AI)? {
            return Ok(0);
        }
        let (mut filters, mut values) = self.archive_filters(&ArchiveQuery {
            opportunities: true,
            subscribed_only: true,
            ..ArchiveQuery::default()
        })?;
        filters.push(
            "EXISTS (SELECT 1 FROM notice_dates n WHERE n.document_id=d.id AND n.kind='deadline' AND n.day=?)"
                .into(),
        );
        values.push(local_today().into());
        self.connection
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM {ITEM_FROM} WHERE {}",
                    filters.join(" AND ")
                ),
                params_from_iter(values.iter()),
                |r| r.get::<_, i64>(0).map(|count| count as u64),
            )
            .map_err(|e| e.to_string())
    }
}

/// The local calendar day; `notice_dates` holds local wall-clock days.
fn local_today() -> String {
    jiff::ZonedDateTime::now().date().to_string()
}
