//! Frozen payload canonicalization and digest helpers (RFC 8785 JCS + SHA-256,
//! no domain-separation prefix). The payload is opaque JSON bytes; AMP-1
//! content validation belongs to ai-pm, not the SDK.

use crate::jcs;
use crate::json;

/// Digest/canonicalization error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigestError(pub String);

impl core::fmt::Display for DigestError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DigestError {}

/// Canonicalize opaque payload JSON bytes to RFC 8785 JCS bytes (≤ 1 MiB).
/// Rejects duplicate object keys, non-finite numbers, lone surrogates,
/// un-canonicalizable input and output over the 1 MiB cap at parse level.
pub fn canonicalize(payload_json_bytes: &[u8]) -> Result<Vec<u8>, DigestError> {
    let text = core::str::from_utf8(payload_json_bytes)
        .map_err(|e| DigestError(format!("payload is not valid UTF-8: {e}")))?;
    let value = json::parse(text).map_err(|e| DigestError(e.0))?;
    jcs::canonicalize(&value).map_err(|e| DigestError(e.0))
}

/// `sha256:` + 64 lowercase hex over the JCS canonical bytes.
pub fn payload_digest(payload_json_bytes: &[u8]) -> Result<String, DigestError> {
    let canonical = canonicalize(payload_json_bytes)?;
    Ok(jcs::sha256_digest(&canonical))
}

/// Validate `sha256:` + exactly 64 lowercase hex.
pub fn is_valid_digest_form(digest: &str) -> bool {
    jcs::is_valid_digest_form(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalize_sorts_keys_and_digest_matches() {
        let a = canonicalize(br#"{"b":1,"a":2}"#).unwrap();
        let b = canonicalize(br#"{"a":2,"b":1}"#).unwrap();
        assert_eq!(a, b);
        assert_eq!(a, br#"{"a":2,"b":1}"#);
        let d1 = payload_digest(br#"{"b":1,"a":2}"#).unwrap();
        let d2 = payload_digest(br#"{"a":2,"b":1}"#).unwrap();
        assert_eq!(d1, d2);
        assert!(is_valid_digest_form(&d1));
    }

    #[test]
    fn rejects_duplicate_keys_and_over_cap() {
        assert!(canonicalize(br#"{"a":1,"a":2}"#).is_err());
        let mut s = String::from("{\"x\":\"");
        s.push_str(&"a".repeat(1_048_576));
        s.push_str("\"}");
        assert!(canonicalize(s.as_bytes()).is_err());
    }
}
