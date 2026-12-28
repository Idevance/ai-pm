//! Goal-chat 用户消息提交指纹（S0 物理契约候选 V0.3 §2）。
//!
//! `goal-chat-submit-v1` typed envelope：RFC 8785 JSON Canonicalization
//! Scheme（JCS）规范化后取 SHA-256，摘要固定 32 字节。参与摘要的字段固定为
//! contract / tenant_id / goal_chat_id / conversation_id / subject_id /
//! actor_principal_id / message_kind / content / metadata / attachments；
//! UUID 一律小写规范字符串；content 不做 NFC/NFD、trim、换行或空白归一化；
//! metadata 键按 JCS 规则（UTF-16 码元序）排序；attachments 数组顺序有语义。
//!
//! 数值边界（S0 §2 依赖决策）：规范化前拒绝非有限值与绝对值 > 2^53−1 的
//! 整数值（JCS/IEEE-754 可精确互操作范围），不静默舍入。serde_json 未启用
//! arbitrary_precision，NaN/Infinity 本就无法进入 `Value`，此处仍对 f64 做
//! 有限性防御。

use serde_json::Value;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// envelope 固定契约标识（参与 hash；变更 = 新契约版本）。
pub const SUBMIT_CONTRACT: &str = "goal-chat-submit-v1";

/// 2^53 − 1：IEEE-754 double 可精确表示的最大连续整数。
const MAX_SAFE_INTEGER: i128 = 9_007_199_254_740_991;

pub struct SubmitFingerprintInput<'a> {
    pub tenant_id: Uuid,
    pub goal_chat_id: Uuid,
    pub conversation_id: Uuid,
    pub subject_id: Uuid,
    pub actor_principal_id: Uuid,
    pub content: &'a str,
    /// 必须是 JSON object（DB CHECK 同口径）。
    pub metadata: &'a Value,
    /// 必须是 JSON array；数组顺序有语义，不排序。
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
        let msg = match self {
            Self::MetadataNotObject => "metadata must be a JSON object",
            Self::AttachmentsNotArray => "attachments must be a JSON array",
            Self::UnsupportedNumber => {
                "metadata/attachments contain a number outside the RFC 8785 safe integer range"
            }
            Self::Canonicalization => "canonical serialization failed",
        };
        f.write_str(msg)
    }
}

/// V0.4 message submission binds idempotency to a Discussion, not a legacy Conversation/Subject pair.
pub const DISCUSSION_SUBMIT_CONTRACT: &str = "goal-chat-discussion-submit-v1";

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

