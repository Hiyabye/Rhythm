//! Similar and duplicate notices: the cosine of latest-revision vectors,
//! with a duplicate also needing the same title and the same digit runs.
use super::super::{is_sha256_hex, trash::NOT_TRASHED, Store};
use super::{
    cosine, decode_vector, vector_join, SimilarNotice, FEED_MODEL, HAS_VECTOR, LATEST_REVISION,
    SIMILARITY_WINDOW, VECTOR_COLUMNS,
};
use rusqlite::{params, OptionalExtension};

/// Lowest cosine score shown as a similar notice.
const SIMILAR_MIN_SCORE: f32 = 0.75;
/// Duplicates need this score plus an identical normalized title and the same
/// digit runs in the body, so a notice with other dates, times or amounts is
/// never treated as a copy.
const DUPLICATE_MIN_SCORE: f32 = 0.97;
fn normalized_title(title: &str) -> String {
    title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
/// Splits leading board tags such as `[공지]` or `(학부)` from a title.
fn title_tags(title: &str) -> (Vec<String>, String) {
    const BRACKETS: [(char, char); 7] = [
        ('[', ']'),
        ('(', ')'),
        ('<', '>'),
        ('【', '】'),
        ('［', '］'),
        ('（', '）'),
        ('〈', '〉'),
    ];
    let mut tags = Vec::new();
    let mut rest = title.trim_start();
    while let Some(&(open, close)) = BRACKETS.iter().find(|(open, _)| rest.starts_with(*open)) {
        let Some(end) = rest.find(close) else {
            break;
        };
        tags.push(normalized_title(&rest[open.len_utf8()..end]));
        rest = rest[end + close.len_utf8()..].trim_start();
    }
    (tags, normalized_title(rest))
}
/// Board reposts add or drop tags; a conflicting tag can name another
/// audience (`[학부]` vs `[대학원]`), so one side's tags must contain the
/// other's. Digits anywhere in the title, tags included, must still agree.
fn same_title(a: &str, b: &str) -> bool {
    let ((a_tags, a_rest), (b_tags, b_rest)) = (title_tags(a), title_tags(b));
    let subset = |x: &[String], y: &[String]| x.iter().all(|tag| y.contains(tag));
    !a_rest.is_empty()
        && a_rest == b_rest
        && (subset(&a_tags, &b_tags) || subset(&b_tags, &a_tags))
        && digit_runs(a) == digit_runs(b)
}
/// Digit runs that are not contact numbers, so an appended contact line does
/// not split a cross-post. Full-width digits (U+FF10–U+FF19) read as ASCII,
/// so `３월` and `3월` match and two full-width dates still differ. Dates
/// written in words are not read.
fn digit_runs(text: &str) -> Vec<String> {
    let chars = text
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            _ => c,
        })
        .collect::<Vec<_>>();
    let mut runs = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let start = index;
        while index < chars.len() && chars[index].is_ascii_digit() {
            index += 1;
        }
        if index > start {
            runs.push(start..index);
        } else {
            index += 1;
        }
    }
    // One separator, optionally followed by a space, joins two runs.
    let joined = |a: &std::ops::Range<usize>, b: &std::ops::Range<usize>, separators: &str| matches!(&chars[a.end..b.start], [s] | [s, ' '] if separators.contains(*s));
    let mut contact = vec![false; runs.len()];
    for k in 0..runs.len() {
        let run = &runs[k];
        // Area code: 02-705-8123, 02)705-8123, 010.1234.5678.
        if k + 2 < runs.len() {
            let (b, c) = (&runs[k + 1], &runs[k + 2]);
            if chars[run.start] == '0'
                && (2..=3).contains(&run.len())
                && joined(run, b, "-.)")
                && (3..=4).contains(&b.len())
                && joined(b, c, "-.")
                && c.len() == 4
            {
                contact[k..=k + 2].fill(true);
            }
        }
        // Local number: 705-8123, but not inside a longer chain. A four-digit
        // exchange is accepted only after a contact word, because `2025-2026`
        // is a year range.
        if k + 1 < runs.len() {
            let next = &runs[k + 1];
            let chained = (k > 0 && joined(&runs[k - 1], run, "-.)"))
                || (k + 2 < runs.len() && joined(next, &runs[k + 2], "-."));
            if !chained
                && next.len() == 4
                && joined(run, next, "-")
                && (run.len() == 3 || (run.len() == 4 && after_contact_word(&chars[..run.start])))
            {
                contact[k..=k + 1].fill(true);
            }
        }
        // Extension: 내선 8123, ☎ 8123, Tel. 8123.
        if (3..=4).contains(&run.len()) && after_contact_word(&chars[..run.start]) {
            contact[k] = true;
        }
    }
    runs.into_iter()
        .zip(contact)
        .filter(|(_, contact)| !contact)
        .map(|(run, _)| chars[run].iter().collect())
        .collect()
}
/// True when `prefix` ends with a contact word, ignoring spaces and `.:()`.
fn after_contact_word(prefix: &[char]) -> bool {
    let end = prefix
        .iter()
        .rposition(|c| !(c.is_whitespace() || ".:()".contains(*c)))
        .map_or(0, |i| i + 1);
    let tail = prefix[end.saturating_sub(3)..end]
        .iter()
        .collect::<String>()
        .to_lowercase();
    ["내선", "☎", "tel", "전화", "연락처"]
        .iter()
        .any(|word| tail.ends_with(word))
}
struct WindowNotice {
    document_id: i64,
    revision_id: i64,
    source_id: String,
    source_name: String,
    title: String,
    published_at: String,
    vector: Vec<f32>,
}

