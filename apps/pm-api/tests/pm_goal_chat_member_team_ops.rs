//! DEV-TASK-179 WP-B（R-08）：Goal-chat 成员协作四路由 HTTP 层契约测试。
//!
//! 覆盖协议 IVP-AI-PM-HTTP-001 §8 的四条新路由（经真实 bearer 鉴权链）：
//! - `GET  /v1/pm/goal-chats/{id}/executions/{eid}`（Execution 详情安全子集）
//! - `GET  /v1/pm/goal-chats/{id}/executions/{eid}/assignments`（成员参与视图）
//! - `POST /v1/pm/goal-chats/{id}/executions/{eid}/cancel`（Execution 级取消）
//! - `PATCH /v1/pm/goal-chats/{id}/collaboration-mode`（协作模式切换）
//!
//! 契约矩阵：200 / 400 `invalid_collaboration_mode` / 404 不泄露存在性
//! （未知 execution、未知 goal-chat、跨租户同形）/ 409 终态（execution 级与
//! 聚合级）/ 403 非 active human（鉴权中间件）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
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
            "permissions": [], "aud": "coder-micro-services",
        }),
        Duration::from_secs(3600),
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

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(request(method, uri, token, body))
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn app(pool: PgPool) -> Router {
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

/// 租户内 active human：principal + identity + tenant_member + owning-Team member。
async fn seed_tenant_member(pool: &PgPool, tenant_id: Uuid, sub: &str, role: &str) -> Uuid {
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
         VALUES ($1, $2, $3)",
    )
    .bind(tenant_id)
    .bind(principal)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(principal)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
    principal
}

