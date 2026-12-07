//! PDO-03C / PDO-03C-FIX1 — Prompt 组装前 Secret Gate（egress）覆盖验证。
//!
//! 威胁模型：
//! 1. ingress 门禁上线**前**落库的污染对话历史行（`ai.conversation_message`）
//!    与历史访谈消息（`discovery.discovery_message`）不得进入模型 Prompt；
//! 2. Chat 动态 injected context（项目画像 `core.project`、项目正式记录
//!    `project_records`、仓库事实 `integration.project_repository`、会话上下文
//!    条目与附件正文 `ai.conversation_context_item` 等）中的历史污染凭据不得
//!    进入模型 Prompt；
//! 3. 必须覆盖**实际最终模型调用 HTTP payload**（wiremock `/chat/completions`），
//!    不仅测独立 redact 函数。

use std::sync::Arc;

use pm_ai::conversation_reply::{redact_history, redact_injected_context, ConversationReplyWorker};
use pm_ai::conversation_router_model::LlmIntentClassifier;
use pm_ai::discovery_context::PgInterviewContextBuilder;
use pm_ai::discovery_orchestrator::DiscoveryOrchestratorWorker;
use pm_application::conversation_router::IntentClassifier;
use pm_domain::SYSTEM_TENANT;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

// 所有 API Key / Token canary 用 concat! 拼装，避免触发 GitHub push protection
// 对测试夹具的源码文本误判。
const CANARY_BEARER_SECRET: &str = "PdoFix1BearerTok9876543210ABCD";
const CANARY_JWT_SIG: &str = "PdoFix1JwtSig1234567890ABCD";
const CANARY_API_KEY_BODY: &str = "PdoFix1ApiKey0123456789abcdefAB";
const CANARY_PASS_VAL: &str = "PdoFix1PassVal9988";
const CANARY_SECRET_VAL: &str = "PdoFix1SecretVal7766";
const CANARY_DSN_PASS: &str = "PdoFix1DsnPw5544";

fn canary_bearer() -> String {
    format!("Bearer {CANARY_BEARER_SECRET}")
}

fn canary_jwt() -> String {
    format!(
        "{}.{}.{}",
        "eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiJwZG8tZml4MSJ9", CANARY_JWT_SIG
    )
}

fn canary_api_key() -> String {
    format!("{}{}", "ghp_", CANARY_API_KEY_BODY)
}

fn canary_password_assign() -> String {
    format!(r#"password = "{CANARY_PASS_VAL}""#)
}

fn canary_secret_assign() -> String {
    format!(r#"client_secret = "{CANARY_SECRET_VAL}""#)
}

fn canary_dsn() -> String {
    format!("postgres://svc:{CANARY_DSN_PASS}@127.0.0.1:5432/prod_ledger")
}

fn assert_no_raw_canaries(payload: &str, context: &str) {
    for needle in [
        CANARY_BEARER_SECRET,
        CANARY_JWT_SIG,
        CANARY_API_KEY_BODY,
        CANARY_PASS_VAL,
        CANARY_SECRET_VAL,
        CANARY_DSN_PASS,
    ] {
        assert!(
            !payload.contains(needle),
            "{context} leaked raw canary `{needle}`: {payload}"
        );
    }
}

async fn seed_project_and_owner(pool: &PgPool, name: &str, description: &str) -> (Uuid, Uuid) {
    let customer_id = Uuid::new_v4();
    let project_id = Uuid::new_v4();
    let owner_id = Uuid::new_v4();
    sqlx::query("INSERT INTO core.customer (id, name, tenant_id) VALUES ($1, 'Acme', $2)")
        .bind(customer_id)
        .bind(SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core.project (id, customer_id, code, name, description, tenant_id) \
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(project_id)
    .bind(customer_id)
    .bind(format!("FIX1-{}", &project_id.simple().to_string()[..8]))
    .bind(name)
    .bind(description)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'human', 'Owner')",
    )
    .bind(owner_id)
    .execute(pool)
    .await
    .unwrap();
    (project_id, owner_id)
}

async fn seed_enabled_provider_with_catalog(
    pool: &PgPool,
    endpoint: &str,
    model: &str,
    principal_id: Uuid,
) -> Uuid {
    let provider_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ai.team_llm_provider \
         (id, tenant_id, name, provider_type, endpoint, configuration, status, created_by) \
         VALUES ($1, $2, 'fix1-wiremock', 'openai_compatible', $3, $4, 'enabled', $5)",
    )
    .bind(provider_id)
    .bind(SYSTEM_TENANT)
    .bind(endpoint)
    .bind(json!({ "model": model }))
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();

    let model_ref: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.team_llm_model \
         (tenant_id, provider_id, model_id, display_name, enabled, created_by) \
         VALUES ($1, $2, $3, $3, true, $4) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(provider_id)
    .bind(model)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO ai.team_llm_model_authorization \
         (tenant_id, model_id, state, granted_by) \
         VALUES ($1, $2, 'team_wide', $3)",
    )
    .bind(SYSTEM_TENANT)
    .bind(model_ref)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO ai.team_llm_model_policy \
         (tenant_id, role_key, model_id, updated_by) \
         VALUES ($1, 'general', $2, $3)",
    )
    .bind(SYSTEM_TENANT)
    .bind(model_ref)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();

    provider_id
}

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

