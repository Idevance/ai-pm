//! PDO-03C — Secret Gate 强制执行位置矩阵（真实库）。
//!
//! 任务书测试要求逐项映射：
//! - PEM / Bearer / JWT / API Key / password 赋值 / 凭据 DSN 全部拒绝；
//! - 拒绝前**不写数据库**（消息数零增量，含 discovery 侧）；
//! - 拒绝前**不调用意图分类器**（Spy 分类器计数 = 0）；
//! - canary 不出现在数据库 / REST / 错误文本；
//! - 直接调用底层持久化入口（`append_message`）不能绕过 Gate；
//! - 历史污染数据（直插存量行）不进入读取结果（遮蔽）；
//! - 普通 UUID / 业务文本 / 正常代码不误报；
//! - assistant 通道被遮蔽后才落库（防御纵深）；
//! - 建会话标题同样受 Gate 约束。

use std::sync::atomic::{AtomicUsize, Ordering};

use pm_application::ai_conversations::{append_message, create_conversation, ConversationError};
use pm_application::conversation_router::{
    send_message, IntentClassification, IntentClassifier, RouterError, RouterMode,
    SendMessageRequest,
};
use pm_application::conversation_sharing::list_messages_in_scope;
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

const CANARY_PEM: &str =
    "-----BEGIN RSA PRIVATE KEY-----\nMIIBCgKCAQEA7 CanaryMaterial\n-----END RSA PRIVATE KEY-----";
const CANARY_BEARER: &str = "Bearer CanaryTokenAbCdEf1234567890";
const CANARY_JWT: &str = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJjYW5hcnkifQ.CanarySignatureMaterial12345";
const CANARY_API_KEY: &str = "ghp_CanaryAbCdEfGhIjKlMnOpQrStUvWx1234";
const CANARY_PASSWORD: &str = r#"password = "CanaryPassw0rdMaterial""#;
const CANARY_DSN: &str = "postgres://svc:CanaryDbPass@127.0.0.1:5432/db";
const CANARY_MARK: &str = "Canary";

/// 项目 + 成员属主（scope 读取入口要求成员资格）。
async fn seed_project_with_owner(pool: &PgPool) -> (Uuid, Uuid) {
    let customer_id = Uuid::new_v4();
    let project_id = Uuid::new_v4();
    let owner = Uuid::new_v4();
    sqlx::query("INSERT INTO core.customer (id, name, tenant_id) VALUES ($1, 'Acme', $2)")
        .bind(customer_id)
        .bind(SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core.project (id, customer_id, code, name, tenant_id) \
         VALUES ($1, $2, 'GATE', 'Gate Project', $3)",
    )
    .bind(project_id)
    .bind(customer_id)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'human', 'Owner')",
    )
    .bind(owner)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(project_id)
    .bind(owner)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    (project_id, owner)
}

async fn seed_conversation(pool: &PgPool, project_id: Uuid, owner: Uuid) -> Uuid {
    create_conversation(pool, SYSTEM_TENANT, project_id, owner, "gate", None)
        .await
        .unwrap()
        .id
}

async fn stored_message_count(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ai.conversation_message")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn canary_rows(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ai.conversation_message WHERE content LIKE '%Canary%'")
        .fetch_one(pool)
        .await
        .unwrap()
}

/// Spy 分类器：任何 `classify` 调用都会计数——Gate 必须保证拒绝路径零调用。
struct SpyClassifier {
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl IntentClassifier for SpyClassifier {
    async fn classify(
        &self,
        _project_id: Uuid,
        _content: &str,
    ) -> Result<IntentClassification, pm_application::conversation_router::ClassifierError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(pm_application::conversation_router::ClassifierError::NoProvider("spy".into()))
    }
}

