//! DEV-TASK-084 增量 2 · 团队级 Harness 凭据集成测试（设计 §4.10 测试清单，
//! C-3 至 C-7 验收；Owner 已确认 2026-12-19 blob 767518bc）。
//!
//! 全部用例在**鉴权开启（测试 JWKS）**形态下运行（`off` 模式没有凭据通道，
//! 不能用于验证凭据规则——设计 §4.10 口径）。协议记录 IVP-AI-PM-MCP-001 V0.1
//! 通道③ 的线路语义以本套件为一致性证据。
//!
//! 覆盖：
//! - C3-1…C3-7 签发/撤销/轮换不依赖个人（C3-6 含租约按 `lease_expires_at` 收敛
//!   断言，DEV-REVIEW-077 F-04）；
//! - C3-8 团队归属登记守卫负路径直接用例（DEV-REVIEW-077 F-06 加固，超出设计
//!   清单的加固项）；
//! - C4-1…C4-4 停用/移除成员不影响凭据（C4-3 个人对照）；
//! - C5-1…C5-5 可见范围限所属团队项目（双团队夹具，C5-2）；
//! - C6-1…C6-3 不能执行正式人工决策（两种拒绝形态，IVP-AI-PM-MCP-001 §7.2；
//!   C6-2 含与 C6-1 相同的无审计行断言，DEV-REVIEW-077 F-03）；
//! - C7-1…C7-5 只能访问 `/mcp`（段级路径检查、无身份残留、X-Header 团队语义）。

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

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn app(pool: PgPool) -> axum::Router {
    router_with_auth_config(pool, test_jwks(), AuthConfig::default())
}

/// 交互式人类令牌（`aud` 存在 → interactive = TrustedHuman 通道）。
fn interactive_token(sub: &str) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": sub, "tid": 1, "username": sub,
            "roles": [], "permissions": [], "aud": "coder-micro-services",
        }),
        Duration::from_secs(300),
    )
    .expect("test token must sign")
}

/// 机器令牌（无 `aud`、有 `client_id` → api_key = ExplicitGrant 通道）。
fn machine_token(sub: &str) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": sub, "tid": 1, "username": sub,
            "roles": [], "permissions": [], "client_id": "key-1",
        }),
        Duration::from_secs(300),
    )
    .expect("test token must sign")
}

fn rest(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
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

fn mcp_post(token: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("host", "127.0.0.1:8090")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn mcp_initialize(token: &str) -> Request<Body> {
    mcp_post(
        token,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26", "capabilities": {},
                "clientInfo": {"name": "team-cred-test", "version": "0.1.0"}
            }
        }),
    )
}

fn mcp_tools_list(token: &str) -> Request<Body> {
    mcp_post(
        token,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    )
}

fn mcp_tool_call(token: &str, tool: &str, arguments: Value) -> Request<Body> {
    mcp_post(
        token,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments}
        }),
    )
}

async fn body_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

// ───────────────────────────────────────────── 夹具（租户 = JWT tid "1" 镜像）

