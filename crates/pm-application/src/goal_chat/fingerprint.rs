//! V0.4 Discussion message idempotency fingerprint.
//!
//! RFC 8785 JSON Canonicalization followed by SHA-256. The binding identity is
//! GoalChat + Discussion kind/id + actor; no legacy Conversation/Subject pair.

use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

pub const DISCUSSION_SUBMIT_CONTRACT: &str = "goal-chat-discussion-submit-v1";
const MAX_SAFE_INTEGER: i128 = 9_007_199_254_740_991;

pub struct DiscussionSubmitFingerprintInput<'a> {
    pub tenant_id: Uuid,
    pub goal_chat_id: Uuid,
    pub discussion_kind: &'a str,
    pub discussion_id: Uuid,
    pub actor_principal_id: Uuid,
    pub content: &'a str,
    pub metadata: &'a Value,
    pub attachments: &'a Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FingerprintError {
    MetadataNotObject,
    AttachmentsNotArray,
    UnsupportedNumber,
    Canonicalization,
}

impl core::fmt::Display for FingerprintError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let message = match self {
            Self::MetadataNotObject => "metadata must be a JSON object",
            Self::AttachmentsNotArray => "attachments must be a JSON array",
            Self::UnsupportedNumber => {
                "metadata/attachments contain a number outside the RFC 8785 safe integer range"
            }
            Self::Canonicalization => "canonical serialization failed",
        };
        f.write_str(message)
    }
}

pub fn discussion_submit_fingerprint(
    input: &DiscussionSubmitFingerprintInput<'_>,
) -> Result<[u8; 32], FingerprintError> {
    if !matches!(input.discussion_kind, "goal" | "subject") {
        return Err(FingerprintError::Canonicalization);
    }
    if !input.metadata.is_object() {
        return Err(FingerprintError::MetadataNotObject);
    }
    if !input.attachments.is_array() {
        return Err(FingerprintError::AttachmentsNotArray);
    }
    reject_out_of_range_numbers(input.metadata)?;
    reject_out_of_range_numbers(input.attachments)?;

    let envelope = serde_json::json!({
        "contract": DISCUSSION_SUBMIT_CONTRACT,
        "tenant_id": input.tenant_id.to_string(),
        "goal_chat_id": input.goal_chat_id.to_string(),
        "discussion_kind": input.discussion_kind,
        "discussion_id": input.discussion_id.to_string(),
        "actor_principal_id": input.actor_principal_id.to_string(),
        "message_kind": "user",
        "content": input.content,
        "metadata": input.metadata,
        "attachments": input.attachments,
    });
    let canonical = serde_json_canonicalizer::to_string(&envelope)
        .map_err(|_| FingerprintError::Canonicalization)?;
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    Ok(hasher.finalize().into())
}

fn reject_out_of_range_numbers(value: &Value) -> Result<(), FingerprintError> {
    match value {
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                if i128::from(integer).abs() > MAX_SAFE_INTEGER {
                    return Err(FingerprintError::UnsupportedNumber);
                }
            } else if let Some(integer) = number.as_u64() {
                if i128::from(integer) > MAX_SAFE_INTEGER {
                    return Err(FingerprintError::UnsupportedNumber);
                }
            } else if let Some(float) = number.as_f64() {
                if !float.is_finite()
                    || (float.trunc() == float && float.abs() >= 9_007_199_254_740_992.0)
                {
                    return Err(FingerprintError::UnsupportedNumber);
                }
            } else {
                return Err(FingerprintError::UnsupportedNumber);
            }
            Ok(())
        }
        Value::Array(items) => items.iter().try_for_each(reject_out_of_range_numbers),
        Value::Object(map) => map.values().try_for_each(reject_out_of_range_numbers),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const TENANT: &str = "00000000-0000-0000-0000-000000000001";
    const GOAL_CHAT: &str = "00000000-0000-0000-0000-000000000002";
    const GOAL_DISCUSSION: &str = "00000000-0000-0000-0000-000000000003";
    const SUBJECT_DISCUSSION: &str = "00000000-0000-0000-0000-000000000004";
    const ACTOR: &str = "00000000-0000-0000-0000-000000000005";

    fn fingerprint(
        kind: &str,
        discussion: &str,
        metadata: &Value,
        attachments: &Value,
    ) -> [u8; 32] {
        discussion_submit_fingerprint(&DiscussionSubmitFingerprintInput {
            tenant_id: Uuid::parse_str(TENANT).unwrap(),
            goal_chat_id: Uuid::parse_str(GOAL_CHAT).unwrap(),
            discussion_kind: kind,
            discussion_id: Uuid::parse_str(discussion).unwrap(),
            actor_principal_id: Uuid::parse_str(ACTOR).unwrap(),
            content: "hello",
            metadata,
            attachments,
        })
        .unwrap()
    }

    #[test]
    fn deterministic_and_object_key_order_independent() {
        let a = fingerprint(
            "goal",
            GOAL_DISCUSSION,
            &json!({"b": 1, "a": 2}),
            &json!([]),
        );
        let b = fingerprint(
            "goal",
            GOAL_DISCUSSION,
            &json!({"a": 2, "b": 1}),
            &json!([]),
        );
        assert_eq!(a, b);
    }

    #[test]
    fn discussion_identity_is_part_of_the_binding() {
        let goal = fingerprint("goal", GOAL_DISCUSSION, &json!({}), &json!([]));
        let subject = fingerprint("subject", SUBJECT_DISCUSSION, &json!({}), &json!([]));
        assert_ne!(goal, subject);
    }

    #[test]
    fn attachment_array_order_is_semantic() {
        let a = fingerprint(
            "goal",
            GOAL_DISCUSSION,
            &json!({}),
            &json!([{"id": "a"}, {"id": "b"}]),
        );
        let b = fingerprint(
            "goal",
            GOAL_DISCUSSION,
            &json!({}),
            &json!([{"id": "b"}, {"id": "a"}]),
        );
        assert_ne!(a, b);
    }

    #[test]
    fn rejects_numbers_outside_jcs_safe_integer_range() {
        let too_large = json!({"nested": [{"value": 9_007_199_254_740_992u64}]});
        let accepted = fingerprint(
            "goal",
            GOAL_DISCUSSION,
            &json!({"value": 9_007_199_254_740_991u64}),
            &json!([]),
        );
        assert_ne!(accepted, [0; 32]);
        assert_eq!(
            discussion_submit_fingerprint(&DiscussionSubmitFingerprintInput {
                tenant_id: Uuid::parse_str(TENANT).unwrap(),
                goal_chat_id: Uuid::parse_str(GOAL_CHAT).unwrap(),
                discussion_kind: "goal",
                discussion_id: Uuid::parse_str(GOAL_DISCUSSION).unwrap(),
                actor_principal_id: Uuid::parse_str(ACTOR).unwrap(),
                content: "hello",
                metadata: &too_large,
                attachments: &json!([]),
            }),
            Err(FingerprintError::UnsupportedNumber)
        );
    }
}