/// 独立租户 + fixture team + 项目：active human 对项目具备 owning-Team 成员资格。
async fn fixture(pool: &PgPool, code: &str, tid: i64) -> (Uuid, Uuid, Uuid) {
    let tenant = seed_tenant(pool, &tid.to_string()).await;
    let principal = seed_tenant_member(pool, tenant, "usr-active", "owner").await;
    let team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap();
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: tenant,
            team_id: team,
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(boot.project_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    (tenant, principal, boot.project_id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_team_four_routes_http_contract_and_auth_matrix(pool: PgPool) {
    let tid = 41i64;
    let (tenant, principal, project_id) = fixture(&pool, "GC-179-HTTP", tid).await;
    let app = app(pool.clone());
    let token = token_for("usr-active", tid);

    // ── 创建 Project-scoped Goal-chat（默认 single_lead）并提交触发一条 Execution。
    let (status, body) = call(
        &app,
        "POST",
        "/v1/pm/goal-chats",
        &token,
        Some(json!({
            "owner_scope": {"kind": "project", "id": project_id.to_string()}
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create body: {body}");
    let gc: Uuid = body["goal_chat"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["goal_chat"]["collaboration_mode"], "single_lead");
    let (subject_status, subject_body) = call(
        &app,
        "POST",
        &format!("/v1/pm/goal-chats/{gc}/subjects"),
        &token,
        Some(json!({"title": "Member team test subject"})),
    )
    .await;
    assert_eq!(
        subject_status,
        StatusCode::CREATED,
        "subject body: {subject_body}"
    );
    let discussion: Uuid = subject_body["subject_discussion_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/goal-chats/{gc}/discussions/{discussion}/messages"),
        &token,
        Some(json!({
            "client_submission_id": Uuid::new_v4().to_string(),
            "content": "触发四路由契约",
            "metadata": {},
            "attachments": []
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "append body: {body}");
    let exec: Uuid = body["execution"]["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(body["execution"]["status"], "queued");

    // ── 路由 1：GET execution 详情（200 安全子集；未知 execution → 404）。
    let detail_uri = format!("/v1/pm/goal-chats/{gc}/executions/{exec}");
    let (status, body) = call(&app, "GET", &detail_uri, &token, None).await;
    assert_eq!(status, StatusCode::OK, "detail body: {body}");
    let detail = &body["execution"];
    assert_eq!(detail["id"], exec.to_string());
    assert_eq!(detail["status"], "queued");
    assert_eq!(detail["attempt_count"], 0);
    assert_eq!(detail["collaboration_mode"], "single_lead");
    assert!(detail["failure_code"].is_null());
    assert!(detail["failure_detail"].is_null());
    assert!(detail["deadline_at"].is_null());
    assert!(detail["created_at"].is_string());
    assert!(detail["updated_at"].is_string());

    let missing_exec = Uuid::new_v4();
    let (status, body) = call(
        &app,
        "GET",
        &format!("/v1/pm/goal-chats/{gc}/executions/{missing_exec}"),
        &token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["message"], "goal_chat_execution_not_found");

    // ── 路由 2：GET assignments（空列表 → 种一行 completed 验证安全子集/摘要切片）。
    let assignments_uri = format!("/v1/pm/goal-chats/{gc}/executions/{exec}/assignments");
    let (status, body) = call(&app, "GET", &assignments_uri, &token, None).await;
    assert_eq!(status, StatusCode::OK, "assignments body: {body}");
    assert_eq!(body["items"].as_array().unwrap().len(), 0);

    let findings = "结".repeat(241);
    sqlx::query(
        "INSERT INTO goal_chat.member_assignment \
           (tenant_id, goal_chat_id, execution_id, member_key, seq_no, instruction, \
            status, attempt_count, result_findings, finished_at) \
         VALUES ($1, $2, $3, 'goal_chat_member_pm', 1, '内部指令不得外泄', 'completed', 1, $4, now())",
    )
    .bind(tenant)
    .bind(gc)
    .bind(exec)
    .bind(&findings)
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = call(&app, "GET", &assignments_uri, &token, None).await;
    assert_eq!(status, StatusCode::OK, "assignments body: {body}");
    let items = body["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let item = &items[0];
    assert_eq!(item["seq_no"], 1);
    assert_eq!(item["member_key"], "goal_chat_member_pm");
    assert_eq!(item["display_name"], "产品经理");
    assert_eq!(item["status"], "completed");
    assert!(item["failure_code"].is_null());
    let expected_summary = format!("{}…", "结".repeat(240));
    assert_eq!(item["summary"], expected_summary, "summary 为 240 字符切片");
    assert!(
        item.get("instruction").is_none(),
        "安全子集不得暴露内部指令"
    );
    assert!(item.get("result_payload").is_none());
    assert!(item.get("result_findings").is_none());

    // ── 路由 3：PATCH collaboration-mode（非法 400；合法 200 且读面反映）。
    let mode_uri = format!("/v1/pm/goal-chats/{gc}/collaboration-mode");
    let (status, body) = call(
        &app,
        "PATCH",
        &mode_uri,
        &token,
        Some(json!({"mode": "agent_swarm"})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "patch invalid: {body}");
    assert_eq!(body["message"], "invalid_collaboration_mode");

    let (status, body) = call(
        &app,
        "PATCH",
        &mode_uri,
        &token,
        Some(json!({"mode": "member_team"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "patch valid: {body}");
    assert_eq!(body["goal_chat"]["collaboration_mode"], "member_team");
    let (status, body) = call(&app, "GET", &detail_uri, &token, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["execution"]["collaboration_mode"], "member_team");

    // ── 路由 4：POST cancel（在途 200 cancelled + 审计；重复 409；聚合终态 409）。
    let cancel_uri = format!("/v1/pm/goal-chats/{gc}/executions/{exec}/cancel");
    let (status, body) = call(&app, "POST", &cancel_uri, &token, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "cancel body: {body}");
    assert_eq!(body["execution"]["status"], "cancelled");
    let (status, body) = call(&app, "POST", &cancel_uri, &token, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["message"], "goal_chat_execution_not_active");

    let audit: (Option<Uuid>, Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT project_id, tenant_id, actor_id FROM governance.audit_log \
          WHERE action = 'goal_chat_execution_cancelled' AND target_id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, (Some(project_id), Some(tenant), Some(principal)));

    let (status, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/goal-chats/{gc}/complete"),
        &token,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "complete body: {body}");
    let (status, body) = call(
        &app,
        "PATCH",
        &mode_uri,
        &token,
        Some(json!({"mode": "single_lead"})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["message"], "goal_chat_not_active");

    // ── 鉴权矩阵：非 active human → 403（鉴权中间件 IAM_PERM_3002）。
    let inactive = seed_tenant_member(&pool, tenant, "usr-inactive", "member").await;
    sqlx::query("UPDATE core.principal SET is_active = false WHERE id = $1")
        .bind(inactive)
        .execute(&pool)
        .await
        .unwrap();
    let inactive_token = token_for("usr-inactive", tid);
    let (status, body) = call(&app, "GET", &detail_uri, &inactive_token, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "inactive body: {body}");
    assert_eq!(body["code"], "IAM_PERM_3002");

    // ── 鉴权矩阵：跨租户 → 四路由统一 404 goal_chat_not_found（不泄露存在性），
    //    与未知 goal-chat 同形。
    let tid_other = 42i64;
    let other_tenant = seed_tenant(&pool, &tid_other.to_string()).await;
    seed_tenant_member(&pool, other_tenant, "usr-other", "owner").await;
    let other_token = token_for("usr-other", tid_other);
    let unknown_gc = Uuid::new_v4();
    let (_, unknown_body) = call(
        &app,
        "GET",
        &format!("/v1/pm/goal-chats/{unknown_gc}/executions/{exec}"),
        &token,
        None,
    )
    .await;
    assert_eq!(unknown_body["message"], "goal_chat_not_found");

    let cross_requests = [
        ("GET", detail_uri.clone(), None),
        ("GET", assignments_uri.clone(), None),
        ("POST", cancel_uri.clone(), Some(json!({}))),
        (
            "PATCH",
            mode_uri.clone(),
            Some(json!({"mode": "single_lead"})),
        ),
    ];
    for (method, uri, body) in cross_requests {
        let (status, response) = call(&app, method, &uri, &other_token, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {uri}: {response}");
        assert_eq!(
            response["message"], "goal_chat_not_found",
            "{method} {uri} 必须与未知 goal-chat 同形收敛"
        );
    }
}