#[test]
fn build_messages_redacts_all_canary_classes_in_injected_context_and_keeps_business_text() {
    let injected = format!(
        "## 项目画像\n业务目标：核心订单结算平台\n授权头：{}\n会话令牌：{}\n\n\
         ## 项目正式记录\n需求：支持多币种对账 {}\n配置：{} 与 {}\n\n\
         ## 仓库事实\n连接串：{}",
        canary_bearer(),
        canary_jwt(),
        canary_api_key(),
        canary_password_assign(),
        canary_secret_assign(),
        canary_dsn(),
    );
    let history = vec![("user".to_string(), "请总结项目的结算业务目标。".to_string())];

    let turns = ConversationReplyWorker::build_messages(&history, Some(&injected));
    assert_eq!(turns.len(), 3, "system + injected context + user turn");
    assert_eq!(turns[0].role, "system");
    assert_eq!(turns[1].role, "system");
    assert_eq!(turns[2].role, "user");

    let injected_turn = &turns[1].content;
    assert_eq!(injected_turn, &redact_injected_context(&injected));
    assert_no_raw_canaries(injected_turn, "build_messages injected system turn");
    for marker in [
        "[REDACTED:bearer_token]",
        "[REDACTED:jwt]",
        "[REDACTED:github_token]",
        "[REDACTED:password_assignment]",
        "[REDACTED:connection_string_credentials]",
    ] {
        assert!(
            injected_turn.contains(marker),
            "expected placeholder {marker} in: {injected_turn}"
        );
    }
    // 普通业务文本保留。
    assert!(
        injected_turn.contains("核心订单结算平台"),
        "{injected_turn}"
    );
    assert!(injected_turn.contains("支持多币种对账"), "{injected_turn}");
    assert_eq!(turns[2].content, "请总结项目的结算业务目标。");
}

