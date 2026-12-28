//! Wire types for reservation, submission, terminal callback and Task request
//! lines, plus serde-free JSON encoding/decoding built on the workspace JSON
//! parser and writer.

use crate::digest::is_valid_digest_form;
use crate::error::{CutError, CutErrorKind, Operation};
use crate::json::{self, Json};
use crate::service::{CONTRACT_VERSION, ServiceKind};

fn obj(pairs: Vec<(&str, Json)>) -> Json {
    Json::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn s(v: &str) -> Json {
    Json::String(v.to_string())
}

fn render(v: &Json) -> Vec<u8> {
    json::render_compact(v).into_bytes()
}

/// Reservation acknowledgement returned by a service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    pub request_uuid: String,
    pub service: String,
    pub expires_at: String,
    pub correlation_id: Option<String>,
}

impl Reservation {
    pub fn parse(
        kind: ServiceKind,
        body: &[u8],
        correlation_id: Option<String>,
    ) -> Result<Self, CutError> {
        let v = parse_json(body)?;
        let request_uuid = req_str(&v, "request_uuid")?;
        let service = req_str(&v, "service")?;
        let expires_at = req_str(&v, "expires_at")?;
        if service != kind.id() {
            return Err(CutError::malformed(format!(
                "reservation service {} does not match requested {}",
                service,
                kind.id()
            )));
        }
        Ok(Self {
            request_uuid,
            service,
            expires_at,
            correlation_id,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitState {
    Submitted,
    Accepted,
    Discarded,
    Failed,
}

impl SubmitState {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "submitted" => Some(Self::Submitted),
            "accepted" => Some(Self::Accepted),
            "discarded" => Some(Self::Discarded),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Accepted => "accepted",
            Self::Discarded => "discarded",
            Self::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSummary {
    pub state: SubmitState,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitAck {
    pub request_uuid: String,
    pub state: SubmitState,
    pub payload_digest: String,
    pub received_at: String,
    pub terminal: Option<TerminalSummary>,
    pub correlation_id: Option<String>,
}

impl SubmitAck {
    pub fn parse(body: &[u8], correlation_id: Option<String>) -> Result<Self, CutError> {
        let v = parse_json(body)?;
        let request_uuid = req_str(&v, "request_uuid")?;
        let state_s = req_str(&v, "state")?;
        let state = SubmitState::parse(&state_s)
            .ok_or_else(|| CutError::malformed(format!("unknown submit state {state_s}")))?;
        let payload_digest = req_str(&v, "payload_digest")?;
        let received_at = req_str(&v, "received_at")?;
        let terminal = match v.get("terminal") {
            Some(Json::Null) | None => None,
            Some(t) => {
                let ts = req_str(t, "state")?;
                let tstate = SubmitState::parse(&ts)
                    .ok_or_else(|| CutError::malformed(format!("unknown terminal state {ts}")))?;
                let reason = t.get("reason").and_then(Json::as_str).map(str::to_string);
                Some(TerminalSummary {
                    state: tstate,
                    reason,
                })
            }
        };
        Ok(Self {
            request_uuid,
            state,
            payload_digest,
            received_at,
            terminal,
            correlation_id,
        })
    }
}

/// Outcome literal used in callbacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Accepted,
    Discarded,
    Failed,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Discarded => "discarded",
            Self::Failed => "failed",
        }
    }
}

/// Accepted evidence varies by service boundary. Each variant can only carry
/// the fields that boundary allows (wrong anchor/project cannot be serialized).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackEvidence {
    Kb {
        git_commit_sha: String,
        changed_paths: Vec<String>,
        paths_truncated: bool,
    },
    Pc {
        git_commit_sha: String,
        anchor_kind: String,
        anchor_id: String,
        changed_paths: Vec<String>,
        paths_truncated: bool,
    },
    Projc {
        git_commit_sha: String,
        project_id: String,
        changed_paths: Vec<String>,
        paths_truncated: bool,
    },
}

impl CallbackEvidence {
    pub fn service(&self) -> ServiceKind {
        match self {
            Self::Kb { .. } => ServiceKind::Kb,
            Self::Pc { .. } => ServiceKind::Pc,
            Self::Projc { .. } => ServiceKind::Projc,
        }
    }

    fn to_json(&self) -> Json {
        match self {
            Self::Kb {
                git_commit_sha,
                changed_paths,
                paths_truncated,
            } => obj(vec![
                ("git_commit_sha".into(), s(git_commit_sha)),
                (
                    "changed_paths".into(),
                    Json::Array(changed_paths.iter().map(|p| s(p)).collect()),
                ),
                ("paths_truncated".into(), Json::Bool(*paths_truncated)),
            ]),
            Self::Pc {
                git_commit_sha,
                anchor_kind,
                anchor_id,
                changed_paths,
                paths_truncated,
            } => obj(vec![
                ("git_commit_sha".into(), s(git_commit_sha)),
                ("anchor_kind".into(), s(anchor_kind)),
                ("anchor_id".into(), s(anchor_id)),
                (
                    "changed_paths".into(),
                    Json::Array(changed_paths.iter().map(|p| s(p)).collect()),
                ),
                ("paths_truncated".into(), Json::Bool(*paths_truncated)),
            ]),
            Self::Projc {
                git_commit_sha,
                project_id,
                changed_paths,
                paths_truncated,
            } => obj(vec![
                ("git_commit_sha".into(), s(git_commit_sha)),
                ("project_id".into(), s(project_id)),
                (
                    "changed_paths".into(),
                    Json::Array(changed_paths.iter().map(|p| s(p)).collect()),
                ),
                ("paths_truncated".into(), Json::Bool(*paths_truncated)),
            ]),
        }
    }
}

/// Outcome and evidence/reason are mutually exclusive at the type level:
/// `Accepted` must carry evidence; non-accepted must carry a reason and can
/// never carry evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackOutcome {
    Accepted { evidence: CallbackEvidence },
    Discarded { reason: String },
    Failed { reason: String },
}

impl CallbackOutcome {
    pub fn outcome(&self) -> Outcome {
        match self {
            Self::Accepted { .. } => Outcome::Accepted,
            Self::Discarded { .. } => Outcome::Discarded,
            Self::Failed { .. } => Outcome::Failed,
        }
    }

