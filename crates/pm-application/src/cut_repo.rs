//! PostgreSQL persistence for `cognition.cut` (DEV-TASK-181 WP-B).
//!
//! Thin SQL adapter over `CutRecord` (single table, migration `0085`).
//! Conditional UPDATEs carry lifecycle guards; callback application locks the
//! row (`FOR UPDATE`) so first-terminal-wins is serialized per CUT.

use chrono::{DateTime, Utc};
use pm_domain::cut_lifecycle::CutStatus;
use pm_domain::cut_service_state::{apply_callback, CallbackApplyResult, CallbackOutcomeKind};
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use uuid::Uuid;

use crate::cut::CutRecord;

#[derive(Debug, thiserror::Error)]
pub enum CutRepoError {
    #[error(transparent)]
    Sqlx(#[from] sqlx::Error),
    #[error("invalid uuid: {0}")]
    Uuid(String),
    #[error("invalid timestamp: {0}")]
    Timestamp(String),
    #[error("unknown cut status: {0}")]
    Status(String),
    #[error("cut state conflict: {0}")]
    Conflict(String),
}

#[derive(Debug, FromRow)]
struct CutRow {
    id: Uuid,
    tenant_id: Uuid,
    title: String,
    payload: Value,
    payload_digest: Option<String>,
    status: String,
    draft_revision: i32,
    user_edited_revision: Option<i32>,
    llm_reviewed_revision: Option<i32>,
    llm_reviewed_at: Option<DateTime<Utc>>,
    source_kind: String,
    source_ref: Option<Value>,
    created_by_kind: String,
    created_by_id: Option<Uuid>,
    confirmed_by: Option<Uuid>,
    confirmed_at: Option<DateTime<Utc>>,
    frozen_at: Option<DateTime<Utc>>,
    frozen_payload: Option<Value>,
    frozen_payload_digest: Option<String>,
    service_state: Value,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

fn rgbs(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn status_from(s: &str) -> Result<CutStatus, CutRepoError> {
    match s {
        "draft" => Ok(CutStatus::Draft),
        "confirmed" => Ok(CutStatus::Confirmed),
        "abandoned" => Ok(CutStatus::Abandoned),
        other => Err(CutRepoError::Status(other.to_string())),
    }
}

fn status_as_str(s: CutStatus) -> &'static str {
    match s {
        CutStatus::Draft => "draft",
        CutStatus::Confirmed => "confirmed",
        CutStatus::Abandoned => "abandoned",
    }
}

impl CutRow {
    fn into_record(self) -> Result<CutRecord, CutRepoError> {
        Ok(CutRecord {
            id: self.id.to_string(),
            tenant_id: self.tenant_id.to_string(),
            title: self.title,
            payload: self.payload,
            payload_digest: self.payload_digest,
            status: status_from(&self.status)?,
            draft_revision: self.draft_revision,
            user_edited_revision: self.user_edited_revision,
            llm_reviewed_revision: self.llm_reviewed_revision,
            llm_reviewed_at: self.llm_reviewed_at.map(rgbs),
            source_kind: self.source_kind,
            source_ref: self.source_ref,
            created_by_kind: self.created_by_kind,
            created_by_id: self.created_by_id.map(|u| u.to_string()),
            confirmed_by: self.confirmed_by.map(|u| u.to_string()),
            confirmed_at: self.confirmed_at.map(rgbs),
            frozen_at: self.frozen_at.map(rgbs),
            frozen_payload: self.frozen_payload,
            frozen_payload_digest: self.frozen_payload_digest,
            service_state: self.service_state,
            created_at: rgbs(self.created_at),
            updated_at: rgbs(self.updated_at),
        })
    }
}

const SELECT_COLS: &str = "id, tenant_id, title, payload, payload_digest, status, draft_revision, \
    user_edited_revision, llm_reviewed_revision, llm_reviewed_at, source_kind, source_ref, \
    created_by_kind, created_by_id, confirmed_by, confirmed_at, frozen_at, frozen_payload, \
    frozen_payload_digest, service_state, created_at, updated_at";

fn parse_uuid(s: &str) -> Result<Uuid, CutRepoError> {
    Uuid::parse_str(s).map_err(|_| CutRepoError::Uuid(s.to_string()))
}

pub struct PgCutRepository<'a> {
    pool: &'a PgPool,
}

impl<'a> PgCutRepository<'a> {
    pub fn new(pool: &'a PgPool) -> Self {
        Self { pool }
    }

