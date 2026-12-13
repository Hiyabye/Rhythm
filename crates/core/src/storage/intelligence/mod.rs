//! Persistent AI state: notice vectors and classifications and the SQL that
//! picks a notice's feed or local one. The model inventory and preferences
//! are in `inventory`, similar notices in `similar`. No filesystem or
//! inference work.
use super::{trash::NOT_TRASHED, Store};
use rhythm_embed::config_hash;
use rusqlite::{params, params_from_iter, types::Value as SqlValue, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AiModel {
    pub id: String,
    pub catalog_id: Option<String>,
    pub name: String,
    pub ownership: String,
    /// `generation` or `embedding`; persisted so a retired catalog entry keeps
    /// its role. Generation models are no longer offered (#226); existing rows
    /// stay until the user removes them.
    #[serde(default = "default_model_kind")]
    pub kind: String,
    pub path: String,
    #[serde(default)]
    pub storage_directory: Option<String>,
    pub sha256: Option<String>,
    pub expected_sha256: Option<String>,
    pub expected_bytes: Option<u64>,
    pub bytes: u64,
    pub source_revision: Option<String>,
    pub source_filename: Option<String>,
    pub status: String,
    pub downloaded_bytes: u64,
    pub resume_etag: Option<String>,
    pub error: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

/// Optional vision projector (mmproj) belonging to one model. It is a separate
/// artifact with its own integrity identity, so a text-only install or a failed
/// projector download never invalidates the model weights.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AiProjector {
    pub model_id: String,
    pub path: String,
    pub sha256: Option<String>,
    pub expected_sha256: String,
    pub expected_bytes: u64,
    pub bytes: u64,
    pub status: String,
    pub downloaded_bytes: u64,
    pub resume_etag: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AiPreferences {
    #[serde(default)]
    pub model_directory: Option<String>,
    #[serde(default)]
    pub embedding_model_id: Option<String>,
    /// Automatic classification runs only when an embedding model is installed.
    #[serde(default = "default_enabled")]
    pub classification_enabled: bool,
}

fn default_model_kind() -> String {
    "generation".into()
}

fn default_enabled() -> bool {
    true
}

/// One revision-scoped embedding classification. The raw score and margin stay
/// local; the UI receives only the category and the low-confidence marker.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct AiClassification {
    pub document_id: i64,
    pub revision_id: i64,
    pub category: String,
    pub low_confidence: bool,
}

/// A notice whose latest-revision embedding is close to another notice's. The
/// cosine score stays local; `duplicate` marks a likely cross-post.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct SimilarNotice {
    pub document_id: i64,
    pub source_id: String,
    pub source_name: String,
    pub title: String,
    pub published_at: String,
    pub duplicate: bool,
}

/// One validated classification write. A struct keeps the persistence
/// boundary readable without loosening argument validation.
pub struct ClassificationWrite<'a> {
    pub document_id: i64,
    pub revision_id: i64,
    pub model_sha256: &'a str,
    pub config_hash: &'a str,
    pub category: &'a str,
    pub score: f32,
    pub margin: f32,
    pub low_confidence: bool,
}

#[derive(Clone, Debug)]
pub struct StoredEmbedding {
    pub dim: u32,
    pub vector: Vec<f32>,
}

/// Upper bound on rows returned by the list/candidate queries below.
const MAX_LIST_LIMIT: u32 = 100;
/// Largest stored embedding dimension.
const MAX_EMBEDDING_DIM: usize = 8192;
/// Newest latest-revision vectors compared per similarity request, so cost
/// stays bounded as the archive grows. Older notices are not matched.
pub const SIMILARITY_WINDOW: usize = 2000;
/// The Workers AI model of the feed's vectors and categories (`docs/FEED.md`,
/// `embedding.model`). A feed row is used while its scope (`<model>#<config
/// hash>`) names this model, whatever its config hash, so a collector config
/// change keeps working in apps not yet updated (user decision, #177 PR 5).
/// Its vectors are comparable with the local GGUF's (#170).
pub const FEED_MODEL: &str = "@cf/qwen/qwen3-embedding-0.6b";
/// The latest revision of `d`.
pub(super) const LATEST_REVISION: &str =
    "(SELECT MAX(r.id) FROM document_revisions r WHERE r.document_id=d.id)";