async fn seed_tenant(pool: &PgPool) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', '1', 'team-cred-test') RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 人类主体（active）+ 身份行 + 租户成员行（JWT sub 解析到该主体）。
async fn seed_human(pool: &PgPool, tenant_id: Uuid, sub: &str) -> Uuid {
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

/// 团队 + Owner 成员行（同租户）。
async fn seed_team(pool: &PgPool, tenant_id: Uuid, name: &str, owner: Uuid) -> Uuid {
    let team: Uuid =
        sqlx::query_scalar("INSERT INTO core.team (tenant_id, name) VALUES ($1, $2) RETURNING id")
            .bind(tenant_id)
            .bind(name)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(team)
    .bind(owner)
    .bind(tenant_id)
    .bind("owner")
    .execute(pool)
    .await
    .unwrap();
    team
}

/// 团队普通成员行。
async fn add_team_member(pool: &PgPool, tenant_id: Uuid, team_id: Uuid, principal: Uuid) {
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(team_id)
    .bind(principal)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
}

/// 归属指定团队的项目（`team_id` 显式落列；不依赖 fixture team）。
async fn seed_project(pool: &PgPool, tenant_id: Uuid, team_id: Uuid, code: &str) -> Uuid {
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, $2, $2, 'active') RETURNING id",
    )
    .bind(tenant_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, $3, $3, 'planning', $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(code)
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 团队设备 + 凭据（经 REST 完成，等价 C3-1 前半；返回设备 id 与一次性明文）。
async fn seed_team_credential(
    app: &axum::Router,
    pool: &PgPool,
    owner_token: &str,
    team_id: Uuid,
    device_name: &str,
) -> (Uuid, String) {
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                "/v1/pm/devices",
                owner_token,
                Some(json!({
                    "name": device_name,
                    "platform": "linux",
                    "owner_team_id": team_id,
                })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "team device register: {v}");
    assert_eq!(v["owner_kind"], json!("team"));
    assert_eq!(v["owner_team_id"], json!(team_id));
    assert!(
        v["owner_principal_id"].is_null(),
        "team device has no personal owner"
    );
    let device_id: Uuid = v["id"].as_str().unwrap().parse().unwrap();

    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                &format!("/v1/pm/devices/{device_id}/credential"),
                owner_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "credential issue: {v}");
    let plaintext = v["key"].as_str().unwrap().to_string();
    // 明文形状联合断言：`cpk_` 前缀 + 64 hex（32 字节）——DEV-REVIEW-077 F-05。
    assert!(
        plaintext.starts_with("cpk_") && plaintext.len() == 4 + 64,
        "credential shape must be `cpk_` + 64 hex: len={}",
        plaintext.len()
    );
    // 落库只有哈希。
    let stored: String =
        sqlx::query_scalar("SELECT credential_key_hash FROM devenv.device WHERE id = $1")
            .bind(device_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(!stored.contains("cpk_"), "only the hash is stored");
    (device_id, plaintext)
}

/// 团队归属可签发的完整默认断言（C3-1 的权限码集合部分）。
async fn assert_team_default_permissions(pool: &PgPool, device_id: Uuid) {
    let perms: Vec<String> =
        sqlx::query_scalar("SELECT granted_permissions FROM devenv.device WHERE id = $1")
            .bind(device_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        perms,
        vec![
            "PM_MCP_READ".to_string(),
            "PM_MCP_AGENT_REPORT".to_string(),
            "PM_MCP_DOCUMENT_WRITE".to_string(),
        ],
        "OD-05 默认权限码（显式写入，不依赖列默认；无 PM_MCP_COMMAND）"
    );
}

/// 工具调用结果：(isError, 文本)。用于断言两种拒绝形态。
async fn tool_result_text(response: axum::response::Response) -> (bool, String) {
    let (_, v) = body_json(response).await;
    let is_error = v["result"]["isError"].as_bool().unwrap_or(false);
    let text = v["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    (is_error, text)
}

// ─────────────────────────────────────────────── C-3 签发/撤销/轮换

/// C3-1：Team Owner 以交互令牌登记团队设备并签发——201 + 一次性明文；库中只有
/// 哈希；权限码 = OD-05 默认集合（READ + AGENT_REPORT + DOCUMENT_WRITE，无 COMMAND）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_1_owner_registers_team_device_and_issues(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");

    let (device_id, _plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-1").await;
    // 明文形状（前缀 + 长度）已在 seed_team_credential 联合断言（F-05）。
    assert_team_default_permissions(&pool, device_id).await;

    // 设备 JSON 带出归属（对外可观察变更）。
    let (status, v) = body_json(
        app.oneshot(rest(
            "GET",
            &format!("/v1/pm/devices/{device_id}"),
            &token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(v["owner_kind"], json!("team"));
    assert_eq!(v["owner_team_id"], json!(team));
    assert!(v["owner_principal_id"].is_null());
}

/// C3-2：用凭据列工具、读本团队项目的任务——成功。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_2_credential_lists_tools_and_reads_own_team_project(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C3-2").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-2").await;

    let response = app
        .clone()
        .oneshot(mcp_initialize(&plaintext))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": project }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(!is_error, "own-team project must read fine: {text}");
}

/// C3-3：撤销后重发同一请求——401 IAM_AUTH_1008（约束 C：下一请求即失效）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_3_revoked_credential_is_rejected(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-3").await;

    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "DELETE",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "revoke: {v}");

    let response = app.oneshot(mcp_initialize(&plaintext)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (_, v) = body_json(response).await;
    assert_eq!(v["code"], json!("IAM_AUTH_1008"));
}

/// C3-4：活动凭据未撤销时签发 → 409 CREDENTIAL_ACTIVE；撤销后再签发 → 新凭据
/// 可用、旧凭据 401（轮换两步制）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_4_rotation_two_step(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, old) = seed_team_credential(&app, &pool, &token, team, "harness-4").await;

    // 活动凭据未撤销时签发 → 409。
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(v["code"], json!("CREDENTIAL_ACTIVE"));

    // 撤销 → 再签发。
    let (status, _) = body_json(
        app.clone()
            .oneshot(rest(
                "DELETE",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let new = v["key"].as_str().unwrap().to_string();
    assert_ne!(new, old);

    // 新凭据可用、旧凭据 401。
    let response = app.clone().oneshot(mcp_initialize(&new)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let response = app.oneshot(mcp_initialize(&old)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

/// C3-5：普通团队成员、以机器令牌出面的同一 Owner、其他团队的 Owner 尝试签发
/// ——均 404，无审计行（不泄露存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_5_non_managers_get_404_without_audit(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let _team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let member = seed_human(&pool, tenant, "member-a").await;
    add_team_member(&pool, tenant, team, member).await;

    let app = app(pool.clone());
    let device_id: Uuid = sqlx::query_scalar(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'team', NULL, $3, 'harness-5', 'linux', 'active') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(tenant)
    .bind(team)
    .fetch_one(&pool)
    .await
    .unwrap();

    for (label, token) in [
        ("ordinary member", interactive_token("member-a")),
        ("machine token of the owner", machine_token("owner-a")),
        ("other team owner", interactive_token("owner-b")),
    ] {
        let (status, v) = body_json(
            app.clone()
                .oneshot(rest(
                    "POST",
                    &format!("/v1/pm/devices/{device_id}/credential"),
                    &token,
                    None,
                ))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{label}: {v}");
    }

    let audit_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE action = 'device.credential.issued'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_rows, 0, "no successful issue means no issue audit");
}

// ─────────────────────────────────────────────── C-4 不依赖个人

/// C4-1：停用团队成员（含签发人）——凭据仍可用（解析不连接任何 principal）。
#[sqlx::test(migrations = "../../migrations")]
async fn c4_1_deactivated_members_do_not_revoke_credential(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let member = seed_human(&pool, tenant, "member-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    add_team_member(&pool, tenant, team, member).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-6").await;

    sqlx::query("UPDATE core.principal SET is_active = false WHERE id = ANY($1)")
        .bind(vec![owner, member])
        .execute(&pool)
        .await
        .unwrap();

    let response = app.oneshot(mcp_initialize(&plaintext)).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "team credential must not depend on any personal account"
    );
}

/// C4-2：移除签发人的团队成员行——凭据仍可用。
#[sqlx::test(migrations = "../../migrations")]
async fn c4_2_removing_issuer_membership_keeps_credential(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-7").await;

    sqlx::query("DELETE FROM core.team_member WHERE team_id = $1 AND principal_id = $2")
        .bind(team)
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();

    let response = app.oneshot(mcp_initialize(&plaintext)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

/// C4-3：对照——个人 `cpk_` 的 owner 被停用 → 401（既有行为保留，OD-07）。
#[sqlx::test(migrations = "../../migrations")]
async fn c4_3_personal_cpk_owner_deactivation_still_revokes(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");

    // 个人设备（不带 owner_team_id）+ 签发。
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                "/v1/pm/devices",
                &token,
                Some(json!({ "name": "personal-1", "platform": "linux" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "personal register: {v}");
    assert_eq!(v["owner_kind"], json!("principal"));
    let device_id: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let plaintext = v["key"].as_str().unwrap().to_string();
    let response = app
        .clone()
        .oneshot(mcp_initialize(&plaintext))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "baseline works");

    sqlx::query("UPDATE core.principal SET is_active = false WHERE id = $1")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    let response = app.oneshot(mcp_initialize(&plaintext)).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::UNAUTHORIZED,
        "owner inactive"
    );
}

/// C4-4：删除仍有团队设备的团队——被外键拒绝（复合外键无级联）。
#[sqlx::test(migrations = "../../migrations")]
async fn c4_4_team_with_devices_cannot_be_deleted(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, _) = seed_team_credential(&app, &pool, &token, team, "harness-8").await;

    let err = sqlx::query("DELETE FROM core.team WHERE id = $1")
        .bind(team)
        .execute(&pool)
        .await;
    assert!(err.is_err(), "team with devices must not delete");
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("fk_device_owner_team_tenant"),
        "deletion blocked by the device composite FK"
    );
    // 注：「团队行缺失则解析为无效」的防御分支（resolve 的 team 分支）在复合
    // 外键在位时结构性不可达——外键保证有设备的团队删不掉，属纵深防御。
}

// ─────────────────────────────────────────────── C-5 可见范围

/// C5-1：读本团队项目——成功。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_1_own_team_project_readable(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C5-1").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-9").await;

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": project }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(!is_error, "{text}");
}

/// C5-2：读同租户另一团队的项目（双团队夹具）——工具 NotFound，不泄露存在性。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_2_other_team_project_in_same_tenant_is_not_found(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let other_project = seed_project(&pool, tenant, team_b, "C5-2-B").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-10").await;

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": other_project }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error, "other-team project must not be visible");
    // 前缀精确断言（NotFound 渲染词表 `not found: `，DEV-REVIEW-077 F-05）。
    assert!(
        text.starts_with("not found:"),
        "must read as not found: {text}"
    );
}

/// C5-3：读已软删的项目——NotFound。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_3_soft_deleted_project_is_not_found(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C5-3").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-11").await;

    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1")
        .bind(project)
        .execute(&pool)
        .await
        .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": project }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error);
    // 前缀精确断言（NotFound 渲染词表 `not found: `，DEV-REVIEW-077 F-05）。
    assert!(text.starts_with("not found:"), "{text}");
}

/// C5-4：`tools/list`——清单恰为 27 个（DEV-TASK-157 / D28-2：26→27 additive，
/// 新增 `pm_resolve_execution`；除此之外无其他新增）。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_4_tools_list_has_exactly_27_tools(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-12").await;

    let response = app.oneshot(mcp_tools_list(&plaintext)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    let tools = v["result"]["tools"].as_array().expect("tools array");
    assert_eq!(
        tools.len(),
        27,
        "26 existing tools + pm_resolve_execution (DEV-TASK-157)"
    );
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == json!("pm_resolve_execution")),
        "the added resolution tool must be listed"
    );
}

/// C5-5：写路径跨团队负向——对他团队项目 `pm_claim_task` / `pm_submit_result`
/// 均 NotFound，无写入（无领取痕迹）。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_5_cross_team_write_paths_are_not_found(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let other_project = seed_project(&pool, tenant, team_b, "C5-5-B").await;
    // 团队 B 项目里的真实就绪任务 + 可领取 Run（证明拒绝来自可见性而非不存在）。
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, revision, tenant_id) \
         VALUES ($1, $1, 'cross-team', 'ready', 1, $2) RETURNING id",
    )
    .bind(other_project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 1, 'queued', $3)",
    )
    .bind(other_project)
    .bind(task_id)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-13").await;

    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_claim_task",
            json!({
                "project_id": other_project,
                "task_id": task_id,
                "client_name": "harness-13",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error);
    assert!(
        text.contains("not found"),
        "claim must read as not found: {text}"
    );

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_submit_result",
            json!({
                "project_id": other_project,
                "run_id": Uuid::new_v4(),
                "lease_token": "not-a-lease",
                "lease_generation": 1,
                "repositories": [],
                "summary": "cross-team attempt",
                "knowledge_proposals": [],
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error);
    assert!(
        text.contains("not found"),
        "submit must read as not found: {text}"
    );

    // 无写入：Run 仍是种子行（无新领取、无 lease 绑定）。
    let (run_count, leased): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(lease_client_id) FROM delivery.task_run WHERE task_id = $1",
    )
    .bind(task_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(run_count, 1, "no new run rows");
    assert_eq!(leased, 0, "no lease was taken");
}

/// C5-6（DEV-TASK-157 / D28-2）：`pm_resolve_execution` 在通道③可用——本团队
/// 项目的 Run 解析出授权元组 + 任务工作上下文；他团队项目的 Run 同一
/// NotFound 语义（不泄露存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_6_resolve_execution_own_team_ok_other_team_not_found(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C5-6").await;
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task \
         (project_id, owner_project_id, title, description, status, revision, tenant_id) \
         VALUES ($1, $1, 'resolve own team', 'harness working instruction', 'ready', 1, $2) \
         RETURNING id",
    )
    .bind(project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 1, 'queued', $3) RETURNING id",
    )
    .bind(project)
    .bind(task_id)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-14").await;

    // 本团队：解析成功，字段齐全。
    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_resolve_execution",
            json!({ "execution_id": run_id }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    assert!(
        !v["result"]["isError"].as_bool().unwrap_or(false),
        "own-team run must resolve: {v}"
    );
    let resolved = &v["result"]["structuredContent"];
    assert_eq!(resolved["project_id"], json!(project));
    assert_eq!(resolved["task_id"], json!(task_id));
    assert_eq!(resolved["run_id"], json!(run_id));
    assert_eq!(resolved["attempt"], json!(1));
    assert_eq!(
        resolved["task"]["description"],
        json!("harness working instruction")
    );

    // 他团队：同一 NotFound 语义（NotFound 渲染词表 `not found: `）。
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let other_project = seed_project(&pool, tenant, team_b, "C5-6-B").await;
    let other_task: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task \
         (project_id, owner_project_id, title, status, revision, tenant_id) \
         VALUES ($1, $1, 'other team work', 'ready', 1, $2) RETURNING id",
    )
    .bind(other_project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_run: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 1, 'queued', $3) RETURNING id",
    )
    .bind(other_project)
    .bind(other_task)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_resolve_execution",
            json!({ "execution_id": other_run }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error, "other-team run must not be visible");
    assert!(
        text.starts_with("not found:"),
        "must read as not found: {text}"
    );
}