    pub async fn get(
        &self,
        tenant_id: &str,
        cut_id: &str,
    ) -> Result<Option<CutRecord>, CutRepoError> {
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "SELECT {SELECT_COLS} FROM cognition.cut WHERE tenant_id = $1 AND id = $2"
        ))
        .bind(parse_uuid(tenant_id)?)
        .bind(parse_uuid(cut_id)?)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    pub async fn list(
        &self,
        tenant_id: &str,
        status: Option<CutStatus>,
    ) -> Result<Vec<CutRecord>, CutRepoError> {
        let rows: Vec<CutRow> = match status {
            Some(st) => {
                sqlx::query_as(&format!(
                    "SELECT {SELECT_COLS} FROM cognition.cut WHERE tenant_id = $1 AND status = $2 \
                     ORDER BY created_at DESC, id ASC"
                ))
                .bind(parse_uuid(tenant_id)?)
                .bind(status_as_str(st))
                .fetch_all(self.pool)
                .await?
            }
            None => {
                sqlx::query_as(&format!(
                    "SELECT {SELECT_COLS} FROM cognition.cut WHERE tenant_id = $1 \
                     ORDER BY created_at DESC, id ASC"
                ))
                .bind(parse_uuid(tenant_id)?)
                .fetch_all(self.pool)
                .await?
            }
        };
        rows.into_iter().map(CutRow::into_record).collect()
    }

    /// List the CUTs created by one handoff-receipt CUT draft batch, ordered by
    /// the batch ordinal (Candidate Intake 阶段 2 traceability link).
    pub async fn list_for_batch(
        &self,
        tenant_id: &str,
        batch_id: Uuid,
    ) -> Result<Vec<CutRecord>, CutRepoError> {
        let rows: Vec<CutRow> = sqlx::query_as(
            "SELECT c.id, c.tenant_id, c.title, c.payload, c.payload_digest, c.status, \
                    c.draft_revision, c.user_edited_revision, c.llm_reviewed_revision, \
                    c.llm_reviewed_at, c.source_kind, c.source_ref, c.created_by_kind, \
                    c.created_by_id, c.confirmed_by, c.confirmed_at, c.frozen_at, \
                    c.frozen_payload, c.frozen_payload_digest, c.service_state, \
                    c.created_at, c.updated_at \
               FROM cognition.cut c \
               JOIN candidate_intake.cut_draft_link l \
                 ON l.tenant_id = c.tenant_id AND l.cut_id = c.id \
              WHERE l.tenant_id = $1 AND l.batch_id = $2 \
              ORDER BY l.ordinal ASC",
        )
        .bind(parse_uuid(tenant_id)?)
        .bind(batch_id)
        .fetch_all(self.pool)
        .await?;
        rows.into_iter().map(CutRow::into_record).collect()
    }

    pub async fn insert_draft(&self, rec: &CutRecord) -> Result<(), CutRepoError> {
        let created = DateTime::parse_from_rfc3339(&rec.created_at)
            .map_err(|_| CutRepoError::Timestamp(rec.created_at.clone()))?
            .with_timezone(&Utc);
        let updated = DateTime::parse_from_rfc3339(&rec.updated_at)
            .map_err(|_| CutRepoError::Timestamp(rec.updated_at.clone()))?
            .with_timezone(&Utc);
        sqlx::query(
            "INSERT INTO cognition.cut (id, tenant_id, title, payload, status, draft_revision, \
             user_edited_revision, llm_reviewed_revision, source_kind, source_ref, created_by_kind, \
             created_by_id, service_state, created_at, updated_at) \
             VALUES ($1,$2,$3,$4,'draft',$5,$6,$7,$8,$9,$10,$11,$12,$13,$13)",
        )
        .bind(parse_uuid(&rec.id)?)
        .bind(parse_uuid(&rec.tenant_id)?)
        .bind(&rec.title)
        .bind(&rec.payload)
        .bind(rec.draft_revision)
        .bind(rec.user_edited_revision)
        .bind(rec.llm_reviewed_revision)
        .bind(&rec.source_kind)
        .bind(&rec.source_ref)
        .bind(&rec.created_by_kind)
        .bind(match rec.created_by_id.as_deref() {
            Some(s) => Some(parse_uuid(s)?),
            None => None,
        })
        .bind(&rec.service_state)
        .bind(created)
        .bind(updated)
        .execute(self.pool)
        .await?;
        Ok(())
    }

