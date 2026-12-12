//! DEV-TASK-049：Project administration 权限 = 目标 Project 归属 Team 的
//! Owner（TrustedHuman 通道）。
//!
//! Owner-approved 规则（DEV-TASK-045 decision，2026-12-09）：human
//! `project_member.role='owner'` 是责任/分配数据，不再授予 AI Role、
//! execution-policy、Team LLM project-policy 或 Project Member 管理 权限；
//! 这些设置由 owning-Team Owner 管理。同时（DEV-TASK-044 通道口径）机器/
//! 委托通道不因解析到人类 principal 而继承管理权，`principal.is_admin`
//! 任意-Team 标志不再绕过目标 Project ownership。
//!
//! 覆盖组合（未声称完整 Cartesian 矩阵）：
//! | 主体 | 通道 | owning-Team？ | 期望 |
//! |---|---|---|---|
//! | owning-Team Owner（无 project_member 行）| interactive | ✓ | 写面 200/204 |
//! | Project Member Owner 责任行（Team Member）| interactive | ✗ | 写面 403 |
//! | owning-Team Owner | api_key/service/unknown | ✓ | 写面 403 |
//! | 普通 Project Member（member 责任行）| interactive | ✗ | 写面 403；读 200 |
//!
//! 夹具说明：fixture Team（`core.fixture_team_id`）即项目 owning Team；测试
//! 直接 SQL 种 Team/成员行，不构造生产 multi-Team onboarding 声明。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

fn sign(claims: Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("test token must sign")
}

fn interactive_token(sub: &str, tid: i64) -> String {
    sign(json!({
        "sub": sub, "tid": tid, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

fn machine_tokens(sub: &str, tid: i64) -> Vec<(&'static str, String)> {
    vec![
        (
            "api_key",
            sign(json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "client_id": "key-abc",
            })),
        ),
        (
            "service",
            sign(json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "service",
            })),
        ),
        (
            "unknown",
            sign(json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "teleport",
            })),
        ),
    ]
}