/// P1-1 端到端最终模型调用 payload 验证：
/// 覆盖 project_profile + project_records + repository_facts + attached context item body，
/// 驱动真实 `ConversationReplyWorker::reply_round()` 并拦截发往 `/chat/completions`
/// 的完整 HTTP 请求体。
#[sqlx::test(migrations = "../../migrations")]
async fn reply_round_final_model_payload_redacts_injected_context_across_all_sources(pool: PgPool) {
    // 1) 项目画像（S1）携带 Bearer Token canary + 正常业务描述。
    let (project_id, owner_id) = seed_project_and_owner(
        &pool,
        "Ledger Core",
        &format!("业务目标：核心订单结算平台（历史备注 {}）", canary_bearer()),
    )
    .await;

    // 2) 项目正式记录（S2）与挂载对象正文（S3+）携带 JWT / API Key / password / secret。
    let requirement_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.requirement (project_id, code, title, tenant_id) \
         VALUES ($1, 'REQ-FIX1', $2, $3) RETURNING id",
    )
    .bind(project_id)
    .bind(format!("支持多币种对账（历史 JWT {}）", canary_jwt()))
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();

    let approved_rev_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.requirement_revision \
         (requirement_id, project_id, version, content, state, content_hash, created_by, tenant_id) \
         VALUES ($1, $2, 1, $3, 'approved', 'hash-fix1', $4, $5) RETURNING id",
    )
    .bind(requirement_id)
    .bind(project_id)
    .bind(json!({
        "markdown": format!(
            "已确认架构约束：账务流水不可覆盖。\n历史密钥：{}\n{}\n{}",
            canary_api_key(),
            canary_password_assign(),
            canary_secret_assign(),
        )
    }))
    .bind(owner_id)
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();

    sqlx::query("UPDATE delivery.requirement SET current_revision_id = $2 WHERE id = $1")
        .bind(requirement_id)
        .bind(approved_rev_id)
        .execute(&pool)
        .await
        .unwrap();

    // 3) 仓库事实（S3）携带含用户名密码的连接字符串 canary + 正常仓库名。
    sqlx::query(
        "INSERT INTO integration.project_repository \
         (tenant_id, project_id, name, url, default_branch, status, head_commit_sha) \
         VALUES ($1, $2, 'atlas-ledger', 'https://example.invalid/atlas-ledger.git', $3, 'verified', 'abc1234')",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(format!("main-{}", canary_dsn()))
    .execute(&pool)
    .await
    .unwrap();

    // 4) 会话（锚定 atlas-ledger）+ 挂载 approved requirement 为 active context item + 用户消息。
    let conversation_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ai.conversation \
         (id, tenant_id, project_id, principal_id, title, context_anchor) \
         VALUES ($1, $2, $3, $4, 'fix1-chat', $5)",
    )
    .bind(conversation_id)
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(owner_id)
    .bind(json!({ "repository_name": "atlas-ledger" }))
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO ai.conversation_context_item \
         (tenant_id, project_id, conversation_id, object_type, object_id, revision_id, \
          attachment, lifecycle, source, added_by) \
         VALUES ($1, $2, $3, 'requirement', $4, $5, 'attached', 'active', 'page', $6)",
    )
    .bind(SYSTEM_TENANT)
    .bind(project_id)
    .bind(conversation_id)
    .bind(requirement_id)
    .bind(approved_rev_id)
    .bind(owner_id)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query(
        "INSERT INTO ai.conversation_message (conversation_id, role, content) \
         VALUES ($1, 'user', '请汇总这个项目的核心目标与架构约束。')",
    )
    .bind(conversation_id)
    .execute(&pool)
    .await
    .unwrap();

    // 5) 启动 wiremock 捕获最终 HTTP 模型调用 payload。
    let server = MockServer::start().await;
    seed_enabled_provider_with_catalog(&pool, &server.uri(), "fix1-chat-model", owner_id).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": "核心目标是订单结算平台，账务流水不可覆盖。"}}]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut worker = ConversationReplyWorker::new(pool.clone());
    let report = worker.reply_round().await.unwrap();
    assert_eq!(report.replied, 1, "reply round must succeed: {report:?}");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "exactly one model HTTP call expected");
    let raw_payload = String::from_utf8(requests[0].body.clone()).unwrap();
    assert_no_raw_canaries(&raw_payload, "final Chat HTTP /chat/completions payload");

    let body: Value = serde_json::from_str(&raw_payload).unwrap();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "system + injected context + user turn");
    assert_eq!(messages[0]["role"], "system");
    assert_eq!(messages[1]["role"], "system");
    assert_eq!(messages[2]["role"], "user");

    let injected_text = messages[1]["content"].as_str().unwrap();
    for marker in [
        "[REDACTED:bearer_token]",
        "[REDACTED:jwt]",
        "[REDACTED:github_token]",
        "[REDACTED:password_assignment]",
        "[REDACTED:connection_string_credentials]",
    ] {
        assert!(
            injected_text.contains(marker),
            "injected system turn missing {marker}: {injected_text}"
        );
    }
    // 各来源普通业务文本完整保留。
    assert!(
        injected_text.contains("核心订单结算平台"),
        "{injected_text}"
    );
    assert!(injected_text.contains("支持多币种对账"), "{injected_text}");
    assert!(injected_text.contains("atlas-ledger"), "{injected_text}");
    assert!(
        injected_text.contains("账务流水不可覆盖"),
        "{injected_text}"
    );
    assert_eq!(
        messages[2]["content"].as_str().unwrap(),
        "请汇总这个项目的核心目标与架构约束。"
    );

    // 模型调用记录与落库回复均无原始 canary。
    let call_err: Option<String> = sqlx::query_scalar(
        "SELECT error_message FROM ai.llm_call_record WHERE project_id = $1 LIMIT 1",
    )
    .bind(project_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_no_raw_canaries(call_err.as_deref().unwrap_or(""), "llm_call_record");
    let assistant_meta: Value = sqlx::query_scalar(
        "SELECT metadata FROM ai.conversation_message \
         WHERE conversation_id = $1 AND role = 'assistant' LIMIT 1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_no_raw_canaries(&assistant_meta.to_string(), "assistant message metadata");
}

/// P1-2 Discovery Prompt 最终模型调用 payload 验证：
/// 历史污染的 `discovery.discovery_message` 行 + 污染项目上下文进入编排轮时，
/// 实际发往 `/chat/completions` 的 HTTP payload 不含任何原始 canary，普通文本保留。
#[sqlx::test(migrations = "../../migrations")]
async fn discovery_orchestrator_final_model_payload_redacts_historical_messages_and_context(
    pool: PgPool,
) {
    let (project_id, owner_id) = seed_project_and_owner(
        &pool,
        "Discovery Core",
        &format!("访谈背景：供应链排产系统（历史密钥 {}）", canary_api_key()),
    )
    .await;

    let session = pm_application::discovery::create_session(
        &pool,
        SYSTEM_TENANT,
        project_id,
        "WEB",
        "TASK_DISCOVERY",
        owner_id,
    )
    .await
    .unwrap();

    // 绕过写入门禁直插历史污染 discovery_message（含 ai 与 user 两轮）。
    sqlx::query(
        "INSERT INTO discovery.discovery_message \
         (tenant_id, session_id, speaker, source, content, seq) \
         VALUES ($1, $2, 'ai', 'WEB', $3, 1), ($1, $2, 'user', 'WEB', $4, 2)",
    )
    .bind(SYSTEM_TENANT)
    .bind(session.id)
    .bind(format!("请介绍系统背景（旧日志 {}）", canary_bearer()))
    .bind(format!(
        "我们正在建设订单结算系统，历史配置：{} / {} / {} / {}",
        canary_jwt(),
        canary_password_assign(),
        canary_secret_assign(),
        canary_dsn(),
    ))
    .execute(&pool)
    .await
    .unwrap();

    let server = MockServer::start().await;
    seed_enabled_provider_with_catalog(&pool, &server.uri(), "fix1-disc-model", owner_id).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "content": json!({
                        "answer_markdown": "已记录订单结算系统背景，请补充验收口径。",
                        "findings": [],
                        "questions": [],
                        "slot_updates": [],
                        "correction": null
                    }).to_string()
                }
            }]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let mut worker = DiscoveryOrchestratorWorker::new(pool.clone())
        .with_context_builder(Arc::new(PgInterviewContextBuilder::new(pool.clone())));
    let report = worker.orchestrate_round().await.unwrap();
    assert_eq!(
        report.applied, 1,
        "orchestrator round must apply: {report:?}"
    );

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let raw_payload = String::from_utf8(requests[0].body.clone()).unwrap();
    assert_no_raw_canaries(
        &raw_payload,
        "final Discovery HTTP /chat/completions payload",
    );

    let body: Value = serde_json::from_str(&raw_payload).unwrap();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "system + ai turn + user turn");
    let system_text = messages[0]["content"].as_str().unwrap();
    let ai_turn = messages[1]["content"].as_str().unwrap();
    let user_turn = messages[2]["content"].as_str().unwrap();

    assert!(
        system_text.contains("[REDACTED:github_token]"),
        "{system_text}"
    );
    assert!(system_text.contains("供应链排产系统"), "{system_text}");

    assert!(ai_turn.contains("[REDACTED:bearer_token]"), "{ai_turn}");
    assert!(ai_turn.contains("请介绍系统背景"), "{ai_turn}");

    for marker in [
        "[REDACTED:jwt]",
        "[REDACTED:password_assignment]",
        "[REDACTED:connection_string_credentials]",
    ] {
        assert!(
            user_turn.contains(marker),
            "user turn missing {marker}: {user_turn}"
        );
    }
    assert!(
        user_turn.contains("我们正在建设订单结算系统"),
        "{user_turn}"
    );

    // 落库模型调用记录无原始 canary。
    let record_meta: Option<Value> =
        sqlx::query_scalar("SELECT metadata FROM ai.llm_call_record WHERE project_id = $1 LIMIT 1")
            .bind(project_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_no_raw_canaries(
        &record_meta.map(|v| v.to_string()).unwrap_or_default(),
        "discovery llm_call_record metadata",
    );
}

