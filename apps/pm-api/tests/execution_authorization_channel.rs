//! DEV-TASK-051：执行授权写面 + 同族管理面的调用通道矩阵（DEV-TASK-043 F-1）。
//!
//! 同主体（usr-lead：租户 Owner + Team Owner + Project owner 责任行）在
//! `interactive` / `api_key` / `service` / `unknown-purpose` / `legacy-unknown`
//! 五个签名通道下逐面对对比：interactive 允许（既有角色策略不变），机器通道
//! 一律拒绝且零副作用。设备面按显式资源授权（devenv.device owner 行）放行
//! 该主体的机器通道；跨租户保持 404 不泄露存在性。不构造 REST CPK
//! `client_credential` 用例（`require_bearer` 限制在 /mcp）。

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

fn interactive_token(sub: &str, tid: i64) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": tid, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

/// 机器/委托通道令牌（同主体）：api_key / service / unknown-purpose /
/// legacy-unknown（构造同 `human_decision_channel`）。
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

fn json_req(token: &str, method: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn call(token: &str, method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

async fn status_of(app: axum::Router, req: Request<Body>) -> StatusCode {
    app.oneshot(req).await.unwrap().status()
}

async fn json_of(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// tid 镜像租户行（鉴权层 ensure_tenant 走 ON CONFLICT 复用同一行）。
async fn mirror_tenant_id(pool: &PgPool, tid: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $2) \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
    .bind(tid)
    .bind(format!("lmms:{tid}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

struct TeamWorld {
    tenant_id: Uuid,
    team_id: Uuid,
    owner_pid: Uuid,
    member_pid: Uuid,
}

/// 种子完整世界：镜像租户 + fixture Team + usr-lead（租户 Owner / Team Owner，
/// 首管流程激活）+ usr-member（Team Member，带身份映射供令牌解析）。
async fn seed_team_world(pool: &PgPool) -> TeamWorld {
    let tenant_id = mirror_tenant_id(pool, "1").await;
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let app = authed_app(pool.clone());
    let me = app
        .oneshot(call(&interactive_token("usr-lead", 1), "GET", "/v1/pm/me"))
        .await
        .unwrap();
    assert_eq!(me.status(), StatusCode::OK, "first-admin provisioning");
    let owner_pid: Uuid = json_of(me).await["principal_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let member_pid: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'usr-member', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, 'usr-member', $2) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(member_pid)
    .execute(pool)
    .await
    .unwrap();
    // usr-member 的租户成员行（首管流程只为 usr-lead 建立；principals 激活面
    // 等以 tenant_member 判定租户归属）。
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(member_pid)
    .execute(pool)
    .await
    .unwrap();
    for (pid, role) in [(owner_pid, "owner"), (member_pid, "member")] {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(team_id)
        .bind(pid)
        .bind(tenant_id)
        .bind(role)
        .execute(pool)
        .await
        .unwrap();
    }
    TeamWorld {
        tenant_id,
        team_id,
        owner_pid,
        member_pid,
    }
}

/// Team 归属 Project + owner 责任行 + ready Task + queued Run。
async fn seed_project_run(
    pool: &PgPool,
    w: &TeamWorld,
    code: &str,
    with_project_owner_row: bool,
) -> (Uuid, Uuid) {
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name) VALUES ($1, $2) RETURNING id",
    )
    .bind(w.tenant_id)
    .bind(format!("DEV-TASK-051-{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, $3, $3, 'planning', $4) RETURNING id",
    )
    .bind(w.tenant_id)
    .bind(customer_id)
    .bind(code)
    .bind(w.team_id)
    .fetch_one(pool)
    .await
    .unwrap();
    if with_project_owner_row {
        sqlx::query(
            "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
             VALUES ($1, $2, $3, 'owner')",
        )
        .bind(w.tenant_id)
        .bind(project_id)
        .bind(w.owner_pid)
        .execute(pool)
        .await
        .unwrap();
    }
    let dev_agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) \
         VALUES ('dev_agent', $1) RETURNING id",
    )
    .bind(format!("dev-agent-{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, title, status, assignee_id, tenant_id) \
         VALUES ($1, $2, 'ready', $3, (SELECT tenant_id FROM core.project WHERE id = $1)) \
         RETURNING id",
    )
    .bind(project_id)
    .bind(format!("task-{code}"))
    .bind(dev_agent)
    .fetch_one(pool)
    .await
    .unwrap();
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, run_kind, status, tenant_id) \
         VALUES ($1, $2, 1, 'delivery', 'queued', (SELECT tenant_id FROM core.project WHERE id = $1)) \
         RETURNING id",
    )
    .bind(project_id)
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (project_id, run_id)
}

async fn auth_rows(pool: &PgPool, run_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_run_execution_authorization WHERE run_id = $1",
    )
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn execution_audit_rows(pool: &PgPool, project_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE project_id = $1 AND action = 'run.execution_authorized'",
    )
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn grant_uri(run_id: Uuid) -> String {
    format!("/v1/pm/task-runs/{run_id}/execution-authorization")
}

fn grant_body() -> serde_json::Value {
    serde_json::json!({
        "reason": "deadline expired, human re-authorization",
        "new_deadline_at": (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339(),
    })
}

/// 矩阵①：执行授权 POST/DELETE。interactive Owner（租户 Owner + Project
/// owner 责任行）授予 201 / 撤销 200；同主体机器通道一律 403 且零副作用；
/// 普通成员 interactive 403（角色策略不变）；interactive 对不存在 run 404。
#[sqlx::test(migrations = "../../migrations")]
async fn execution_authorization_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let (project_id, run_id) = seed_project_run(&pool, &w, "051-A", true).await;

    // 交互通道：租户 Owner 分支（run_authorization_ctx 现按 $3 正确绑定主体）。
    let status = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-lead", 1),
            "POST",
            &grant_uri(run_id),
            grant_body(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "interactive owner may grant");
    assert_eq!(auth_rows(&pool, run_id).await, 1);
    let auth_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM delivery.task_run_execution_authorization WHERE run_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    // 同主体机器通道：授予/撤销一律 403（先于存在性/角色语义），零副作用。
    let audit_before = execution_audit_rows(&pool, project_id).await;
    assert_eq!(audit_before, 1, "only the interactive grant audited");
    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            json_req(&token, "POST", &grant_uri(run_id), grant_body()),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} grant denied");
        let status = status_of(
            app.clone(),
            json_req(
                &token,
                "DELETE",
                &grant_uri(run_id),
                serde_json::json!({ "authorization_id": auth_id }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} revoke denied");
    }
    assert_eq!(
        auth_rows(&pool, run_id).await,
        1,
        "machine denials leave no authorization row"
    );
    assert_eq!(
        execution_audit_rows(&pool, project_id).await,
        1,
        "machine denials leave no audit row"
    );

    // 撤销仍由交互通道完成。
    let status = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-lead", 1),
            "DELETE",
            &grant_uri(run_id),
            serde_json::json!({ "authorization_id": auth_id }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive owner may revoke");
    let revoked: bool = sqlx::query_scalar(
        "SELECT revoked_at IS NOT NULL FROM delivery.task_run_execution_authorization WHERE id = $1",
    )
    .bind(auth_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(revoked, "revoke must mark the row");

    // 普通成员 interactive：TrustedHuman 但无 Lead/Approver 角色 → 403。
    let status = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-member", 1),
            "POST",
            &grant_uri(run_id),
            grant_body(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "member lacks manager role");

    // interactive 对不存在 run：404（通道放行后的存在性语义保持）。
    let status = status_of(
        app,
        json_req(
            &interactive_token("usr-lead", 1),
            "POST",
            &grant_uri(Uuid::new_v4()),
            grant_body(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "unknown run hidden");
}

/// 矩阵②：跨租户 run 对 TrustedHuman 404 不泄露存在性（机器通道已在 ①中
/// 全部 403 前置）。
#[sqlx::test(migrations = "../../migrations")]
async fn execution_authorization_cross_tenant_hidden(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let _ = seed_project_run(&pool, &w, "051-XT1", true).await;

    let xt_tenant = mirror_tenant_id(&pool, "2").await;
    let xt_team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(xt_tenant)
        .fetch_one(&pool)
        .await
        .unwrap();
    let xt_world = TeamWorld {
        tenant_id: xt_tenant,
        team_id: xt_team,
        owner_pid: Uuid::new_v4(),
        member_pid: Uuid::new_v4(),
    };
    let (_, xt_run) = seed_project_run(&pool, &xt_world, "051-XT2", false).await;

    let status = status_of(
        app,
        json_req(
            &interactive_token("usr-lead", 1),
            "POST",
            &grant_uri(xt_run),
            grant_body(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant run hidden");
}

/// 矩阵③：系统 embedding 配置面（admin_config）。interactive 管理员读写
/// 正常；同主体机器通道 GET/PUT 一律 403 且配置不变；普通成员 403。
#[sqlx::test(migrations = "../../migrations")]
async fn admin_config_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let _ = &w;
    let put_body = serde_json::json!({
        "endpoint": "http://127.0.0.1:11434",
        "model": "bge-m3",
        "enabled": false,
    });

    let status = status_of(
        app.clone(),
        call(
            &interactive_token("usr-lead", 1),
            "GET",
            "/v1/admin/embedding-config",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive admin reads config");
    let status = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-lead", 1),
            "PUT",
            "/v1/admin/embedding-config",
            put_body.clone(),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive admin writes config");
    let before = json_of(
        app.clone()
            .oneshot(call(
                &interactive_token("usr-lead", 1),
                "GET",
                "/v1/admin/embedding-config",
            ))
            .await
            .unwrap(),
    )
    .await;

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            call(&token, "GET", "/v1/admin/embedding-config"),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} read denied");
        let status = status_of(
            app.clone(),
            json_req(
                &token,
                "PUT",
                "/v1/admin/embedding-config",
                put_body.clone(),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} write denied");
    }
    let after = json_of(
        app.clone()
            .oneshot(call(
                &interactive_token("usr-lead", 1),
                "GET",
                "/v1/admin/embedding-config",
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(before, after, "machine denials leave config unchanged");

    let status = status_of(
        app,
        call(
            &interactive_token("usr-member", 1),
            "GET",
            "/v1/admin/embedding-config",
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-admin member denied");
}

/// 矩阵④：主体激活面（principals PATCH）。interactive 管理员正常；同主体
/// 机器通道 403 且目标主体激活态不变。
#[sqlx::test(migrations = "../../migrations")]
async fn principals_patch_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;

    let uri = format!("/v1/pm/principals/{}", w.member_pid);
    let status = status_of(
        app.clone(),
        json_req(
            &interactive_token("usr-lead", 1),
            "PATCH",
            &uri,
            serde_json::json!({ "is_active": false }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive admin may deactivate");
    let active: bool = sqlx::query_scalar("SELECT is_active FROM core.principal WHERE id = $1")
        .bind(w.member_pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!active);

    sqlx::query("UPDATE core.principal SET is_active = true WHERE id = $1")
        .bind(w.member_pid)
        .execute(&pool)
        .await
        .unwrap();

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(
            app.clone(),
            json_req(
                &token,
                "PATCH",
                &uri,
                serde_json::json!({ "is_active": false }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} patch denied");
    }
    let active: bool = sqlx::query_scalar("SELECT is_active FROM core.principal WHERE id = $1")
        .bind(w.member_pid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(active, "machine denials must not flip activation");
}

/// 矩阵⑤：设备凭据/权限管理面（pm_devices ensure_credential_manager）。
/// 交互管理员可管理租户内设备；机器通道只能作用于**自己名下**设备（显式
/// 资源授权），借管理员角色管理他人设备一律 404 不泄露存在性。
#[sqlx::test(migrations = "../../migrations")]
async fn pm_devices_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;

    let device_id: Uuid = sqlx::query_scalar(
        "INSERT INTO devenv.device (id, tenant_id, owner_principal_id, name, platform) \
         VALUES ($1, $2, $3, 'member-device', 'windows') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(w.tenant_id)
    .bind(w.member_pid)
    .fetch_one(&pool)
    .await
    .unwrap();
    let issue_uri = format!("/v1/pm/devices/{device_id}/credential");

    // 交互管理员：跨设备管理角色（TrustedHuman）→ 可签发。
    let status = status_of(
        app.clone(),
        call(&interactive_token("usr-lead", 1), "POST", &issue_uri),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "interactive admin issues credential"
    );

    // 机器管理员令牌：借 is_admin 管理他人设备 → 404（角色继承被切断）。
    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(app.clone(), call(&token, "POST", &issue_uri)).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{channel} admin-branch hidden"
        );
    }

    // 设备 owner（usr-member）机器通道：显式资源授权 → 可为自己设备签发；
    // 但前一步管理员已签发未撤销凭据 → 409 冲突即证明守卫放行到达服务层。
    let status = status_of(
        app.clone(),
        call(&machine_tokens("usr-member", 1)[0].1, "POST", &issue_uri),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "machine owner passes guard, hits active-credential conflict"
    );

    // 设备 owner 交互通道：同样放行（409 语义一致）。
    let status = status_of(
        app,
        call(&interactive_token("usr-member", 1), "POST", &issue_uri),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "human owner passes guard");
}

/// 矩阵⑥：Team LLM 模型目录/授权/策略面（team_llm_catalog require_admin）。
/// interactive Team Owner 正常读目录；同主体机器通道 403；普通成员 403。
#[sqlx::test(migrations = "../../migrations")]
async fn team_llm_catalog_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let models_uri = format!("/v1/pm/teams/{}/llm-models", w.team_id);

    let status = status_of(
        app.clone(),
        call(&interactive_token("usr-lead", 1), "GET", &models_uri),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interactive owner lists catalog");

    for (channel, token) in machine_tokens("usr-lead", 1) {
        let status = status_of(app.clone(), call(&token, "GET", &models_uri)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} catalog denied");
    }

    let status = status_of(
        app,
        call(&interactive_token("usr-member", 1), "GET", &models_uri),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "non-owner member denied");
}

/// TEAM-COLLAB 回归：旧 Tenant Owner 被降级为 Team Member 后，
/// 即使 tenant_member.role 仍为 owner，也不得管理该 Team 项目的 Run 授权。
#[sqlx::test(migrations = "../../migrations")]
async fn demoted_team_owner_cannot_manage_run_authorization(pool: PgPool) {
    let app = authed_app(pool.clone());
    let w = seed_team_world(&pool).await;
    let (project_id, run_id) = seed_project_run(&pool, &w, "055-DEMOTED", false).await;

    // 保留另一位 Team Owner，符合「最后一位 Owner 不可降级」的领域规则。
    let second_owner: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'second-team-owner', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(w.team_id)
    .bind(second_owner)
    .bind(w.tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    // 模拟合法 Team 角色降级：tenant_member 旧行故意保持 owner。
    sqlx::query(
        "UPDATE core.team_member SET role = 'member' \
         WHERE team_id = $1 AND tenant_id = $2 AND principal_id = $3",
    )
    .bind(w.team_id)
    .bind(w.tenant_id)
    .bind(w.owner_pid)
    .execute(&pool)
    .await
    .unwrap();
    let legacy_tenant_role: String = sqlx::query_scalar(
        "SELECT role FROM core.tenant_member WHERE tenant_id = $1 AND principal_id = $2",
    )
    .bind(w.tenant_id)
    .bind(w.owner_pid)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        legacy_tenant_role, "owner",
        "fixture must retain stale tenant role"
    );

    let team_role: String = sqlx::query_scalar(
        "SELECT role FROM core.team_member WHERE team_id = $1 AND tenant_id = $2 AND principal_id = $3",
    )
    .bind(w.team_id)
    .bind(w.tenant_id)
    .bind(w.owner_pid)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(team_role, "member");

    let response = app
        .oneshot(json_req(
            &interactive_token("usr-lead", 1),
            "POST",
            &grant_uri(run_id),
            grant_body(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        auth_rows(&pool, run_id).await,
        0,
        "denial has no authorization side effect"
    );
    assert_eq!(
        execution_audit_rows(&pool, project_id).await,
        0,
        "denial has no audit side effect"
    );
}