/// C5-7（DEV-TASK-163 / D29-1）：SEM 已受理的 queued Run（`executor_kind='sem'`
/// + `sem_request_id` 已持久化）经通道③ `pm_claim_task` **放行 harness 认领**——
/// 签发真租约（attempt 5/6 在此恒 conflict，断点 H 修复的端到端证据）；
/// `pm_report_progress` 凭租约续租推进。他团队项目的 SEM Run 保持 NotFound
/// （不泄露存在性，与 resolve 同款可见性谓词）。
#[sqlx::test(migrations = "../../migrations")]
async fn c5_7_sem_run_claim_and_progress_over_team_credential(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C5-7").await;
    // 可领取性判定 4~6 前置：dev_agent 指派 + verified 可写仓 + 基线可解析。
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('dev_agent', 'harness') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    // 执行主体锚（P4-ORG Phase 4）：agent 职能行落 ai.project_agent_member；
    // principal.kind='dev_agent' + role_kind='developer'（bootstrap 同款形态）。
    sqlx::query(
        "INSERT INTO ai.project_agent_member (tenant_id, project_id, principal_id, role_kind) \
         VALUES ($1, $2, $3, 'developer')",
    )
    .bind(tenant)
    .bind(project)
    .bind(agent)
    .execute(&pool)
    .await
    .unwrap();
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task \
         (project_id, owner_project_id, title, description, status, revision, assignee_id, tenant_id) \
         VALUES ($1, $1, 'sem harness task', 'harness working instruction', 'ready', 1, $2, $3) \
         RETURNING id",
    )
    .bind(project)
    .bind(agent)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let repo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO integration.project_repository (project_id, name, url, status, head_commit_sha, tenant_id) \
         VALUES ($1, 'web', 'git@host:c5-7', 'verified', 'headsha', $2) RETURNING id",
    )
    .bind(project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository \
         (task_id, project_id, repository_id, write_access, base_ref, base_commit, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', 'headsha', $4)",
    )
    .bind(task_id)
    .bind(project)
    .bind(repo_id)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    // SEM 受理形态：executor_kind='sem' + sem_request_id 已持久化（dispatch 落账同款）。
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run \
         (project_id, task_id, attempt_no, status, executor_kind, sem_request_id, tenant_id) \
         VALUES ($1, $2, 1, 'queued', 'sem', $3, $4) RETURNING id",
    )
    .bind(project)
    .bind(task_id)
    .bind(Uuid::new_v4())
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-15").await;

    // 本团队：SEM queued Run 认领成功，签发真租约（通道②同款 client:{device_id} 身份）。
    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_claim_task",
            json!({
                "project_id": project,
                "task_id": task_id,
                "client_name": "opencode-harness",
                "client_version": "1.0.0"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    assert!(
        !v["result"]["isError"].as_bool().unwrap_or(false),
        "SEM queued run must be claimable over the MCP tool face: {v}"
    );
    let claimed = &v["result"]["structuredContent"];
    assert_eq!(claimed["run_id"], json!(run_id));
    assert_eq!(claimed["lease_generation"], json!(1));
    assert_eq!(
        claimed["lease_owner"],
        json!(format!("client:{device_id}")),
        "channel 3 device identity stamps lease_owner"
    );
    let lease_token = claimed["lease_token"].as_str().unwrap().to_string();
    let stored: (String, Option<Uuid>) =
        sqlx::query_as("SELECT status, sem_request_id FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored.0, "claimed");
    assert!(
        stored.1.is_some(),
        "SEM acceptance ledger survives the claim"
    );
    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "claimed");

    // 续租：pm_report_progress 凭真租约推进（首报 started → 任务 running）。
    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_report_progress",
            json!({
                "project_id": project,
                "run_id": run_id,
                "lease_token": lease_token,
                "lease_generation": 1,
                "stage": "started",
                "note": "harness bootstrapped",
                "blocked": false
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    assert!(
        !v["result"]["isError"].as_bool().unwrap_or(false),
        "lease renewal must work on the SEM-claimed run: {v}"
    );
    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "running");

    // 他团队：SEM Run 同一 NotFound 语义（不可见 ≠ 403，无存在性泄漏）。
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let other_project = seed_project(&pool, tenant, team_b, "C5-7-B").await;
    let other_task: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task \
         (project_id, owner_project_id, title, status, revision, tenant_id) \
         VALUES ($1, $1, 'other team work', 'ready', 1, $2) RETURNING id",
    )
    .bind(other_project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_run: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run \
         (project_id, task_id, attempt_no, status, executor_kind, sem_request_id, tenant_id) \
         VALUES ($1, $2, 1, 'queued', 'sem', $3, $4) RETURNING id",
    )
    .bind(other_project)
    .bind(other_task)
    .bind(Uuid::new_v4())
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_claim_task",
            json!({
                "project_id": other_project,
                "task_id": other_task,
                "client_name": "opencode-harness"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error, "other-team SEM run must not be visible");
    assert!(
        text.starts_with("not found:"),
        "must read as not found: {text}"
    );
    let untouched: String =
        sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
            .bind(other_run)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        untouched, "queued",
        "no lease may be taken on an invisible run"
    );
}

// ─────────────────────────────────────────────── C-6 正式人工决策

/// C6-1：持 `PM_MCP_DOCUMENT_WRITE` 的凭据调用确认工具——HTTP 200 + 工具结果
/// `isError` + 文本 `forbidden:` 开头 + 无确认审计行（拒绝在工具层通道门，
/// IVP-AI-PM-MCP-001 §7.2 形态 A）。
#[sqlx::test(migrations = "../../migrations")]
async fn c6_1_document_write_cannot_confirm(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C6-1").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-14").await;

    // 追加 PM_MCP_DOCUMENT_WRITE（默认已含）+ COMMAND 以证明拒绝来自通道门
    // 而非权限门。
    let actor = pm_application::actor::AuditActor::principal(owner);
    pm_application::device_credential::set_granted_permissions(
        &pool,
        tenant,
        device_id,
        &[
            "PM_MCP_READ".to_string(),
            "PM_MCP_DOCUMENT_WRITE".to_string(),
            "PM_MCP_AGENT_REPORT".to_string(),
            "PM_MCP_COMMAND".to_string(),
        ],
        &actor,
    )
    .await
    .unwrap();

    let audit_before: i64 = sqlx::query_scalar("SELECT count(*) FROM governance.audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_confirm_document_proposal",
            json!({
                "project_id": project,
                "proposal_id": Uuid::new_v4(),
                "confirmed_by": owner,
                "operation_id": "c6-1",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "gate lives in the tool layer"
    );
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error);
    assert!(
        text.starts_with("forbidden:"),
        "must be the human-decision channel gate: {text}"
    );

    let audit_after: i64 = sqlx::query_scalar("SELECT count(*) FROM governance.audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audit_before, audit_after, "no confirmation audit row");
}

/// C6-2：调用否决工具——同上（同一通道门；含与 C6-1 相同的「无确认审计行」
/// 断言——设计 §4.10 C6-2 断言列「同上」，DEV-REVIEW-077 F-03）。
#[sqlx::test(migrations = "../../migrations")]
async fn c6_2_document_write_cannot_veto(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C6-2").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-15").await;

    let audit_before: i64 = sqlx::query_scalar("SELECT count(*) FROM governance.audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_veto_document_revision",
            json!({
                "project_id": project,
                "revision_id": Uuid::new_v4(),
                "vetoed_by": owner,
                "reason": "nope",
                "operation_id": "c6-2",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (is_error, text) = tool_result_text(response).await;
    assert!(is_error);
    assert!(text.starts_with("forbidden:"), "{text}");

    let audit_after: i64 = sqlx::query_scalar("SELECT count(*) FROM governance.audit_log")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(audit_before, audit_after, "no veto audit row");
}

/// C6-3：未持 `PM_MCP_DOCUMENT_WRITE` 的凭据调用确认工具——HTTP 403
/// `IAM_PERM_3001`（HTTP 权限门先于工具层，形态 B）。
#[sqlx::test(migrations = "../../migrations")]
async fn c6_3_without_document_write_is_403_at_http_gate(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C6-3").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-16").await;

    // 收紧为仅 READ（不含 DOCUMENT_WRITE）。
    let actor = pm_application::actor::AuditActor::principal(owner);
    pm_application::device_credential::set_granted_permissions(
        &pool,
        tenant,
        device_id,
        &["PM_MCP_READ".to_string()],
        &actor,
    )
    .await
    .unwrap();

    let response = app
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_confirm_document_proposal",
            json!({
                "project_id": project,
                "proposal_id": Uuid::new_v4(),
                "confirmed_by": owner,
                "operation_id": "c6-3",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let (_, v) = body_json(response).await;
    assert_eq!(v["code"], json!("IAM_PERM_3001"));
}

// ─────────────────────────────────────────────── C-7 只能访问 /mcp

/// C7-1：凭据请求 `GET /v1/pm/projects`——401 `IAM_AUTH_1007`。
#[sqlx::test(migrations = "../../migrations")]
async fn c7_1_projects_rest_is_rejected(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-17").await;

    let response = app
        .oneshot(rest("GET", "/v1/pm/projects", &plaintext, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (_, v) = body_json(response).await;
    assert_eq!(v["code"], json!("IAM_AUTH_1007"));
}

/// C7-2：凭据请求团队、设备凭据管理等 REST 路由——均 401 `IAM_AUTH_1007`。
#[sqlx::test(migrations = "../../migrations")]
async fn c7_2_rest_management_routes_are_rejected(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C7-2").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-18").await;

    for uri in [
        "/v1/pm/teams".to_string(),
        "/v1/pm/devices".to_string(),
        format!("/v1/pm/devices/{device_id}"),
        format!("/v1/pm/projects/{project}"),
        format!("/v1/pm/devices/{device_id}/revoke"),
    ] {
        let response = app
            .clone()
            .oneshot(rest("GET", &uri, &plaintext, None))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{uri}");
        let (_, v) = body_json(response).await;
        assert_eq!(v["code"], json!("IAM_AUTH_1007"), "{uri}");
    }
}

/// C7-3：用团队凭据经 REST 签发另一把凭据——401 `IAM_AUTH_1007`，无签发审计。
#[sqlx::test(migrations = "../../migrations")]
async fn c7_3_cannot_self_issue_via_rest(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-19").await;

    let audit_before: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE action = 'device.credential.issued'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();

    let response = app
        .clone()
        .oneshot(rest(
            "POST",
            &format!("/v1/pm/devices/{device_id}/credential"),
            &plaintext,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (_, v) = body_json(response).await;
    assert_eq!(v["code"], json!("IAM_AUTH_1007"));

    let audit_after: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE action = 'device.credential.issued'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        audit_before, audit_after,
        "the attempt must not issue anything (only the seed issue exists)"
    );
}

/// C7-4：团队凭据请求全程的 `core.tenant` / `core.principal` / 身份表残留——
/// 无任何新行（守住「resolve_principal 不进入身份路径」，DEV-REVIEW-075 F-01）。
#[sqlx::test(migrations = "../../migrations")]
async fn c7_4_no_identity_rows_left_behind(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C7-4").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (_, plaintext) = seed_team_credential(&app, &pool, &token, team, "harness-20").await;

    let before = identity_row_counts(&pool).await;

    // 一组完整请求面：initialize、tools/list、读工具（含不可见项目负路径）。
    for request in [
        mcp_initialize(&plaintext),
        mcp_tools_list(&plaintext),
        mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": project }),
        ),
        mcp_tool_call(
            &plaintext,
            "pm_list_tasks",
            json!({ "project_id": Uuid::new_v4() }),
        ),
    ] {
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }

    let after = identity_row_counts(&pool).await;
    assert_eq!(
        before, after,
        "team credential requests must not touch identity tables"
    );
}

/// C7-4 的身份表行数快照（租户 / 主体 / 身份 / 租户成员）。
async fn identity_row_counts(pool: &PgPool) -> (i64, i64, i64, i64) {
    let tenants: i64 = sqlx::query_scalar("SELECT count(*) FROM core.tenant")
        .fetch_one(pool)
        .await
        .unwrap();
    let principals: i64 = sqlx::query_scalar("SELECT count(*) FROM core.principal")
        .fetch_one(pool)
        .await
        .unwrap();
    let identities: i64 = sqlx::query_scalar("SELECT count(*) FROM core.principal_identity")
        .fetch_one(pool)
        .await
        .unwrap();
    let members: i64 = sqlx::query_scalar("SELECT count(*) FROM core.tenant_member")
        .fetch_one(pool)
        .await
        .unwrap();
    (tenants, principals, identities, members)
}

/// C7-5：团队设备经 X-Header 设备声明路径——**默认拒绝**（本实现选择的明确
/// 语义）：声明被忽略、原因 `team_owned`、审计留痕；请求本身不受影响（声明仅
/// 归因）。凭据即声明的主路径不受影响（C3-2 等用例已覆盖）。
#[sqlx::test(migrations = "../../migrations")]
async fn c7_5_x_header_claim_on_team_device_is_ignored_as_team_owned(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C7-5").await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, _) = seed_team_credential(&app, &pool, &token, team, "harness-21").await;

    // 人类交互通道 + X-Header 指向团队设备（owner 为空 → TeamOwned 分支）。
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(
            "authorization",
            format!("Bearer {}", interactive_token("owner-a")),
        )
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("host", "127.0.0.1:8090")
        .header("x-ai-pm-device-id", device_id.to_string())
        .body(Body::from(
            json!({
                "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                "params": {"name": "pm_list_tasks", "arguments": {"project_id": project}}
            })
            .to_string(),
        ))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "attribution-only: the claim must not reject the request"
    );

    let (count, reason): (i64, Option<String>) = sqlx::query_as(
        "SELECT count(*), max(after_data->>'reason') FROM governance.tenant_audit_log \
          WHERE action = 'device_attribution_ignored' \
            AND after_data->>'reason' = 'team_owned'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(count >= 1, "ignored claim must be audited as team_owned");
    assert_eq!(reason.as_deref(), Some("team_owned"));
}

// ─────────────────────────────────────────────── C3-6 / C3-7（评审补充）

/// C3-6：撤销后，撤销前已领取的在途租约 Run——无法再经 MCP 做任何调用（HTTP
/// 鉴权层一律 401，即使租约令牌本身仍有效）；租约按 `lease_expires_at` 收敛
///（Run 行保留领取事实，过期后走既有可重领路径）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_6_revoked_credential_closes_in_flight_lease(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let project = seed_project(&pool, tenant, team, "C3-6").await;

    // 项目执行主体（dev_agent）——领取的工具层前置（设计 §4.9）。
    let dev_agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) \
         VALUES ('dev_agent', 'c3-6-dev') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO ai.project_agent_member (tenant_id, project_id, principal_id, role_kind) \
         VALUES ($1, $2, $3, 'developer')",
    )
    .bind(tenant)
    .bind(project)
    .bind(dev_agent)
    .execute(&pool)
    .await
    .unwrap();
    // 就绪任务 + 可写仓库 + 可领取 Run。
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, revision, tenant_id, assignee_id) \
         VALUES ($1, $1, 'c3-6', 'ready', 1, $2, $3) RETURNING id",
    )
    .bind(project)
    .bind(tenant)
    .bind(dev_agent)
    .fetch_one(&pool)
    .await
    .unwrap();
    let repo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO integration.project_repository (project_id, name, url, status, head_commit_sha, tenant_id) \
         VALUES ($1, 'web', 'git@host:repo', 'verified', 'headsha', $2) RETURNING id",
    )
    .bind(project)
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository (task_id, project_id, repository_id, write_access, base_ref, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', $4)",
    )
    .bind(task_id)
    .bind(project)
    .bind(repo_id)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    // 可领取 Run（Model A 候选：queued + next_dispatch_at 到点）。
    sqlx::query(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 1, 'queued', $3)",
    )
    .bind(project)
    .bind(task_id)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(pool.clone());
    let token = interactive_token("owner-a");
    let (device_id, plaintext) =
        seed_team_credential(&app, &pool, &token, team, "harness-22").await;

    // 撤销前：凭据通道领取成功（在途租约）。
    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_claim_task",
            json!({
                "project_id": project,
                "task_id": task_id,
                "client_name": "harness-22",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    let run_id: Uuid = v
        .pointer("/result/structuredContent/run_id")
        .or_else(|| v.pointer("/result/run_id"))
        .and_then(|x| x.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_else(|| panic!("claim must return run_id: {v}"));

    let (lease_client, lease_exp): (Option<Uuid>, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as(
            "SELECT lease_client_id, lease_expires_at FROM delivery.task_run WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        lease_client,
        Some(device_id),
        "lease bound to the team device"
    );
    assert!(
        lease_exp.is_some_and(|exp| exp > chrono::Utc::now()),
        "in-flight lease with future expiry"
    );

    // 撤销凭据。
    let (status, _) = body_json(
        app.clone()
            .oneshot(rest(
                "DELETE",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // 撤销后：任何 MCP 调用（含持有效租约令牌的 get_run_context）一律 401。
    let response = app
        .clone()
        .oneshot(mcp_tool_call(
            &plaintext,
            "pm_get_run_context",
            json!({
                "project_id": project,
                "run_id": run_id,
                "lease_token": "whatever-would-have-been-valid",
                "lease_generation": 1,
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let (_, v) = body_json(response).await;
    assert_eq!(v["code"], json!("IAM_AUTH_1008"));

    // 「租约按 lease_expires_at 收敛」（设计 §4.10 C3-6 断言列；DEV-REVIEW-077
    // F-04）：模拟时间推进越过租约到期点后，claimed Run 回到可重领状态——
    // 同一团队设备换新凭据（轮换两步制）可对同一 Run 重领（generation+1）。
    // 时间推进用 SQL 把 lease_expires_at 置为过去（避免真实等待）。
    sqlx::query(
        "UPDATE delivery.task_run \
            SET lease_expires_at = now() - interval '1 second' \
          WHERE id = $1",
    )
    .bind(run_id)
    .execute(&pool)
    .await
    .unwrap();

    // 同一团队设备签发新凭据（旧凭据已撤销 → 签发成功）。
    let (status, v) = body_json(
        app.clone()
            .oneshot(rest(
                "POST",
                &format!("/v1/pm/devices/{device_id}/credential"),
                &token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "rotation after revoke: {v}");
    let renewed = v["key"].as_str().unwrap().to_string();

    // 过期 Run 重领成功：同一 Run、generation+1、租约重新绑定团队设备。
    let response = app
        .oneshot(mcp_tool_call(
            &renewed,
            "pm_claim_task",
            json!({
                "project_id": project,
                "task_id": task_id,
                "client_name": "harness-22",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (_, v) = body_json(response).await;
    let reclaimed_run: Uuid = v
        .pointer("/result/structuredContent/run_id")
        .or_else(|| v.pointer("/result/run_id"))
        .and_then(|x| x.as_str())
        .and_then(|s| Uuid::parse_str(s).ok())
        .unwrap_or_else(|| panic!("expired lease must be reclaimable: {v}"));
    assert_eq!(reclaimed_run, run_id, "same run converges to reclaimable");
    let generation: i32 =
        v.pointer("/result/structuredContent/lease_generation")
            .or_else(|| v.pointer("/result/lease_generation"))
            .and_then(|x| x.as_i64())
            .unwrap_or_else(|| panic!("claim must return lease_generation: {v}")) as i32;
    assert_eq!(generation, 2, "re-claim issues generation+1");
    let (lease_client, lease_exp): (Option<Uuid>, Option<chrono::DateTime<chrono::Utc>>) =
        sqlx::query_as(
            "SELECT lease_client_id, lease_expires_at FROM delivery.task_run WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        lease_client,
        Some(device_id),
        "lease re-bound to the team device"
    );
    assert!(
        lease_exp.is_some_and(|exp| exp > chrono::Utc::now()),
        "fresh lease with future expiry"
    );
}

/// C3-7：团队设备登记请求体带 `is_runner: true`——登记被拒绝（DEV-REVIEW-075
/// F-06 负向断言；领取型载体语义不向团队设备开放）。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_7_team_device_rejects_is_runner_true(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let app = app(pool.clone());
    let token = interactive_token("owner-a");

    let (status, v) = body_json(
        app.oneshot(rest(
            "POST",
            "/v1/pm/devices",
            &token,
            Some(json!({
                "name": "harness-runner",
                "platform": "linux",
                "owner_team_id": team,
                "is_runner": true,
            })),
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "is_runner=true must be rejected: {v}"
    );
}

/// 团队归属登记守卫的负路径直接用例（DEV-REVIEW-077 F-06 加固建议）：非 Owner
/// 的三种身份（普通团队成员 / 以机器令牌出面的同一 Owner / 其他团队的 Owner）
/// 带 `owner_team_id` 登记团队设备——均 404（不泄露存在性），且无设备落库。
/// 守卫与签发守卫共用 `is_scoped_team_owner`（C3-5 已间接覆盖签发侧）；本用例
/// 锁定登记侧的直接负路径。
#[sqlx::test(migrations = "../../migrations")]
async fn c3_8_team_registration_rejects_non_owners(pool: PgPool) {
    let tenant = seed_tenant(&pool).await;
    let owner = seed_human(&pool, tenant, "owner-a").await;
    let team = seed_team(&pool, tenant, "team-a", owner).await;
    let other_owner = seed_human(&pool, tenant, "owner-b").await;
    let _team_b = seed_team(&pool, tenant, "team-b", other_owner).await;
    let member = seed_human(&pool, tenant, "member-a").await;
    add_team_member(&pool, tenant, team, member).await;

    let app = app(pool.clone());
    for (label, token) in [
        ("ordinary team member", interactive_token("member-a")),
        ("machine token of the owner", machine_token("owner-a")),
        ("other team owner", interactive_token("owner-b")),
    ] {
        let (status, v) = body_json(
            app.clone()
                .oneshot(rest(
                    "POST",
                    "/v1/pm/devices",
                    &token,
                    Some(json!({
                        "name": "harness-negative",
                        "platform": "linux",
                        "owner_team_id": team,
                    })),
                ))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{label}: {v}");
    }

    // 守卫拒绝发生在任何 INSERT 之前：无设备落库。
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM devenv.device")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(devices, 0, "no device row may be created by rejected calls");
}
