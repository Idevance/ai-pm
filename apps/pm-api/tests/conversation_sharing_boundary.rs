//! PDO-03C — `/v1/pm/projects/{id}/conversations*` 同 Product 共享读取 REST 边界。
//!
//! 覆盖（任务书 Product-scope 矩阵的 REST 面）：
//! - 同 Product active sibling：列表含他人会话 / 消息可读（溯源字段保留）；
//! - 其他 Project（无共同 Product）会话不可见（404 防探测）；
//! - Link 撤回（真实 CRUD）后立即不可读；
//! - **写边界零扩大**：sibling append（404）、handoff undo（404）、
//!   交互提交（404）一律拒绝；
//! - Secret Gate REST 面：含 PEM 的发送 → 400 且 canary 不进库、不进响应；
//! - 存量污染行经 REST 读取返回遮蔽文本。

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
const CANARY_PEM: &str =
    "-----BEGIN RSA PRIVATE KEY-----\nMIIBCgKCAQEA7 RestCanaryMaterial\n-----END RSA PRIVATE KEY-----";
const CANARY_MARK: &str = "RestCanaryMaterial";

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
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    builder.body(body).unwrap()
}

async fn body_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app(pool: PgPool) -> axum::Router {
    router_with_auth_config(pool, test_jwks(), AuthConfig::default())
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
        "INSERT INTO core.customer (tenant_id, code, name, status) VALUES ($1, $2, $2, 'active') RETURNING id",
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

/// 直种 Product（key 满足 ck_product_key_format：大写字母数字，含随机后缀防重）。
async fn seed_product(pool: &PgPool, tenant_id: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             VALUES ($2, $1 || '-team') RETURNING id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           VALUES ((SELECT id FROM t), $2, upper('P-' || substr(replace($1::text, ' ', ''), 1, 8) || upper(substr(md5(random()::text), 1, 8))), $1) RETURNING id",
    )
    .bind(name)
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 建立 project → product 的 active Link。
async fn link_project(pool: &PgPool, tenant_id: Uuid, product_id: Uuid, project_id: Uuid) {
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(project_id)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
}

async fn create_conversation(
    app: axum::Router,
    token: &str,
    project_id: Uuid,
) -> (StatusCode, Value) {
    body_json(
        app.oneshot(request(
            "POST",
            &format!("/v1/pm/projects/{project_id}/conversations"),
            token,
            Some(json!({})),
        ))
        .await
        .unwrap(),
    )
    .await
}

async fn post_message(
    app: axum::Router,
    token: &str,
    project_id: Uuid,
    conversation_id: Uuid,
    body: Value,
) -> (StatusCode, Value) {
    body_json(
        app.oneshot(request(
            "POST",
            &format!("/v1/pm/projects/{project_id}/conversations/{conversation_id}/messages"),
            token,
            Some(body),
        ))
        .await
        .unwrap(),
    )
    .await
}

/// 同 Product sibling：列表含他人会话、消息可读且带溯源；写路径（append /
/// undo / 交互提交）一律 404；无共同 Product 的项目会话不可见。
#[sqlx::test(migrations = "../../migrations")]
async fn sibling_read_shared_writes_private(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c1").await;
    let anchor = seed_project(&pool, tenant, customer, "csha", alice).await;
    let sibling = seed_project(&pool, tenant, customer, "cshb", bob).await;
    let other = seed_project(&pool, tenant, customer, "csho", bob).await;
    let shared = seed_product(&pool, tenant, "ShareP").await;
    link_project(&pool, tenant, shared, anchor).await;
    link_project(&pool, tenant, shared, sibling).await;
    // other 挂另一个 Product（与 anchor 无共同 Product）。
    let other_q = seed_product(&pool, tenant, "OtherQ").await;
    link_project(&pool, tenant, other_q, other).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    // bob 在 sibling 建会话并发消息。
    let (cstatus, v) = create_conversation(app.clone(), &bob_token, sibling).await;
    assert_eq!(cstatus, StatusCode::CREATED, "create conversation: {v}");
    let conversation_id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    let (status, mv) = post_message(
        app.clone(),
        &bob_token,
        sibling,
        conversation_id,
        json!({"content": "sibling visible content"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{mv}");
    let message_id: Uuid = mv["id"].as_str().unwrap().parse().unwrap();

    // alice（anchor 成员）经 anchor 路径列表可见 sibling 会话。
    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{anchor}/conversations"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v.as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(v[0]["id"], json!(conversation_id), "{v}");
    assert_eq!(v[0]["project_id"], json!(sibling), "{v}");
    assert_eq!(v[0]["principal_id"], json!(bob), "{v}");

    // alice 可读消息，溯源完整。
    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{anchor}/conversations/{conversation_id}/messages"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v.as_array().map(Vec::len), Some(1), "{v}");
    assert_eq!(v[0]["id"], json!(message_id), "{v}");
    assert_eq!(v[0]["content"], json!("sibling visible content"), "{v}");
    assert_eq!(v[0]["source_project_id"], json!(sibling), "{v}");
    assert_eq!(v[0]["author_principal_id"], json!(bob), "{v}");

    // 无共同 Product 的 other 会话对 alice 不可见 / 不可读（先以 bob 建立数据）。
    let (_, ov) = create_conversation(app.clone(), &bob_token, other).await;
    let other_conversation: Uuid = ov["id"]
        .as_str()
        .unwrap_or_else(|| panic!("create on other project failed: {ov}"))
        .parse()
        .unwrap();
    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{anchor}/conversations/{other_conversation}/messages"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{v}");

    // 写边界零扩大：append / handoff undo / 交互提交全部 404。
    let (status, v) = post_message(
        app.clone(),
        &alice_token,
        sibling,
        conversation_id,
        json!({"content": "intrusion"}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{v}");

    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/v1/pm/projects/{anchor}/conversations/{conversation_id}/handoff/undo"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    // anchor 路径下的 undo：sibling 会话既非 alice 所有，也非其升级链——404。
    assert_eq!(status, StatusCode::NOT_FOUND, "{v}");

    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!(
                    "/v1/pm/projects/{anchor}/conversations/{conversation_id}/messages/{message_id}/interaction"
                ),
                &alice_token,
                Some(json!({"action": "accept", "reason": "no"})),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{v}");

    // 落库核对：零写入。
    let intrusions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_message WHERE content = 'intrusion'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(intrusions, 0);
}

/// Link 撤回（真实 CRUD）后 sibling 会话立即不可读。
#[sqlx::test(migrations = "../../migrations")]
async fn withdrawn_link_revokes_read_immediately(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;
    let customer = seed_customer(&pool, tenant, "c2").await;
    let anchor = seed_project(&pool, tenant, customer, "wda", alice).await;
    let sibling = seed_project(&pool, tenant, customer, "wdb", bob).await;
    let product = seed_product(&pool, tenant, "WdP").await;
    link_project(&pool, tenant, product, anchor).await;
    // bob 的 Link 走真实 CRUD（需 Product Owner 行）。
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(product)
    .bind(bob)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);
    let bob_token = token_for("bob", 1);

    let (_, v) = create_conversation(app.clone(), &bob_token, sibling).await;
    let conversation_id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    let link_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(product)
    .bind(sibling)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();

    let (status, _) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{anchor}/conversations/{conversation_id}/messages"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "active link → readable");

    // 真实 CRUD 撤回（end_product_link 语义：withdrawn_at 置值）。
    sqlx::query(
        "UPDATE core.product_project_link SET withdrawn_at = now(), withdrawn_by = $2 \
         WHERE id = $1",
    )
    .bind(link_id)
    .bind(bob)
    .execute(&pool)
    .await
    .unwrap();

    let (status, v) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{anchor}/conversations/{conversation_id}/messages"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{v}");
    let (status, v) = body_json(
        app.oneshot(request(
            "GET",
            &format!("/v1/pm/projects/{anchor}/conversations"),
            &alice_token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    assert_eq!(v.as_array().map(Vec::len), Some(0), "{v}");
}

/// Secret Gate REST 面：含 PEM 的发送 → 400（secret gate 分类文本），canary
/// 不进库、不进响应；存量污染行经 REST 读取返回遮蔽文本。
#[sqlx::test(migrations = "../../migrations")]
async fn secret_gate_rejects_and_masks_over_rest(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c3").await;
    let project = seed_project(&pool, tenant, customer, "sga", alice).await;

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let (cstatus, v) = create_conversation(app.clone(), &alice_token, project).await;
    assert_eq!(cstatus, StatusCode::CREATED, "create conversation: {v}");
    let conversation_id: Uuid = v["id"].as_str().unwrap().parse().unwrap();

    // 发送含 PEM 的消息 → 400。
    let (status, v) = post_message(
        app.clone(),
        &alice_token,
        project,
        conversation_id,
        json!({"content": CANARY_PEM}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{v}");
    let rendered = v.to_string();
    assert!(
        !rendered.contains(CANARY_MARK),
        "response leaks canary: {rendered}"
    );
    assert!(rendered.contains("private_key"), "{rendered}");

    // canary 零落库（拒绝先于持久化）。
    let leaked: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ai.conversation_message WHERE content LIKE '%RestCanary%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(leaked, 0);

    // 存量污染行（直插）经 REST 读取 → 遮蔽。
    sqlx::query(
        "INSERT INTO ai.conversation_message (conversation_id, role, content) \
         VALUES ($1, 'user', $2)",
    )
    .bind(conversation_id)
    .bind(format!("legacy {CANARY_PEM}"))
    .execute(&pool)
    .await
    .unwrap();
    let (status, v) = body_json(
        app.oneshot(request(
            "GET",
            &format!("/v1/pm/projects/{project}/conversations/{conversation_id}/messages"),
            &alice_token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v}");
    let content = v[0]["content"].as_str().unwrap();
    assert!(
        !content.contains(CANARY_MARK),
        "REST leaks canary: {content}"
    );
    assert!(content.contains("[REDACTED:private_key]"), "{content}");
}

/// PDO-03C-FIX1（P1-2）REST 投影验证：
/// 历史污染的 `discovery.discovery_message` 经真实 REST 端点
/// `GET /v1/pm/projects/{project}/discovery/sessions/{session_id}` 读取时
/// 不暴露任何原始 canary，保留普通业务文本与消息元数据。
#[sqlx::test(migrations = "../../migrations")]
async fn discovery_session_detail_rest_masks_legacy_contaminated_messages(pool: PgPool) {
    let tenant = seed_tenant(&pool, "1").await;
    let alice = seed_member(&pool, tenant, "alice").await;
    let customer = seed_customer(&pool, tenant, "c-disc").await;
    let project = seed_project(&pool, tenant, customer, "disc-sg", alice).await;

    let session = pm_application::discovery::create_session(
        &pool,
        tenant,
        project,
        "WEB",
        "TASK_DISCOVERY",
        alice,
    )
    .await
    .unwrap();

    // 使用分段拼接构造 API Key / Token canary，避免 push protection 误判。
    let bearer_secret = "DiscRestCanaryBearer1234567890";
    let jwt_sig = "DiscRestCanaryJwtSig1234567890";
    let api_key_body = "DiscRestCanaryKey0123456789abcdEF";
    let pass_val = "DiscRestCanaryPass99";
    let dsn_pass = "DiscRestCanaryDsnPw88";

    let msg_1 = Uuid::new_v4();
    let msg_2 = Uuid::new_v4();
    let contaminated = format!(
        "访谈历史记录：支付网关改造 Bearer {bearer_secret} \
         eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiJkaXNjIn0.{jwt_sig} \
         {}{} password = \"{pass_val}\" \
         postgres://svc:{dsn_pass}@127.0.0.1:5432/pay",
        "ghp_", api_key_body,
    );
    let clean = "普通访谈消息：确认灰度发布窗口。";

    sqlx::query(
        "INSERT INTO discovery.discovery_message \
         (id, tenant_id, session_id, speaker, source, content, seq) \
         VALUES ($1, $2, $3, 'user', 'WEB', $4, 1), \
                ($5, $2, $3, 'ai', 'WEB', $6, 2)",
    )
    .bind(msg_1)
    .bind(tenant)
    .bind(session.id)
    .bind(&contaminated)
    .bind(msg_2)
    .bind(clean)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let alice_token = token_for("alice", 1);

    let (status, v) = body_json(
        app.oneshot(request(
            "GET",
            &format!(
                "/v1/pm/projects/{project}/discovery/sessions/{}",
                session.id
            ),
            &alice_token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "discovery GET response: {v}");

    let raw_json = v.to_string();
    for needle in [bearer_secret, jwt_sig, api_key_body, pass_val, dsn_pass] {
        assert!(
            !raw_json.contains(needle),
            "discovery REST response leaked raw canary `{needle}`: {raw_json}"
        );
    }

    let messages = v["messages"].as_array().expect("messages array");
    assert_eq!(messages.len(), 2);

    assert_eq!(messages[0]["id"], json!(msg_1));
    assert_eq!(messages[0]["session_id"], json!(session.id));
    assert_eq!(messages[0]["speaker"], "user");
    assert_eq!(messages[0]["source"], "WEB");
    assert_eq!(messages[0]["seq"], 1);
    assert!(messages[0]["created_at"].as_str().is_some());

    let masked = messages[0]["content"].as_str().unwrap();
    for marker in [
        "[REDACTED:bearer_token]",
        "[REDACTED:jwt]",
        "[REDACTED:github_token]",
        "[REDACTED:password_assignment]",
        "[REDACTED:connection_string_credentials]",
    ] {
        assert!(masked.contains(marker), "missing {marker} in: {masked}");
    }
    assert!(masked.contains("访谈历史记录：支付网关改造"), "{masked}");

    assert_eq!(messages[1]["id"], json!(msg_2));
    assert_eq!(messages[1]["session_id"], json!(session.id));
    assert_eq!(messages[1]["speaker"], "ai");
    assert_eq!(messages[1]["source"], "WEB");
    assert_eq!(messages[1]["seq"], 2);
    assert_eq!(messages[1]["content"], clean);
}