    pub async fn update_draft(
        &self,
        tenant_id: &str,
        cut_id: &str,
        title: &str,
        payload: &Value,
        draft_revision: i32,
        user_edited_revision: Option<i32>,
        updated_at: &str,
    ) -> Result<Option<CutRecord>, CutRepoError> {
        let updated = DateTime::parse_from_rfc3339(updated_at)
            .map_err(|_| CutRepoError::Timestamp(updated_at.to_string()))?
            .with_timezone(&Utc);
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "UPDATE cognition.cut SET title = $3, payload = $4, draft_revision = $5, \
             user_edited_revision = $6, updated_at = $7 \
             WHERE tenant_id = $1 AND id = $2 AND status = 'draft' RETURNING {SELECT_COLS}"
        ))
        .bind(parse_uuid(tenant_id)?)
        .bind(parse_uuid(cut_id)?)
        .bind(title)
        .bind(payload)
        .bind(draft_revision)
        .bind(user_edited_revision)
        .bind(updated)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    pub async fn record_llm_review(
        &self,
        tenant_id: &str,
        cut_id: &str,
        reviewed_revision: i32,
        reviewed_at: &str,
    ) -> Result<Option<CutRecord>, CutRepoError> {
        let at = DateTime::parse_from_rfc3339(reviewed_at)
            .map_err(|_| CutRepoError::Timestamp(reviewed_at.to_string()))?
            .with_timezone(&Utc);
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "UPDATE cognition.cut SET llm_reviewed_revision = $3, llm_reviewed_at = $4, \
             updated_at = $4 WHERE tenant_id = $1 AND id = $2 AND status = 'draft' \
             AND draft_revision = $3 RETURNING {SELECT_COLS}"
        ))
        .bind(parse_uuid(tenant_id)?)
        .bind(parse_uuid(cut_id)?)
        .bind(reviewed_revision)
        .bind(at)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    pub async fn confirm(&self, rec: &CutRecord) -> Result<Option<CutRecord>, CutRepoError> {
        let ts = |s: &Option<String>| -> Result<Option<DateTime<Utc>>, CutRepoError> {
            s.as_deref()
                .map(|s| {
                    DateTime::parse_from_rfc3339(s)
                        .map(|d| d.with_timezone(&Utc))
                        .map_err(|_| CutRepoError::Timestamp(s.to_string()))
                })
                .transpose()
        };
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "UPDATE cognition.cut SET status = 'confirmed', confirmed_by = $3, confirmed_at = $4, \
             frozen_at = $5, frozen_payload = $6, frozen_payload_digest = $7, payload_digest = $7, \
             service_state = $8, updated_at = $4 \
             WHERE tenant_id = $1 AND id = $2 AND status = 'draft' \
             AND (user_edited_revision IS NULL OR llm_reviewed_revision = draft_revision) \
             RETURNING {SELECT_COLS}"
        ))
        .bind(parse_uuid(&rec.tenant_id)?)
        .bind(parse_uuid(&rec.id)?)
        .bind(match rec.confirmed_by.as_deref() {
            Some(s) => Some(parse_uuid(s)?),
            None => None,
        })
        .bind(ts(&rec.confirmed_at)?)
        .bind(ts(&rec.frozen_at)?)
        .bind(&rec.frozen_payload)
        .bind(&rec.frozen_payload_digest)
        .bind(&rec.service_state)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    pub async fn abandon(
        &self,
        tenant_id: &str,
        cut_id: &str,
        now: &str,
    ) -> Result<Option<CutRecord>, CutRepoError> {
        let at = DateTime::parse_from_rfc3339(now)
            .map_err(|_| CutRepoError::Timestamp(now.to_string()))?
            .with_timezone(&Utc);
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "UPDATE cognition.cut SET status = 'abandoned', updated_at = $3 \
             WHERE tenant_id = $1 AND id = $2 AND status = 'draft' RETURNING {SELECT_COLS}"
        ))
        .bind(parse_uuid(tenant_id)?)
        .bind(parse_uuid(cut_id)?)
        .bind(at)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    /// Persist updated `service_state` on a confirmed CUT.
    pub async fn update_service_state(
        &self,
        tenant_id: &str,
        cut_id: &str,
        service_state: &Value,
        now: &str,
    ) -> Result<Option<CutRecord>, CutRepoError> {
        let at = DateTime::parse_from_rfc3339(now)
            .map_err(|_| CutRepoError::Timestamp(now.to_string()))?
            .with_timezone(&Utc);
        let row: Option<CutRow> = sqlx::query_as(&format!(
            "UPDATE cognition.cut SET service_state = $3, updated_at = $4 \
             WHERE tenant_id = $1 AND id = $2 AND status = 'confirmed' RETURNING {SELECT_COLS}"
        ))
        .bind(parse_uuid(tenant_id)?)
        .bind(parse_uuid(cut_id)?)
        .bind(service_state)
        .bind(at)
        .fetch_optional(self.pool)
        .await?;
        row.map(CutRow::into_record).transpose()
    }

    /// Atomic callback apply: row lock + domain first-terminal-wins.
    #[allow(clippy::too_many_arguments)]
    pub async fn apply_callback(
        &self,
        tenant_id: &str,
        service: &str,
        request_uuid: &str,
        outcome: CallbackOutcomeKind,
        reason: Option<&str>,
        evidence: Option<&Value>,
        decided_at: &str,
        now: &str,
    ) -> Result<CallbackApplyResult, CutRepoError> {
        let at = DateTime::parse_from_rfc3339(now)
            .map_err(|_| CutRepoError::Timestamp(now.to_string()))?
            .with_timezone(&Utc);
        let mut tx = self.pool.begin().await?;
        let row: Option<(Uuid, Uuid, Value)> = sqlx::query_as(
            "SELECT id, tenant_id, service_state FROM cognition.cut \
             WHERE tenant_id = $1 AND status = 'confirmed' \
             AND service_state -> $2 ->> 'request_uuid' = $3 FOR UPDATE",
        )
        .bind(parse_uuid(tenant_id)?)
        .bind(service)
        .bind(request_uuid)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((id, tenant, mut state)) = row else {
            tx.rollback().await?;
            return Ok(CallbackApplyResult::UnknownRequest);
        };
        let result = apply_callback(
            &mut state,
            service,
            request_uuid,
            outcome,
            reason,
            evidence,
            decided_at,
        );
        if matches!(result, CallbackApplyResult::RecordedFirstTerminal) {
            let updated = sqlx::query(
                "UPDATE cognition.cut SET service_state = $3, updated_at = $4 \
                 WHERE tenant_id = $1 AND id = $2 AND status = 'confirmed'",
            )
            .bind(tenant)
            .bind(id)
            .bind(&state)
            .bind(at)
            .execute(&mut *tx)
            .await?;
            if updated.rows_affected() != 1 {
                return Err(CutRepoError::Conflict(
                    "cut changed while applying callback".into(),
                ));
            }
        }
        tx.commit().await?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trip() {
        for s in [CutStatus::Draft, CutStatus::Confirmed, CutStatus::Abandoned] {
            assert_eq!(status_from(status_as_str(s)).unwrap(), s);
        }
        assert!(matches!(status_from("bogus"), Err(CutRepoError::Status(_))));
        assert!(matches!(parse_uuid("nope"), Err(CutRepoError::Uuid(_))));
    }
}
