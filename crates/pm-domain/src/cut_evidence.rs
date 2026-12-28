//! CUT evidence normalization, five-state verification and AMP-1 payload
//! validation helpers (DEV-TASK-181 WP-C; CUT baseline §15).
//!
//! Pure domain functions only: no git subprocess, database or network I/O.
//! Callers feed blob bytes read via `git show <commit>:<path>`.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// `quote_sha256` normalization error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuoteError {
    /// `line_start`/`line_end` invalid or outside the blob.
    LineOutOfRange,
}

/// Normalize a blob quote per AMP-1 §15.3:
/// split raw blob bytes on `\n` (0x0A), strip the line-terminating newline only
/// (`\r` is preserved, no trimming), join lines `line_start..=line_end` with
/// `\n` (no trailing newline), SHA-256 lowercase hex with `sha256:` prefix.
pub fn quote_sha256(blob: &[u8], line_start: usize, line_end: usize) -> Result<String, QuoteError> {
    if line_start == 0 || line_end < line_start {
        return Err(QuoteError::LineOutOfRange);
    }
    let mut lines: Vec<&[u8]> = blob.split(|b| *b == b'\n').collect();
    // A trailing newline terminates the last line; it does not create an extra empty line.
    if blob.ends_with(b"\n") && lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    if line_end > lines.len() {
        return Err(QuoteError::LineOutOfRange);
    }
    let selected = &lines[line_start - 1..line_end];
    let joined = selected.join(&b'\n');
    let mut hasher = Sha256::new();
    hasher.update(&joined);
    let fin = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in fin {
        hex.push_str(&format!("{b:02x}"));
    }
    Ok(format!("sha256:{hex}"))
}

/// Evidence verification state (five states, AMP-1 / design §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceState {
    Unverified,
    Verified,
    Mismatch,
    Unverifiable,
    Error,
}

impl EvidenceState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::Verified => "verified",
            Self::Mismatch => "mismatch",
            Self::Unverifiable => "unverifiable",
            Self::Error => "error",
        }
    }

    /// `mismatch` blocks confirmation; `unverified` cannot be confirmed or
    /// cited as verified fact; `unverifiable`/`error` are retryable.
    pub const fn blocks_confirmation(self) -> bool {
        matches!(self, Self::Mismatch | Self::Unverified | Self::Error)
    }

    pub const fn retryable(self) -> bool {
        matches!(self, Self::Unverifiable | Self::Error)
    }
}

/// Stable reason codes for non-verified evidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyReason {
    CommitNotFound,
    PathNotFound,
    LineOutOfRange,
    QuoteMismatch,
    GitError,
    Timeout,
    RepoNotSynced,
}

impl VerifyReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CommitNotFound => "commit_not_found",
            Self::PathNotFound => "path_not_found",
            Self::LineOutOfRange => "line_out_of_range",
            Self::QuoteMismatch => "quote_mismatch",
            Self::GitError => "git_error",
            Self::Timeout => "timeout",
            Self::RepoNotSynced => "repo_not_synced",
        }
    }
}

/// Result of verifying one `repo_file` evidence item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceVerdict {
    pub state: EvidenceState,
    pub reason: Option<VerifyReason>,
}

impl EvidenceVerdict {
    pub fn verified() -> Self {
        Self {
            state: EvidenceState::Verified,
            reason: None,
        }
    }

    pub fn failed(state: EvidenceState, reason: VerifyReason) -> Self {
        Self {
            state,
            reason: Some(reason),
        }
    }
}

/// Verify a `repo_file` quote against raw blob bytes. The caller is responsible
/// for mapping git read failures to `Unverifiable`/`Error` verdicts.
pub fn verify_repo_file_quote(
    blob: &[u8],
    line_start: usize,
    line_end: usize,
    claimed_quote_sha256: Option<&str>,
) -> EvidenceVerdict {
    let Ok(actual) = quote_sha256(blob, line_start, line_end) else {
        return EvidenceVerdict::failed(EvidenceState::Mismatch, VerifyReason::LineOutOfRange);
    };
    match claimed_quote_sha256 {
        Some(claimed) if claimed != actual => {
            EvidenceVerdict::failed(EvidenceState::Mismatch, VerifyReason::QuoteMismatch)
        }
        _ => EvidenceVerdict::verified(),
    }
}

