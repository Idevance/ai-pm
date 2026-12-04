//! Batch 3C `/v1/pm/projects/{pid}/conversations/{cid}/messages/{mid}/interaction`
//! 交互写回契约：终态落库 + 信封回读 + 生命周期（幂等/单向/权限）。
//!
//! 覆盖整合计划验收项 A-16~A-22（四反馈语义 / 幂等单向 / 回读持久化 / 权限）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn token_for(sub: &str, tid: i64) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": sub, "tid": tid, "username": sub, "roles": [],
            "permissions": ["PM_MCP_READ"], "aud": "coder-micro-services",
        }),
        Duration::from_secs(300),
    )
    .expect("test token must sign")
}

fn request(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json");
    match body {
        Some(v) => builder.body(Body::from(v.to_string())).unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

fn app(pool: PgPool) -> axum::Router {
    router_with_auth_config(pool, test_jwks(), AuthConfig::default())
}

async fn body_json(response: axum::response::Response) -> (StatusCode, Value) {
    let (status, body) = (response.status(), response.into_body());
    let bytes = to_bytes(body, usize::MAX).await.unwrap();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, value)
}

async fn seed_tenant(pool: &PgPool, external_key: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(external_key)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_member(pool: &PgPool, tenant_id: Uuid, sub: &str) -> Uuid {
    let principal: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(sub)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3)",
    )
    .bind(tenant_id)
    .bind(sub)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'member')",
    )
    .bind(tenant_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    principal
}

async fn seed_customer(pool: &PgPool, tenant_id: Uuid, code: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name) VALUES ($1, $2, $2) RETURNING id",
    )
    .bind(tenant_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_project(
    pool: &PgPool,
    tenant_id: Uuid,
    customer_id: Uuid,
    code: &str,
    member: Uuid,
) -> Uuid {
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, $3, 'planning') RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(member)
    .execute(pool)
    .await
    .unwrap();
    project_id
}

