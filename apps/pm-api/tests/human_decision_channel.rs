//! DEV-TASK-038-SECURITY-04 / F-1：REST 人工决策通道 Default Deny 权限矩阵。
//!
//! F-1：正式人工决策入口不得仅凭 `principal.kind='human'` 放行——机器通道
//! （`api_key` / `client_credential` / `service` / `unknown`）携带真人 JWT 或
//! 人类 principal 时必须 403，且拒绝发生在任何写入/状态迁移/审计落账之前。
//!
//! 矩阵（auth_mode × 主体）：
//!
//! | auth_mode | 主体 | 期望 |
//! |---|---|---|
//! | interactive | owning Team 人类成员 | 允许（走完 Human + Team 校验）|
//! | interactive | Team 外人类 | 拒绝（可见性 404，不泄露存在性）|
//! | interactive | Agent 主体（kind≠human）| 拒绝（查库 Human 门 403）|
//! | api_key / service / unknown（含旧令牌推断）| 人类 principal | 一律 403 |
//! | off | dev-off 人类（显式开发/测试配置）| 允许 |
//! | off + AI_PM_ENV 非 dev/test（含未设置/未知值）| — | 拒绝启动（auth.rs 单测）|
//!
//! 通道判定真源 = 鉴权层 `auth_mode`（`purpose` 声明或旧令牌推断），客户端不可
//! 自报；测试用同一人类 principal（usr-lead，first-admin 激活）配不同通道令牌，
//! 并同时种 owning Team 成员行与显式 `project_member` 行——可见性对全部通道
//! 放行，因此断言到的 403 都来自统一人工决策通道门本身，而非可见性。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::{router_with_auth_config, router_with_feed_and_knowledge};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

fn sign(claims: serde_json::Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("test token must sign")
}

fn call(token: &str, method: &str, uri: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap()
}

fn json_patch(token: &str, uri: &str, body: serde_json::Value) -> Request<Body> {
    // 与 post_json 同族：PATCH + JSON 体的最小封装。
    Request::builder()
        .method("PATCH")
        .uri(uri)
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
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

// ────────────────────────────────────────────────────── 通道令牌（同主体多通道）

/// 交互式真人令牌（`aud` 存在 → interactive）。
fn interactive_token(sub: &str) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

/// API Key 令牌（`client_id` → api_key）。
fn api_key_token(sub: &str) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "client_id": "key-abc",
    }))
}

/// service 用途令牌（`purpose=service` → service 通道；roles 不带 service，
/// 避免 resolve_principal 的 IAM_PERM_3003 抢先——隔离测试通道门本身）。
fn service_purpose_token(sub: &str) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "purpose": "service",
    }))
}

/// 未知用途令牌（`purpose` 枚举外值 → unknown，fail-closed）。
fn unknown_purpose_token(sub: &str) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [], "purpose": "teleport",
    }))
}

/// 存量旧令牌：无 purpose 且无 aud/client_id（旧推断 → unknown）。
fn legacy_unknown_token(sub: &str) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [],
    }))
}

/// 全部机器通道令牌（同一主体）。
fn machine_tokens(sub: &str) -> Vec<(&'static str, String)> {
    vec![
        ("api_key", api_key_token(sub)),
        ("service", service_purpose_token(sub)),
        ("unknown-purpose", unknown_purpose_token(sub)),
        ("legacy-unknown", legacy_unknown_token(sub)),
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

// ─────────────────────────────────────────────────────────────── 夹具种子

/// 种子：令牌租户（lmms:1 镜像租户，≠ SYSTEM_TENANT）+ 该租户的 fixture 锚
/// Team（0065 `core.fixture_team_id`）+ 归属该 Team 的项目。
async fn seed_project(pool: &PgPool, code: &str) -> Uuid {
    // 与 b1_policy_guard 同款：tid=1 镜像租户行（JWT tid=1 → 此租户）。
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', '1', 'lmms:1') \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = core.tenant.display_name \
         RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let outcome = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("Project {code}"),
            tenant_id,
            team_id,
        },
    )
    .await
    .unwrap();
    outcome.project_id
}