/// 全部高危 canary 形态逐一拒绝；错误文本不含 canary；零持久化、零分类器调用。
#[sqlx::test(migrations = "../../migrations")]
async fn secret_ingress_is_rejected_before_db_and_classifier(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    let classifier = SpyClassifier {
        calls: AtomicUsize::new(0),
    };
    let before = stored_message_count(&pool).await;

    let cases = [
        ("pem", CANARY_PEM.to_string()),
        ("bearer", CANARY_BEARER.to_string()),
        ("jwt", CANARY_JWT.to_string()),
        ("api_key", CANARY_API_KEY.to_string()),
        ("password_assignment", CANARY_PASSWORD.to_string()),
        ("dsn", CANARY_DSN.to_string()),
        // 组合业务文本（命中变更意图关键词，若无 Gate 会走分类器）。
        (
            "pem_with_intent",
            format!("系统需要支持 SSO，先导入密钥 {CANARY_PEM}"),
        ),
    ];
    for (why, content) in cases {
        let err = send_message(
            &pool,
            &classifier,
            RouterMode::On,
            SYSTEM_TENANT,
            project,
            owner,
            conversation,
            SendMessageRequest {
                content,
                content_type: None,
                mode: None,
                discovery_session_id: None,
            },
        )
        .await
        .expect_err(&format!("must reject: {why}"));
        let RouterError::SecretRejected(summary) = err else {
            panic!("{why}: expected SecretRejected, got {err:?}");
        };
        assert!(
            !summary.contains(CANARY_MARK),
            "{why}: error leaks canary: {summary}"
        );
    }

    // 拒绝路径零持久化、零分类器调用、canary 零落库。
    assert_eq!(
        stored_message_count(&pool).await,
        before,
        "rejected messages must not be persisted"
    );
    assert_eq!(
        classifier.calls.load(Ordering::SeqCst),
        0,
        "classifier must not be invoked"
    );
    assert_eq!(
        canary_rows(&pool).await,
        0,
        "canary must not reach the database"
    );
}

/// 显式 interview 升级请求同样先过 Gate（拒绝前不建 discovery 会话）。
#[sqlx::test(migrations = "../../migrations")]
async fn explicit_interview_upgrade_is_gated_too(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    let classifier = SpyClassifier {
        calls: AtomicUsize::new(0),
    };

    let err = send_message(
        &pool,
        &classifier,
        RouterMode::On,
        SYSTEM_TENANT,
        project,
        owner,
        conversation,
        SendMessageRequest {
            content: CANARY_BEARER.to_string(),
            content_type: None,
            mode: Some("interview".into()),
            discovery_session_id: None,
        },
    )
    .await
    .expect_err("interview upgrade must also pass the gate");
    assert!(matches!(err, RouterError::SecretRejected(_)), "{err:?}");

    let sessions: i64 = sqlx::query_scalar("SELECT count(*) FROM discovery.discovery_session")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        sessions, 0,
        "no discovery session may be created on rejection"
    );
    assert_eq!(classifier.calls.load(Ordering::SeqCst), 0);
}

/// 直接调用底层持久化入口不能绕过 Gate（user 拒绝；assistant 遮蔽后落库）。
#[sqlx::test(migrations = "../../migrations")]
async fn low_level_append_message_cannot_bypass_the_gate(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;

    // user：拒绝。
    let err = append_message(
        &pool,
        SYSTEM_TENANT,
        project,
        owner,
        conversation,
        "user",
        CANARY_API_KEY,
        "markdown",
        serde_json::json!({}),
    )
    .await
    .expect_err("user ingress must be rejected at the persistence entry");
    let ConversationError::SecretRejected(summary) = err else {
        panic!("expected SecretRejected, got {err:?}");
    };
    assert!(
        !summary.contains(CANARY_MARK),
        "error leaks canary: {summary}"
    );

    // assistant：遮蔽后落库（内部链路纵深——模型复述凭据不得入库）。
    let assistant = append_message(
        &pool,
        SYSTEM_TENANT,
        project,
        owner,
        conversation,
        "assistant",
        &format!("sure, here is {CANARY_DSN}"),
        "markdown",
        serde_json::json!({}),
    )
    .await
    .unwrap();
    assert!(
        !assistant.content.contains(CANARY_MARK),
        "assistant content must be masked before persist: {}",
        assistant.content
    );
    assert!(
        assistant
            .content
            .contains("[REDACTED:connection_string_credentials]"),
        "{}",
        assistant.content
    );
    // 溯源字段单点填充。
    assert_eq!(assistant.source_project_id, project);
    assert_eq!(assistant.author_principal_id, owner);
    assert_eq!(canary_rows(&pool).await, 0);
}

/// 历史污染数据（直插存量行，模拟 Gate 上线前的库）不进入读取结果。
#[sqlx::test(migrations = "../../migrations")]
async fn legacy_contaminated_rows_are_redacted_on_read(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    sqlx::query(
        "INSERT INTO ai.conversation_message (conversation_id, role, content) \
         VALUES ($1, 'user', $2)",
    )
    .bind(conversation)
    .bind(format!("legacy row with {CANARY_JWT} inside"))
    .execute(&pool)
    .await
    .unwrap();

    let views = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        project,
        owner,
        conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(views.len(), 1);
    assert!(
        !views[0].content.contains(CANARY_MARK),
        "legacy content must be redacted: {}",
        views[0].content
    );
    assert!(
        views[0].content.contains("[REDACTED:jwt]"),
        "{}",
        views[0].content
    );
}