async fn create_conversation(app: axum::Router, token: &str, project_id: Uuid) -> Uuid {
    let (status, v) = body_json(
        app.oneshot(request(
            "POST",
            &format!("/v1/pm/projects/{project_id}/conversations"),
            token,
            Some(json!({})),
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    Uuid::parse_str(v["id"].as_str().unwrap()).unwrap()
}

/// 播一条带信封的 assistant 消息（交互靶子）。
async fn seed_card_message(pool: &PgPool, conversation_id: Uuid, envelope_status: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO ai.conversation_message \
             (conversation_id, role, content, content_type, metadata) \
         VALUES ($1, 'assistant', '卡片消息', 'markdown', \
                 jsonb_build_object('envelope', jsonb_build_object( \
                     'id', 'env-1', 'type', 'recommendation', 'status', $2::text, \
                     'identity', jsonb_build_object('name', 'AI-PM'), \
                     'createdAt', '2026-11-09T00:00:00Z', 'title', '建议', \
                     'payload', jsonb_build_object( \
                         'summary', 's', 'explanationMarkdown', 'e', \
                         'benefits', jsonb_build_array(), 'risks', jsonb_build_array())))) \
         RETURNING id",
    )
    .bind(conversation_id)
    .bind(envelope_status)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn submit_interaction(
    app: axum::Router,
    token: &str,
    project_id: Uuid,
    conversation_id: Uuid,
    message_id: Uuid,
    body: Value,
) -> (StatusCode, Value) {
    body_json(
        app.oneshot(request(
            "POST",
            &format!(
                "/v1/pm/projects/{project_id}/conversations/{conversation_id}/\
                 messages/{message_id}/interaction"
            ),
            token,
            Some(body),
        ))
        .await
        .unwrap(),
    )
    .await
}

/// A-16 接受反馈：accept → 201 accepted + 记录号；信封回读终态 + result。
#[sqlx::test(migrations = "../../migrations")]
async fn accept_records_terminal_and_updates_envelope(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let (status, v) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    assert_eq!(v["status"], json!("accepted"));
    assert_eq!(v["action"], json!("accept"));
    assert_eq!(v["decided_by"], json!(alice));
    let reference = v["reference"].as_str().unwrap();
    assert!(reference.starts_with("INT-"), "{reference}");
    assert_eq!(v["replayed"], json!(false));

    // A-21 回读：消息信封终态化 + 记录号结果。
    let (envelope_status, result): (String, Value) = sqlx::query_as(
        "SELECT metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(envelope_status, "accepted");
    assert_eq!(result["recorded"], json!(true));
    assert_eq!(result["reference"], json!(reference));
}

/// A-17 拒绝反馈：reject 带原因 → rejected；原因落库且回读可见；缺原因 400。
#[sqlx::test(migrations = "../../migrations")]
async fn reject_requires_reason_and_persists_it(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    // 缺原因 → 400。
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "reject"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 带原因 → 201 rejected + 原因落库。
    let (status, v) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "reject", "reason": "风险不可接受"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    assert_eq!(v["status"], json!("rejected"));
    assert_eq!(v["reason"], json!("风险不可接受"));
}

/// A-18 提交/决策反馈：decision 未勾本人确认 400（服务端复验）；确认后 resolved。
#[sqlx::test(migrations = "../../migrations")]
async fn decision_requires_confirmation_and_option(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    // 未勾本人确认 → 400。
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "decision", "option_id": "opt-1"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 勾了确认但缺 option → 400。
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "decision", "answer": {"confirmed": true}}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 确认 + option → 201 resolved。
    let (status, v) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "decision", "option_id": "opt-1",
               "answer": {"confirmed": true, "comment": "按方案 A 执行"}}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{v}");
    assert_eq!(v["status"], json!("resolved"));
    assert_eq!(v["option_id"], json!("opt-1"));
}

/// A-19 失败反馈：未知动作 400；纯文本消息（无信封）不可交互 400。
#[sqlx::test(migrations = "../../migrations")]
async fn invalid_action_and_plain_message_are_rejected(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    // 未知动作 → 400。
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "explode"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 纯文本消息（无信封）→ 400 not interactive。
    let plain_id: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.conversation_message (conversation_id, role, content) \
         VALUES ($1, 'assistant', '纯文本') RETURNING id",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        plain_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/// A-20 幂等与单向：同 action 重提交 200 既有记录（replayed）；换 action 409。
#[sqlx::test(migrations = "../../migrations")]
async fn terminal_is_idempotent_for_same_action_and_conflicts_on_change(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let (status, v1) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // 同 action 幂等 → 200 + replayed=true + 同一记录号。
    let (status, v2) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(v2["replayed"], json!(true));
    assert_eq!(v2["reference"], v1["reference"]);

    // 换 action → 409。
    let (status, _) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "reject", "reason": "反悔"}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// A-21 回读持久化（幂等之外的另一面）：信封终态化后 GET messages 带终态与结果。
#[sqlx::test(migrations = "../../migrations")]
async fn envelope_readback_visible_via_messages_list(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    let app = app(pool.clone());
    let token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let (_, v) = submit_interaction(
        app.clone(),
        &token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    let reference = v["reference"].as_str().unwrap().to_string();

    let (status, items) = body_json(
        app.oneshot(request(
            "GET",
            &format!(
                "/v1/pm/projects/{project}/conversations/{conversation_id}/messages?latest=true&limit=50"
            ),
            &token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let card = items
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["id"] == json!(message_id.to_string()))
        .expect("card message listed");
    assert_eq!(card["metadata"]["envelope"]["status"], json!("accepted"));
    assert_eq!(
        card["metadata"]["envelope"]["result"]["reference"],
        json!(reference)
    );
    assert_eq!(
        card["metadata"]["envelope"]["result"]["recorded"],
        json!(true)
    );
}

/// A-22 权限：非属主（同项目另一成员）对他人会话交互 → 404 同形防探测。
#[sqlx::test(migrations = "../../migrations")]
async fn cross_owner_interaction_is_404(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let project = seed_project(&pool, tenant, customer, "p1", alice).await;
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(tenant)
    .bind(project)
    .bind(bob)
    .execute(&pool)
    .await
    .unwrap();
    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let (status, _) = submit_interaction(
        app.clone(),
        &bob_token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn send_raw(app: axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let response = app.oneshot(req).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// PDO-03C-FIX2（P1-4）REST 写入拒绝与安全边界：
/// - reason / answer 深层嵌套字符串 / option_id 含 canary → 400；
/// - 数据库零新增 interaction 行、消息 envelope 保持 presented 未终态化；
/// - 响应与错误信息不含原始 canary，仅含分类码与偏移；
/// - 不改变项目/会话权限、不扩大同 Product sibling 跨 Project 写权。
#[sqlx::test(migrations = "../../migrations")]
async fn secret_gate_rejects_interaction_write_over_rest_and_preserves_boundaries(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c-sg").await;
    let project = seed_project(&pool, tenant, customer, "p-sg-a", alice).await;
    let sibling = seed_project(&pool, tenant, customer, "p-sg-b", bob).await;

    // 挂同一 Product 验证跨 Project 写入权限零扩大。
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) VALUES ($1, 'sg-int-team') RETURNING id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           VALUES ((SELECT id FROM t), $1, 'P-SGINT01', 'SGInt') RETURNING id",
    )
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    for pid in [project, sibling] {
        sqlx::query(
            "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(product_id)
        .bind(pid)
        .bind(tenant)
        .execute(&pool)
        .await
        .unwrap();
    }

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );

    let bearer_canary = "RestIntCanaryBearer1234567890AB";
    let opt_canary_body = "RestIntOptCanary0123456789abcdefGH";
    let opt_canary = format!("{}{}", "ghp_", opt_canary_body);
    let dsn_pw_canary = "RestIntDsnCanaryPw99";
    let deep_pw_canary = "RestIntDeepPassCanary88";

    let rejected_payloads = [
        (
            "reason_bearer",
            json!({
                "action": "reject",
                "reason": format!("拒绝原因携带 Bearer {bearer_canary}")
            }),
            "bearer_token",
        ),
        (
            "answer_deep_nested_dsn",
            json!({
                "action": "decision",
                "option_id": "opt-1",
                "answer": {
                    "confirmed": true,
                    "level1": {
                        "level2": [
                            {"memo": format!("db=postgres://svc:{dsn_pw_canary}@127.0.0.1:5432/app")},
                            {"password": deep_pw_canary}
                        ]
                    }
                }
            }),
            "connection_string_credentials",
        ),
        (
            "option_id_api_key",
            json!({
                "action": "decision",
                "option_id": opt_canary,
                "answer": {"confirmed": true}
            }),
            "github_token",
        ),
    ];

    for (label, body, expected_kind) in rejected_payloads {
        let (status, raw) =
            send_raw(app.clone(), request("POST", &uri, &alice_token, Some(body))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {raw}");
        assert!(
            raw.contains(expected_kind),
            "{label}: missing classification {expected_kind} in {raw}"
        );
        assert!(
            raw.contains("byte offset"),
            "{label}: missing safe offset in {raw}"
        );
        for needle in [
            bearer_canary,
            opt_canary_body,
            dsn_pw_canary,
            deep_pw_canary,
        ] {
            assert!(!raw.contains(needle), "{label}: leaked `{needle}` in {raw}");
        }
    }

    // 1) 数据库零新增 interaction 行。
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_interaction WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0, "rejected requests must not insert rows");

    // 2) 消息 envelope 保持 presented，未写入 result。
    let (env_status, env_result): (String, Option<Value>) = sqlx::query_as(
        "SELECT metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());

    // 3) 跨 Project sibling 成员仍无写权（404，既不可直写 project 也不可借 sibling 路径写）。
    let (status_direct, _) = submit_interaction(
        app.clone(),
        &bob_token,
        project,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status_direct, StatusCode::NOT_FOUND);
    let (status_via_sibling, _) = submit_interaction(
        app.clone(),
        &bob_token,
        sibling,
        conversation_id,
        message_id,
        json!({"action": "accept"}),
    )
    .await;
    assert_eq!(status_via_sibling, StatusCode::NOT_FOUND);

    // 4) 属主权限未受影响：随后正常干净提交成功 201。
    let (status_ok, v) = submit_interaction(
        app.clone(),
        &alice_token,
        project,
        conversation_id,
        message_id,
        json!({
            "action": "decision",
            "option_id": "opt-safe",
            "answer": {"confirmed": true, "note": "正常确认提交"}
        }),
    )
    .await;
    assert_eq!(status_ok, StatusCode::CREATED, "{v}");
    assert_eq!(v["status"], json!("resolved"));
    assert_eq!(v["answer"]["confirmed"], json!(true));
}

/// PDO-03C-FIX2（P1-3 + P1-4）历史污染数据经 GET interactions 统一遮蔽：
/// - 覆盖 Bearer / JWT / API Key / password 赋值 / DSN 五类 + 跨 160 字符边界凭据；
/// - 覆盖污染 reason / option_id / 深层嵌套 answer；
/// - 零原始 canary（含跨边界片段）、安全占位符齐全、JSON 类型/结构与普通业务文本保留；
/// - 属主隔离 404 不变。
#[sqlx::test(migrations = "../../migrations")]
async fn get_interactions_redacts_legacy_secrets_and_160_char_boundary(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c-hist").await;
    let project = seed_project(&pool, tenant, customer, "p-hist", alice).await;
    // bob 是同项目成员但非会话属主，用于验证 404 属主隔离不变。
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(tenant)
    .bind(project)
    .bind(bob)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;

    let bearer_val = "HistGetBearerCanary1234567890AB";
    let jwt_sig = "HistGetJwtSigCanary1234567890AB";
    let api_key_body = "HistGetGhCanary0123456789abcdefghI";
    let pass_val = "HistGetPassCanary99";
    let dsn_pw = "HistGetDsnCanaryPw88";
    let boundary_secret = "HistBoundaryCrossSecret77665544332211";
    let reason_secret = "HistReasonBearerCanary1234567890";
    let ans_secret = "HistAnsDsnCanaryPw66";
    let ans_pw_val = "HistAnsNestedPass55";

    // 145 字符前缀 + " Bearer "(8) = 153；凭据从第 153 字符起跨越 160 边界：
    // 旧 SQL `LEFT(m.content, 160)` 会直接切出 "Bearer HistBou" 碎片并逃逸正则；
    // 先遮蔽再截断则完整替换后再取前 160 字符，零碎片残留。
    let prefix_145 = "B".repeat(145);
    let seed_cases = [
        (
            "INT-HIST0001",
            format!("业务摘要1：Bearer {bearer_val} 结尾"),
            None,
            json!({"confirmed": true, "idx": 1}),
        ),
        (
            "INT-HIST0002",
            format!("业务摘要2：eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJ1MSJ9.{jwt_sig} 结尾"),
            None,
            json!({"confirmed": false, "idx": 2}),
        ),
        (
            "INT-HIST0003",
            format!("业务摘要3：{}{} 结尾", "ghp_", api_key_body),
            None,
            json!({"idx": 3}),
        ),
        (
            "INT-HIST0004",
            format!("业务摘要4：password = \"{pass_val}\" 结尾"),
            None,
            json!({"idx": 4}),
        ),
        (
            "INT-HIST0005",
            format!("业务摘要5：postgres://svc:{dsn_pw}@127.0.0.1:5432/pay 结尾"),
            None,
            json!({"idx": 5}),
        ),
        (
            "INT-HIST0006",
            format!("{prefix_145} Bearer {boundary_secret} 跨边界后缀"),
            Some(format!("历史拒绝原因 Bearer {reason_secret} 业务理由保留")),
            json!({
                "confirmed": true,
                "score": 95,
                "items": [1, false, format!("postgres://app:{ans_secret}@127.0.0.1:5432/db")],
                "nested": {
                    "password": ans_pw_val,
                    "comment": "保留普通业务说明"
                }
            }),
        ),
    ];

    for (reference, msg_content, reason, answer) in seed_cases {
        let msg_id: Uuid = sqlx::query_scalar(
            "INSERT INTO ai.conversation_message (conversation_id, role, content) \
             VALUES ($1, 'assistant', $2) RETURNING id",
        )
        .bind(conversation_id)
        .bind(&msg_content)
        .fetch_one(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO ai.conversation_interaction \
             (tenant_id, project_id, conversation_id, message_id, action, status, \
              reason, option_id, answer, decided_by, reference) \
             VALUES ($1, $2, $3, $4, 'decision', 'resolved', $5, 'opt-1', $6, $7, $8)",
        )
        .bind(tenant)
        .bind(project)
        .bind(conversation_id)
        .bind(msg_id)
        .bind(reason)
        .bind(answer)
        .bind(alice)
        .bind(reference)
        .execute(&pool)
        .await
        .unwrap();
    }

    let get_uri = format!("/v1/pm/projects/{project}/conversations/{conversation_id}/interactions");

    // 1) 非属主（同项目成员 bob）→ 404 同形，属主隔离不变。
    let (peer_status, _) = send_raw(app.clone(), request("GET", &get_uri, &bob_token, None)).await;
    assert_eq!(peer_status, StatusCode::NOT_FOUND);

    // 2) 属主读取 → 200，零原始 canary（含跨 160 边界片段），结构与业务文本保留。
    let (status, raw) = send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for needle in [
        bearer_val,
        jwt_sig,
        api_key_body,
        pass_val,
        dsn_pw,
        boundary_secret,
        "HistBou",
        "HistBoundary",
        "77665544332211",
        reason_secret,
        ans_secret,
        ans_pw_val,
    ] {
        assert!(
            !raw.contains(needle),
            "GET interactions leaked `{needle}`: {raw}"
        );
    }

    let parsed: Value = serde_json::from_str(&raw).unwrap();
    let list = parsed["interactions"].as_array().unwrap();
    assert_eq!(list.len(), 6);

    let find_ref = |r: &str| {
        list.iter()
            .find(|item| item["reference"] == json!(r))
            .unwrap_or_else(|| panic!("missing {r}"))
    };

    assert!(find_ref("INT-HIST0001")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:bearer_token]"));
    assert!(find_ref("INT-HIST0001")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("业务摘要1"));
    assert!(find_ref("INT-HIST0002")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:jwt]"));
    assert!(find_ref("INT-HIST0003")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:github_token]"));
    assert!(find_ref("INT-HIST0004")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:password_assignment]"));
    assert!(find_ref("INT-HIST0005")["message_excerpt"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:connection_string_credentials]"));

    let r6 = find_ref("INT-HIST0006");
    let excerpt6 = r6["message_excerpt"].as_str().unwrap();
    assert!(
        excerpt6.chars().count() <= 160,
        "len={}",
        excerpt6.chars().count()
    );
    assert!(excerpt6.starts_with(&prefix_145), "{excerpt6}");
    assert!(excerpt6.contains("[REDACTED"), "{excerpt6}");
    assert!(!excerpt6.contains("Bearer"), "{excerpt6}");

    let reason6 = r6["reason"].as_str().unwrap();
    assert!(reason6.contains("[REDACTED:bearer_token]"));
    assert!(reason6.contains("业务理由保留"));

    assert_eq!(r6["answer"]["confirmed"], json!(true));
    assert_eq!(r6["answer"]["score"], json!(95));
    assert_eq!(r6["answer"]["items"][0], json!(1));
    assert_eq!(r6["answer"]["items"][1], json!(false));
    assert_eq!(
        r6["answer"]["items"][2],
        json!("[REDACTED:connection_string_credentials]")
    );
    assert_eq!(
        r6["answer"]["nested"]["password"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(r6["answer"]["nested"]["comment"], json!("保留普通业务说明"));
}

/// PDO-03C-FIX2（P1-4）历史污染记录的幂等重放响应：
/// 同 action 重放返回 200 既有记录，历史 reason / option_id / answer 已遮蔽，
/// 原始 canary 不进入 HTTP 响应，且非属主重放仍 404。
#[sqlx::test(migrations = "../../migrations")]
async fn idempotent_replay_redacts_legacy_contaminated_interaction_over_rest(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c-rep").await;
    let project = seed_project(&pool, tenant, customer, "p-rep", alice).await;
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(tenant)
    .bind(project)
    .bind(bob)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "resolved").await;

    let legacy_reason_token = "ReplayReasonBearer1234567890XYZ";
    let legacy_ans_dsn = "ReplayAnsDsnSecret99";
    let legacy_ans_pw = "ReplayAnsPassSecret88";

    sqlx::query(
        "INSERT INTO ai.conversation_interaction \
         (tenant_id, project_id, conversation_id, message_id, action, status, \
          reason, option_id, answer, decided_by, reference) \
         VALUES ($1, $2, $3, $4, 'decision', 'resolved', $5, 'opt-legacy', $6, $7, 'INT-REPLAY01')",
    )
    .bind(tenant)
    .bind(project)
    .bind(conversation_id)
    .bind(message_id)
    .bind(format!("旧原因 Bearer {legacy_reason_token} 保留文本"))
    .bind(json!({
        "confirmed": true,
        "count": 5,
        "nested": {
            "endpoint": format!("postgres://u:{legacy_ans_dsn}@127.0.0.1:5432/db"),
            "password": legacy_ans_pw,
            "summary": "保留业务摘要"
        }
    }))
    .bind(alice)
    .execute(&pool)
    .await
    .unwrap();

    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );

    // 1) 同 action 幂等重放 → 200，replayed=true，历史 reason/answer 已遮蔽，零原始 canary。
    let (status, raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &alice_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-clean",
                "answer": {"confirmed": true}
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for needle in [legacy_reason_token, legacy_ans_dsn, legacy_ans_pw] {
        assert!(!raw.contains(needle), "replay leaked `{needle}`: {raw}");
    }
    let v: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(v["replayed"], json!(true));
    assert_eq!(v["reference"], json!("INT-REPLAY01"));
    assert!(v["reason"]
        .as_str()
        .unwrap()
        .contains("[REDACTED:bearer_token]"));
    assert!(v["reason"].as_str().unwrap().contains("保留文本"));
    assert_eq!(v["answer"]["confirmed"], json!(true));
    assert_eq!(v["answer"]["count"], json!(5));
    assert_eq!(
        v["answer"]["nested"]["endpoint"],
        json!("[REDACTED:connection_string_credentials]")
    );
    assert_eq!(
        v["answer"]["nested"]["password"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(v["answer"]["nested"]["summary"], json!("保留业务摘要"));

    // 2) 非属主对已终态记录发起同 action 重放 → 404（不得泄露既有记录）。
    let (peer_status, peer_raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &bob_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-clean",
                "answer": {"confirmed": true}
            })),
        ),
    )
    .await;
    assert_eq!(peer_status, StatusCode::NOT_FOUND, "{peer_raw}");
}

/// PDO-03C-FIX3（P1-5）历史污染数据含敏感键下的数组与嵌套对象结构：
/// - GET interactions：`password` / `access_token` 等敏感键的数组元素、多层嵌套
///   对象后代字符串全部遮蔽；数组/对象/数字/布尔/null 结构保留；
/// - 同 action 幂等重放：响应同样零原始 canary 且结构一致。
/// ghp 令牌为运行期拼接的假密钥，避免 GitHub push protection 误判。
#[sqlx::test(migrations = "../../migrations")]
async fn get_and_replay_redact_sensitive_subtree_arrays_and_nested_objects(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c-sub").await;
    let project = seed_project(&pool, tenant, customer, "p-sub", alice).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "resolved").await;

    let subtree_a = "SubtreeRestCanary10";
    let subtree_b = "SubtreeRestCanary20";
    let subtree_c = "SubtreeRestCanary30";
    let subtree_d = "SubtreeRestCanary40";
    let gh_body = "SubtreeGhCanary0123456789abcdefghIJ";
    let gh_token = format!("{}{}", "ghp_", gh_body);

    let legacy_answer = json!({
        "confirmed": true,
        "count": 42,
        "ratio": 0.5,
        "empty": null,
        "legacy": {
            "password": [
                subtree_a,
                {"access_token": gh_token, "memo": subtree_b}
            ],
            "api_key": {
                "value": subtree_c,
                "metadata": {"description": subtree_d}
            }
        },
        "business_note": "保留普通业务说明"
    });

    sqlx::query(
        "INSERT INTO ai.conversation_interaction \
         (tenant_id, project_id, conversation_id, message_id, action, status, \
          reason, option_id, answer, decided_by, reference) \
         VALUES ($1, $2, $3, $4, 'decision', 'resolved', NULL, 'opt-1', $5, $6, 'INT-SUBTREE01')",
    )
    .bind(tenant)
    .bind(project)
    .bind(conversation_id)
    .bind(message_id)
    .bind(&legacy_answer)
    .bind(alice)
    .execute(&pool)
    .await
    .unwrap();

    let get_uri = format!("/v1/pm/projects/{project}/conversations/{conversation_id}/interactions");

    // 1) 属主 GET → 200，敏感子树（数组/嵌套对象）全部遮蔽，零原始 canary。
    let (status, raw) = send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for needle in [
        subtree_a,
        subtree_b,
        subtree_c,
        subtree_d,
        gh_body,
        "SubtreeGhCanary",
    ] {
        assert!(
            !raw.contains(needle),
            "GET interactions leaked `{needle}`: {raw}"
        );
    }
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    let list = parsed["interactions"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    let answer = &list[0]["answer"];

    // JSON 类型与结构保留：数字 / 布尔 / null / 数组 / 嵌套对象。
    assert_eq!(answer["confirmed"], json!(true));
    assert_eq!(answer["count"], json!(42));
    assert_eq!(answer["ratio"], json!(0.5));
    assert_eq!(answer["empty"], json!(null));
    assert_eq!(answer["business_note"], json!("保留普通业务说明"));

    let password_items = answer["legacy"]["password"].as_array().unwrap();
    assert_eq!(password_items.len(), 2);
    assert_eq!(password_items[0], json!("[REDACTED:password_assignment]"));
    // PDO-03C-FIX4：敏感子树内纯令牌串同样单次整串遮蔽为通用
    // password_assignment 占位符（原 github_token 局部遮蔽废止）。
    assert_eq!(
        password_items[1]["access_token"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        password_items[1]["memo"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        answer["legacy"]["api_key"]["value"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        answer["legacy"]["api_key"]["metadata"]["description"],
        json!("[REDACTED:password_assignment]")
    );

    // 2) 同 action 幂等重放 → 200，replayed=true，响应同样零原始 canary、结构一致。
    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );
    let (replay_status, replay_raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &alice_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-clean",
                "answer": {"confirmed": true}
            })),
        ),
    )
    .await;
    assert_eq!(replay_status, StatusCode::OK, "{replay_raw}");
    for needle in [
        subtree_a,
        subtree_b,
        subtree_c,
        subtree_d,
        gh_body,
        "SubtreeGhCanary",
    ] {
        assert!(
            !replay_raw.contains(needle),
            "replay leaked `{needle}`: {replay_raw}"
        );
    }
    let replayed: Value = serde_json::from_str(&replay_raw).unwrap();
    assert_eq!(replayed["replayed"], json!(true));
    assert_eq!(replayed["reference"], json!("INT-SUBTREE01"));
    let replay_answer = &replayed["answer"];
    assert_eq!(replay_answer["confirmed"], json!(true));
    assert_eq!(replay_answer["count"], json!(42));
    assert_eq!(replay_answer["ratio"], json!(0.5));
    assert_eq!(replay_answer["empty"], json!(null));
    assert_eq!(replay_answer["business_note"], json!("保留普通业务说明"));
    let replay_password = replay_answer["legacy"]["password"].as_array().unwrap();
    assert_eq!(replay_password.len(), 2);
    assert_eq!(replay_password[0], json!("[REDACTED:password_assignment]"));
    assert_eq!(
        replay_password[1]["access_token"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        replay_password[1]["memo"],
        json!("[REDACTED:password_assignment]")
    );
    assert_eq!(
        replay_answer["legacy"]["api_key"]["metadata"]["description"],
        json!("[REDACTED:password_assignment]")
    );
}

/// PDO-03C-FIX4 历史污染数据含敏感子树混合字符串：单次 egress 即完整遮蔽。
/// - GET interactions：敏感键下混合文本（秘密 + 令牌 + 业务文本混排）、
///   敏感键下数组混合文本、嵌套对象后代混合文本在**第一次服务端投影**即
///   整串遮蔽（不得只遮令牌保留周边明文，也不依赖二次读取或客户端处理）；
/// - 普通业务字段维持局部令牌遮蔽（普通文本保留，不全局整串遮蔽）；
/// - 数字 / 布尔 / null 与 JSON 结构保留；
/// - 同 action 幂等重放：200、replayed=true，第一次响应与重放响应的 answer
///   安全语义一致，响应同样零原始 canary。
/// 直接检查原始 HTTP 响应字符串中的 canary（不经反序列化）。
/// ghp 令牌为运行期拼接的假密钥，避免 GitHub push protection 误判。
#[sqlx::test(migrations = "../../migrations")]
async fn get_and_replay_redact_mixed_strings_in_sensitive_subtrees_on_first_pass(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c-mix").await;
    let project = seed_project(&pool, tenant, customer, "p-mix", alice).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "resolved").await;

    let mix_a = "Fix4MixCanaryA1";
    let mix_b = "Fix4MixCanaryB2";
    let mix_c = "Fix4MixCanaryC3";
    let mix_d = "Fix4MixCanaryD4";
    let mix_e = "Fix4MixCanaryE5";
    let mix_f = "Fix4MixCanaryF6";
    let gh_body = "Fix4MixGhCanary0123456789abcdefghIJ";
    let gh_token = format!("{}{}", "ghp_", gh_body);

    let legacy_answer = json!({
        "confirmed": true,
        "count": 42,
        "ratio": 0.25,
        "empty": null,
        "password": format!("{mix_a} {gh_token} {mix_b}"),
        "credentials": {
            "password": [
                format!("{mix_c} {gh_token} {mix_d}"),
                {"memo": format!("{mix_e} Bearer {mix_f}")}
            ]
        },
        "business_note": format!("普通业务说明 {gh_token} 继续保留")
    });

    sqlx::query(
        "INSERT INTO ai.conversation_interaction \
         (tenant_id, project_id, conversation_id, message_id, action, status, \
          reason, option_id, answer, decided_by, reference) \
         VALUES ($1, $2, $3, $4, 'decision', 'resolved', NULL, 'opt-1', $5, $6, 'INT-MIXSUB01')",
    )
    .bind(tenant)
    .bind(project)
    .bind(conversation_id)
    .bind(message_id)
    .bind(&legacy_answer)
    .bind(alice)
    .execute(&pool)
    .await
    .unwrap();

    let canaries = [
        mix_a,
        mix_b,
        mix_c,
        mix_d,
        mix_e,
        mix_f,
        gh_body,
        "Fix4MixGhCanary",
    ];

    let get_uri = format!("/v1/pm/projects/{project}/conversations/{conversation_id}/interactions");

    // 1) 属主 GET → 200：原始响应字符串零 canary，敏感子树混合串首次投影
    //    即整串遮蔽，普通字段局部遮蔽，结构/类型保留。
    let (status, raw) = send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(status, StatusCode::OK, "{raw}");
    for needle in canaries {
        assert!(
            !raw.contains(needle),
            "GET interactions leaked `{needle}`: {raw}"
        );
    }
    let parsed: Value = serde_json::from_str(&raw).unwrap();
    let list = parsed["interactions"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    let answer = &list[0]["answer"];

    // 敏感子树混合字符串：单次投影后均为整串替换的通用占位符。
    assert_eq!(answer["password"], json!("[REDACTED:password_assignment]"));
    let cred_items = answer["credentials"]["password"].as_array().unwrap();
    assert_eq!(cred_items.len(), 2);
    assert_eq!(cred_items[0], json!("[REDACTED:password_assignment]"));
    assert_eq!(
        cred_items[1]["memo"],
        json!("[REDACTED:password_assignment]")
    );

    // 普通业务字段：局部遮蔽令牌、普通文本保留（无行为回退）。
    assert_eq!(
        answer["business_note"],
        json!("普通业务说明 [REDACTED:github_token] 继续保留")
    );

    // JSON 结构与类型保留：数字 / 布尔 / null / 数组 / 嵌套对象。
    assert_eq!(answer["confirmed"], json!(true));
    assert_eq!(answer["count"], json!(42));
    assert_eq!(answer["ratio"], json!(0.25));
    assert_eq!(answer["empty"], json!(null));

    // 2) 同 action 幂等重放 → 200、replayed=true：原始响应同样零 canary，
    //    answer 安全语义与 GET 第一次投影一致（不依赖第二次读取）。
    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );
    let (replay_status, replay_raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &alice_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-clean",
                "answer": {"confirmed": true}
            })),
        ),
    )
    .await;
    assert_eq!(replay_status, StatusCode::OK, "{replay_raw}");
    for needle in canaries {
        assert!(
            !replay_raw.contains(needle),
            "replay leaked `{needle}`: {replay_raw}"
        );
    }
    let replayed: Value = serde_json::from_str(&replay_raw).unwrap();
    assert_eq!(replayed["replayed"], json!(true));
    assert_eq!(replayed["reference"], json!("INT-MIXSUB01"));
    assert_eq!(
        replayed["answer"], *answer,
        "replay answer must agree with the first GET projection"
    );
}

/// PDO-03C-FIX5（P1）Ingress 完整占位符校验（真实 REST / 持久化链路）：
/// 敏感字段中的「模板标记 + 明文」混合串在 `gate_interaction_request`
/// → `scan_json` 处被拒绝，且拒绝先于任何 DB 查询 / 事务 / 持久化：
/// - 400 只含分类码与安全偏移，响应零 canary；
/// - 数据库零 interaction 行、消息信封保持 presented、消息正文不变；
/// - 后续 GET interactions 不返回该 canary；
/// - 完整占位符（`${ENV_SECRET}`）仍正常落库并原样回读（修复不越界）。
#[sqlx::test(migrations = "../../migrations")]
async fn secret_gate_fix5_rejects_mixed_template_under_sensitive_key(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c-fix5").await;
    let project = seed_project(&pool, tenant, customer, "p-fix5", alice).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );

    let canary_direct = "Fix5RestMixCanaryA1";
    let canary_deep = "Fix5RestMixCanaryB2";
    let canary_code = "Fix5RestMixCanaryC3";

    let rejected_payloads = [
        (
            "direct_sensitive_key",
            json!({
                "action": "decision",
                "option_id": "opt-fix5-1",
                "answer": {
                    "confirmed": true,
                    "password": format!("prefix ${{ENV_SECRET}} {canary_direct}")
                }
            }),
        ),
        (
            "deep_array_object",
            json!({
                "action": "decision",
                "option_id": "opt-fix5-2",
                "answer": {
                    "confirmed": true,
                    "credentials": {
                        "password": [ { "note": format!("{{{{secret}}}} {canary_deep}") } ]
                    }
                }
            }),
        ),
        (
            "code_prefix_plus_text",
            json!({
                "action": "decision",
                "option_id": "opt-fix5-3",
                "answer": {
                    "confirmed": true,
                    "api_key": format!("process.env.API_KEY {canary_code}")
                }
            }),
        ),
    ];

    for (label, body) in rejected_payloads {
        let (status, raw) =
            send_raw(app.clone(), request("POST", &uri, &alice_token, Some(body))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {raw}");
        assert!(
            raw.contains("password_assignment"),
            "{label}: missing classification in {raw}"
        );
        assert!(
            raw.contains("byte offset"),
            "{label}: missing safe offset in {raw}"
        );
        for needle in [canary_direct, canary_deep, canary_code, "ENV_SECRET"] {
            assert!(!raw.contains(needle), "{label}: leaked `{needle}` in {raw}");
        }
    }

    // 1) 拒绝先于持久化：零 interaction 行，且全表无任何 canary 残留。
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_interaction WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0, "rejected requests must not insert rows");
    let canary_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_interaction \
         WHERE answer::text LIKE '%Fix5RestMixCanary%' OR reason LIKE '%Fix5RestMixCanary%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(canary_rows, 0, "no canary may reach the interaction table");

    // 2) 消息正文与信封未被拒绝请求改动（仍 presented、无 result）。
    let (content, env_status, env_result): (String, String, Option<Value>) = sqlx::query_as(
        "SELECT content, metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(content, "卡片消息");
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());

    // 3) 后续读取不可能读出该 canary（GET interactions 真链路）。
    let get_uri = format!("/v1/pm/projects/{project}/conversations/{conversation_id}/interactions");
    let (get_status, get_raw) =
        send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(get_status, StatusCode::OK, "{get_raw}");
    let listed: Value = serde_json::from_str(&get_raw).unwrap();
    assert_eq!(listed["interactions"].as_array().unwrap().len(), 0);
    for needle in [canary_direct, canary_deep, canary_code] {
        assert!(
            !get_raw.contains(needle),
            "GET leaked `{needle}`: {get_raw}"
        );
    }

    // 4) 完整占位符不被 FIX5 误伤：正常落库、响应与回读均原样保留。
    let (ok_status, ok_raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &alice_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-fix5-safe",
                "answer": {
                    "confirmed": true,
                    "password": "${ENV_SECRET}",
                    "note": "完整占位符提交"
                }
            })),
        ),
    )
    .await;
    assert_eq!(ok_status, StatusCode::CREATED, "{ok_raw}");
    let stored_answer: Value = sqlx::query_scalar(
        "SELECT answer FROM ai.conversation_interaction WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored_answer["password"],
        json!("${ENV_SECRET}"),
        "complete placeholder must persist verbatim"
    );

    let (get2_status, get2_raw) =
        send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(get2_status, StatusCode::OK, "{get2_raw}");
    let listed2: Value = serde_json::from_str(&get2_raw).unwrap();
    let rows = listed2["interactions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["answer"]["password"], json!("${ENV_SECRET}"));
    assert_eq!(rows[0]["answer"]["note"], json!("完整占位符提交"));
}