/// 激活真人 principal（first-admin：usr-lead）并种 owning Team 成员行 +
/// 显式 `project_member` 行（机器通道可见性用），返回 principal id。
async fn join_human_team(pool: &PgPool, project_id: Uuid) -> Uuid {
    let app = authed_app(pool.clone());
    let browser = interactive_token("usr-lead");
    let me = app
        .oneshot(call(&browser, "GET", "/v1/pm/me"))
        .await
        .unwrap();
    let me = json_of(me).await;
    let principal_id: Uuid = me["principal_id"].as_str().unwrap().parse().unwrap();
    // 调用者租户（镜像租户）与其 fixture 锚 Team。
    let tenant_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.tenant WHERE provider = 'lmms' AND external_key = '1'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let team_id: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant_id)
        .fetch_one(pool)
        .await
        .unwrap();
    // owning Team 有效人类成员行（TEAM-COLLAB 可见性边界）。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
    // 显式 project_member 行：机器通道（ExplicitGrant 口径）可见性放行，
    // 保证拒绝来自通道门而非可见性 404。
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    principal_id
}

/// 种子一个激活的 Agent 主体（kind='dev_agent'）+ 身份映射（interactive 令牌
/// 指向它——通道是交互式，主体不是人类）。
async fn seed_agent_principal(pool: &PgPool, subject: &str) -> Uuid {
    // 身份映射须落在调用者租户（tid=1 镜像租户）。
    let tenant_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.tenant WHERE provider = 'lmms' AND external_key = '1'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let agent_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'dev_agent', 'matrix-agent', true)",
    )
    .bind(agent_id)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(subject)
    .bind(agent_id)
    .execute(pool)
    .await
    .unwrap();
    agent_id
}

