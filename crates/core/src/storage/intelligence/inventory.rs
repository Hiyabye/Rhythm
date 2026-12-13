//! The model inventory (managed and external GGUF files, retired vision
//! projectors) and the AI preferences. Rows only: the caller owns files.
use super::super::{is_sha256_hex, Store};
use super::{AiModel, AiPreferences, AiProjector};
use rusqlite::{params, OptionalExtension, Row};

const PROJECTOR_COLUMNS: &str = "model_id,path,sha256,expected_sha256,expected_bytes,bytes,status,downloaded_bytes,resume_etag,error";
const MODEL_COLUMNS: &str = "id,catalog_id,name,ownership,path,sha256,expected_sha256,expected_bytes,bytes,source_revision,source_filename,status,downloaded_bytes,resume_etag,error,created_at,updated_at,storage_directory,kind";
/// Byte cap for stored paths and error text.
const MAX_FIELD_BYTES: usize = 8192;
fn model_row(row: &Row<'_>) -> rusqlite::Result<AiModel> {
    Ok(AiModel {
        id: row.get(0)?,
        catalog_id: row.get(1)?,
        name: row.get(2)?,
        ownership: row.get(3)?,
        path: row.get(4)?,
        sha256: row.get(5)?,
        expected_sha256: row.get(6)?,
        expected_bytes: row.get::<_, Option<i64>>(7)?.map(|v| v as u64),
        bytes: row.get::<_, i64>(8)? as u64,
        source_revision: row.get(9)?,
        source_filename: row.get(10)?,
        status: row.get(11)?,
        downloaded_bytes: row.get::<_, i64>(12)? as u64,
        resume_etag: row.get(13)?,
        error: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        storage_directory: row.get(17)?,
        kind: row.get(18)?,
    })
}
fn projector_row(row: &Row<'_>) -> rusqlite::Result<AiProjector> {
    Ok(AiProjector {
        model_id: row.get(0)?,
        path: row.get(1)?,
        sha256: row.get(2)?,
        expected_sha256: row.get(3)?,
        expected_bytes: row.get::<_, i64>(4)? as u64,
        bytes: row.get::<_, i64>(5)? as u64,
        status: row.get(6)?,
        downloaded_bytes: row.get::<_, i64>(7)? as u64,
        resume_etag: row.get(8)?,
        error: row.get(9)?,
    })
}
// Filesystem permissions, link checks and canonicalization belong to the caller.
// The persistence boundary still rejects malformed or relative directory input.
fn validate_model_directory(directory: Option<&str>) -> Result<(), String> {
    if directory.is_some_and(|directory| {
        directory.len() > 4096
            || directory.contains('\0')
            || !std::path::Path::new(directory).is_absolute()
    }) {
        return Err("모델 저장 폴더는 올바른 절대 경로로 지정해 주세요.".into());
    }
    Ok(())
}
fn changed(count: usize) -> Result<(), String> {
    if count == 0 {
        Err("AI 항목을 찾을 수 없거나 상태가 변경되었습니다.".into())
    } else {
        Ok(())
    }
}