/// 建 **会话标题** 同样受 Gate 约束（标题会随视图与交接摘要外发）。
#[sqlx::test(migrations = "../../migrations")]
async fn conversation_title_is_gated(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let err = create_conversation(
        &pool,
        SYSTEM_TENANT,
        project,
        owner,
        &format!("debug notes {CANARY_BEARER}"),
        None,
    )
    .await
    .expect_err("title carrying a bearer token must be rejected");
    assert!(
        matches!(err, ConversationError::SecretRejected(_)),
        "{err:?}"
    );
    let conversations: i64 = sqlx::query_scalar("SELECT count(*) FROM ai.conversation")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        conversations, 0,
        "rejected conversation must not be created"
    );
}

/// 普通内容（UUID / 业务文本 / 正常代码）不误报，正常落库且读取原样返回。
#[sqlx::test(migrations = "../../migrations")]
async fn ordinary_content_is_not_false_positived(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;

    let ordinary = [
        "本项目需要支持手机号登录，密码策略至少 12 位，包含 UUID 550e8400-e29b-41d4-a716-446655440000 的记录。",
        "const password = process.env.PASSWORD; // normal code",
        "docs: https://example.com/path?q=1 and postgres://127.0.0.1:16433/aipm (no creds)",
        "We should support SSO login for the admin console.",
    ];
    for content in ordinary {
        send_message(
            &pool,
            &pm_application::conversation_router::DisabledClassifier,
            RouterMode::On,
            SYSTEM_TENANT,
            project,
            owner,
            conversation,
            SendMessageRequest {
                content: content.to_string(),
                content_type: None,
                mode: None,
                discovery_session_id: None,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("false positive on: {content} ({e:?})"));
    }
    let views = list_messages_in_scope(
        &pool,
        SYSTEM_TENANT,
        project,
        owner,
        conversation,
        None,
        None,
        None,
        None,
        false,
    )
    .await
    .unwrap();
    assert_eq!(views.len(), ordinary.len());
    for (view, original) in views.iter().zip(ordinary.iter()) {
        assert_eq!(
            &view.content, original,
            "clean text must pass through unchanged"
        );
    }
    assert_eq!(canary_rows(&pool).await, 0);
}

/// PDO-03C-FIX1（P1-2）：历史污染的 Discovery Message 经共享读取投影
/// （`list_messages` / `get_session_detail`）返回时统一执行 Secret Gate 遮蔽，
/// 原始 canary 不可见，普通文本与消息元数据（id/session_id/speaker/source/seq/created_at）完整保留。
#[sqlx::test(migrations = "../../migrations")]
async fn legacy_discovery_messages_are_redacted_on_list_and_session_detail(pool: PgPool) {
    let (project, owner) = seed_project_with_owner(&pool).await;
    let session = pm_application::discovery::create_session(
        &pool,
        SYSTEM_TENANT,
        project,
        "WEB",
        "TASK_DISCOVERY",
        owner,
    )
    .await
    .unwrap();

    // 绕过写入门禁直插历史污染行（模拟 Gate 上线前的存量数据）。
    let msg_user_id = Uuid::new_v4();
    let msg_ai_id = Uuid::new_v4();
    let msg_clean_id = Uuid::new_v4();
    let user_raw =
        format!("需求背景：订单导出接口；旧凭据 {CANARY_BEARER} / {CANARY_JWT} / {CANARY_API_KEY}");
    let ai_raw = format!("收到，请确认配置项：{CANARY_PASSWORD} 与 {CANARY_DSN} 及 {CANARY_PEM}");
    let clean_raw = "普通业务对话：确认本周五评审发布计划。";

    sqlx::query(
        "INSERT INTO discovery.discovery_message \
         (id, tenant_id, session_id, speaker, source, content, seq) \
         VALUES ($1, $2, $3, 'user', 'WEB', $4, 1), \
                ($5, $2, $3, 'ai', 'WEB', $6, 2), \
                ($7, $2, $3, 'user', 'WEB', $8, 3)",
    )
    .bind(msg_user_id)
    .bind(SYSTEM_TENANT)
    .bind(session.id)
    .bind(&user_raw)
    .bind(msg_ai_id)
    .bind(&ai_raw)
    .bind(msg_clean_id)
    .bind(clean_raw)
    .execute(&pool)
    .await
    .unwrap();

    // 1) list_messages() 统一遮蔽。
    let listed = pm_application::discovery::list_messages(&pool, SYSTEM_TENANT, session.id)
        .await
        .unwrap();
    assert_eq!(listed.len(), 3);

    assert_eq!(listed[0].id, msg_user_id);
    assert_eq!(listed[0].session_id, session.id);
    assert_eq!(listed[0].speaker, "user");
    assert_eq!(listed[0].source, "WEB");
    assert_eq!(listed[0].seq, 1);
    assert!(
        !listed[0].content.contains(CANARY_MARK),
        "{}",
        listed[0].content
    );
    assert!(
        listed[0].content.contains("[REDACTED:bearer_token]"),
        "{}",
        listed[0].content
    );
    assert!(
        listed[0].content.contains("[REDACTED:jwt]"),
        "{}",
        listed[0].content
    );
    assert!(
        listed[0].content.contains("[REDACTED:github_token]"),
        "{}",
        listed[0].content
    );
    assert!(
        listed[0].content.contains("需求背景：订单导出接口"),
        "{}",
        listed[0].content
    );

    assert_eq!(listed[1].id, msg_ai_id);
    assert_eq!(listed[1].session_id, session.id);
    assert_eq!(listed[1].speaker, "ai");
    assert_eq!(listed[1].source, "WEB");
    assert_eq!(listed[1].seq, 2);
    assert!(
        !listed[1].content.contains(CANARY_MARK),
        "{}",
        listed[1].content
    );
    assert!(
        listed[1].content.contains("[REDACTED:password_assignment]"),
        "{}",
        listed[1].content
    );
    assert!(
        listed[1]
            .content
            .contains("[REDACTED:connection_string_credentials]"),
        "{}",
        listed[1].content
    );
    assert!(
        listed[1].content.contains("[REDACTED:private_key]"),
        "{}",
        listed[1].content
    );
    assert!(
        listed[1].content.contains("收到，请确认配置项"),
        "{}",
        listed[1].content
    );

    assert_eq!(listed[2].id, msg_clean_id);
    assert_eq!(listed[2].session_id, session.id);
    assert_eq!(listed[2].speaker, "user");
    assert_eq!(listed[2].source, "WEB");
    assert_eq!(listed[2].seq, 3);
    assert_eq!(listed[2].content, clean_raw);

    // 2) get_session_detail() 同样返回已遮蔽消息且完整保留会话与消息结构。
    let detail = pm_application::discovery::get_session_detail(&pool, SYSTEM_TENANT, session.id)
        .await
        .unwrap();
    assert_eq!(detail.session.id, session.id);
    assert_eq!(detail.messages.len(), 3);
    let serialized = serde_json::to_string(&detail).unwrap();
    assert!(
        !serialized.contains(CANARY_MARK),
        "session detail leaks canary: {serialized}"
    );
    assert_eq!(detail.messages[0].id, msg_user_id);
    assert_eq!(detail.messages[0].created_at, listed[0].created_at);
    assert_eq!(detail.messages[1].id, msg_ai_id);
    assert_eq!(detail.messages[1].created_at, listed[1].created_at);
    assert_eq!(detail.messages[2].content, clean_raw);
}

/// 播一条带交互信封的 assistant 消息（供 PDO-03C-FIX2 交互门禁测试用）。
async fn seed_card_message_with_content(
    pool: &PgPool,
    conversation_id: Uuid,
    content: &str,
    envelope_status: &str,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO ai.conversation_message \
             (conversation_id, role, content, content_type, metadata) \
         VALUES ($1, 'assistant', $2, 'markdown', \
                 jsonb_build_object('envelope', jsonb_build_object( \
                     'id', 'env-sg-1', 'type', 'recommendation', 'status', $3::text, \
                     'identity', jsonb_build_object('name', 'AI-PM'), \
                     'createdAt', '2026-12-04T00:00:00Z', 'title', '建议', \
                     'payload', jsonb_build_object( \
                         'summary', 's', 'explanationMarkdown', 'e', \
                         'benefits', jsonb_build_array(), 'risks', jsonb_build_array())))) \
         RETURNING id",
    )
    .bind(conversation_id)
    .bind(content)
    .bind(envelope_status)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// PDO-03C-FIX2（P1-4）：`submit_interaction` 在 DB 事务之前拒绝 `reason` / `option_id` /
/// 递归 `answer` 中的凭据；不写入 interaction 行、不终态化消息信封、错误不含原始 canary。
#[sqlx::test(migrations = "../../migrations")]
async fn interaction_submit_rejects_secrets_before_persistence_and_preserves_envelope(
    pool: PgPool,
) {
    use pm_application::ai_interactions::{
        submit_interaction, InteractionError, InteractionRequest,
    };

    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    let message_id =
        seed_card_message_with_content(&pool, conversation, "请确认部署策略", "presented").await;

    let api_key_canary = format!("{}{}", "ghp_", "IntGateCanary0123456789abcdefghIJ");
    let cases = [
        (
            "reason_bearer",
            InteractionRequest {
                action: "reject".to_string(),
                reason: Some(format!("拒绝原因含 {CANARY_BEARER}")),
                option_id: None,
                answer: None,
            },
            "bearer_token",
        ),
        (
            "option_id_api_key",
            InteractionRequest {
                action: "decision".to_string(),
                reason: None,
                option_id: Some(api_key_canary.clone()),
                answer: Some(serde_json::json!({"confirmed": true})),
            },
            "github_token",
        ),
        (
            "answer_nested_dsn",
            InteractionRequest {
                action: "decision".to_string(),
                reason: None,
                option_id: Some("opt-1".to_string()),
                answer: Some(serde_json::json!({
                    "confirmed": true,
                    "details": {
                        "items": [
                            {"note": format!("回滚脚本 {CANARY_DSN}")},
                            42
                        ]
                    }
                })),
            },
            "connection_string_credentials",
        ),
        (
            "answer_sensitive_key",
            InteractionRequest {
                action: "submit".to_string(),
                reason: None,
                option_id: None,
                answer: Some(serde_json::json!({
                    "nested": {
                        "password": "IntGateCanaryPassword99",
                        "enabled": true
                    }
                })),
            },
            "password_assignment",
        ),
    ];

    for (label, req, expected_kind) in cases {
        let err = submit_interaction(
            &pool,
            SYSTEM_TENANT,
            project,
            conversation,
            message_id,
            owner,
            &req,
        )
        .await
        .expect_err(&format!("{label}: must be rejected"));
        let msg = match &err {
            InteractionError::SecretRejected(m) => m.as_str(),
            other => panic!("{label}: expected SecretRejected, got {other:?}"),
        };
        assert!(
            msg.contains(expected_kind),
            "{label}: missing kind {expected_kind} in {msg}"
        );
        for needle in [
            CANARY_MARK,
            "IntGateCanary0123456789abcdefghIJ",
            "IntGateCanaryPassword99",
        ] {
            assert!(!msg.contains(needle), "{label}: error leaks canary: {msg}");
        }
    }

    // 零写入、信封保持 presented 未终态化。
    let interaction_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai.conversation_interaction")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(interaction_count, 0);
    let (env_status, env_result): (String, Option<serde_json::Value>) = sqlx::query_as(
        "SELECT metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());

    // 正常业务交互仍可正常提交并保留 JSON 类型。
    let ok = submit_interaction(
        &pool,
        SYSTEM_TENANT,
        project,
        conversation,
        message_id,
        owner,
        &InteractionRequest {
            action: "decision".to_string(),
            reason: Some("按业务评审结论推进".to_string()),
            option_id: Some("opt-a".to_string()),
            answer: Some(serde_json::json!({
                "confirmed": true,
                "priority": 2,
                "comment": "无敏感信息，保留 550e8400-e29b-41d4-a716-446655440000"
            })),
        },
    )
    .await
    .unwrap();
    assert_eq!(ok.status, "resolved");
    assert_eq!(
        ok.answer.as_ref().unwrap()["confirmed"],
        serde_json::json!(true)
    );
    assert_eq!(
        ok.answer.as_ref().unwrap()["priority"],
        serde_json::json!(2)
    );
}

/// PDO-03C-FIX2（P1-3 + P1-4）：`list_interactions` 与 `submit_interaction` 幂等重放
/// 共享同一安全投影——历史污染的 `reason` / `option_id` / 嵌套 `answer` 与跨 160 字符
/// 边界的 `message_excerpt` 全部先遮蔽再截断，保留业务文本、JSON 类型与属主隔离。
#[sqlx::test(migrations = "../../migrations")]
async fn interaction_list_and_replay_redact_legacy_records_and_boundary_excerpt(pool: PgPool) {
    use pm_application::ai_context_items::{list_interactions, ContextItemError};
    use pm_application::ai_interactions::{
        submit_interaction, InteractionError, InteractionRequest,
    };

    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;

    // 构造跨 160 字符边界的凭据（前 145 字符普通文本 + " Bearer "(8) = 153，
    // 凭据本体从第 153 字符起跨越 160 边界，验证先遮蔽再截断且零碎片残留）。
    let boundary_secret = "BoundaryCrossSecretToken9876543210XYZ";
    let prefix = "A".repeat(145);
    let boundary_content = format!("{prefix} Bearer {boundary_secret} 尾部业务说明");
    let msg_boundary =
        seed_card_message_with_content(&pool, conversation, &boundary_content, "resolved").await;

    let legacy_reason_secret = "LegacyReasonBearer1234567890ABC";
    let legacy_opt_secret = format!("{}{}", "ghp_", "LegacyOptCanary0123456789abcdefghI");
    let legacy_dsn_pw = "LegacyAnsDsnPw77";
    let legacy_pw = "LegacyAnsPass88";

    sqlx::query(
        "INSERT INTO ai.conversation_interaction \
         (tenant_id, project_id, conversation_id, message_id, action, status, \
          reason, option_id, answer, decided_by, reference) \
         VALUES ($1, $2, $3, $4, 'decision', 'resolved', $5, $6, $7, $8, 'INT-LEG00001')",
    )
    .bind(SYSTEM_TENANT)
    .bind(project)
    .bind(conversation)
    .bind(msg_boundary)
    .bind(format!("历史原因 Bearer {legacy_reason_secret} 保留说明"))
    .bind(&legacy_opt_secret)
    .bind(serde_json::json!({
        "confirmed": true,
        "count": 7,
        "flags": [true, false],
        "nested": {
            "dsn": format!("postgres://svc:{legacy_dsn_pw}@127.0.0.1:5432/prod"),
            "password": legacy_pw,
            "business": "保留业务字段"
        }
    }))
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();

    // 1) list_interactions：全部遮蔽 + 跨 160 边界无任何凭据碎片残留。
    let items = list_interactions(&pool, SYSTEM_TENANT, project, owner, conversation)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    let serialized = serde_json::to_string(&items).unwrap();
    for needle in [
        boundary_secret,
        "Boundar",
        "BoundaryCross",
        "9876543210XYZ",
        legacy_reason_secret,
        "LegacyOptCanary",
        legacy_dsn_pw,
        legacy_pw,
    ] {
        assert!(
            !serialized.contains(needle),
            "list_interactions leaked `{needle}`: {serialized}"
        );
    }
    let excerpt = items[0].message_excerpt.as_deref().unwrap();
    assert!(
        excerpt.chars().count() <= 160,
        "excerpt must be <= 160 chars, got {}",
        excerpt.chars().count()
    );
    assert!(excerpt.starts_with(&prefix), "{excerpt}");
    assert!(excerpt.contains("[REDACTED"), "{excerpt}");
    assert!(items[0]
        .reason
        .as_deref()
        .unwrap()
        .contains("[REDACTED:bearer_token]"));
    assert!(items[0].reason.as_deref().unwrap().contains("保留说明"));
    assert_eq!(
        items[0].option_id.as_deref(),
        Some("[REDACTED:github_token]")
    );
    assert_eq!(items[0].answer["confirmed"], serde_json::json!(true));
    assert_eq!(items[0].answer["count"], serde_json::json!(7));
    assert_eq!(items[0].answer["flags"], serde_json::json!([true, false]));
    assert_eq!(
        items[0].answer["nested"]["dsn"],
        serde_json::json!("[REDACTED:connection_string_credentials]")
    );
    assert_eq!(
        items[0].answer["nested"]["password"],
        serde_json::json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        items[0].answer["nested"]["business"],
        serde_json::json!("保留业务字段")
    );

    // 2) 同 action 幂等重放（row_to_view）：历史污染字段同样已遮蔽。
    let replayed = submit_interaction(
        &pool,
        SYSTEM_TENANT,
        project,
        conversation,
        msg_boundary,
        owner,
        &InteractionRequest {
            action: "decision".to_string(),
            reason: None,
            option_id: Some("opt-clean".to_string()),
            answer: Some(serde_json::json!({"confirmed": true})),
        },
    )
    .await
    .unwrap();
    assert!(replayed.replayed);
    assert_eq!(replayed.reference, "INT-LEG00001");
    let replayed_json = serde_json::to_string(&replayed).unwrap();
    for needle in [
        legacy_reason_secret,
        "LegacyOptCanary",
        legacy_dsn_pw,
        legacy_pw,
    ] {
        assert!(
            !replayed_json.contains(needle),
            "replayed interaction leaked `{needle}`: {replayed_json}"
        );
    }
    assert_eq!(
        replayed.answer.as_ref().unwrap()["confirmed"],
        serde_json::json!(true)
    );
    assert_eq!(
        replayed.answer.as_ref().unwrap()["nested"]["password"],
        serde_json::json!("[REDACTED:password_assignment]")
    );

    // 3) 属主隔离不变：非属主读取与重放均 NotFound。
    let outsider = Uuid::new_v4();
    let list_err = list_interactions(&pool, SYSTEM_TENANT, project, outsider, conversation)
        .await
        .unwrap_err();
    assert!(matches!(list_err, ContextItemError::NotFound));
    let replay_err = submit_interaction(
        &pool,
        SYSTEM_TENANT,
        project,
        conversation,
        msg_boundary,
        outsider,
        &InteractionRequest {
            action: "decision".to_string(),
            reason: None,
            option_id: Some("opt-clean".to_string()),
            answer: Some(serde_json::json!({"confirmed": true})),
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(replay_err, InteractionError::NotFound));
}

/// PDO-03C-FIX5（P1）：`submit_interaction` → `gate_interaction_request` →
/// `scan_json` 真链路——敏感字段中的「模板标记 + 明文」混合串不再借
/// `contains("${")` / `contains("{{")` 豁免；拒绝先于事务与持久化，
/// 完整占位符仍按既有规则放行并原样落库。
#[sqlx::test(migrations = "../../migrations")]
async fn interaction_mixed_template_under_sensitive_key_is_rejected_before_persistence(
    pool: PgPool,
) {
    use pm_application::ai_interactions::{
        submit_interaction, InteractionError, InteractionRequest,
    };

    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    let message_id =
        seed_card_message_with_content(&pool, conversation, "请确认发布策略", "presented").await;

    let canary_direct = "Fix5AppMixCanary01";
    let canary_deep = "Fix5AppMixCanary02";
    let canary_code = "Fix5AppMixCanary03";

    let cases = [
        (
            "direct_mixed_template",
            serde_json::json!({
                "confirmed": true,
                "password": format!("prefix ${{ENV_SECRET}} {canary_direct}")
            }),
        ),
        (
            "deep_array_object_mixed_template",
            serde_json::json!({
                "confirmed": true,
                "wrapper": {
                    "password": [ { "note": format!("{{{{secret}}}} {canary_deep}") } ]
                }
            }),
        ),
        (
            "code_prefix_plus_text",
            serde_json::json!({
                "confirmed": true,
                "api_key": format!("process.env.API_KEY {canary_code}")
            }),
        ),
    ];

    for (label, answer) in cases {
        let err = submit_interaction(
            &pool,
            SYSTEM_TENANT,
            project,
            conversation,
            message_id,
            owner,
            &InteractionRequest {
                action: "decision".to_string(),
                reason: None,
                option_id: Some("opt-fix5".to_string()),
                answer: Some(answer),
            },
        )
        .await
        .expect_err(&format!("{label}: must be rejected"));
        let msg = match &err {
            InteractionError::SecretRejected(m) => m.as_str(),
            other => panic!("{label}: expected SecretRejected, got {other:?}"),
        };
        assert!(
            msg.contains("password_assignment"),
            "{label}: missing classification in {msg}"
        );
        assert!(msg.contains("byte offset"), "{label}: {msg}");
        for needle in [canary_direct, canary_deep, canary_code, "ENV_SECRET"] {
            assert!(
                !msg.contains(needle),
                "{label}: error leaks `{needle}`: {msg}"
            );
        }
    }

    // 拒绝先于持久化：零 interaction 行、信封保持 presented、消息正文不变。
    let interaction_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai.conversation_interaction")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(interaction_count, 0, "rejected requests must not persist");
    let (env_status, env_result): (String, Option<serde_json::Value>) = sqlx::query_as(
        "SELECT metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());

    // 完整占位符不因 FIX5 被误拒：正常落库并原样保留。
    let ok = submit_interaction(
        &pool,
        SYSTEM_TENANT,
        project,
        conversation,
        message_id,
        owner,
        &InteractionRequest {
            action: "decision".to_string(),
            reason: None,
            option_id: Some("opt-fix5-safe".to_string()),
            answer: Some(serde_json::json!({
                "confirmed": true,
                "password": "${ENV_SECRET}",
                "note": "完整占位符提交"
            })),
        },
    )
    .await
    .unwrap();
    assert_eq!(ok.status, "resolved");
    assert_eq!(
        ok.answer.as_ref().unwrap()["password"],
        serde_json::json!("${ENV_SECRET}")
    );
    let stored: serde_json::Value =
        sqlx::query_scalar("SELECT answer FROM ai.conversation_interaction")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored["password"], serde_json::json!("${ENV_SECRET}"));
}

/// PDO-03C-FIX6（P1-8）：`submit_interaction` 真链路——敏感键下的**短字面值**
/// 与**短凭据赋值模板**不再借长度豁免绕过 Secret Gate；拒绝先于事务与持久化，
/// 信封保持 presented、消息正文不变；完整合法占位符仍可正常提交并原样落库。
#[sqlx::test(migrations = "../../migrations")]
async fn interaction_short_literal_under_sensitive_key_is_rejected_before_persistence(
    pool: PgPool,
) {
    use pm_application::ai_interactions::{
        submit_interaction, InteractionError, InteractionRequest,
    };

    let (project, owner) = seed_project_with_owner(&pool).await;
    let conversation = seed_conversation(&pool, project, owner).await;
    let message_id =
        seed_card_message_with_content(&pool, conversation, "请确认发布策略", "presented").await;

    let message_before: String =
        sqlx::query_scalar("SELECT content FROM ai.conversation_message WHERE id = $1")
            .bind(message_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    // 短字面值 + 短凭据赋值模板：ingress 必须拒绝。
    let cases = [
        (
            "short_literal",
            serde_json::json!({
                "confirmed": true,
                "password": "abcde"
            }),
        ),
        (
            "short_literal_placeholder_word",
            serde_json::json!({
                "confirmed": true,
                "secret": "password"
            }),
        ),
        (
            "short_assignment_template",
            serde_json::json!({
                "confirmed": true,
                "wrapper": { "password": [ { "note": "{{password=abc}}" } ] }
            }),
        ),
    ];

    for (label, answer) in cases {
        let err = submit_interaction(
            &pool,
            SYSTEM_TENANT,
            project,
            conversation,
            message_id,
            owner,
            &InteractionRequest {
                action: "decision".to_string(),
                reason: None,
                option_id: Some("opt-fix6".to_string()),
                answer: Some(answer),
            },
        )
        .await
        .expect_err(&format!("{label}: must be rejected"));
        let msg = match &err {
            InteractionError::SecretRejected(m) => m.as_str(),
            other => panic!("{label}: expected SecretRejected, got {other:?}"),
        };
        assert!(
            msg.contains("password_assignment"),
            "{label}: missing classification in {msg}"
        );
        assert!(msg.contains("byte offset"), "{label}: {msg}");
        for needle in ["abcde", "abc", "{{password"] {
            assert!(
                !msg.contains(needle),
                "{label}: error leaks `{needle}`: {msg}"
            );
        }
    }

    // 拒绝先于持久化：零 interaction 行、信封保持 presented、消息正文不变。
    let interaction_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai.conversation_interaction")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(interaction_count, 0, "rejected requests must not persist");
    let (env_status, env_result): (String, Option<serde_json::Value>) = sqlx::query_as(
        "SELECT metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());
    let message_after: String =
        sqlx::query_scalar("SELECT content FROM ai.conversation_message WHERE id = $1")
            .bind(message_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        message_after, message_before,
        "message body must not change"
    );

    // 完整合法占位符不因 FIX6 被误拒：正常落库并原样保留。
    let ok = submit_interaction(
        &pool,
        SYSTEM_TENANT,
        project,
        conversation,
        message_id,
        owner,
        &InteractionRequest {
            action: "decision".to_string(),
            reason: None,
            option_id: Some("opt-fix6-safe".to_string()),
            answer: Some(serde_json::json!({
                "confirmed": true,
                "password": "${ENV_SECRET}",
                "note": "完整占位符提交"
            })),
        },
    )
    .await
    .unwrap();
    assert_eq!(ok.status, "resolved");
    assert_eq!(
        ok.answer.as_ref().unwrap()["password"],
        serde_json::json!("${ENV_SECRET}")
    );
    let stored: serde_json::Value =
        sqlx::query_scalar("SELECT answer FROM ai.conversation_interaction")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored["password"], serde_json::json!("${ENV_SECRET}"));
}
