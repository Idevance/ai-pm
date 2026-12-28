//! CUT wire SDK consumption seam (DEV-TASK-181 WP-B; DEV-决策-034 D34-3).
//!
//! Keeps the ai-pm side on the single shared `cut-sdk` crate for digest,
//! routes, error mapping and client calls. Full dispatch orchestration and
//! persistence are layered on top in WP-B.

use cut_sdk::ServiceKind;

/// Services that every confirmed CUT must be dispatched to.
pub const ALL_CUT_SERVICES: [ServiceKind; 3] = ServiceKind::ALL;

/// Compute the frozen CUT payload digest via the shared SDK implementation.
pub fn digest_payload(payload_json: &[u8]) -> Result<String, cut_sdk::DigestError> {
    cut_sdk::payload_digest(payload_json)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn consumes_shared_sdk_digest_and_routes() {
        let d = digest_payload(br#"{"b":1,"a":2}"#).unwrap();
        assert_eq!(d, digest_payload(br#"{"a":2,"b":1}"#).unwrap());
        assert!(cut_sdk::is_valid_digest_form(&d));
        assert_eq!(ServiceKind::Kb.callback_path(), "/v1/cut/callbacks/kb");
        assert_eq!(ALL_CUT_SERVICES.len(), 3);
        let err = cut_sdk::CutError::from_code("RATE_LIMITED", Some(429), "slow", true, None);
        assert!(err.retryable);
    }
}