/// Joins `d` to its category at `revision` (SQL): the feed's (`fc`) for a
/// notice the feed described, the local model's (`lc`) for any other. Binds
/// the feed model, then the local SHA-256 (NULL without an installed model)
/// and config hash.
pub(super) fn classification_join(revision: &str) -> String {
    format!(
        "LEFT JOIN feed_classifications fc ON d.from_feed=1 AND fc.document_id=d.id AND fc.revision_id={revision}
           AND substr(fc.scope,1,instr(fc.scope,'#')-1)=?
         LEFT JOIN notice_classifications lc ON d.from_feed=0 AND lc.document_id=d.id AND lc.revision_id={revision}
           AND lc.model_sha256=? AND lc.config_hash=?"
    )
}
/// The latest-revision category of `d` (NULL when unclassified), chosen as
/// `classification_join` chooses it and with the same bound values. Only the
/// branch of the notice's origin runs, so a whole-archive count stays close to
/// one lookup per notice.
pub(super) const CURRENT_CATEGORY: &str = "CASE WHEN d.from_feed=1 THEN
     (SELECT fc.category FROM feed_classifications fc WHERE fc.document_id=d.id
        AND fc.revision_id=(SELECT MAX(r.id) FROM document_revisions r WHERE r.document_id=d.id)
        AND substr(fc.scope,1,instr(fc.scope,'#')-1)=?)
   ELSE (SELECT lc.category FROM notice_classifications lc WHERE lc.document_id=d.id
        AND lc.revision_id=(SELECT MAX(r.id) FROM document_revisions r WHERE r.document_id=d.id)
        AND lc.model_sha256=? AND lc.config_hash=?) END";
/// Joins `d` to its vector at `revision` like `classification_join` (`fe`
/// from the feed, `le` local). Binds the feed model, then the local SHA-256.
/// `VECTOR_COLUMNS` reads the revision, the local dimension (NULL for the
/// feed's int8 encoding) and the bytes for `decode_vector`.
pub(super) fn vector_join(revision: &str) -> String {
    format!(
        "LEFT JOIN feed_embeddings fe ON d.from_feed=1 AND fe.document_id=d.id AND fe.revision_id={revision}
           AND substr(fe.scope,1,instr(fe.scope,'#')-1)=?
         LEFT JOIN notice_embeddings le ON d.from_feed=0 AND le.document_id=d.id AND le.revision_id={revision}
           AND le.model_sha256=?"
    )
}
pub(super) const VECTOR_COLUMNS: &str =
    "COALESCE(fe.revision_id,le.revision_id),le.dim,COALESCE(fe.vector,le.vector)";
pub(super) const HAS_VECTOR: &str = "COALESCE(fe.vector,le.vector) IS NOT NULL";
/// A vector read through `VECTOR_COLUMNS`: the feed's int8 encoding when
/// `dim` is NULL, the local f32 one otherwise. Both decode to unit length.
pub(super) fn decode_vector(dim: Option<i64>, bytes: &[u8]) -> Result<Vec<f32>, String> {
    let Some(dim) = dim else {
        return match rhythm_feed::vector::decode(bytes) {
            Ok(mut vectors) if vectors.len() == 1 => Ok(vectors.remove(0)),
            _ => Err("저장된 임베딩이 완전하지 않습니다.".into()),
        };
    };
    decode_embedding(dim, bytes)
}
pub(super) fn decode_embedding(dim: i64, bytes: &[u8]) -> Result<Vec<f32>, String> {
    let dim =
        usize::try_from(dim).map_err(|_| "저장된 임베딩 크기가 올바르지 않습니다.".to_string())?;
    if dim == 0 || dim > MAX_EMBEDDING_DIM || bytes.len() != dim * 4 {
        return Err("저장된 임베딩이 완전하지 않습니다.".into());
    }
    let vector = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect::<Vec<_>>();
    if vector.iter().any(|value| !value.is_finite()) {
        return Err("저장된 임베딩 값이 올바르지 않습니다.".into());
    }
    Ok(vector)
}
/// Stored vectors are unit length, so the dot product is the cosine.
pub(super) fn cosine(a: &[f32], b: &[f32]) -> Option<f32> {
    (a.len() == b.len()).then(|| a.iter().zip(b).map(|(x, y)| x * y).sum())
}
fn id_pair(row: &Row<'_>) -> rusqlite::Result<(i64, i64)> {
    Ok((row.get(0)?, row.get(1)?))
}
fn classification_row(row: &Row<'_>) -> rusqlite::Result<AiClassification> {
    Ok(AiClassification {
        document_id: row.get(0)?,
        revision_id: row.get(1)?,
        category: row.get(2)?,
        low_confidence: row.get(3)?,
    })
}
fn valid_local(local: Option<(&str, &str)>) -> bool {
    local.is_none_or(|(model, config)| valid_hash(model) && valid_hash(config))
}
/// The values `classification_join` binds.
fn classification_values(local: Option<(&str, &str)>) -> Vec<SqlValue> {
    let (model, config) = local.unzip();
    vec![
        SqlValue::Text(FEED_MODEL.into()),
        model.map_or(SqlValue::Null, |v| SqlValue::Text(v.into())),
        config.map_or(SqlValue::Null, |v| SqlValue::Text(v.into())),
    ]
}
pub(super) fn valid_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

