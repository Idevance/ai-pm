//! PDO-03C — Prompt 组装前 Secret Gate（egress）挂点验证。
//!
//! 威胁模型：ingress 门禁上线**前**落库的污染历史行（`load_history` 原样
//! 读出）不得进入模型 Prompt。`redact_history` 是 `build_messages` 的挂点
//! （lib-test 目标有基线存量断裂 E0063，故以集成测试验证——只编译 lib 本体）。

use pm_ai::conversation_reply::redact_history;

#[test]
fn contaminated_history_never_reaches_prompt() {
    let history = vec![
        (
            "user".to_string(),
            "server started\n-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAK\n-----END RSA PRIVATE KEY-----".to_string(),
        ),
        (
            "assistant".to_string(),
            "your token is Bearer AbCdEf12345678901234567890".to_string(),
        ),
        (
            "user".to_string(),
            "connect via postgres://aipm:s3cret-pw@127.0.0.1:16433/aipm please".to_string(),
        ),
        (
            "user".to_string(),
            "普通安全文本：UUID 550e8400-e29b-41d4-a716-446655440000".to_string(),
        ),
    ];
    let turns = redact_history(&history);
    let joined: String = turns
        .iter()
        .map(|(r, c)| format!("{r}: {c}"))
        .collect::<Vec<_>>()
        .join("\n");
    // 零 canary 原文。
    assert!(!joined.contains("MIIBOgIBAAJBAK"), "{joined}");
    assert!(!joined.contains("AbCdEf12345678901234567890"), "{joined}");
    assert!(!joined.contains("s3cret-pw"), "{joined}");
    // 命中处以分类码占位。
    assert!(joined.contains("[REDACTED:private_key]"), "{joined}");
    assert!(joined.contains("[REDACTED:bearer_token]"), "{joined}");
    assert!(
        joined.contains("[REDACTED:connection_string_credentials]"),
        "{joined}"
    );
    // 角色与安全文本原样保留。
    assert!(joined.contains("user: 普通安全文本"), "{joined}");
    assert!(
        joined.contains("550e8400-e29b-41d4-a716-446655440000"),
        "{joined}"
    );
    assert_eq!(turns.len(), history.len());
    for (turn, original) in turns.iter().zip(history.iter()) {
        assert_eq!(turn.0, original.0, "roles must be preserved");
    }
}

#[test]
fn clean_history_passes_through_byte_identical() {
    let history = vec![
        ("user".to_string(), "这个项目的进度怎么样？".to_string()),
        ("assistant".to_string(), "目前一切正常。".to_string()),
    ];
    assert_eq!(redact_history(&history), history);
}
