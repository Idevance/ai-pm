//! CUT application use-case layer (DEV-TASK-181 WP-B).
//!
//! Pure, persistence-agnostic orchestration over the frozen domain rules:
//! draft lifecycle (edit → LLM review → human confirm/freeze), per-service
//! reserve/submit state recording and first-terminal-wins callback apply.
//! Persistence shape mirrors `cognition.cut` (migration `0085`); the DB
//! repository and HTTP routes plug onto the same record fields.

use std::collections::HashMap;
use std::sync::Mutex;

use pm_domain::cut_evidence::validate_amp1_payload;
use pm_domain::cut_lifecycle::{
    ConfirmReject, CutDraftGuardState, CutStatus, bump_draft_revision, check_confirm_guard,
    record_llm_review,
};
use pm_domain::cut_service_state::{
    CUT_SERVICES, CallbackApplyResult, CallbackOutcomeKind, apply_callback, record_reservation,
    record_submit_state,
};
use serde_json::{Value, json};

/// Application-layer CUT errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutUseCaseError {
    NotFound,
    /// Confirmation guard rejected (stale / missing LLM review, wrong status).
    ConfirmRejected(ConfirmReject),
    /// Status / state-machine precondition failed.
    Conflict(String),
    /// Input payload failed AMP-1 validation.
    Validation(Vec<String>),
}

/// Compute AMP-1 canonical payload digest (`sha256:<hex>`) for raw JSON bytes.
pub fn payload_digest_bytes(bytes: &[u8]) -> Result<String, String> {
    cut_sdk::payload_digest(bytes).map_err(|e| e.0)
}

/// One `cognition.cut` row (single-table CUT model, `0085_cognition_cut.sql`).
#[derive(Debug, Clone, PartialEq)]
pub struct CutRecord {
    pub id: String,
    pub tenant_id: String,
    pub title: String,
    pub payload: Value,
    pub payload_digest: Option<String>,
    pub status: CutStatus,
    pub draft_revision: i32,
    pub user_edited_revision: Option<i32>,
    pub llm_reviewed_revision: Option<i32>,
    pub llm_reviewed_at: Option<String>,
    pub source_kind: String,
    pub source_ref: Option<Value>,
    pub created_by_kind: String,
    pub created_by_id: Option<String>,
    pub confirmed_by: Option<String>,
    pub confirmed_at: Option<String>,
    pub frozen_at: Option<String>,
    pub frozen_payload: Option<Value>,
    pub frozen_payload_digest: Option<String>,
    pub service_state: Value,
    pub created_at: String,
    pub updated_at: String,
}

impl CutRecord {
    fn guard_state(&self) -> CutDraftGuardState {
        CutDraftGuardState {
            status: self.status,
            draft_revision: self.draft_revision,
            user_edited_revision: self.user_edited_revision,
            llm_reviewed_revision: self.llm_reviewed_revision,
        }
    }
}

/// In-memory CUT use-case service. All methods are tenant-scoped.
#[derive(Default)]
pub struct CutUseCases {
    cuts: Mutex<HashMap<String, CutRecord>>,
}

impl CutUseCases {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, tenant_id: &str, cut_id: &str) -> Result<CutRecord, CutUseCaseError> {
        let map = self.cuts.lock().expect("cuts lock");
        map.get(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .cloned()
            .ok_or(CutUseCaseError::NotFound)
    }