/// Map a git read failure into a retryable verdict (missing object => unverifiable).
pub fn unverifiable_verdict(reason: VerifyReason) -> EvidenceVerdict {
    EvidenceVerdict::failed(EvidenceState::Unverifiable, reason)
}

/// Map a transient infrastructure failure into an `error` verdict.
pub fn error_verdict(reason: VerifyReason) -> EvidenceVerdict {
    EvidenceVerdict::failed(EvidenceState::Error, reason)
}

/// Basic AMP-1 payload structural checks (CUT baseline §15.2/§15.3).
/// Returns a list of violations; empty means structurally valid for the
/// checked subset. Deep enum/quota checks remain with the persistence layer.
pub fn validate_amp1_payload(payload: &Value) -> Vec<String> {
    let mut errors = Vec::new();
    let Some(obj) = payload.as_object() else {
        return vec!["payload must be a JSON object".to_string()];
    };
    for field in [
        "cut_id",
        "tenant_id",
        "title",
        "summary",
        "statement",
        "source",
        "evidence",
        "created_at",
        "frozen_at",
    ] {
        if !obj.contains_key(field) {
            errors.push(format!("missing required field `{field}`"));
        }
    }
    if let Some(title) = obj.get("title").and_then(Value::as_str) {
        if title.chars().count() > 200 {
            errors.push("title exceeds 200 characters".to_string());
        }
    } else if obj.contains_key("title") {
        errors.push("title must be a string".to_string());
    }
    if let Some(summary) = obj.get("summary").and_then(Value::as_str) {
        if summary.chars().count() > 1000 {
            errors.push("summary exceeds 1000 characters".to_string());
        }
    } else if obj.contains_key("summary") {
        errors.push("summary must be a string".to_string());
    }
    let cut_id = obj.get("cut_id").and_then(Value::as_str);
    if let Some(rels) = obj.get("relations").and_then(Value::as_object) {
        for key in ["requirements", "tasks", "cuts"] {
            let Some(arr) = rels.get(key).and_then(Value::as_array) else {
                continue;
            };
            for rel in arr {
                let Some(rel_obj) = rel.as_object() else {
                    errors.push(format!("relations.{key} entries must be objects"));
                    continue;
                };
                let relation = rel_obj.get("relation").and_then(Value::as_str);
                if !matches!(
                    relation,
                    Some("related_to" | "depends_on" | "supersedes" | "derived_from")
                ) {
                    errors.push(format!("relations.{key} has invalid relation"));
                }
                if key == "cuts" {
                    if let (Some(target), Some(me)) =
                        (rel_obj.get("cut_id").and_then(Value::as_str), cut_id)
                    {
                        if target == me {
                            errors.push("relations.cuts must not self-reference".to_string());
                        }
                    }
                }
            }
        }
    }
    if let Some(evidence) = obj.get("evidence") {
        let Some(items) = evidence.as_array() else {
            errors.push("evidence must be an array".to_string());
            return errors;
        };
        for (i, item) in items.iter().enumerate() {
            let Some(ev) = item.as_object() else {
                errors.push(format!("evidence[{i}] must be an object"));
                continue;
            };
            let kind = ev.get("kind").and_then(Value::as_str);
            if !matches!(
                kind,
                Some("repo_file" | "repo_commit" | "requirement" | "task" | "conversation" | "doc")
            ) {
                errors.push(format!("evidence[{i}].kind is invalid"));
                continue;
            }
            if kind == Some("repo_file") {
                for f in ["repo", "commit", "path", "line_start", "line_end"] {
                    if !ev.contains_key(f) {
                        errors.push(format!("evidence[{i}] missing `{f}`"));
                    }
                }
                if let (Some(ls), Some(le)) = (
                    ev.get("line_start").and_then(Value::as_u64),
                    ev.get("line_end").and_then(Value::as_u64),
                ) {
                    if ls == 0 || le < ls {
                        errors.push(format!("evidence[{i}] invalid line range"));
                    }
                }
            }
            if kind == Some("repo_commit") {
                for f in ["repo", "commit"] {
                    if !ev.contains_key(f) {
                        errors.push(format!("evidence[{i}] missing `{f}`"));
                    }
                }
            }
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest_of(bytes: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(bytes);
        let out = h.finalize();
        let mut hex = String::new();
        for b in out {
            hex.push_str(&format!("{b:02x}"));
        }
        format!("sha256:{hex}")
    }

    #[test]
    fn golden_lf_blob_lines() {
        let blob = b"alpha\nbeta\ngamma\n";
        assert_eq!(quote_sha256(blob, 1, 1).unwrap(), digest_of(b"alpha"));
        assert_eq!(quote_sha256(blob, 2, 3).unwrap(), digest_of(b"beta\ngamma"));
    }

    #[test]
    fn golden_crlf_preserves_cr_and_does_not_normalize() {
        let blob = b"alpha\r\nbeta\r\n";
        // CR is part of the line text; no CRLF -> LF normalization.
        assert_eq!(quote_sha256(blob, 1, 1).unwrap(), digest_of(b"alpha\r"));
        assert_ne!(quote_sha256(blob, 1, 1).unwrap(), digest_of(b"alpha"));
    }

    #[test]
    fn out_of_range_is_mismatch_line_out_of_range() {
        let blob = b"one\ntwo\n";
        let v = verify_repo_file_quote(blob, 2, 3, None);
        assert_eq!(v.state, EvidenceState::Mismatch);
        assert_eq!(v.reason, Some(VerifyReason::LineOutOfRange));
    }

    #[test]
    fn quote_mismatch_and_match() {
        let blob = b"one\ntwo\n";
        let good = quote_sha256(blob, 2, 2).unwrap();
        assert_eq!(
            verify_repo_file_quote(blob, 2, 2, Some(&good)).state,
            EvidenceState::Verified
        );
        let bad = verify_repo_file_quote(blob, 2, 2, Some(&digest_of(b"other")));
        assert_eq!(bad.state, EvidenceState::Mismatch);
        assert_eq!(bad.reason, Some(VerifyReason::QuoteMismatch));
    }

    #[test]
    fn retryable_states_and_confirmation_guard() {
        assert!(EvidenceState::Mismatch.blocks_confirmation());
        assert!(EvidenceState::Unverified.blocks_confirmation());
        assert!(!EvidenceState::Verified.blocks_confirmation());
        assert!(EvidenceState::Unverifiable.retryable());
        assert!(EvidenceState::Error.retryable());
        assert_eq!(
            unverifiable_verdict(VerifyReason::PathNotFound).state,
            EvidenceState::Unverifiable
        );
        assert_eq!(
            error_verdict(VerifyReason::Timeout).state,
            EvidenceState::Error
        );
    }

    #[test]
    fn amp1_minimal_validation() {
        let ok = serde_json::json!({
            "cut_id":"c1","tenant_id":"t1","title":"t","summary":"s","statement":"st",
            "source":{"kind":"source_analysis","ref":"r"},
            "evidence":[{"kind":"repo_file","repo":"r","commit":"sha1:abc","path":"a.rs","line_start":1,"line_end":2}],
            "created_at":"2026-12-28T00:00:00.000Z","frozen_at":"2026-12-28T00:00:01.000Z"
        });
        assert!(validate_amp1_payload(&ok).is_empty());
        let mut bad = ok.clone();
        bad["relations"] = serde_json::json!({"cuts":[{"relation":"related_to","cut_id":"c1"}]});
        assert!(validate_amp1_payload(&bad)
            .iter()
            .any(|e| e.contains("self-reference")));
        let mut long_title = ok.clone();
        long_title["title"] = Value::String("x".repeat(201));
        assert!(validate_amp1_payload(&long_title)
            .iter()
            .any(|e| e.contains("200")));
    }
}