/// PDO-03C-FIX6（P1-8）：REST 真链路——敏感键下的**短字面值**与**短凭据赋值
/// 模板**不再借长度豁免绕过 Secret Gate；400 拒绝只含分类码与安全偏移，
/// 零 interaction 行、信封保持 presented、消息正文不变；完整合法占位符
/// 仍 201 落库并原样回读。
#[sqlx::test(migrations = "../../migrations")]
async fn secret_gate_fix6_rejects_short_literal_under_sensitive_key(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c-fix6").await;
    let project = seed_project(&pool, tenant, customer, "p-fix6", alice).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let conversation_id = create_conversation(app.clone(), &alice_token, project).await;
    let message_id = seed_card_message(&pool, conversation_id, "presented").await;

    let uri = format!(
        "/v1/pm/projects/{project}/conversations/{conversation_id}/messages/{message_id}/interaction"
    );

    let rejected_payloads = [
        (
            "short_literal",
            json!({
                "action": "decision",
                "option_id": "opt-fix6-1",
                "answer": {
                    "confirmed": true,
                    "password": "abcde"
                }
            }),
        ),
        (
            "short_literal_placeholder_word",
            json!({
                "action": "decision",
                "option_id": "opt-fix6-2",
                "answer": {
                    "confirmed": true,
                    "secret": "password"
                }
            }),
        ),
        (
            "short_assignment_template",
            json!({
                "action": "decision",
                "option_id": "opt-fix6-3",
                "answer": {
                    "confirmed": true,
                    "wrapper": { "password": [ { "note": "{{password=abc}}" } ] }
                }
            }),
        ),
    ];

    for (label, body) in rejected_payloads {
        let (status, raw) =
            send_raw(app.clone(), request("POST", &uri, &alice_token, Some(body))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{label}: {raw}");
        assert!(
            raw.contains("password_assignment"),
            "{label}: missing classification in {raw}"
        );
        assert!(
            raw.contains("byte offset"),
            "{label}: missing safe offset in {raw}"
        );
        for needle in ["abcde", "{{password"] {
            assert!(!raw.contains(needle), "{label}: leaked `{needle}` in {raw}");
        }
    }

    // 1) 拒绝先于持久化：零 interaction 行，且全表无任何短字面值残留。
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_interaction WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 0, "rejected requests must not insert rows");
    let literal_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_interaction \
         WHERE answer::text LIKE '%abcde%' OR answer::text LIKE '%{{password%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(literal_rows, 0, "no short literal may reach the table");

    // 2) 消息正文与信封未被拒绝请求改动（仍 presented、无 result）。
    let (content, env_status, env_result): (String, String, Option<Value>) = sqlx::query_as(
        "SELECT content, metadata->'envelope'->>'status', metadata->'envelope'->'result' \
         FROM ai.conversation_message WHERE id = $1",
    )
    .bind(message_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(content, "卡片消息");
    assert_eq!(env_status, "presented");
    assert!(env_result.is_none());

    // 3) 后续读取不可能读出短字面值（GET interactions 真链路）。
    let get_uri = format!("/v1/pm/projects/{project}/conversations/{conversation_id}/interactions");
    let (get_status, get_raw) =
        send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(get_status, StatusCode::OK, "{get_raw}");
    let listed: Value = serde_json::from_str(&get_raw).unwrap();
    assert_eq!(listed["interactions"].as_array().unwrap().len(), 0);
    for needle in ["abcde", "{{password"] {
        assert!(
            !get_raw.contains(needle),
            "GET leaked `{needle}`: {get_raw}"
        );
    }

    // 4) 完整占位符不被 FIX6 误伤：201 落库、响应与回读均原样保留。
    let (ok_status, ok_raw) = send_raw(
        app.clone(),
        request(
            "POST",
            &uri,
            &alice_token,
            Some(json!({
                "action": "decision",
                "option_id": "opt-fix6-safe",
                "answer": {
                    "confirmed": true,
                    "password": "${ENV_SECRET}",
                    "note": "完整占位符提交"
                }
            })),
        ),
    )
    .await;
    assert_eq!(ok_status, StatusCode::CREATED, "{ok_raw}");
    let stored_answer: Value = sqlx::query_scalar(
        "SELECT answer FROM ai.conversation_interaction WHERE conversation_id = $1",
    )
    .bind(conversation_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        stored_answer["password"],
        json!("${ENV_SECRET}"),
        "complete placeholder must persist verbatim"
    );

    let (get2_status, get2_raw) =
        send_raw(app.clone(), request("GET", &get_uri, &alice_token, None)).await;
    assert_eq!(get2_status, StatusCode::OK, "{get2_raw}");
    let listed2: Value = serde_json::from_str(&get2_raw).unwrap();
    let rows = listed2["interactions"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["answer"]["password"], json!("${ENV_SECRET}"));
    assert_eq!(rows[0]["answer"]["note"], json!("完整占位符提交"));
}