mod inventory;
pub(super) mod retired_key;
mod similar;

impl Store {
    /// Latest revisions whose current model/config classification is missing,
    /// newest publication first. A stored vector from another config is reused
    /// by the caller, so this query only tracks the classification row. Only
    /// Cybercampus notices are embedded locally: public notices take the feed's
    /// vector and category, and notices archived before the feed that it never described keep what
    /// was stored before (#178).
    pub fn ai_embedding_candidates(
        &self,
        model_sha256: &str,
        config_hash: &str,
        limit: u32,
    ) -> Result<Vec<(i64, i64)>, String> {
        if !valid_hash(model_sha256) || !valid_hash(config_hash) {
            return Err("분류 모델 정보가 올바르지 않습니다.".into());
        }
        self.connection
            .prepare(&format!(
                "SELECT d.id,r.id FROM documents d
                 JOIN document_revisions r ON r.id=(
                     SELECT MAX(latest.id) FROM document_revisions latest WHERE latest.document_id=d.id
                 )
                 WHERE d.source_id='{}' AND length(trim(r.title))>0
                   AND NOT EXISTS(
                       SELECT 1 FROM notice_classifications c
                       WHERE c.document_id=d.id AND c.revision_id=r.id
                         AND c.model_sha256=?1 AND c.config_hash=?2
                   )
                   AND {NOT_TRASHED}
                 ORDER BY r.collected_at DESC,r.id DESC LIMIT ?3",
                crate::archive::catalog::CYBERCAMPUS_SOURCE_ID
            ))
            .map_err(|e| e.to_string())?
            .query_map(
                params![model_sha256, config_hash, limit.min(MAX_LIST_LIMIT)],
                id_pair,
            )
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    /// Title and archived body for classification. Reads one revision only and
    /// never fetches the source or opens attachments.
    pub fn classification_text(
        &self,
        document_id: i64,
        revision_id: i64,
    ) -> Result<Option<(String, String)>, String> {
        self.connection
            .query_row(
                "SELECT title,body_text FROM document_revisions WHERE id=?1 AND document_id=?2",
                params![revision_id, document_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    pub fn ai_embedding(
        &self,
        document_id: i64,
        revision_id: i64,
        model_sha256: &str,
    ) -> Result<Option<StoredEmbedding>, String> {
        if !valid_hash(model_sha256) {
            return Err("분류 모델 정보가 올바르지 않습니다.".into());
        }
        let row: Option<(i64, Vec<u8>)> = self
            .connection
            .query_row(
                "SELECT dim,vector FROM notice_embeddings WHERE document_id=?1 AND revision_id=?2 AND model_sha256=?3",
                params![document_id, revision_id, model_sha256],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|e| e.to_string())?;
        row.map(|(dim, bytes)| {
            let vector = decode_embedding(dim, &bytes)?;
            Ok(StoredEmbedding {
                dim: vector.len() as u32,
                vector,
            })
        })
        .transpose()
    }
    pub fn ai_save_embedding(
        &self,
        document_id: i64,
        revision_id: i64,
        model_sha256: &str,
        vector: &[f32],
    ) -> Result<(), String> {
        if !valid_hash(model_sha256)
            || vector.is_empty()
            || vector.len() > MAX_EMBEDDING_DIM
            || vector.iter().any(|value| !value.is_finite())
        {
            return Err("임베딩 값을 저장할 수 없습니다.".into());
        }
        let mut bytes = Vec::with_capacity(vector.len() * 4);
        for value in vector {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        self.connection
            .execute(
                "INSERT INTO notice_embeddings(document_id,revision_id,model_sha256,dim,vector)
                 VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(document_id,revision_id,model_sha256) DO UPDATE SET
                   dim=excluded.dim,vector=excluded.vector,created_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                params![document_id, revision_id, model_sha256, vector.len() as i64, bytes],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    pub fn ai_save_classification(&self, value: &ClassificationWrite<'_>) -> Result<(), String> {
        if !valid_hash(value.model_sha256)
            || !valid_hash(value.config_hash)
            || value.category.is_empty()
            || value.category.len() > 32
            || !value.score.is_finite()
            || !value.margin.is_finite()
            || !(-1.0..=1.0).contains(&value.score)
            || !(-2.0..=2.0).contains(&value.margin)
        {
            return Err("분류 결과를 저장할 수 없습니다.".into());
        }
        self.connection
            .execute(
                "INSERT INTO notice_classifications(document_id,revision_id,model_sha256,config_hash,category,score,margin,low_confidence)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
                 ON CONFLICT(document_id,revision_id,model_sha256,config_hash) DO UPDATE SET
                   category=excluded.category,score=excluded.score,margin=excluded.margin,
                   low_confidence=excluded.low_confidence,created_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')",
                params![
                    value.document_id,
                    value.revision_id,
                    value.model_sha256,
                    value.config_hash,
                    value.category,
                    value.score as f64,
                    value.margin as f64,
                    value.low_confidence
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// The values `classification_join` binds for the installed local model.
    pub(super) fn classification_scope(&self) -> Result<Vec<SqlValue>, String> {
        let model = self.ai_embedding_model_sha()?;
        Ok(classification_values(
            model.as_deref().map(|model| (model, config_hash())),
        ))
    }
    /// SHA-256 of the selected embedding model while it is installed; stored
    /// vectors and classifications are scoped by it.
    pub fn ai_embedding_model_sha(&self) -> Result<Option<String>, String> {
        let Some(id) = self.ai_preferences()?.embedding_model_id else {
            return Ok(None);
        };
        Ok(self
            .ai_model(&id)?
            .filter(|model| model.kind == "embedding" && model.status == "installed")
            .and_then(|model| model.sha256))
    }
    /// Latest-revision classifications for a visible page: the feed's for a
    /// feed notice, the local model's (in `local`, SHA-256 and config hash) for
    /// any other. Stale rows stay as history.
    pub fn ai_classifications_for_documents(
        &self,
        document_ids: &[i64],
        local: Option<(&str, &str)>,
    ) -> Result<Vec<AiClassification>, String> {
        if document_ids.is_empty() {
            return Ok(Vec::new());
        }
        if document_ids.len() > 200 || !valid_local(local) {
            return Err("분류 조회 범위를 확인해 주세요.".into());
        }
        let placeholders = vec!["?"; document_ids.len()].join(",");
        let sql = format!(
            "SELECT d.id,COALESCE(fc.revision_id,lc.revision_id),COALESCE(fc.category,lc.category),
                    COALESCE(fc.low_confidence,lc.low_confidence)
             FROM documents d {}
             WHERE d.id IN ({placeholders}) AND COALESCE(fc.category,lc.category) IS NOT NULL
             ORDER BY d.id",
            classification_join(LATEST_REVISION)
        );
        let mut values = classification_values(local);
        values.extend(document_ids.iter().map(|id| SqlValue::Integer(*id)));
        self.connection
            .prepare(&sql)
            .map_err(|e| e.to_string())?
            .query_map(params_from_iter(values), classification_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn ai_classification(
        &self,
        document_id: i64,
        revision_id: i64,
        local: Option<(&str, &str)>,
    ) -> Result<Option<AiClassification>, String> {
        if !valid_local(local) {
            return Err("분류 모델 정보가 올바르지 않습니다.".into());
        }
        let mut values = classification_values(local);
        values.push(SqlValue::Integer(document_id));
        self.connection
            .query_row(
                &format!(
                    "SELECT d.id,COALESCE(fc.revision_id,lc.revision_id),COALESCE(fc.category,lc.category),
                            COALESCE(fc.low_confidence,lc.low_confidence)
                     FROM documents d {}
                     WHERE d.id=? AND COALESCE(fc.category,lc.category) IS NOT NULL",
                    // An integer cannot inject SQL, and it appears twice.
                    classification_join(&revision_id.to_string())
                ),
                params_from_iter(values),
                classification_row,
            )
            .optional()
            .map_err(|e| e.to_string())
    }
}