impl Store {
    /// Similar notices for each requested document, compared by the cosine of
    /// latest-revision vectors: the feed's for a feed notice, the local
    /// model's (`local_model`, its SHA-256) for any other. Only the newest
    /// `SIMILARITY_WINDOW` notices with a vector are candidates, and a document
    /// without one gets an empty list. Each list holds every duplicate first,
    /// then up to `limit` matches in total.
    pub fn ai_similar_notices(
        &self,
        document_ids: &[i64],
        local_model: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(i64, Vec<SimilarNotice>)>, String> {
        if document_ids.is_empty() {
            return Ok(Vec::new());
        }
        if document_ids.len() > 200
            || !local_model.is_none_or(is_sha256_hex)
            || limit == 0
            || limit > 50
        {
            return Err("비슷한 공지 조회 범위를 확인해 주세요.".into());
        }
        let window = self
            .connection
            .prepare(&format!(
                "SELECT d.id,{VECTOR_COLUMNS},d.source_id,{},d.title,d.published_at
                 FROM documents d
                 JOIN sources s ON s.id=d.source_id
                 {}
                 WHERE {HAS_VECTOR} AND {NOT_TRASHED}
                 ORDER BY d.published_at DESC,d.id DESC
                 LIMIT ?",
                source_label!(),
                vector_join(LATEST_REVISION)
            ))
            .map_err(|e| e.to_string())?
            .query_map(
                params![FEED_MODEL, local_model, SIMILARITY_WINDOW as i64],
                |row| {
                    Ok((
                        WindowNotice {
                            document_id: row.get(0)?,
                            revision_id: row.get(1)?,
                            source_id: row.get(4)?,
                            source_name: row.get(5)?,
                            title: row.get(6)?,
                            published_at: row.get(7)?,
                            vector: Vec::new(),
                        },
                        row.get::<_, Option<i64>>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .map_err(|e| e.to_string())?
            .filter_map(|row| {
                let (mut notice, dim, bytes) = match row {
                    Ok(row) => row,
                    Err(error) => return Some(Err(error.to_string())),
                };
                // One damaged vector must not fail every lookup; skip its row.
                notice.vector = decode_vector(dim, &bytes).ok()?;
                Some(Ok(notice))
            })
            .collect::<Result<Vec<_>, String>>()?;
        // Candidate bodies are reduced to their digit runs once, so a cached
        // entry holds a title and a few short strings instead of a whole body.
        let mut bodies = std::collections::HashMap::<i64, Option<(String, Vec<String>)>>::new();
        let mut results = Vec::with_capacity(document_ids.len());
        for &document_id in document_ids {
            let target = match window.iter().find(|n| n.document_id == document_id) {
                Some(notice) => Some((notice.revision_id, notice.vector.clone())),
                None => self.current_vector(document_id, local_model)?,
            };
            let Some((revision_id, vector)) = target else {
                results.push((document_id, Vec::new()));
                continue;
            };
            let target_text = self
                .classification_text(document_id, revision_id)?
                .map(|(title, body)| (title, digit_runs(&body)));
            let mut scored = Vec::new();
            for (notice, score) in window
                .iter()
                .filter(|n| n.document_id != document_id)
                .filter_map(|n| cosine(&vector, &n.vector).map(|score| (n, score)))
                .filter(|(_, score)| *score >= SIMILAR_MIN_SCORE)
            {
                let duplicate = score >= DUPLICATE_MIN_SCORE && {
                    if let std::collections::hash_map::Entry::Vacant(slot) =
                        bodies.entry(notice.document_id)
                    {
                        slot.insert(
                            self.classification_text(notice.document_id, notice.revision_id)?
                                .map(|(title, body)| (title, digit_runs(&body))),
                        );
                    }
                    match (&target_text, &bodies[&notice.document_id]) {
                        (Some((title, digits)), Some((other_title, other_digits))) => {
                            same_title(title, other_title) && digits == other_digits
                        }
                        _ => false,
                    }
                };
                scored.push((notice, score, duplicate));
            }
            scored.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then(b.1.total_cmp(&a.1))
                    .then(b.0.document_id.cmp(&a.0.document_id))
            });
            let duplicates = scored.iter().filter(|(_, _, duplicate)| *duplicate).count();
            let similar = scored
                .into_iter()
                .take(duplicates.max(limit))
                .map(|(notice, _, duplicate)| SimilarNotice {
                    document_id: notice.document_id,
                    source_id: notice.source_id.clone(),
                    source_name: notice.source_name.clone(),
                    title: notice.title.clone(),
                    published_at: notice.published_at.clone(),
                    duplicate,
                })
                .collect();
            results.push((document_id, similar));
        }
        Ok(results)
    }
    /// A document's latest-revision vector, chosen as `ai_similar_notices`
    /// chooses it. A damaged vector counts as none, as in its window: one
    /// notice must not fail the lookup for every other.
    fn current_vector(
        &self,
        document_id: i64,
        local_model: Option<&str>,
    ) -> Result<Option<(i64, Vec<f32>)>, String> {
        let row: Option<(i64, Option<i64>, Vec<u8>)> = self
            .connection
            .query_row(
                &format!(
                    "SELECT {VECTOR_COLUMNS} FROM documents d {} WHERE d.id=? AND {HAS_VECTOR}",
                    vector_join(LATEST_REVISION)
                ),
                params![FEED_MODEL, local_model, document_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        Ok(row.and_then(|(revision, dim, bytes)| {
            decode_vector(dim, &bytes)
                .ok()
                .map(|vector| (revision, vector))
        }))
    }
}
