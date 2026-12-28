//! RFC 8785 JSON Canonicalization Scheme (JCS) for the PC service.
//!
//! The CUT line (IVP-AI-PM-PC-CUT-001 0.1.1 §5.6) canonicalizes frozen CUT
//! payloads with JCS and digests the UTF-8 bytes with SHA-256, with **no
//! domain-separation prefix** on the CUT digest. The manifest/proposal
//! preimage digests (PC design §14.2, P-11) use the same canonicalizer with
//! their own `PC-PROPOSAL` / `PC-MANIFEST` domain prefixes.
//!
//! Number serialization follows ES6 `Number::toString` (RFC 8785 §3.2.2.3).
//! Rust's `{:e}` formatting already produces the shortest round-trip digit
//! string; this module re-shapes those digits per the ECMAScript rules so
//! output is byte-identical to reference JCS implementations.

use crate::json::{Json, JsonError, write_escaped_string};
use sha2::{Digest, Sha256};

/// Hard cap applied to canonical output: the normalized CUT payload bytes
/// must be ≤ 1 MiB (protocol §4/§5.6).
pub const MAX_CANONICAL_BYTES: usize = 1_048_576;

/// Canonicalize a parsed JSON value to RFC 8785 bytes.
///
/// The input must have come from [`crate::json::parse`] (duplicate keys,
/// lone surrogates and non-finite numbers already rejected there); this
/// function re-checks finiteness defensively.
pub fn canonicalize(value: &Json) -> Result<Vec<u8>, JsonError> {
    let out = canonicalize_unbounded(value)?;
    if out.len() > MAX_CANONICAL_BYTES {
        return Err(JsonError(format!(
            "canonical output is {} bytes; JCS output must be at most {MAX_CANONICAL_BYTES} bytes",
            out.len()
        )));
    }
    Ok(out)
}

/// Canonicalize without the 1 MiB output cap. The submit path uses this so
/// that "canonical bytes exceed the §4 payload limit" is reported as
/// 413 `PAYLOAD_TOO_LARGE` (C-24) instead of a 400 canonicalization failure;
/// the cap check is the caller's responsibility.
pub fn canonicalize_unbounded(value: &Json) -> Result<Vec<u8>, JsonError> {
    let mut out = Vec::new();
    write_value(value, &mut out)?;
    Ok(out)
}

fn write_value(value: &Json, out: &mut Vec<u8>) -> Result<(), JsonError> {
    match value {
        Json::Null => out.extend_from_slice(b"null"),
        Json::Bool(true) => out.extend_from_slice(b"true"),
        Json::Bool(false) => out.extend_from_slice(b"false"),
        Json::Number(n) => {
            if !n.is_finite() {
                return Err(JsonError(
                    "non-finite number cannot be canonicalized".into(),
                ));
            }
            out.extend_from_slice(es6_number(*n).as_bytes());
        }
        Json::String(s) => write_escaped_string(out, s),
        Json::Array(items) => {
            out.push(b'[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_value(item, out)?;
            }
            out.push(b']');
        }
        Json::Object(members) => {
            // RFC 8785 §3.2.3: sort keys by their UTF-16 code units.
            let mut sorted: Vec<&(String, Json)> = members.iter().collect();
            sorted.sort_by(|a, b| utf16_key_cmp(&a.0, &b.0));
            out.push(b'{');
            for (i, (key, val)) in sorted.iter().enumerate() {
                if i > 0 {
                    out.push(b',');
                }
                write_escaped_string(out, key);
                out.push(b':');
                write_value(val, out)?;
            }
            out.push(b'}');
        }
    }
    Ok(())
}

/// RFC 8785 §3.2.3 sorts object keys by UTF-16 code units, not by code
/// points. The order differs from pure code-point order only for strings
/// containing characters outside the BMP mixed with characters in
/// U+E000..U+FFFF, so both are compared as UTF-16 sequences.
fn utf16_key_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let a16: Vec<u16> = a.encode_utf16().collect();
    let b16: Vec<u16> = b.encode_utf16().collect();
    a16.cmp(&b16)
}

/// `sha256:` + 64 lowercase hex digits over `bytes` (protocol §5.6 digest
/// form; also used by the manifest layer with its own prefixed input).
pub fn sha256_digest(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let fin = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in fin {
        hex.push_str(&format!("{b:02x}"));
    }
    format!("sha256:{hex}")
}