    pub fn list(&self, tenant_id: &str) -> Vec<CutRecord> {
        let map = self.cuts.lock().expect("cuts lock");
        let mut out: Vec<CutRecord> = map
            .values()
            .filter(|c| c.tenant_id == tenant_id)
            .cloned()
            .collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(a.id.cmp(&b.id)));
        out
    }

    /// Create a draft (manual / source-analysis import). Never auto-confirms.
    #[allow(clippy::too_many_arguments)]
    pub fn create_draft(
        &self,
        tenant_id: &str,
        title: &str,
        payload: Value,
        source_kind: &str,
        source_ref: Option<Value>,
        created_by_kind: &str,
        created_by_id: Option<&str>,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        if title.trim().is_empty() {
            return Err(CutUseCaseError::Validation(vec!["title is empty".into()]));
        }
        let id = cut_sdk::uuid_v4();
        let rec = CutRecord {
            id: id.clone(),
            tenant_id: tenant_id.to_string(),
            title: title.to_string(),
            payload,
            payload_digest: None,
            status: CutStatus::Draft,
            draft_revision: 1,
            user_edited_revision: None,
            llm_reviewed_revision: None,
            llm_reviewed_at: None,
            source_kind: source_kind.to_string(),
            source_ref,
            created_by_kind: created_by_kind.to_string(),
            created_by_id: created_by_id.map(|s| s.to_string()),
            confirmed_by: None,
            confirmed_at: None,
            frozen_at: None,
            frozen_payload: None,
            frozen_payload_digest: None,
            service_state: json!({}),
            created_at: now.to_string(),
            updated_at: now.to_string(),
        };
        self.cuts.lock().expect("cuts lock").insert(id, rec.clone());
        Ok(rec)
    }

    /// Edit draft content: bumps `draft_revision` (invalidating any prior LLM
    /// review) and, for human edits, records `user_edited_revision`.
    pub fn edit_draft(
        &self,
        tenant_id: &str,
        cut_id: &str,
        title: Option<&str>,
        payload: Value,
        human_edit: bool,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let rec = map
            .get_mut(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .ok_or(CutUseCaseError::NotFound)?;
        if rec.status != CutStatus::Draft {
            return Err(CutUseCaseError::Conflict(
                "only draft cuts can be edited".into(),
            ));
        }
        if let Some(t) = title {
            if t.trim().is_empty() {
                return Err(CutUseCaseError::Validation(vec!["title is empty".into()]));
            }
            rec.title = t.to_string();
        }
        rec.payload = payload;
        let mut guard = rec.guard_state();
        bump_draft_revision(&mut guard, human_edit);
        rec.draft_revision = guard.draft_revision;
        rec.user_edited_revision = guard.user_edited_revision;
        rec.updated_at = now.to_string();
        Ok(rec.clone())
    }

    /// Record an LLM review against the exact current `draft_revision`.
    pub fn record_llm_review(
        &self,
        tenant_id: &str,
        cut_id: &str,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let rec = map
            .get_mut(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .ok_or(CutUseCaseError::NotFound)?;
        if rec.status != CutStatus::Draft {
            return Err(CutUseCaseError::Conflict(
                "LLM review only applies to drafts".into(),
            ));
        }
        let mut guard = rec.guard_state();
        record_llm_review(&mut guard);
        rec.llm_reviewed_revision = guard.llm_reviewed_revision;
        rec.llm_reviewed_at = Some(now.to_string());
        rec.updated_at = now.to_string();
        Ok(rec.clone())
    }

    /// Human confirmation: guard check → freeze AMP-1 payload + digest →
    /// initialize the three service states to `pending_reservation`.
    pub fn confirm(
        &self,
        tenant_id: &str,
        cut_id: &str,
        confirmed_by: &str,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let rec = map
            .get_mut(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .ok_or(CutUseCaseError::NotFound)?;
        check_confirm_guard(&rec.guard_state()).map_err(CutUseCaseError::ConfirmRejected)?;

        // Freeze the AMP-1 payload: draft body + immutable envelope fields.
        let mut frozen = rec.payload.as_object().cloned().unwrap_or_default();
        frozen.insert("cut_id".into(), json!(rec.id));
        frozen.insert("tenant_id".into(), json!(rec.tenant_id));
        frozen.insert("title".into(), json!(rec.title));
        frozen.insert("created_at".into(), json!(rec.created_at));
        frozen.insert("frozen_at".into(), json!(now));
        let frozen = Value::Object(frozen);
        let errors = validate_amp1_payload(&frozen);
        if !errors.is_empty() {
            return Err(CutUseCaseError::Validation(errors));
        }
        let bytes = serde_json::to_vec(&frozen).map_err(|e| {
            CutUseCaseError::Validation(vec![format!("frozen payload serialize: {e}")])
        })?;
        let digest = cut_sdk::payload_digest(&bytes).map_err(|e| {
            CutUseCaseError::Validation(vec![format!("frozen payload digest: {}", e.0)])
        })?;

        let mut service_state = json!({});
        for service in CUT_SERVICES {
            if let Some(root) = service_state.as_object_mut() {
                root.insert(
                    service.to_string(),
                    json!({ "submit_state": "pending_reservation" }),
                );
            }
        }
        rec.status = CutStatus::Confirmed;
        rec.confirmed_by = Some(confirmed_by.to_string());
        rec.confirmed_at = Some(now.to_string());
        rec.frozen_at = Some(now.to_string());
        rec.frozen_payload = Some(frozen);
        rec.frozen_payload_digest = Some(digest.clone());
        rec.payload_digest = Some(digest);
        rec.service_state = service_state;
        rec.updated_at = now.to_string();
        Ok(rec.clone())
    }

    pub fn abandon(
        &self,
        tenant_id: &str,
        cut_id: &str,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let rec = map
            .get_mut(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .ok_or(CutUseCaseError::NotFound)?;
        if rec.status != CutStatus::Draft {
            return Err(CutUseCaseError::Conflict(
                "only draft cuts can be abandoned".into(),
            ));
        }
        rec.status = CutStatus::Abandoned;
        rec.updated_at = now.to_string();
        Ok(rec.clone())
    }

    /// Record a successful reserve for one service (confirmed cuts only).
    pub fn record_reservation(
        &self,
        tenant_id: &str,
        cut_id: &str,
        service: &str,
        reservation_key: &str,
        request_uuid: &str,
        expires_at: &str,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        self.mutate_confirmed(tenant_id, cut_id, now, |rec| {
            record_reservation(
                &mut rec.service_state,
                service,
                reservation_key,
                request_uuid,
                expires_at,
            );
            Ok(())
        })
    }

    /// Record a submit ACK state for the recorded `request_uuid`.
    pub fn record_submit_state(
        &self,
        tenant_id: &str,
        cut_id: &str,
        service: &str,
        request_uuid: &str,
        submit_state: &str,
        payload_digest: &str,
        now: &str,
    ) -> Result<CutRecord, CutUseCaseError> {
        self.mutate_confirmed(tenant_id, cut_id, now, |rec| {
            if record_submit_state(
                &mut rec.service_state,
                service,
                request_uuid,
                submit_state,
                payload_digest,
            ) {
                Ok(())
            } else {
                Err(CutUseCaseError::Conflict(
                    "request_uuid does not match the recorded reservation".into(),
                ))
            }
        })
    }

    /// Apply a service terminal callback: first terminal wins; same terminal
    /// is idempotent; a different terminal conflicts; unknown request UUIDs
    /// are reported as unknown without mutating any CUT.
    pub fn apply_callback(
        &self,
        tenant_id: &str,
        service: &str,
        request_uuid: &str,
        outcome: CallbackOutcomeKind,
        reason: Option<&str>,
        evidence: Option<&Value>,
        decided_at: &str,
        now: &str,
    ) -> Result<CallbackApplyResult, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let target = map
            .values_mut()
            .filter(|c| c.tenant_id == tenant_id && c.status == CutStatus::Confirmed)
            .find(|c| {
                c.service_state
                    .get(service)
                    .and_then(|s| s.get("request_uuid"))
                    .and_then(Value::as_str)
                    == Some(request_uuid)
            });
        let Some(rec) = target else {
            return Ok(CallbackApplyResult::UnknownRequest);
        };
        let result = apply_callback(
            &mut rec.service_state,
            service,
            request_uuid,
            outcome,
            reason,
            evidence,
            decided_at,
        );
        if matches!(result, CallbackApplyResult::RecordedFirstTerminal) {
            rec.updated_at = now.to_string();
        }
        Ok(result)
    }

    fn mutate_confirmed(
        &self,
        tenant_id: &str,
        cut_id: &str,
        now: &str,
        f: impl FnOnce(&mut CutRecord) -> Result<(), CutUseCaseError>,
    ) -> Result<CutRecord, CutUseCaseError> {
        let mut map = self.cuts.lock().expect("cuts lock");
        let rec = map
            .get_mut(cut_id)
            .filter(|c| c.tenant_id == tenant_id)
            .ok_or(CutUseCaseError::NotFound)?;
        if rec.status != CutStatus::Confirmed {
            return Err(CutUseCaseError::Conflict("CUT is not confirmed".into()));
        }
        f(rec)?;
        rec.updated_at = now.to_string();
        Ok(rec.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "11111111-1111-4111-8111-111111111111";

    fn draft_payload() -> Value {
        json!({
            "summary": "摘要",
            "statement": "陈述正文",
            "source": {"kind": "human", "ref": {"note": "manual"}},
            "evidence": [{"kind": "requirement", "ref": "REQ-1"}]
        })
    }

    fn service() -> CutUseCases {
        CutUseCases::new()
    }

    fn make_draft(s: &CutUseCases) -> CutRecord {
        s.create_draft(
            T,
            "标题",
            draft_payload(),
            "human",
            None,
            "user",
            Some("u-1"),
            "2026-12-28T00:00:00.000Z",
        )
        .unwrap()
    }

    #[test]
    fn edit_invalidates_review_and_blocks_confirm_until_rereviewed() {
        let s = service();
        let c = make_draft(&s);
        // Edit → user_edited_revision = draft_revision = 2, no review yet → reject.
        let c = s
            .edit_draft(T, &c.id, None, draft_payload(), true, "t1")
            .unwrap();
        assert_eq!(c.draft_revision, 2);
        assert_eq!(c.user_edited_revision, Some(2));
        assert_eq!(
            s.confirm(T, &c.id, "u-1", "t2"),
            Err(CutUseCaseError::ConfirmRejected(
                ConfirmReject::StaleLlmReview
            ))
        );
        // Review at revision 2 → confirm passes.
        s.record_llm_review(T, &c.id, "t2").unwrap();
        let confirmed = s.confirm(T, &c.id, "u-1", "t3").unwrap();
        assert_eq!(confirmed.status, CutStatus::Confirmed);
        // Review then edit again → stale again.
        let c2 = make_draft(&s);
        let c2 = s
            .edit_draft(T, &c2.id, None, draft_payload(), true, "t1")
            .unwrap();
        s.record_llm_review(T, &c2.id, "t2").unwrap();
        let c2 = s
            .edit_draft(T, &c2.id, None, draft_payload(), true, "t3")
            .unwrap();
        assert_eq!(c2.draft_revision, 3);
        assert_eq!(c2.llm_reviewed_revision, Some(2));
        assert_eq!(
            s.confirm(T, &c2.id, "u-1", "t4"),
            Err(CutUseCaseError::ConfirmRejected(
                ConfirmReject::StaleLlmReview
            ))
        );
    }

    #[test]
    fn unedited_draft_confirms_without_review_and_freezes_payload() {
        let s = service();
        let c = make_draft(&s);
        let c = s
            .confirm(T, &c.id, "u-1", "2026-12-28T01:00:00.000Z")
            .unwrap();
        assert_eq!(c.status, CutStatus::Confirmed);
        let frozen = c.frozen_payload.as_ref().unwrap();
        assert_eq!(frozen["cut_id"], json!(c.id));
        assert_eq!(frozen["tenant_id"], json!(T));
        assert_eq!(frozen["frozen_at"], json!("2026-12-28T01:00:00.000Z"));
        let digest = c.frozen_payload_digest.as_ref().unwrap();
        assert!(cut_sdk::is_valid_digest_form(digest));
        assert_eq!(digest, c.payload_digest.as_ref().unwrap());
        for svc in CUT_SERVICES {
            assert_eq!(c.service_state[svc]["submit_state"], "pending_reservation");
        }
        // Confirmed cuts are immutable.
        assert!(matches!(
            s.edit_draft(T, &c.id, None, draft_payload(), true, "t"),
            Err(CutUseCaseError::Conflict(_))
        ));
    }

    #[test]
    fn abandon_only_for_drafts() {
        let s = service();
        let c = make_draft(&s);
        let a = s.abandon(T, &c.id, "t1").unwrap();
        assert_eq!(a.status, CutStatus::Abandoned);
        let c2 = make_draft(&s);
        s.confirm(T, &c2.id, "u-1", "t1").unwrap();
        assert!(matches!(
            s.abandon(T, &c2.id, "t2"),
            Err(CutUseCaseError::Conflict(_))
        ));
    }

    #[test]
    fn reservation_submit_and_first_terminal_callbacks() {
        let s = service();
        let c = make_draft(&s);
        let c = s.confirm(T, &c.id, "u-1", "t1").unwrap();
        let c = s
            .record_reservation(T, &c.id, "pc", "rk-1", "u1", "exp", "t2")
            .unwrap();
        assert_eq!(c.service_state["pc"]["submit_state"], "reserved");
        let c = s
            .record_submit_state(T, &c.id, "pc", "u1", "submitted", "sha256:aa", "t3")
            .unwrap();
        assert_eq!(c.service_state["pc"]["submit_state"], "submitted");
        // Wrong request_uuid conflicts.
        assert!(matches!(
            s.record_submit_state(T, &c.id, "pc", "other", "submitted", "d", "t3"),
            Err(CutUseCaseError::Conflict(_))
        ));
        // Unknown request -> UnknownRequest (no mutation).
        let ev = json!({"git_commit_sha":"sha1:aa"});
        assert_eq!(
            s.apply_callback(
                T,
                "pc",
                "unknown",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&ev),
                "t4",
                "t4"
            )
            .unwrap(),
            CallbackApplyResult::UnknownRequest
        );
        // First terminal recorded.
        assert_eq!(
            s.apply_callback(
                T,
                "pc",
                "u1",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&ev),
                "t4",
                "t4"
            )
            .unwrap(),
            CallbackApplyResult::RecordedFirstTerminal
        );
        // Same terminal duplicate → idempotent.
        assert_eq!(
            s.apply_callback(
                T,
                "pc",
                "u1",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&ev),
                "t5",
                "t5"
            )
            .unwrap(),
            CallbackApplyResult::DuplicateSameTerminal
        );
        // Different terminal → conflict (never overwritten).
        assert_eq!(
            s.apply_callback(
                T,
                "pc",
                "u1",
                CallbackOutcomeKind::Failed,
                Some("boom"),
                None,
                "t6",
                "t6"
            )
            .unwrap(),
            CallbackApplyResult::ConflictDifferentTerminal
        );
        let stored = s.get(T, &c.id).unwrap();
        assert_eq!(
            stored.service_state["pc"]["callback"]["outcome"],
            "accepted"
        );
        // Other services untouched.
        assert_eq!(
            stored.service_state["projc"]["submit_state"],
            "pending_reservation"
        );
    }

    #[test]
    fn confirm_rejects_payload_failing_amp1() {
        let s = service();
        let bad = json!({"summary": "s"});
        let c = s
            .create_draft(T, "t", bad, "human", None, "user", Some("u"), "t0")
            .unwrap();
        assert!(matches!(
            s.confirm(T, &c.id, "u-1", "t1"),
            Err(CutUseCaseError::Validation(_))
        ));
        assert_eq!(s.get(T, &c.id).unwrap().status, CutStatus::Draft);
    }
}
