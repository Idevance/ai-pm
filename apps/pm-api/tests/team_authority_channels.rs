//! DEV-TASK-046：Team-wide 授权通道边界（窄范围实现配套测试）。
//!
//! 同一人类 principal 在 `interactive` 与机器/委托通道（`api_key` / `service` /
//! `unknown-purpose` / `legacy-unknown`）下的权限差异：Team-wide 创建面
//!（建团 / 建 Product / 建项目）对机器通道一律 403，且拒绝发生在任何业务行
//! 写入/审计之前（零副作用断言）。完整回归矩阵由 DEV-TASK-047 补齐。
//!
//! 通道真源 = 鉴权层 `auth_mode`（`purpose` 声明或旧令牌推断），客户端不可
//! 自报；夹具与 `human_decision_channel` 同款（同主体多通道签名令牌）。
//! CPK `client_credential` 仅限 /mcp（require_bearer 强制），不属于 REST
//! 测试面——本文件不构造 REST CPK 用例。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

fn sign(claims: serde_json::Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("test token must sign")
}

/// 交互式真人令牌（`aud` 存在 → interactive）。
fn interactive_token(sub: &str, tid: i64) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": tid, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

/// 全部机器通道令牌（同一主体）：
/// - `client_id` → api_key（旧推断）；
/// - `purpose=service` → service（roles 不带 service，避开 resolve_principal
///   的 IAM_PERM_3003 抢先——隔离测试通道门本身）；
/// - `purpose=teleport` → unknown（枚举外值 fail-closed）；
/// - 无 purpose/aud/client_id → legacy unknown（旧推断）。
fn machine_tokens(sub: &str, tid: i64) -> Vec<(&'static str, String)> {
    vec![
        (
            "api_key",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "client_id": "key-abc",
            })),
        ),
        (
            "service",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "service",
            })),
        ),
        (
            "unknown-purpose",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [], "purpose": "teleport",
            })),
        ),
        (
            "legacy-unknown",
            sign(serde_json::json!({
                "sub": sub, "tid": tid, "username": sub,
                "roles": [], "permissions": [],
            })),
        ),
    ]
}

fn authed_app(pool: PgPool) -> axum::Router {
    router_with_auth_config(
        pool.clone(),
        Arc::new(JWKSCache::from_pem(PUBLIC_PEM).unwrap()),
        AuthConfig {
            first_admin_tenant: Some("1".to_string()),
            first_admin_subject: Some("usr-lead".to_string()),
        },
    )
}

fn call(token: &str, method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn post_json(token: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

async fn status_of(app: axum::Router, req: Request<Body>) -> StatusCode {
    app.oneshot(req).await.unwrap().status()
}

async fn json_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// tid 镜像租户行（human_decision_channel 同款：先落行，鉴权层 ensure_tenant
/// 走 ON CONFLICT 复用同一行）。
async fn mirror_tenant_id(pool: &PgPool, tid: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name)          VALUES ('lmms', $1, $2)          ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name          RETURNING id",
    )
    .bind(tid)
    .bind(format!("lmms:{tid}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

// ───────────────────────────────────────── 矩阵⓪ 建团认领（Team bootstrap）

/// 建团：interactive（未激活 principal 自助路径）→ 201 成团并激活；
/// 同主体机器通道 → 403，且该租户零 Team 行、principal 保持未激活
///（拒绝先于租户改写/Team 行/member 行/审计）。
#[sqlx::test(migrations = "../../migrations")]
async fn team_creation_machine_channel_denied_with_zero_side_effects(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', '9', 'lmms:9') \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    // interactive（tid=9，自助路径，未激活 principal 可建团）→ 201。
    let created = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 9),
            "/v1/pm/teams",
            serde_json::json!({ "name": "Channel Team" }),
        ),
    )
    .await;
    assert_eq!(created, StatusCode::CREATED, "interactive human may claim");
    let teams_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(teams_after, 1);

    // 机器通道在第二个租户上：一律 403，且该租户零 Team 行。
    let tenant_x: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', '10', 'lmms:10') \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    for (channel, token) in machine_tokens("usr-lead", 10) {
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                "/v1/pm/teams",
                serde_json::json!({ "name": "Machine Team" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }
    let teams_x: i64 = sqlx::query_scalar("SELECT count(*) FROM core.team WHERE tenant_id = $1")
        .bind(tenant_x)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        teams_x, 0,
        "denied machine create must leave zero team rows"
    );
    // 机器通道租户内零激活 human principal（建团附带激活未发生）。
    let activated_x: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.principal p           JOIN core.principal_identity pi ON pi.principal_id = p.id          WHERE p.kind = 'human' AND p.is_active AND pi.tenant_id = $1",
    )
    .bind(tenant_x)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        activated_x, 0,
        "machine channel must not activate principals in its tenant"
    );
}