/// 走 创建→起草→提交 到 pending_confirmation（HTTP 链路，browser 令牌）。
async fn submitted_revision(
    app: &axum::Router,
    project_id: Uuid,
    code: &str,
) -> (Uuid, Uuid, String) {
    let browser = interactive_token("usr-lead");
    let created = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/requirements"),
            serde_json::json!({
                "code": code,
                "title": "Channel matrix requirement",
                "priority": "high",
                "description": "F-1 通道矩阵夹具"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED, "requirement created");
    let body = json_of(created).await;
    let requirement_id: Uuid = body["requirement"]["id"].as_str().unwrap().parse().unwrap();
    let revision_id: Uuid = body["requirement"]["latest_revision_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let detail = app
        .clone()
        .oneshot(call(
            &browser,
            "GET",
            &format!("/v1/pm/requirements/{requirement_id}"),
        ))
        .await
        .unwrap();
    let detail = json_of(detail).await;
    let markdown = detail["revisions"][0]["markdown"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    // 071 收敛门（DEV-TASK-074）：提交前补结构化条目（澄清循环的最小形式）。
    let patched = app
        .clone()
        .oneshot(json_patch(
            &browser,
            &format!("/v1/pm/requirements/{requirement_id}/revisions/{revision_id}"),
            serde_json::json!({
                "markdown": markdown,
                "items": [
                    {"id": "NG-1", "kind": "non_goal", "text": "示例非目标"},
                    {"id": "R-1", "kind": "rule", "text": "示例规则", "source": "owner"},
                    {"id": "EX-1", "kind": "example", "text": "示例例子", "origin": "owner", "refs": ["R-1"]},
                    {"id": "AC-1", "kind": "acceptance_criterion", "text": "示例验收", "refs": ["R-1"], "verification": "测试场景"}
                ]
            }),
        ))
        .await
        .unwrap();
    assert_eq!(patched.status(), StatusCode::OK, "items patched");
    let submitted = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/requirements/{requirement_id}/revisions/{revision_id}/submit"),
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(submitted.status(), StatusCode::OK, "revision submitted");
    let submitted_body = json_of(submitted).await;
    let hash = submitted_body["revision"]["content_hash"]
        .as_str()
        .unwrap()
        .to_string();
    (requirement_id, revision_id, hash)
}

/// 修订仍处 pending_confirmation 且零确认记录（拒绝未产生任何业务状态变化）。
async fn assert_revision_untouched(app: &axum::Router, requirement_id: Uuid, revision_id: Uuid) {
    let browser = interactive_token("usr-lead");
    let detail = app
        .clone()
        .oneshot(call(
            &browser,
            "GET",
            &format!("/v1/pm/requirements/{requirement_id}"),
        ))
        .await
        .unwrap();
    let detail = json_of(detail).await;
    let revision = detail["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"].as_str() == Some(revision_id.to_string().as_str()))
        .expect("revision still present")
        .clone();
    assert_eq!(
        revision["state"].as_str().unwrap(),
        "pending_confirmation",
        "denied confirm must not change revision state"
    );
    assert_eq!(
        detail["confirmations"].as_array().map(Vec::len),
        Some(0),
        "denied confirm must not record a confirmation"
    );
}

// ───────────────────────────────────────────── 矩阵① REST 建任务（人类面通道）

/// interactive + owning Team 人类 → 允许（同一主体换机器通道 → 一律 403）。
/// create_task 的统一门先于租户校验执行，机器通道 403 与项目无关。
#[sqlx::test(migrations = "../../migrations")]
async fn rest_task_creation_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "CH-MTX-1").await;
    join_human_team(&pool, project_id).await;
    let browser = interactive_token("usr-lead");

    // interactive + Team 人类成员 → 201（create_task 需显式 project_id）。
    let created = app
        .clone()
        .oneshot(post_json(
            &browser,
            "/v1/pm/tasks",
            serde_json::json!({ "title": "human interactive task", "project_id": project_id }),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED, "interactive human");

    // 同一人类 principal：机器通道一律 403（F-1 修复前 api_key 被拦、
    // service/unknown 放行——四通道现全数 Default Deny）。统一门先于
    // project_in_tenant 执行，403 与项目有效性无关。
    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                "/v1/pm/tasks",
                serde_json::json!({ "title": "machine", "project_id": project_id }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }
}

/// interactive + Agent 主体（kind='dev_agent'）→ 403（查库 Human 门，
/// 不信任通道/令牌声明）。
#[sqlx::test(migrations = "../../migrations")]
async fn interactive_agent_principal_denied_on_task_creation(pool: PgPool) {
    let app = authed_app(pool.clone());
    seed_project(&pool, "CH-MTX-2").await;
    seed_agent_principal(&pool, "agent-1").await;
    let agent_token = interactive_token("agent-1");
    let status = status_of(
        app,
        post_json(
            &agent_token,
            "/v1/pm/tasks",
            serde_json::json!({ "title": "x" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "agent principal must deny");
}

// ─────────────────────── 矩阵② 需求修订确认（原 ensure_trusted_context 宽松门族）

/// interactive + Team 人类 → 正常确认；同主体机器通道 → 403 且零状态变化；
/// interactive + Team 外人类 → 404 且零状态变化。本用例是本套件唯一走
/// ambient 知识库根的用例（submit 的 Git 写点），内部顺序执行避免并行竞态。
#[sqlx::test(migrations = "../../migrations")]
async fn requirement_confirm_channel_matrix(pool: PgPool) {
    common::ensure_knowledge_env();
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "CH-MTX-3").await;
    join_human_team(&pool, project_id).await;
    let (requirement_id, revision_id, hash) = submitted_revision(&app, project_id, "REQ-MTX").await;

    // interactive + Team 人类成员 → 200（普通确认流程不回归）。
    let browser = interactive_token("usr-lead");
    let confirmed = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/requirements/{requirement_id}/revisions/{revision_id}/confirm"),
            serde_json::json!({ "expected_content_hash": hash }),
        ))
        .await
        .unwrap();
    assert_eq!(
        confirmed.status(),
        StatusCode::OK,
        "interactive human confirm"
    );

    // 机器通道对 pending_confirmation 修订确认 → 403（修复前 service/unknown
    // 可携带人类 principal 通过宽松路径确认）；每通道一条新修订并验证零状态变化。
    for (channel, token) in machine_tokens("usr-lead") {
        let (req_id, rev_id, _) =
            submitted_revision(&app, project_id, &format!("REQ-MTX-{channel}")).await;
        let status = status_of(
            app.clone(),
            post_json(
                &token,
                &format!("/v1/pm/requirements/{req_id}/revisions/{rev_id}/confirm"),
                serde_json::json!({ "expected_content_hash": "unused" }),
            ),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
        assert_revision_untouched(&app, req_id, rev_id).await;
    }

    // interactive + Team 外人类 → 404（可见性先行，不泄露存在性；状态不变）。
    // Team 外真人：激活、人类，但无 owning Team 成员行（身份映射在镜像租户）。
    let tenant_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.tenant WHERE provider = 'lmms' AND external_key = '1'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let outsider = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'outsider', true)",
    )
    .bind(outsider)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind("outsider-1")
    .bind(outsider)
    .execute(&pool)
    .await
    .unwrap();

    let (out_req, out_rev, _) = submitted_revision(&app, project_id, "REQ-OUT").await;
    let outsider_token = interactive_token("outsider-1");
    let status = status_of(
        app.clone(),
        post_json(
            &outsider_token,
            &format!("/v1/pm/requirements/{out_req}/revisions/{out_rev}/confirm"),
            serde_json::json!({ "expected_content_hash": "deadbeef" }),
        ),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "out-of-team human: invisible project"
    );
    assert_revision_untouched(&app, out_req, out_rev).await;
}