/// Validate a `payload_digest` field: `sha256:` + exactly 64 lowercase hex.
pub fn is_valid_digest_form(digest: &str) -> bool {
    let Some(hex) = digest.strip_prefix("sha256:") else {
        return false;
    };
    hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub use crate::json::es6_number;

/// Domain-separated preimage digest per PC design §14.2 (P-11):
/// `prefix_bytes || JCS(preimage)` under SHA-256, lowercase hex, `sha256:`
/// tagged. Prefixes are the frozen byte sequences `PC-PROPOSAL\0v1\0` and
/// `PC-MANIFEST\0v1\0` — never spelled as visible "NUL" characters.
pub fn domain_digest(prefix: &[u8], preimage: &Json) -> Result<String, JsonError> {
    let mut buf = Vec::with_capacity(prefix.len() + 256);
    buf.extend_from_slice(prefix);
    buf.extend_from_slice(&canonicalize(preimage)?);
    Ok(sha256_digest(&buf))
}

/// The frozen `PC-PROPOSAL` domain prefix: `50 43 2D 50 52 4F 50 4F 53 41 4C
/// 00 76 31 00`.
pub const PROPOSAL_PREFIX: &[u8] = b"PC-PROPOSAL\x00v1\x00";
/// The frozen `PC-MANIFEST` domain prefix: `50 43 2D 4D 41 4E 49 46 45 53 54
/// 00 76 31 00`.
pub const MANIFEST_PREFIX: &[u8] = b"PC-MANIFEST\x00v1\x00";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn canon(text: &str) -> String {
        String::from_utf8(canonicalize(&parse(text).unwrap()).unwrap()).unwrap()
    }

    #[test]
    fn canonicalizes_empty_object() {
        assert_eq!(canon("{}"), "{}");
    }

    #[test]
    fn sorts_keys_by_utf16_code_units() {
        // ASCII lexicographic order.
        assert_eq!(canon(r#"{"b":1,"a":2}"#), r#"{"a":2,"b":1}"#);
        // U+10000 encodes in UTF-16 as the surrogate pair D83D DE00 (for
        // U+1F600) whose first unit (D83D) sorts BEFORE U+FFFD even though
        // the code point is higher — RFC 8785 sorts by UTF-16 code units.
        let ordered = canon("{\"\u{1F600}\":1,\"\u{FFFD}\":2}");
        assert_eq!(ordered, "{\"\u{1F600}\":1,\"\u{FFFD}\":2}");
    }

    #[test]
    fn es6_numbers_match_reference_vectors() {
        // RFC 8785 §3.2.2.3 / ES6 Number::toString reference vectors.
        let cases: &[(f64, &str)] = &[
            (0.0, "0"),
            (-0.0, "0"),
            (1.0, "1"),
            (-1.0, "-1"),
            (1.5, "1.5"),
            (1234567890123456789123.0, "1.2345678901234568e+21"),
            (1e21, "1e+21"),
            (1e20, "100000000000000000000"),
            (1e-6, "0.000001"),
            (5e-7, "5e-7"),
            (0.000001, "0.000001"),
            (-5e-7, "-5e-7"),
            (1234567890.1234567, "1234567890.1234567"),
            (12345678901234567890.0, "12345678901234567000"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (9007199254740993.0, "9007199254740992"),
            (123.456e-30, "1.23456e-28"),
        ];
        for (input, expected) in cases {
            assert_eq!(&es6_number(*input), expected, "input {input:e}");
        }
    }

    #[test]
    fn unicode_string_vectors() {
        // BMP, astral and control characters: JCS escapes control chars and
        // writes everything else as raw UTF-8 (no surrogate escapes, no
        // NFC/NFD transformation).
        assert_eq!(
            canon("{\"k\":\"\\u000b\\nfö \u{1F600}\"}"),
            "{\"k\":\"\\u000b\\nfö \u{1F600}\"}"
        );
    }

    #[test]
    fn nested_structure_is_compact() {
        assert_eq!(
            canon(r#"{"a":[1,{"b":null},true],"c":{}}"#),
            r#"{"a":[1,{"b":null},true],"c":{}}"#
        );
    }

    #[test]
    fn digest_form_and_prefixes() {
        let d = sha256_digest(b"abc");
        assert!(d.starts_with("sha256:"));
        assert_eq!(d.len(), "sha256:".len() + 64);
        assert!(is_valid_digest_form(&d));
        assert!(!is_valid_digest_form("sha256:AB"));
        assert!(!is_valid_digest_form("SHA256:00"));
        // Prefix byte sequences are exactly the frozen 15-byte sequences.
        assert_eq!(PROPOSAL_PREFIX, b"PC-PROPOSAL\x00v1\x00");
        assert_eq!(MANIFEST_PREFIX, b"PC-MANIFEST\x00v1\x00");
        assert_eq!(PROPOSAL_PREFIX.len(), 15);
        assert_eq!(MANIFEST_PREFIX.len(), 15);
    }

    #[test]
    fn canonical_output_over_1mib_is_rejected() {
        // A 1 MiB canonical output stays legal; anything over is refused.
        // Body = 6 + N + 2 bytes, so N = 1_048_576 - 8 is exactly at the cap.
        let ok = format!("{{\"s\":\"{}\"}}", "a".repeat(1_048_576 - 8));
        assert!(canonicalize(&parse(&ok).unwrap()).is_ok());
        let too_big = format!("{{\"s\":\"{}\"}}", "a".repeat(1_048_576 - 7));
        assert!(canonicalize(&parse(&too_big).unwrap()).is_err());
    }
}