/// 纵深防御：即使绕过 `send_message` 直接调用 `LlmIntentClassifier::classify`，
/// 最终发往 `/chat/completions` 的 payload 也不含原始 canary。
#[sqlx::test(migrations = "../../migrations")]
async fn intent_classifier_final_model_payload_redacts_direct_input(pool: PgPool) {
    let (project_id, owner_id) =
        seed_project_and_owner(&pool, "Classifier Core", "normal project").await;
    let server = MockServer::start().await;
    seed_enabled_provider_with_catalog(&pool, &server.uri(), "fix1-router-model", owner_id).await;
    Mock::given(method("POST"))
        .and(path("/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{"message": {"content": r#"{"intent":"project_query","confidence":0.9}"#}}]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let classifier = LlmIntentClassifier::new(pool.clone());
    let input = format!("查看部署状态 {} 与 {}", canary_bearer(), canary_dsn());
    let result = classifier.classify(project_id, &input).await.unwrap();
    assert_eq!(
        result.intent,
        pm_application::conversation_router::Intent::ProjectQuery
    );

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    let raw_payload = String::from_utf8(requests[0].body.clone()).unwrap();
    assert_no_raw_canaries(&raw_payload, "direct LlmIntentClassifier HTTP payload");
    assert!(
        raw_payload.contains("[REDACTED:bearer_token]"),
        "{raw_payload}"
    );
    assert!(
        raw_payload.contains("[REDACTED:connection_string_credentials]"),
        "{raw_payload}"
    );
    assert!(raw_payload.contains("查看部署状态"), "{raw_payload}");
}