/// 计算 `goal-chat-submit-v1` 提交指纹（SHA-256 32 字节）。
///
/// 相同语义 envelope 必须得到相同 digest；任一绑定字段变化必须得到不同
/// canonical bytes（golden 向量测试见本文件底部）。
pub fn submit_fingerprint(
    input: &SubmitFingerprintInput<'_>,
) -> Result<[u8; 32], FingerprintError> {
    if !input.metadata.is_object() {
        return Err(FingerprintError::MetadataNotObject);
    }
    if !input.attachments.is_array() {
        return Err(FingerprintError::AttachmentsNotArray);
    }
    reject_out_of_range_numbers(input.metadata)?;
    reject_out_of_range_numbers(input.attachments)?;

    let envelope = serde_json::json!({
        "contract": SUBMIT_CONTRACT,
        "tenant_id": input.tenant_id.to_string(),
        "goal_chat_id": input.goal_chat_id.to_string(),
        "conversation_id": input.conversation_id.to_string(),
        "subject_id": input.subject_id.to_string(),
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

/// 递归拒绝非有限值与 |value| > 2^53−1 的整数值（S0 §2：不启用静默舍入）。
fn reject_out_of_range_numbers(value: &Value) -> Result<(), FingerprintError> {
    match value {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                let v = i128::from(i);
                if v.abs() > MAX_SAFE_INTEGER {
                    return Err(FingerprintError::UnsupportedNumber);
                }
            } else if let Some(u) = n.as_u64() {
                if i128::from(u) > MAX_SAFE_INTEGER {
                    return Err(FingerprintError::UnsupportedNumber);
                }
            } else if let Some(f) = n.as_f64() {
                // serde_json 无 arbitrary_precision 时 Number 不可能非有限，
                // 仍按 S0 §2 防御性检查；非零小数落在 double 可表示范围即放行。
                if !f.is_finite() || (f.trunc() == f && f.abs() >= 9_007_199_254_740_992.0) {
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
    use std::str::FromStr;

    #[allow(clippy::too_many_arguments)] // 测试断言辅助（指纹全字段直写），打包结构反增映射层
    fn fp(
        tenant: &str,
        gc: &str,
        conv: &str,
        subject: &str,
        actor: &str,
        content: &str,
        metadata: &Value,
        attachments: &Value,
    ) -> [u8; 32] {
        submit_fingerprint(&SubmitFingerprintInput {
            tenant_id: Uuid::from_str(tenant).unwrap(),
            goal_chat_id: Uuid::from_str(gc).unwrap(),
            conversation_id: Uuid::from_str(conv).unwrap(),
            subject_id: Uuid::from_str(subject).unwrap(),
            actor_principal_id: Uuid::from_str(actor).unwrap(),
            content,
            metadata,
            attachments,
        })
        .unwrap()
    }

    const T: &str = "00000000-0000-0000-0000-000000000001";
    const G: &str = "00000000-0000-0000-0000-000000000002";
    const C: &str = "00000000-0000-0000-0000-000000000003";
    const S: &str = "00000000-0000-0000-0000-000000000004";
    const A: &str = "00000000-0000-0000-0000-000000000005";

    #[test]
    fn deterministic_and_order_independent() {
        let a = fp(T, G, C, S, A, "你好", &json!({"b": 1, "a": 2}), &json!([]));
        let b = fp(T, G, C, S, A, "你好", &json!({"a": 2, "b": 1}), &json!([]));
        assert_eq!(a, b, "相同语义 envelope（仅键序不同）必须同 digest");
    }

    #[test]
    fn rfc8785_known_vectors() {
        // RFC 8785 §3.2.3 / Appendix B 子集（与 envelope 同一规范化路径）：
        // 空对象、键排序、嵌套、数字 ES6 格式化。
        let cases: Vec<(Value, &str)> = vec![
            (json!({}), "{}"),
            (json!({"b": 1, "a": 2}), r#"{"a":2,"b":1}"#),
            (
                json!([1, false, {"aa": 1, "bb": 2}, {"aa": 1, "b": 2}]),
                r#"[1,false,{"aa":1,"bb":2},{"aa":1,"b":2}]"#,
            ),
            (json!({"n": 1.0}), r#"{"n":1}"#),
            (json!({"n": 4.50}), r#"{"n":4.5}"#),
            (json!({"n": 2e-3}), r#"{"n":0.002}"#),
            (json!({"n": 100, "s": "a\nb"}), r#"{"n":100,"s":"a\nb"}"#),
        ];
        for (input, expected) in cases {
            let canonical = serde_json_canonicalizer::to_string(&input).expect("canonicalization");
            assert_eq!(canonical, expected, "input: {input}");
        }
    }

    #[test]
    fn jcs_sorts_by_utf16_code_units_not_utf8_bytes() {
        // U+EFFF（单 UTF-16 码元，UTF-8 字节更小）vs U+1F600（代理对 D83D）：
        // UTF-16 序 → 😀(D83D) 在前；UTF-8 字节序 → U+EFFF 在前。
        // JCS 要求前者——若实现按字节排序则本测试失败。
        let input = json!({"a": 1, ";": 1, "\u{efff}": 2, "\u{1F600}": 3});
        let canonical = serde_json_canonicalizer::to_string(&input).unwrap();
        let pos_emoji = canonical.find('\u{1F600}').expect("emoji key present");
        let pos_priv = canonical.find('\u{EFFF}').expect("private-use key present");
        assert!(
            pos_emoji < pos_priv,
            "JCS 必须按 UTF-16 码元序排序键（got: {canonical:?}）"
        );
    }

    #[test]
    fn null_vs_missing_differ() {
        let with_null = fp(T, G, C, S, A, "x", &json!({"a": null}), &json!([]));
        let without = fp(T, G, C, S, A, "x", &json!({}), &json!([]));
        assert_ne!(with_null, without, "显式 null 与字段缺失必须不同");
    }

    #[test]
    fn attachment_order_is_semantic() {
        let a = fp(
            T,
            G,
            C,
            S,
            A,
            "x",
            &json!({}),
            &json!([{"id": "0f0e0d0c-0000-0000-0000-000000000001", "media_type": "text/plain"}]),
        );
        let b = fp(
            T,
            G,
            C,
            S,
            A,
            "x",
            &json!({}),
            &json!([{"media_type": "text/plain", "id": "0f0e0d0c-0000-0000-0000-000000000001"}]),
        );
        assert_eq!(a, b, "对象键序不影响");
        let reversed = fp(
            T,
            G,
            C,
            S,
            A,
            "x",
            &json!({}),
            &json!([{"id": "0f0e0d0c-0000-0000-0000-000000000002", "media_type": "text/plain"},
                    {"id": "0f0e0d0c-0000-0000-0000-000000000001", "media_type": "text/plain"}]),
        );
        assert_ne!(a, reversed, "附件数组顺序有语义");
    }

    #[test]
    fn binding_field_changes_differ() {
        let base = fp(T, G, C, S, A, "content", &json!({}), &json!([]));
        let other_actor = fp(
            T,
            G,
            C,
            S,
            "00000000-0000-0000-0000-000000000006",
            "content",
            &json!({}),
            &json!([]),
        );
        let other_subject = fp(
            T,
            G,
            C,
            "00000000-0000-0000-0000-000000000007",
            A,
            "content",
            &json!({}),
            &json!([]),
        );
        let other_content = fp(T, G, C, S, A, "content ", &json!({}), &json!([]));
        for (name, d) in [
            ("actor", other_actor),
            ("subject", other_subject),
            ("content", other_content),
        ] {
            assert_ne!(base, d, "绑定字段 {name} 变化必须改变 digest");
        }
    }

    #[test]
    fn rejects_numbers_outside_safe_range() {
        // 2^53（u64）拒绝；2^53−1 接受；负向同样。
        let over_u64 = json!({"n": 9_007_199_254_740_992u64});
        let at_boundary_u64 = json!({"n": 9_007_199_254_740_991u64});
        let over_i64 = json!({"n": -9_007_199_254_740_992i64});
        // 整数值的 f64 超界拒绝（1e30 = 整数值 10^30）。
        let big_float = json!({"n": 1e30});
        let nested = json!({"deep": [{"n": 9_007_199_254_740_992u64}]});
        for bad in [over_u64, over_i64, big_float, nested] {
            let err = submit_fingerprint(&SubmitFingerprintInput {
                tenant_id: Uuid::from_str(T).unwrap(),
                goal_chat_id: Uuid::from_str(G).unwrap(),
                conversation_id: Uuid::from_str(C).unwrap(),
                subject_id: Uuid::from_str(S).unwrap(),
                actor_principal_id: Uuid::from_str(A).unwrap(),
                content: "x",
                metadata: &bad,
                attachments: &json!([]),
            })
            .unwrap_err();
            assert_eq!(err, FingerprintError::UnsupportedNumber, "input: {bad}");
        }
        let ok = submit_fingerprint(&SubmitFingerprintInput {
            tenant_id: Uuid::from_str(T).unwrap(),
            goal_chat_id: Uuid::from_str(G).unwrap(),
            conversation_id: Uuid::from_str(C).unwrap(),
            subject_id: Uuid::from_str(S).unwrap(),
            actor_principal_id: Uuid::from_str(A).unwrap(),
            content: "x",
            metadata: &at_boundary_u64,
            attachments: &json!([]),
        });
        assert!(ok.is_ok(), "2^53−1 必须接受");
    }

    #[test]
    fn rejects_wrong_shapes() {
        let input_meta = SubmitFingerprintInput {
            tenant_id: Uuid::from_str(T).unwrap(),
            goal_chat_id: Uuid::from_str(G).unwrap(),
            conversation_id: Uuid::from_str(C).unwrap(),
            subject_id: Uuid::from_str(S).unwrap(),
            actor_principal_id: Uuid::from_str(A).unwrap(),
            content: "x",
            metadata: &json!([1]),
            attachments: &json!([]),
        };
        assert_eq!(
            submit_fingerprint(&input_meta),
            Err(FingerprintError::MetadataNotObject)
        );
        let input_att = SubmitFingerprintInput {
            metadata: &json!({}),
            attachments: &json!({"a": 1}),
            ..input_meta
        };
        assert_eq!(
            submit_fingerprint(&input_att),
            Err(FingerprintError::AttachmentsNotArray)
        );
    }
}