impl Store {
    pub(in crate::storage) fn reset_ai_interrupted(&self) -> Result<(), String> {
        self.connection.execute_batch("UPDATE ai_models SET status='cancelled',error='설치가 중단되었습니다. 이어받기를 선택해 주세요.',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status IN ('downloading','verifying'); UPDATE ai_projectors SET status='cancelled',error='이미지 인식 모듈 설치가 중단되었습니다. 이어받기를 선택해 주세요.',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE status IN ('downloading','verifying');").map_err(|e|e.to_string())
    }
    pub fn ai_models(&self) -> Result<Vec<AiModel>, String> {
        self.connection
            .prepare(&format!(
                "SELECT {MODEL_COLUMNS} FROM ai_models ORDER BY created_at,id"
            ))
            .map_err(|e| e.to_string())?
            .query_map([], model_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn ai_model(&self, id: &str) -> Result<Option<AiModel>, String> {
        self.connection
            .query_row(
                &format!("SELECT {MODEL_COLUMNS} FROM ai_models WHERE id=?1"),
                [id],
                model_row,
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    /// Caller owns filesystem validation; `installed` requires an actual artifact identity.
    pub fn ai_upsert_model(&self, model: &AiModel) -> Result<(), String> {
        validate_model_directory(model.storage_directory.as_deref())?;
        if model.bytes > i64::MAX as u64
            || model.downloaded_bytes > i64::MAX as u64
            || model.expected_bytes.is_some_and(|v| v > i64::MAX as u64)
            || model.id.is_empty()
            || model.id.len() > 128
            || model.name.trim().is_empty()
            || model.name.len() > 512
            || model.path.is_empty()
            || model.path.len() > MAX_FIELD_BYTES
            || model.sha256.as_deref().is_some_and(|h| !is_sha256_hex(h))
            || model
                .expected_sha256
                .as_deref()
                .is_some_and(|h| !is_sha256_hex(h))
            || (model.status == "installed"
                && (model.sha256.is_none()
                    || model.bytes == 0
                    || model
                        .expected_sha256
                        .as_ref()
                        .is_some_and(|expected| model.sha256.as_ref() != Some(expected))
                    || model
                        .expected_bytes
                        .is_some_and(|expected| expected != model.bytes)))
            || !["generation", "embedding"].contains(&model.kind.as_str())
            || model
                .error
                .as_ref()
                .is_some_and(|e| e.len() > MAX_FIELD_BYTES)
        {
            return Err("모델 등록 정보를 확인해 주세요.".into());
        }
        self.connection.execute("INSERT INTO ai_models(id,catalog_id,name,ownership,path,sha256,expected_sha256,expected_bytes,bytes,source_revision,source_filename,status,downloaded_bytes,resume_etag,error,storage_directory,kind) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17) ON CONFLICT(id) DO UPDATE SET catalog_id=excluded.catalog_id,name=excluded.name,ownership=excluded.ownership,path=excluded.path,sha256=excluded.sha256,expected_sha256=excluded.expected_sha256,expected_bytes=excluded.expected_bytes,bytes=excluded.bytes,source_revision=excluded.source_revision,source_filename=excluded.source_filename,status=excluded.status,downloaded_bytes=excluded.downloaded_bytes,resume_etag=excluded.resume_etag,error=excluded.error,storage_directory=excluded.storage_directory,kind=excluded.kind,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')", params![model.id,model.catalog_id,model.name,model.ownership,model.path,model.sha256,model.expected_sha256,model.expected_bytes.map(|v|v as i64),model.bytes as i64,model.source_revision,model.source_filename,model.status,model.downloaded_bytes as i64,model.resume_etag,model.error,model.storage_directory,model.kind]).map_err(|e|e.to_string())?;
        Ok(())
    }
    /// Removes inventory only; never deletes files. Derived embedding vectors
    /// and classifications are removed with the model identity they belong to,
    /// once no other inventory row has that identity.
    pub fn ai_remove_model(&self, id: &str) -> Result<(), String> {
        let sha: Option<String> = self
            .connection
            .query_row("SELECT sha256 FROM ai_models WHERE id=?1", [id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|e| e.to_string())?
            .flatten();
        changed(
            self.connection
                .execute("DELETE FROM ai_models WHERE id=?1", [id])
                .map_err(|e| e.to_string())?,
        )?;
        // Another inventory row (a managed install and an external copy of the
        // same file) may still own these vectors.
        let shared = match &sha {
            Some(sha) => self
                .connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM ai_models WHERE sha256=?1)",
                    [sha],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(|e| e.to_string())?,
            None => false,
        };
        if let Some(sha) = sha.filter(|_| !shared) {
            self.connection
                .execute(
                    "DELETE FROM notice_embeddings WHERE model_sha256=?1",
                    [&sha],
                )
                .map_err(|e| e.to_string())?;
            self.connection
                .execute(
                    "DELETE FROM notice_classifications WHERE model_sha256=?1",
                    [&sha],
                )
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    /// Projector rows only come from the retired vision install, so only tests
    /// write or list them; removal and restore read one through `ai_projector`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn ai_projectors(&self) -> Result<Vec<AiProjector>, String> {
        self.connection
            .prepare(&format!(
                "SELECT {PROJECTOR_COLUMNS} FROM ai_projectors ORDER BY model_id"
            ))
            .map_err(|e| e.to_string())?
            .query_map([], projector_row)
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())
    }
    pub fn ai_projector(&self, model_id: &str) -> Result<Option<AiProjector>, String> {
        self.connection
            .query_row(
                &format!("SELECT {PROJECTOR_COLUMNS} FROM ai_projectors WHERE model_id=?1"),
                [model_id],
                projector_row,
            )
            .optional()
            .map_err(|e| e.to_string())
    }
    /// Caller owns filesystem validation; `installed` requires the actual artifact identity.
    #[cfg(any(test, feature = "test-support"))]
    pub fn ai_upsert_projector(&self, projector: &AiProjector) -> Result<(), String> {
        if projector.path.is_empty()
            || projector.path.len() > MAX_FIELD_BYTES
            || projector.expected_bytes == 0
            || projector.expected_bytes > i64::MAX as u64
            || projector.bytes > i64::MAX as u64
            || projector.downloaded_bytes > i64::MAX as u64
            || !is_sha256_hex(&projector.expected_sha256)
            || projector
                .sha256
                .as_deref()
                .is_some_and(|h| !is_sha256_hex(h))
            || projector
                .error
                .as_ref()
                .is_some_and(|e| e.len() > MAX_FIELD_BYTES)
            || (projector.status == "installed"
                && (projector.sha256.as_deref() != Some(&projector.expected_sha256)
                    || projector.bytes != projector.expected_bytes))
        {
            return Err("이미지 인식 모듈 정보를 확인해 주세요.".into());
        }
        let exists: bool = self
            .connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM ai_models WHERE id=?1)",
                [&projector.model_id],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if !exists {
            return Err("이미지 인식 모듈을 연결할 모델을 찾을 수 없습니다.".into());
        }
        self.connection
            .execute("INSERT INTO ai_projectors(model_id,path,sha256,expected_sha256,expected_bytes,bytes,status,downloaded_bytes,resume_etag,error) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10) ON CONFLICT(model_id) DO UPDATE SET path=excluded.path,sha256=excluded.sha256,expected_sha256=excluded.expected_sha256,expected_bytes=excluded.expected_bytes,bytes=excluded.bytes,status=excluded.status,downloaded_bytes=excluded.downloaded_bytes,resume_etag=excluded.resume_etag,error=excluded.error,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')", params![projector.model_id, projector.path, projector.sha256, projector.expected_sha256, projector.expected_bytes as i64, projector.bytes as i64, projector.status, projector.downloaded_bytes as i64, projector.resume_etag, projector.error])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// Removes inventory only. The caller deletes verified managed bytes first.
    pub fn ai_remove_projector(&self, model_id: &str) -> Result<(), String> {
        self.connection
            .execute("DELETE FROM ai_projectors WHERE model_id=?1", [model_id])
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// The preferences automatic AI work obeys. With the AI extension off the
    /// stored choices are kept, but no classification or semantic search runs.
    pub fn ai_effective_preferences(&self) -> Result<AiPreferences, String> {
        let mut preferences = self.ai_preferences()?;
        if !self.enabled(crate::extensions::AI)? {
            preferences.classification_enabled = false;
        }
        Ok(preferences)
    }
    pub fn ai_preferences(&self) -> Result<AiPreferences, String> {
        self.connection
            .query_row(
                "SELECT model_directory,embedding_model_id,classification_enabled FROM ai_preferences WHERE id=1",
                [],
                |r| {
                    Ok(AiPreferences {
                        model_directory: r.get(0)?,
                        embedding_model_id: r.get(1)?,
                        classification_enabled: r.get(2)?,
                    })
                },
            )
            .map_err(|e| e.to_string())
    }
    pub fn ai_save_preferences(&self, preferences: &AiPreferences) -> Result<(), String> {
        validate_model_directory(preferences.model_directory.as_deref())?;
        if let Some(id) = &preferences.embedding_model_id {
            if self
                .ai_model(id)?
                .is_none_or(|m| m.status != "installed" || m.kind != "embedding")
            {
                return Err("설치가 완료된 분류 모델을 선택해 주세요.".into());
            }
        }
        self.connection
            .execute(
                "UPDATE ai_preferences SET model_directory=?1,embedding_model_id=?2,classification_enabled=?3 WHERE id=1",
                params![
                    preferences.model_directory,
                    preferences.embedding_model_id,
                    preferences.classification_enabled
                ],
            )
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    /// Changes only the destination for future downloads, never model inventory.
    pub fn ai_save_model_directory(&self, directory: Option<&str>) -> Result<(), String> {
        validate_model_directory(directory)?;
        self.connection
            .execute(
                "UPDATE ai_preferences SET model_directory=?1 WHERE id=1",
                [directory],
            )
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}