fn authed_app(pool: PgPool) -> axum::Router {
    router_with_auth_config(
        pool.clone(),
        Arc::new(JWKSCache::from_pem(PUBLIC_PEM).unwrap()),
        AuthConfig::default(),
    )
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    let req = match body {
        Some(b) => builder
            .header("content-type", "application/json")
            .body(Body::from(b.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    };
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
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

/// 激活 human + 身份映射 + fixture Team 成员行（role 参数）。
async fn seed_human(pool: &PgPool, tenant_id: Uuid, sub: &str, team_role: &str) -> Uuid {
    let pid: Uuid = sqlx::query_scalar(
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
    .bind(pid)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(pid)
    .bind(team_role)
    .execute(pool)
    .await
    .unwrap();
    pid
}

/// 手工种项目（owning Team = fixture Team；不走 bootstrap）。
async fn seed_project(pool: &PgPool, tenant_id: Uuid, code: &str) -> Uuid {
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name) VALUES ($1, 'c') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, $3, $3, 'planning', core.fixture_team_id($1)) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_project_member(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    principal_id: Uuid,
    role: &str,
) {
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
}

/// 写面 URL 家族：AI Role enabled / execution-policy / AI model policy /
/// Project 成员授予。`grant_target` 必须是已存在的 principal（授予前置校验
/// 先于 manager 判定，不存在的目标按 404 拒绝——不是本任务断言的语义）。
fn write_uris(project_id: Uuid, grant_target: Uuid) -> Vec<(&'static str, String, Value)> {
    let fake_id = Uuid::new_v4();
    vec![
        (
            "ai_role_enabled",
            format!("/v1/pm/projects/{project_id}/ai-roles/{fake_id}/enabled"),
            json!({"enabled": false}),
        ),
        (
            "execution_policy",
            format!("/v1/pm/projects/{project_id}/ai-team/execution-policies/project"),
            json!({"require_human_approval": true}),
        ),
        (
            "ai_model_policy",
            format!("/v1/pm/projects/{project_id}/ai-model-policies"),
            json!({"expected_revision": 1}),
        ),
        (
            "project_member_grant",
            format!("/v1/pm/projects/{project_id}/members"),
            json!({"principal_id": grant_target}),
        ),
    ]
}

/// owning-Team Owner（**无任何 project_member 行**）interactive → 写面全部放行
/// （200/201/204 家族；AI Role 目录可能 404 role_id 不存在，但绝不能 403）。
#[sqlx::test(migrations = "../../migrations")]
async fn owning_team_owner_administers_without_project_member_row(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = seed_tenant(&pool, "51").await;
    let owner = seed_human(&pool, tenant_id, "usr-owner", "owner").await;
    let project_id = seed_project(&pool, tenant_id, "R49-1").await;
    let _ = owner;
    let token = interactive_token("usr-owner", 51);

    let grant_target = seed_human(&pool, tenant_id, "usr-grant-target", "member").await;
    for (what, uri, body) in write_uris(project_id, grant_target) {
        let method = match what {
            "project_member_grant" => "POST",
            _ => "PUT",
        };
        let (status, resp) = call(&app, method, &uri, &token, Some(body)).await;
        assert_ne!(
            status,
            StatusCode::FORBIDDEN,
            "owning-team owner must not be forbidden on {what}: {resp}"
        );
        assert_ne!(
            status,
            StatusCode::UNAUTHORIZED,
            "owning-team owner must authenticate on {what}"
        );
    }
}

/// Project Member Owner **责任行**（Team Member，非 owning-Team Owner）：
/// 写面一律 403——责任数据不是管理授权。
#[sqlx::test(migrations = "../../migrations")]
async fn project_member_owner_row_alone_cannot_administer(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = seed_tenant(&pool, "52").await;
    let pm_owner = seed_human(&pool, tenant_id, "usr-pmowner", "member").await;
    let project_id = seed_project(&pool, tenant_id, "R49-2").await;
    seed_project_member(&pool, tenant_id, project_id, pm_owner, "owner").await;
    let token = interactive_token("usr-pmowner", 52);

    let grant_target = seed_human(&pool, tenant_id, "usr-grant-target", "member").await;
    for (what, uri, body) in write_uris(project_id, grant_target) {
        let method = match what {
            "project_member_grant" => "POST",
            _ => "PUT",
        };
        let (status, resp) = call(&app, method, &uri, &token, Some(body)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "project member owner row must not administer {what}: {resp}"
        );
    }
    // 零副作用：项目成员行仍只有该责任行自己。
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.project_member WHERE project_id = $1")
            .bind(project_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 1, "denied grant must add zero project member rows");
}

/// owning-Team Owner × 机器通道（api_key/service/unknown）：写面一律 403
/// ——机器凭据不继承人类 Owner 的项目管理权。
#[sqlx::test(migrations = "../../migrations")]
async fn machine_channels_cannot_administer_project_settings(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = seed_tenant(&pool, "53").await;
    let _owner = seed_human(&pool, tenant_id, "usr-owner", "owner").await;
    let project_id = seed_project(&pool, tenant_id, "R49-3").await;

    let grant_target = seed_human(&pool, tenant_id, "usr-grant-target", "member").await;
    for (channel, token) in machine_tokens("usr-owner", 53) {
        for (what, uri, body) in write_uris(project_id, grant_target) {
            let method = match what {
                "project_member_grant" => "POST",
                _ => "PUT",
            };
            let (status, resp) = call(&app, method, &uri, &token, Some(body)).await;
            assert_eq!(
                status,
                StatusCode::FORBIDDEN,
                "{channel} must not administer {what}: {resp}"
            );
        }
    }
}

/// 普通 Project Member（member 责任行）：写面 403；读面（AI Role 目录）200
/// ——责任/分配/汇报行为不回归。
#[sqlx::test(migrations = "../../migrations")]
async fn plain_project_member_keeps_read_but_not_admin(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = seed_tenant(&pool, "54").await;
    let _owner = seed_human(&pool, tenant_id, "usr-owner", "owner").await;
    let member = seed_human(&pool, tenant_id, "usr-member", "member").await;
    let project_id = seed_project(&pool, tenant_id, "R49-4").await;
    seed_project_member(&pool, tenant_id, project_id, member, "member").await;
    let token = interactive_token("usr-member", 54);

    // 读面 200（目录可见）。
    let (status, _) = call(
        &app,
        "GET",
        &format!("/v1/pm/projects/{project_id}/ai-roles"),
        &token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "member reads role catalog");

    // 写面 403。
    let grant_target = seed_human(&pool, tenant_id, "usr-grant-target", "member").await;
    for (what, uri, body) in write_uris(project_id, grant_target) {
        let method = match what {
            "project_member_grant" => "POST",
            _ => "PUT",
        };
        let (status, resp) = call(&app, method, &uri, &token, Some(body)).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "member denied on {what}: {resp}"
        );
    }
}

/// Project Member Owner 责任行同样不能转移/撤销项目成员（S01 写面同口径）。
#[sqlx::test(migrations = "../../migrations")]
async fn project_member_owner_row_cannot_transfer_or_revoke(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = seed_tenant(&pool, "55").await;
    let pm_owner = seed_human(&pool, tenant_id, "usr-pmowner", "member").await;
    let other = seed_human(&pool, tenant_id, "usr-other", "member").await;
    let project_id = seed_project(&pool, tenant_id, "R49-5").await;
    seed_project_member(&pool, tenant_id, project_id, pm_owner, "owner").await;
    seed_project_member(&pool, tenant_id, project_id, other, "member").await;
    let token = interactive_token("usr-pmowner", 55);

    let (status, resp) = call(
        &app,
        "DELETE",
        &format!("/v1/pm/projects/{project_id}/members/{other}"),
        &token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "revoke denied: {resp}");
    let (status, resp) = call(
        &app,
        "POST",
        &format!("/v1/pm/projects/{project_id}/owner-transfer"),
        &token,
        Some(json!({"new_owner_principal_id": other})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "transfer denied: {resp}");
    // 责任行未被撤销/转移。
    let role: String = sqlx::query_scalar(
        "SELECT role FROM core.project_member \
          WHERE project_id = $1 AND principal_id = $2",
    )
    .bind(project_id)
    .bind(pm_owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(role, "owner", "responsibility row untouched by denial");
}