    fn to_json(&self) -> Json {
        match self {
            Self::Accepted { evidence } => obj(vec![
                ("outcome".into(), s("accepted")),
                ("evidence".into(), evidence.to_json()),
            ]),
            Self::Discarded { reason } => obj(vec![
                ("outcome".into(), s("discarded")),
                ("reason".into(), s(reason)),
            ]),
            Self::Failed { reason } => obj(vec![
                ("outcome".into(), s("failed")),
                ("reason".into(), s(reason)),
            ]),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackPayload {
    pub service: ServiceKind,
    pub request_uuid: String,
    pub outcome: CallbackOutcome,
    pub decided_at: String,
}

impl CallbackPayload {
    pub fn validate(&self) -> Result<(), CutError> {
        if self.request_uuid.is_empty() {
            return Err(validation("request_uuid must not be empty"));
        }
        if self.decided_at.is_empty() {
            return Err(validation("decided_at must not be empty"));
        }
        if let CallbackOutcome::Accepted { evidence } = &self.outcome {
            if evidence.service() != self.service {
                return Err(validation(format!(
                    "callback evidence variant {} does not match service {}",
                    evidence.service().id(),
                    self.service.id()
                )));
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Json {
        obj(vec![
            ("contract_version".into(), s(CONTRACT_VERSION)),
            ("service".into(), s(self.service.id())),
            ("request_uuid".into(), s(&self.request_uuid)),
            ("outcome".into(), self.outcome.to_json()),
            ("decided_at".into(), s(&self.decided_at)),
        ])
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        render(&self.to_json())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    pub ref_kind: String,
    pub ref_id: String,
}

impl Ref {
    pub fn new(ref_kind: impl Into<String>, ref_id: impl Into<String>) -> Self {
        Self {
            ref_kind: ref_kind.into(),
            ref_id: ref_id.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequestPayload {
    pub service: ServiceKind,
    pub source_request_id: String,
    pub tenant_id: String,
    pub source_cut_id: Option<String>,
    pub purpose: String,
    pub title: String,
    pub description: String,
    pub related_refs: Vec<Ref>,
    /// Optional scope: PC `product_id`, ProjC `project_id`; forbidden for KB.
    pub scope_id: Option<String>,
}

impl TaskRequestPayload {
    pub fn validate(&self) -> Result<(), CutError> {
        if self.source_request_id.is_empty() || self.tenant_id.is_empty() {
            return Err(validation(
                "source_request_id and tenant_id must not be empty",
            ));
        }
        for r in &self.related_refs {
            if !self.service.ref_kinds().contains(&r.ref_kind.as_str()) {
                return Err(validation(format!(
                    "ref_kind {} is not allowed for service {}",
                    r.ref_kind,
                    self.service.id()
                )));
            }
            if r.ref_id.is_empty() {
                return Err(validation("related_refs[].ref_id must not be empty"));
            }
        }
        if self.service == ServiceKind::Kb && self.scope_id.is_some() {
            return Err(validation("KB Task request has no optional scope field"));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Json {
        let mut pairs: Vec<(&str, Json)> = vec![
            ("contract_version", s(CONTRACT_VERSION)),
            ("service", s(self.service.id())),
            ("source_request_id", s(&self.source_request_id)),
            ("tenant_id", s(&self.tenant_id)),
        ];
        if let Some(cut) = &self.source_cut_id {
            pairs.push(("source_cut_id", s(cut)));
        }
        pairs.push(("purpose", s(&self.purpose)));
        pairs.push(("title", s(&self.title)));
        pairs.push(("description", s(&self.description)));
        pairs.push((
            "related_refs",
            Json::Array(
                self.related_refs
                    .iter()
                    .map(|r| {
                        let mut rp = vec![("ref_kind", s(&r.ref_kind)), ("ref_id", s(&r.ref_id))];
                        if let Some(scope) = &self.scope_id {
                            match self.service {
                                ServiceKind::Pc => rp.push(("product_id", s(scope))),
                                ServiceKind::Projc => rp.push(("project_id", s(scope))),
                                ServiceKind::Kb => {}
                            }
                        }
                        obj(rp)
                    })
                    .collect(),
            ),
        ));
        if let Some(scope) = &self.scope_id {
            match self.service {
                ServiceKind::Pc => pairs.push(("product_id", s(scope))),
                ServiceKind::Projc => pairs.push(("project_id", s(scope))),
                ServiceKind::Kb => {}
            }
        }
        obj(pairs)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        render(&self.to_json())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequestAck {
    pub source_request_id: String,
    pub accepted: bool,
    pub correlation_id: Option<String>,
}

impl TaskRequestAck {
    pub fn parse(body: &[u8], correlation_id: Option<String>) -> Result<Self, CutError> {
        let v = parse_json(body)?;
        let source_request_id = req_str(&v, "source_request_id")?;
        let accepted = v
            .get("accepted")
            .and_then(Json::as_bool)
            .ok_or_else(|| CutError::malformed("missing required field accepted"))?;
        Ok(Self {
            source_request_id,
            accepted,
            correlation_id,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallbackAck {
    pub acknowledged: bool,
    pub correlation_id: Option<String>,
}

impl CallbackAck {
    pub fn parse(body: &[u8], correlation_id: Option<String>) -> Result<Self, CutError> {
        let v = parse_json(body)?;
        let acknowledged = v
            .get("acknowledged")
            .and_then(Json::as_bool)
            .or_else(|| v.get("ack").and_then(Json::as_bool))
            .unwrap_or(true);
        Ok(Self {
            acknowledged,
            correlation_id,
        })
    }
}

/// Validate a digest form before submitting.
pub fn validate_submit_inputs(
    tenant_id: &str,
    request_uuid: &str,
    payload_digest: &str,
    payload_json: &[u8],
) -> Result<(), CutError> {
    if tenant_id.is_empty() || request_uuid.is_empty() {
        return Err(validation("tenant_id and request_uuid must not be empty"));
    }
    if !is_valid_digest_form(payload_digest) {
        return Err(validation(
            "payload_digest must be sha256:<64 lowercase hex>",
        ));
    }
    if payload_json.is_empty() {
        return Err(validation("payload must not be empty"));
    }
    if payload_json.len() > 1_048_576 {
        return Err(CutError::new(
            CutErrorKind::PayloadTooLarge,
            None,
            "payload exceeds 1 MiB",
        ));
    }
    Ok(())
}

fn validation(msg: impl Into<String>) -> CutError {
    CutError::new(CutErrorKind::ValidationFailed, None, msg)
}

fn parse_json(body: &[u8]) -> Result<Json, CutError> {
    let text = core::str::from_utf8(body)
        .map_err(|e| CutError::malformed(format!("invalid UTF-8: {e}")))?;
    json::parse(text).map_err(|e| CutError::malformed(format!("invalid JSON: {}", e.0)))
}

fn req_str(v: &Json, field: &str) -> Result<String, CutError> {
    v.get(field)
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| CutError::malformed(format!("missing required field {field}")))
}

/// Parse the frozen wire error envelope `{"error":{"code","message","retryable"}}`.
pub fn parse_error_envelope(body: &[u8], status: u16, correlation_id: Option<String>) -> CutError {
    let fallback = || match status {
        401 => CutErrorKind::AuthenticationFailed,
        403 => CutErrorKind::AuthorizationDenied,
        400 => CutErrorKind::ValidationFailed,
        404 => CutErrorKind::ReservationNotFound,
        409 => CutErrorKind::IdempotencyConflict,
        413 => CutErrorKind::PayloadTooLarge,
        410 => CutErrorKind::ReservationExpired,
        429 => CutErrorKind::RateLimited,
        500 => CutErrorKind::InternalError,
        503 => CutErrorKind::ServiceUnavailable,
        _ => CutErrorKind::Unknown {
            code: format!("HTTP_{status}"),
        },
    };
    let parsed = parse_json(body).ok();
    let err_obj = parsed.as_ref().and_then(|v| v.get("error"));
    let Some(e) = err_obj else {
        let mut err = CutError::new(fallback(), Some(status), "malformed error envelope");
        err.correlation_id = correlation_id;
        return err;
    };
    let Some(code) = e.get("code").and_then(Json::as_str) else {
        let mut err = CutError::new(fallback(), Some(status), "error envelope missing code");
        err.correlation_id = correlation_id;
        return err;
    };
    let message = e
        .get("message")
        .and_then(Json::as_str)
        .unwrap_or("")
        .chars()
        .take(512)
        .collect::<String>();
    let retryable = e.get("retryable").and_then(Json::as_bool).unwrap_or(false);
    CutError::from_code(code, Some(status), message, retryable, correlation_id)
}

/// Retry-After parsing (integer seconds only; HTTP-date is ignored).
pub fn parse_retry_after(resp: &crate::transport::HttpResponse) -> Option<u64> {
    resp.header("Retry-After")
        .and_then(|v| v.trim().parse::<u64>().ok())
}

#[allow(dead_code)]
fn _assert_operation(_: Operation) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callback_outcome_is_type_level_exclusive() {
        let accepted = CallbackOutcome::Accepted {
            evidence: CallbackEvidence::Pc {
                git_commit_sha: "abc".into(),
                anchor_kind: "product".into(),
                anchor_id: "p1".into(),
                changed_paths: vec!["a.md".into()],
                paths_truncated: false,
            },
        };
        let v = accepted.to_json();
        assert!(v.get("evidence").is_some());
        assert!(v.get("reason").is_none());
        let failed = CallbackOutcome::Failed {
            reason: "boom".into(),
        };
        let v2 = failed.to_json();
        assert!(v2.get("reason").is_some());
        assert!(v2.get("evidence").is_none());
    }

    #[test]
    fn callback_validation_rejects_mismatched_evidence() {
        let cb = CallbackPayload {
            service: ServiceKind::Kb,
            request_uuid: "u".into(),
            outcome: CallbackOutcome::Accepted {
                evidence: CallbackEvidence::Projc {
                    git_commit_sha: "abc".into(),
                    project_id: "p".into(),
                    changed_paths: vec![],
                    paths_truncated: false,
                },
            },
            decided_at: "2026-12-28T00:00:00.000Z".into(),
        };
        assert!(cb.validate().is_err());
    }

    #[test]
    fn task_request_ref_kinds_are_per_service() {
        let tr = TaskRequestPayload {
            service: ServiceKind::Kb,
            source_request_id: "s".into(),
            tenant_id: "t".into(),
            source_cut_id: None,
            purpose: "p".into(),
            title: "ti".into(),
            description: "d".into(),
            related_refs: vec![Ref::new("pc_object", "x")],
            scope_id: None,
        };
        assert!(tr.validate().is_err());
        let ok = TaskRequestPayload {
            related_refs: vec![Ref::new("kb_document", "x")],
            ..tr
        };
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn error_codes_map_all_sixteen_plus_unknown() {
        let codes = [
            "AUTHENTICATION_FAILED",
            "AUTHORIZATION_DENIED",
            "VALIDATION_FAILED",
            "PAYLOAD_TOO_LARGE",
            "PAYLOAD_DIGEST_MISMATCH",
            "RESERVATION_NOT_FOUND",
            "RESERVATION_EXPIRED",
            "RESERVATION_KEY_CONFLICT",
            "IDEMPOTENCY_CONFLICT",
            "TASK_REQUEST_CONFLICT",
            "VERSION_UNSUPPORTED",
            "RATE_LIMITED",
            "CALLBACK_CONFLICT",
            "CALLBACK_UNKNOWN_REQUEST",
            "INTERNAL_ERROR",
            "SERVICE_UNAVAILABLE",
        ];
        for c in codes {
            assert!(
                !matches!(CutErrorKind::from_code(c), CutErrorKind::Unknown { .. }),
                "{c}"
            );
        }
        let unk = CutError::from_code("NOPE", Some(418), "x", true, None);
        assert!(!unk.retryable);
        assert_eq!(
            unk.kind,
            CutErrorKind::Unknown {
                code: "NOPE".into()
            }
        );
    }

    #[test]
    fn parses_error_envelope() {
        let e = parse_error_envelope(
            br#"{"error":{"code":"RATE_LIMITED","message":"slow","retryable":true}}"#,
            429,
            Some("cid".into()),
        );
        assert_eq!(e.kind, CutErrorKind::RateLimited);
        assert!(e.retryable);
        assert_eq!(e.correlation_id.as_deref(), Some("cid"));
    }
}
