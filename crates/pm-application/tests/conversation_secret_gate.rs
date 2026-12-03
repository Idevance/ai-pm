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