// ─────────────────────────────── 矩阵③ 审批裁决（require_human_principal 族）

/// review-approvals decision：机器通道 403（修复前 require_human_principal 不设
/// 通道闸——api_key 携人类 principal 可裁决）；interactive 穿过门后到服务层
/// NotFound 404。
#[sqlx::test(migrations = "../../migrations")]
async fn review_approval_decision_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "CH-MTX-5").await;
    join_human_team(&pool, project_id).await;
    let approval_id = Uuid::new_v4();

    let uri = format!("/v1/pm/review-approvals/{approval_id}/decision");
    let decision_body = serde_json::json!({ "project_id": project_id, "decision": "approved" });

    // 机器通道：可见性（显式成员行）放行 → 统一人工决策通道门 403。
    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(app.clone(), post_json(&token, &uri, decision_body.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }

    // interactive：穿过人工门 → 审批不存在 → 服务层 404。
    let browser = interactive_token("usr-lead");
    let status = status_of(app, post_json(&browser, &uri, decision_body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "interactive reaches service");
}

// ───────────────────────────────────── 矩阵④ 监督冻结（监督三权力人类面）

/// supervision freeze：机器通道 403；interactive 穿过门 → freeze 正常执行 200。
#[sqlx::test(migrations = "../../migrations")]
async fn supervision_freeze_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "CH-MTX-6").await;
    join_human_team(&pool, project_id).await;
    let body = serde_json::json!({
        "project_id": project_id,
        "actor_id": Uuid::new_v4(),
        "reason": "matrix"
    });

    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(
            app.clone(),
            post_json(&token, "/api/v1/supervision/freeze", body.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }

    let browser = interactive_token("usr-lead");
    let status = status_of(app, post_json(&browser, "/api/v1/supervision/freeze", body)).await;
    // interactive 穿过人工门后到达服务层：bootstrap 项目自带 AI 配置，
    // freeze 正常执行 → 200 frozen（对比机器通道 403）。
    assert_eq!(status, StatusCode::OK, "interactive freeze executes");
}

// ─────────────────────────────────── 矩阵⑤ 红线确认（知识确认人类面）

/// documents 红线确认：机器通道 403；interactive 穿过门 → 服务层提案不存在 404。
#[sqlx::test(migrations = "../../migrations")]
async fn redline_confirm_channel_matrix(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "CH-MTX-7").await;
    join_human_team(&pool, project_id).await;
    let proposal_id = Uuid::new_v4();
    let uri = format!("/v1/pm/documents/proposals/{proposal_id}/confirm");
    let body = serde_json::json!({
        "project_id": project_id,
        "confirmed_by": Uuid::new_v4(),
        "operation_id": "op-matrix"
    });

    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(app.clone(), post_json(&token, &uri, body.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }

    let browser = interactive_token("usr-lead");
    let status = status_of(app, post_json(&browser, &uri, body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "interactive reaches service");
}

// ───────────────────────────────────────────── 矩阵⑥ off 模式（开发信任域）

/// off + 人类（dev-only 显式配置）→ 允许；off 环境严格允许列表矩阵见
/// `auth.rs` 单测（off_mode_env_matrix_is_strict_allowlist）。dev-off 锚在
/// SYSTEM_TENANT（0065 夹具种子），故本用例按系统租户播种。
#[sqlx::test(migrations = "../../migrations")]
async fn off_mode_human_allowed_in_dev_config(pool: PgPool) {
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let outcome = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "CH-MTX-8".to_string(),
            project_name: "Project CH-MTX-8".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    common::join_dev(&pool, outcome.project_id).await;
    let created = app
        .oneshot(post_json(
            "",
            "/v1/pm/tasks",
            serde_json::json!({ "title": "dev-off task", "project_id": outcome.project_id }),
        ))
        .await
        .unwrap();
    assert_eq!(created.status(), StatusCode::CREATED, "off-mode dev human");
}
