//! Per-service CUT state tracked on the single `cognition.cut` row
//! (`service_state` JSONB). Pure state-machine helpers; persistence and HTTP
//! calls live in the use-case layer.

use serde_json::{json, Value};

use crate::cut_evidence::EvidenceState;

/// Services receiving every confirmed CUT.
pub const CUT_SERVICES: [&str; 3] = ["kb", "pc", "projc"];

/// Terminal callback outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackOutcomeKind {
    Accepted,
    Discarded,
    Failed,
}

impl CallbackOutcomeKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "accepted" => Some(Self::Accepted),
            "discarded" => Some(Self::Discarded),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Discarded => "discarded",
            Self::Failed => "failed",
        }
    }
}

/// First-terminal-wins result for applying a service callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackApplyResult {
    /// No terminal existed; terminal stored now (also records evidence).
    RecordedFirstTerminal,
    /// Same terminal outcome repeated: idempotent, no state change.
    DuplicateSameTerminal,
    /// Different terminal already exists: conflict, caller returns 409.
    ConflictDifferentTerminal,
    /// Request UUID unknown on this row/service.
    UnknownRequest,
}

fn service_entry<'a>(
    state: &'a mut Value,
    service: &str,
) -> Option<&'a mut serde_json::Map<String, Value>> {
    state.as_object_mut()?.get_mut(service)?.as_object_mut()
}

/// Record a successful reservation (`request_uuid` + `reservation_key`) for a service.
pub fn record_reservation(
    state: &mut Value,
    service: &str,
    reservation_key: &str,
    request_uuid: &str,
    expires_at: &str,
) {
    if !CUT_SERVICES.contains(&service) {
        return;
    }
    let root = state.as_object_mut().expect("service_state must be object");
    let entry = root.entry(service).or_insert_with(|| json!({}));
    if let Some(obj) = entry.as_object_mut() {
        obj.insert("reservation_key".into(), json!(reservation_key));
        obj.insert("request_uuid".into(), json!(request_uuid));
        obj.insert("expires_at".into(), json!(expires_at));
        obj.insert("submit_state".into(), json!("reserved"));
    }
}

/// Record submission acceptance (`submitted`/`accepted`... from service ACK).
pub fn record_submit_state(
    state: &mut Value,
    service: &str,
    request_uuid: &str,
    submit_state: &str,
    payload_digest: &str,
) -> bool {
    let Some(entry) = service_entry(state, service) else {
        return false;
    };
    if entry.get("request_uuid").and_then(Value::as_str) != Some(request_uuid) {
        return false;
    }
    entry.insert("submit_state".into(), json!(submit_state));
    entry.insert("payload_digest".into(), json!(payload_digest));
    true
}

/// Apply a terminal callback using first-terminal-wins semantics.
/// `evidence` is only stored for `accepted`; `reason` for non-accepted.
pub fn apply_callback(
    state: &mut Value,
    service: &str,
    request_uuid: &str,
    outcome: CallbackOutcomeKind,
    reason: Option<&str>,
    evidence: Option<&Value>,
    decided_at: &str,
) -> CallbackApplyResult {
    let Some(entry) = service_entry(state, service) else {
        return CallbackApplyResult::UnknownRequest;
    };
    if entry.get("request_uuid").and_then(Value::as_str) != Some(request_uuid) {
        return CallbackApplyResult::UnknownRequest;
    }
    if let Some(existing) = entry.get("callback").and_then(Value::as_object) {
        let existing_kind = existing
            .get("outcome")
            .and_then(Value::as_str)
            .and_then(CallbackOutcomeKind::parse);
        return match existing_kind {
            Some(k) if k == outcome => CallbackApplyResult::DuplicateSameTerminal,
            _ => CallbackApplyResult::ConflictDifferentTerminal,
        };
    }
    let callback = match outcome {
        CallbackOutcomeKind::Accepted => json!({
            "outcome": "accepted",
            "evidence": evidence.cloned().unwrap_or(Value::Null),
            "decided_at": decided_at,
        }),
        other => json!({
            "outcome": other.as_str(),
            "reason": reason.unwrap_or(""),
            "decided_at": decided_at,
        }),
    };
    entry.insert("callback".into(), callback);
    entry.insert("submit_state".into(), json!(outcome.as_str()));
    CallbackApplyResult::RecordedFirstTerminal
}

/// Guard: accepted evidence must never be recorded for a mismatched/unverified
/// quote state. Callers pass the worst evidence state of the payload.
pub fn accepted_allowed_by_evidence(state: EvidenceState) -> bool {
    !state.blocks_confirmation()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_terminal_then_duplicate_and_conflict() {
        let mut state = json!({});
        record_reservation(&mut state, "pc", "rk", "u1", "t");
        assert_eq!(
            apply_callback(
                &mut state,
                "pc",
                "u2",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&json!({"git_commit_sha":"abc"})),
                "now"
            ),
            CallbackApplyResult::UnknownRequest
        );
        let ev = json!({"git_commit_sha":"abc","anchor_kind":"product","anchor_id":"p","changed_paths":["a.md"],"paths_truncated":false});
        assert_eq!(
            apply_callback(
                &mut state,
                "pc",
                "u1",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&ev),
                "now"
            ),
            CallbackApplyResult::RecordedFirstTerminal
        );
        assert_eq!(
            apply_callback(
                &mut state,
                "pc",
                "u1",
                CallbackOutcomeKind::Accepted,
                None,
                Some(&ev),
                "later"
            ),
            CallbackApplyResult::DuplicateSameTerminal
        );
        assert_eq!(
            apply_callback(
                &mut state,
                "pc",
                "u1",
                CallbackOutcomeKind::Discarded,
                Some("no"),
                None,
                "later"
            ),
            CallbackApplyResult::ConflictDifferentTerminal
        );
        assert_eq!(state["pc"]["callback"]["outcome"], "accepted");
    }

    #[test]
    fn non_accepted_has_reason_and_no_evidence() {
        let mut state = json!({"kb": {"request_uuid": "u1"}});
        assert_eq!(
            apply_callback(
                &mut state,
                "kb",
                "u1",
                CallbackOutcomeKind::Discarded,
                Some("duplicate"),
                Some(&json!({"x":1})),
                "now"
            ),
            CallbackApplyResult::RecordedFirstTerminal
        );
        assert!(state["kb"]["callback"].get("evidence").is_none());
        assert_eq!(state["kb"]["callback"]["reason"], "duplicate");
    }

    #[test]
    fn submit_state_only_for_matching_request() {
        let mut state = json!({});
        record_reservation(&mut state, "projc", "rk", "u1", "t");
        assert!(record_submit_state(
            &mut state,
            "projc",
            "u1",
            "submitted",
            "sha256:x"
        ));
        assert!(!record_submit_state(
            &mut state,
            "projc",
            "other",
            "submitted",
            "sha256:x"
        ));
        assert!(!accepted_allowed_by_evidence(EvidenceState::Mismatch));
        assert!(accepted_allowed_by_evidence(EvidenceState::Verified));
    }
}