// ───────────────────────────────────────── 矩阵① 建 Product（Team-wide 创建）

/// 建 Product：interactive Team 成员 → 201；同主体机器通道 → 403 且零
/// product/product_member/审计行。
#[sqlx::test(migrations = "../../migrations")]
async fn product_creation_machine_channel_denied_with_zero_side_effects(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = mirror_tenant_id(&pool, "1").await;
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    // usr-lead（first-admin，interactive）加入 fixture Team。
    let me = app
        .clone()
        .oneshot(call(&interactive_token("usr-lead", 1), "GET", "/v1/pm/me"))
        .await
        .unwrap();
    let principal_id: Uuid = json_of(me).await["principal_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    // interactive → 201。
    let created = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            &format!("/v1/pm/teams/{team_id}/products"),
            serde_json::json!({ "name": "Interactive Product" }),
        ),
    )
    .await;
    assert_eq!(created, StatusCode::CREATED, "interactive team member");
    let products_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.product WHERE team_id = $1")
            .bind(team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(products_after, 1);

    // 同主体机器通道 → 403；零 product / product_member 行增量。
    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!("/v1/pm/teams/{team_id}/products"),
                serde_json::json!({ "name": "Machine Product" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }
    let products_now: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.product WHERE team_id = $1")
            .bind(team_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(products_now, 1, "denied creates must add zero products");
    let member_rows: i64 = sqlx::query_scalar("SELECT count(*) FROM core.product_member")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        member_rows, 1,
        "denied creates must add zero product members"
    );
}

// ───────────────────────────────────────── 矩阵② 建项目（Team-wide 创建）

/// 建项目：interactive owning-Team 成员 → 201；同主体机器通道 → 403 且零
/// project/project_member/agent 行增量。
#[sqlx::test(migrations = "../../migrations")]
async fn project_creation_machine_channel_denied_with_zero_side_effects(pool: PgPool) {
    let app = authed_app(pool.clone());
    let tenant_id = mirror_tenant_id(&pool, "1").await;
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    let me = app
        .clone()
        .oneshot(call(&interactive_token("usr-lead", 1), "GET", "/v1/pm/me"))
        .await
        .unwrap();
    let principal_id: Uuid = json_of(me).await["principal_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    // interactive → 201。
    let created = status_of(
        app.clone(),
        post_json(
            &interactive_token("usr-lead", 1),
            "/v1/pm/projects",
            serde_json::json!({
                "code": "CH-PROJ-1", "name": "Channel Project", "team_id": team_id
            }),
        ),
    )
    .await;
    assert_eq!(
        created,
        StatusCode::CREATED,
        "interactive owning-Team member"
    );
    let projects_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.project WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(projects_after, 1);

    // 同主体机器通道 → 403；零 project 行增量。
    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                "/v1/pm/projects",
                serde_json::json!({
                    "code": &format!("CH-PROJ-{channel}"),
                    "name": "Machine Project",
                    "team_id": team_id
                }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }
    let projects_now: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.project WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(projects_now, 1, "denied creates must add zero projects");
}
