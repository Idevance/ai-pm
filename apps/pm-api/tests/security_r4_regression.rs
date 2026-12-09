//! DEV-TASK-038-SECURITY-04-R1 攻击路径回归（R-04-01 / R-04-02 / R-04-03 / R-04-05）。
//!
//! SECURITY-04 独立审查 R-04-01~05 的正式回归套件，分别证明：
//! 1. **R-04-01 决策主体来自认证调用者**——红线 confirm/veto 的落账主体
//!    （`redline_confirmed_by`、`governance.audit_log.actor_id`）= 认证 principal，
//!    请求体 `confirmed_by` / `vetoed_by` 无授权作用（他人/Agent ID 被忽略）；
//! 2. **R-04-02 create_task 项目可见性**——owning Team 人类放行；同租户其他
//!    Team 人类 / 跨租户人类 404；机器通道仍被人工决策门 403；拒绝先于
//!    Task 行与成功审计；
//! 3. **R-04-03 Issue/Risk/Blocker ID 级写操作可见性**——resolve/cancel/
//!    mitigate/close/clear 五入口按 服务端归属解析 404 → 项目可见性 404 →
//!    人工决策门 403 前置，拒绝先于状态迁移与活动/审计落账；
//! 4. **R-04-05 通道门与可见性证明分离**——机器通道测试显式种 `project_member`
//!    行（可见性放行，403 证明来自通道门本身）；可见性测试用交互式人类缺
//!    Team membership（404 证明来自可见性，不用通道拒绝替代，也不用缺成员
//!    夹具替代通道门）。R-04-04 off 环境严格允许列表矩阵见 `auth.rs` 单测
//!    （`off_mode_env_matrix_is_strict_allowlist`）。
//!
//! 通道判定真源 = 鉴权层 `auth_mode`（客户端不可自报）；同一人类 principal
//! 配不同通道令牌（与 human_decision_channel 同款夹具）。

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

// ─────────────────────────────────────────────────────────────── 令牌签发

fn sign(claims: serde_json::Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("test token must sign")
}

/// 交互式真人令牌（`aud` 存在 → interactive；tid → lmms:{tid} 镜像租户）。
fn interactive_token(sub: &str, tid: i64) -> String {
    sign(serde_json::json!({
        "sub": sub, "tid": tid, "username": sub,
        "roles": [], "permissions": [], "aud": "coder-micro-services",
    }))
}

/// API Key / service / unknown-purpose / legacy-unknown 机器通道令牌（同主体）。
fn machine_tokens(sub: &str) -> Vec<(&'static str, String)> {
    let base = serde_json::json!({
        "sub": sub, "tid": 1, "username": sub,
        "roles": [], "permissions": [],
    });
    let with = |extra: serde_json::Value| {
        let mut claims = base.clone();
        claims
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        sign(claims)
    };
    vec![
        (
            "api_key",
            with(serde_json::json!({ "client_id": "key-r1" })),
        ),
        ("service", with(serde_json::json!({ "purpose": "service" }))),
        (
            "unknown-purpose",
            with(serde_json::json!({ "purpose": "teleport" })),
        ),
        ("legacy-unknown", sign(base.clone())),
    ]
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

/// tid=1 镜像租户 + 该租户 fixture 锚 Team + 归属该 Team 的项目 → project_id。
async fn seed_project(pool: &PgPool, code: &str) -> Uuid {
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

/// 激活 usr-lead 真人（first-admin）并种 owning Team 成员行 + 显式
/// `project_member` 行，返回 principal id（认证主体真源）。
async fn join_human_team(pool: &PgPool, project_id: Uuid) -> Uuid {
    let app = authed_app(pool.clone());
    let me = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/v1/pm/me")
                .header(
                    "authorization",
                    format!("Bearer {}", interactive_token("usr-lead", 1)),
                )
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let me = json_of(me).await;
    let principal_id: Uuid = me["principal_id"].as_str().unwrap().parse().unwrap();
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

/// 种一个激活人类 principal + 身份映射（租户内、无任何 Team membership）——
/// 可见性拒绝测试的「Team 外人类」夹具（404 必须来自可见性而非通道门）。
async fn seed_outsider_human(pool: &PgPool, subject: &str, tenant_external_key: &str) -> Uuid {
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $2) \
         ON CONFLICT (provider, external_key) DO UPDATE SET display_name = excluded.display_name \
         RETURNING id",
    )
    .bind(tenant_external_key)
    .bind(format!("lmms:{tenant_external_key}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let principal_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', $2, true)",
    )
    .bind(principal_id)
    .bind(subject)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(subject)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    principal_id
}

/// 种一个激活 Agent 主体（kind='dev_agent'）+ 身份映射（tid=1 镜像租户）。
async fn seed_agent_principal(pool: &PgPool, subject: &str) -> Uuid {
    let tenant_id: Uuid = sqlx::query_scalar(
        "SELECT id FROM core.tenant WHERE provider = 'lmms' AND external_key = '1'",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let agent_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'dev_agent', 'r1-agent', true)",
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

/// 直接种一条 `redline_pending` 提案（command_center_acceptance 同款），
/// 绕开提交质量门——本套件验证的是确认/否决决策主体，不是质量门。
/// `created_by` 取已存在的 principal（满足外键；与决策主体无关）。
async fn seed_redline_proposal(
    pool: &PgPool,
    project_id: Uuid,
    doc_key: &str,
    created_by: Uuid,
) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO ai.document_proposal \
            (project_id, doc_key, doc_type, canonical_path, proposed_markdown, \
             proposed_content_hash, status, redline_kind, created_by, tenant_id) \
         VALUES ($1, $2, 'knowledge', $3, '# R1 proposal', 'h-r1', \
                 'redline_pending', 'rewrite_delivered', $4, \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(project_id)
    .bind(doc_key)
    .bind(format!("docs/r1/{doc_key}.md"))
    .bind(created_by)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ────────────────────────────────────────────── R-04-01 决策主体 = 认证调用者

/// 攻击路径：interactive Team Human 在请求体里提交**另一个人类**或 **Agent**
/// 的 ID，试图以他人/机器身份完成红线确认与审计落账。
///
/// 修复后：决策主体唯一真源 = `principal.principal_id`——
/// - 提案 A：`confirmed_by = Team 外人类 ID` → 200，但
///   `ai.document_proposal.redline_confirmed_by` = 认证调用者（≠ 请求体值）；
/// - 提案 B：`confirmed_by = dev_agent ID` → 同样以认证调用者落账
///   （修复前该值会进服务层 require_human 与审计主体）；
/// - 否决：`vetoed_by = dev_agent ID` → 否决成功且
///   `governance.audit_log.actor_id`（action='veto_document_revision'）=
///   认证调用者（Agent ID 永远过不了人工门，能落账即证明主体被替换）。
#[sqlx::test(migrations = "../../migrations")]
async fn r0401_redline_decision_subject_is_authenticated_caller(pool: PgPool) {
    common::ensure_knowledge_env();
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "R1-01").await;
    let caller = join_human_team(&pool, project_id).await;
    let peer = seed_outsider_human(&pool, "r1-peer", "1").await;
    let agent = seed_agent_principal(&pool, "r1-agent").await;
    assert_ne!(
        caller, peer,
        "fixture: bodies must reference another principal"
    );
    let browser = interactive_token("usr-lead", 1);

    // 提案 A：请求体 confirmed_by = Team 外人类 ID → 仍以认证调用者确认落账。
    let proposal_a = seed_redline_proposal(&pool, project_id, "R1-DOC-A", caller).await;
    let confirmed = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/documents/proposals/{proposal_a}/confirm"),
            serde_json::json!({
                "project_id": project_id,
                "confirmed_by": peer, // 请求体身份 ≠ 认证主体（R-04-01 攻击载荷）
                "operation_id": "r1-confirm-a",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(
        confirmed.status(),
        StatusCode::OK,
        "interactive Team human confirms (body id must be ignored)"
    );
    let (ledger_a, audit_a): (Uuid, Uuid) = sqlx::query_as(
        "SELECT p.redline_confirmed_by, \
                (SELECT actor_id FROM governance.audit_log \
                  WHERE action = 'commit_document_revision' AND target_id = r.id LIMIT 1) \
           FROM ai.document_proposal p \
           JOIN ai.document_revision r ON r.id = p.resulting_revision_id \
          WHERE p.id = $1",
    )
    .bind(proposal_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        ledger_a, caller,
        "redline_confirmed_by = authenticated caller"
    );
    assert_ne!(
        ledger_a, peer,
        "body peer id must not become the decision subject"
    );
    assert_eq!(
        audit_a, caller,
        "confirm audit actor = authenticated caller"
    );

    // 提案 B：请求体 confirmed_by = dev_agent ID → 同样以认证调用者落账
    // （修复前服务层 require_human(agent) 会 403，审计主体也会取 agent）。
    let proposal_b = seed_redline_proposal(&pool, project_id, "R1-DOC-B", caller).await;
    let confirmed_b = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/documents/proposals/{proposal_b}/confirm"),
            serde_json::json!({
                "project_id": project_id,
                "confirmed_by": agent,
                "operation_id": "r1-confirm-b",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(
        confirmed_b.status(),
        StatusCode::OK,
        "body agent id ignored"
    );
    let ledger_b: Uuid =
        sqlx::query_scalar("SELECT redline_confirmed_by FROM ai.document_proposal WHERE id = $1")
            .bind(proposal_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        ledger_b, caller,
        "agent id must not become the decision subject"
    );

    // 否决：对提案 A 产生的 published 修订，请求体 vetoed_by = dev_agent ID。
    // 成功否决 + 审计主体 = 认证调用者 ⇒ 否决主体来自认证，而非请求体。
    let revision_a: Uuid =
        sqlx::query_scalar("SELECT resulting_revision_id FROM ai.document_proposal WHERE id = $1")
            .bind(proposal_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    let vetoed = app
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/documents/revisions/{revision_a}/veto"),
            serde_json::json!({
                "project_id": project_id,
                "vetoed_by": agent,
                "reason": "R-04-01 decision subject regression",
                "operation_id": "r1-veto-a",
            }),
        ))
        .await
        .unwrap();
    assert_eq!(
        vetoed.status(),
        StatusCode::OK,
        "veto executes as authenticated caller (body agent id ignored)"
    );
    let (revision_status, veto_actor): (String, Uuid) = sqlx::query_as(
        "SELECT r.status, \
                (SELECT actor_id FROM governance.audit_log \
                  WHERE action = 'veto_document_revision' AND target_id = r.id LIMIT 1) \
           FROM ai.document_revision r WHERE r.id = $1",
    )
    .bind(revision_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(revision_status, "rolled_back", "veto performed by caller");
    assert_eq!(
        veto_actor, caller,
        "veto audit actor = authenticated caller"
    );
}

/// 通道门回归（与 R-04-01 互补）：机器通道（api_key/service/unknown，显式
/// `project_member` 行使可见性放行）对红线确认 → 403 且提案零状态变化——
/// 主体替换修复不得弱化 F-1 通道 Default Deny。
#[sqlx::test(migrations = "../../migrations")]
async fn r0401_redline_machine_channel_still_denied(pool: PgPool) {
    common::ensure_knowledge_env();
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "R1-02").await;
    let caller = join_human_team(&pool, project_id).await; // 含显式成员行：机器通道可见性放行
    let proposal = seed_redline_proposal(&pool, project_id, "R1-DOC-M", caller).await;
    let uri = format!("/v1/pm/documents/proposals/{proposal}/confirm");
    let body = serde_json::json!({
        "project_id": project_id,
        "confirmed_by": caller,
        "operation_id": "r1-machine",
    });

    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(app.clone(), post_json(&token, &uri, body.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }
    let (proposal_status, confirmations): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, redline_confirmed_by FROM ai.document_proposal WHERE id = $1",
    )
    .bind(proposal)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        proposal_status, "redline_pending",
        "denied confirm must not mutate proposal"
    );
    assert_eq!(
        confirmations, None,
        "denied confirm must not record a decision subject"
    );
}

// ─────────────────────────────────────────── R-04-02 create_task 项目可见性

/// 攻击路径：同租户其他 Team / 跨租户的人类对**不可见项目**创建 Task
/// （修复前仅校验 tenant 存在性，任务落入自己不可见的项目）。
/// owning Team 人类放行；拒绝一律 404 且无 Task 行、无成功审计；
/// 机器通道（显式成员行可见性放行）继续被人工决策门 403——证明通道门与
/// 可见性是两个独立断言，互不替代。
#[sqlx::test(migrations = "../../migrations")]
async fn r0402_create_task_project_visibility(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "R1-03").await;
    let _caller = join_human_team(&pool, project_id).await;
    let browser = interactive_token("usr-lead", 1);
    let uri = "/v1/pm/tasks";
    let body = serde_json::json!({ "title": "R1 visibility", "project_id": project_id });

    // ① owning Team 人类 → 201（合法路径不回归）。
    let created = app
        .clone()
        .oneshot(post_json(&browser, uri, body.clone()))
        .await
        .unwrap();
    assert_eq!(
        created.status(),
        StatusCode::CREATED,
        "owning Team human allowed"
    );
    let task_count_after_allow: i64 =
        sqlx::query_scalar("SELECT count(*) FROM delivery.task WHERE project_id = $1")
            .bind(project_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        task_count_after_allow, 1,
        "allow path created exactly one task"
    );

    // ② 同租户 Team 外人类 → 404（可见性拒绝；无 Task、无成功审计）。
    let _outsider = seed_outsider_human(&pool, "r1-outsider", "1").await;
    let outsider_token = interactive_token("r1-outsider", 1);
    let denied = app
        .clone()
        .oneshot(post_json(&outsider_token, uri, body.clone()))
        .await
        .unwrap();
    assert_eq!(
        denied.status(),
        StatusCode::NOT_FOUND,
        "same-tenant out-of-Team human: invisible project"
    );

    // ③ 跨租户人类 → 404。
    let _cross = seed_outsider_human(&pool, "r1-cross", "2").await;
    let cross_token = interactive_token("r1-cross", 2);
    let denied_cross = app
        .clone()
        .oneshot(post_json(&cross_token, uri, body.clone()))
        .await
        .unwrap();
    assert_eq!(
        denied_cross.status(),
        StatusCode::NOT_FOUND,
        "cross-tenant: 404"
    );

    // ④ 机器通道（可见性已放行）→ 人工决策门 403。
    for (channel, token) in machine_tokens("usr-lead") {
        let status = status_of(app.clone(), post_json(&token, uri, body.clone())).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{channel} must deny");
    }

    // 拒绝副作用检查：无新 Task、无新增 task.create 成功审计。
    let (task_count, audit_count): (i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT count(*) FROM delivery.task WHERE project_id = $1), \
            (SELECT count(*) FROM governance.audit_log \
              WHERE project_id = $1 AND action = 'task.create')",
    )
    .bind(project_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(task_count, 1, "denials must not create tasks");
    assert_eq!(
        audit_count, 1,
        "exactly the allow-path success audit exists"
    );
}

// ─────────────────────── R-04-03 Issue/Risk/Blocker ID 级写操作项目可见性

/// 攻击路径：持实体 ID 直接调用 resolve/cancel/mitigate/close/clear——
/// 修复前仅有人工决策门（无项目可见性），同租户 Team 外人类可迁移
/// 不可见项目的实体状态。
/// 五入口统一前置：服务端归属解析 404 → 可见性 404 → 人工决策门 403 前置，
/// 拒绝后无状态迁移、无 `core.work_item_activity` 落账。
///
/// 实际覆盖矩阵（SECURITY-04-R1 测试补充后的真实执行组合）：
/// - 同 Team 人类（交互式）：issue resolve / risk mitigate / blocker clear → 2xx；
/// - Team 外同租户人类（交互式，无 membership）：五入口全部 404；
/// - 跨租户人类（交互式）：issue resolve / risk close / blocker clear → 404；
/// - 机器通道（api_key / service / unknown-purpose / legacy-unknown，显式
///   `project_member` 行）：issue resolve / risk mitigate / blocker clear → 403；
/// - 幽灵 ID（owning Team 人类）：issue resolve / risk close / blocker clear → 404；
/// - 全部拒绝路径：状态不变、`work_item_activity` 仅 create 各 1 条。
/// 五入口×四类主体的全组合并未逐一执行，未列出的组合不在此声明。
#[sqlx::test(migrations = "../../migrations")]
async fn r0403_issue_risk_blocker_id_write_visibility(pool: PgPool) {
    let app = authed_app(pool.clone());
    let project_id = seed_project(&pool, "R1-04").await;
    let _caller = join_human_team(&pool, project_id).await;
    let browser = interactive_token("usr-lead", 1);

    // owning Team 人类经合法创建入口备料（创建面已有可见性 + 通道门）。
    let issue = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/issues"),
            serde_json::json!({ "title": "R1 issue", "severity": "high" }),
        ))
        .await
        .unwrap();
    assert_eq!(
        issue.status(),
        StatusCode::CREATED,
        "fixture: issue created"
    );
    let issue_id: Uuid = json_of(issue).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    let risk = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/risks"),
            serde_json::json!({ "title": "R1 risk" }),
        ))
        .await
        .unwrap();
    assert_eq!(risk.status(), StatusCode::CREATED, "fixture: risk created");
    let risk_id: Uuid = json_of(risk).await["id"].as_str().unwrap().parse().unwrap();

    let blocker = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/blockers"),
            serde_json::json!({ "title": "R1 blocker" }),
        ))
        .await
        .unwrap();
    assert_eq!(
        blocker.status(),
        StatusCode::CREATED,
        "fixture: blocker created"
    );
    let blocker_id: Uuid = json_of(blocker).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // ① 同 Team 人类：合法状态迁移（resolve / mitigate / clear）。
    let resolve = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/issues/{issue_id}/resolve"),
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(
        resolve.status(),
        StatusCode::NO_CONTENT,
        "same-Team human resolves"
    );
    let mitigate = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/risks/{risk_id}/mitigate"),
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(
        mitigate.status(),
        StatusCode::NO_CONTENT,
        "same-Team human mitigates"
    );
    let clear = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/blockers/{blocker_id}/clear"),
            serde_json::json!({}),
        ))
        .await
        .unwrap();
    assert_eq!(
        clear.status(),
        StatusCode::NO_CONTENT,
        "same-Team human clears"
    );
    let statuses: (String, String, String) = sqlx::query_as(
        "SELECT \
            (SELECT status FROM delivery.issue WHERE id = $1), \
            (SELECT status FROM delivery.risk WHERE id = $2), \
            (SELECT status FROM delivery.blocker WHERE id = $3)",
    )
    .bind(issue_id)
    .bind(risk_id)
    .bind(blocker_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        statuses,
        ("resolved".into(), "mitigating".into(), "cleared".into())
    );

    // ② 拒绝路径备料：新 issue/risk/blocker 保持 open/identified/open。
    let issue2 = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/issues"),
            serde_json::json!({ "title": "R1 issue 2" }),
        ))
        .await
        .unwrap();
    let issue2_id: Uuid = json_of(issue2).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let risk2 = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/risks"),
            serde_json::json!({ "title": "R1 risk 2" }),
        ))
        .await
        .unwrap();
    let risk2_id: Uuid = json_of(risk2).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let blocker2 = app
        .clone()
        .oneshot(post_json(
            &browser,
            &format!("/v1/pm/projects/{project_id}/blockers"),
            serde_json::json!({ "title": "R1 blocker 2" }),
        ))
        .await
        .unwrap();
    let blocker2_id: Uuid = json_of(blocker2).await["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    async fn activity_count(pool: &PgPool, target_id: Uuid) -> i64 {
        // activity 经 core.work_item（target_type/target_id）挂接领域对象。
        sqlx::query_scalar(
            "SELECT count(*) FROM core.work_item_activity a \
               JOIN core.work_item w ON w.id = a.item_id \
              WHERE w.target_id = $1",
        )
        .bind(target_id)
        .fetch_one(pool)
        .await
        .unwrap()
    }

    // Team 外人类（同租户、交互式、无 membership）→ 五入口全部 404 且零变化。
    let _outsider = seed_outsider_human(&pool, "r1-woutsider", "1").await;
    let outsider = interactive_token("r1-woutsider", 1);
    let attempts: [(&str, String, bool); 5] = [
        (
            "resolve-issue",
            format!("/v1/pm/issues/{issue2_id}/resolve"),
            true,
        ),
        (
            "cancel-issue",
            format!("/v1/pm/issues/{issue2_id}/cancel"),
            true,
        ),
        (
            "mitigate-risk",
            format!("/v1/pm/risks/{risk2_id}/mitigate"),
            false,
        ),
        (
            "close-risk",
            format!("/v1/pm/risks/{risk2_id}/close"),
            false,
        ),
        (
            "clear-blocker",
            format!("/v1/pm/blockers/{blocker2_id}/clear"),
            false,
        ),
    ];
    for (name, uri, needs_body) in attempts {
        let request = if needs_body {
            post_json(&outsider, &uri, serde_json::json!({ "reason": "outsider" }))
        } else {
            post_json(&outsider, &uri, serde_json::json!({}))
        };
        let status = status_of(app.clone(), request).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{name}: out-of-Team human must not see the entity"
        );
    }
    let after_outsider: (String, String, String) = sqlx::query_as(
        "SELECT \
            (SELECT status FROM delivery.issue WHERE id = $1), \
            (SELECT status FROM delivery.risk WHERE id = $2), \
            (SELECT status FROM delivery.blocker WHERE id = $3)",
    )
    .bind(issue2_id)
    .bind(risk2_id)
    .bind(blocker2_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        after_outsider,
        ("open".into(), "identified".into(), "open".into()),
        "out-of-Team denials must not transition state"
    );

    // 跨租户人类 → 404（归属解析按 tenant 锚定，实体视为不存在）。
    let _cross = seed_outsider_human(&pool, "r1-cross2", "2").await;
    let cross = interactive_token("r1-cross2", 2);
    let status = status_of(
        app.clone(),
        post_json(
            &cross,
            &format!("/v1/pm/issues/{issue2_id}/resolve"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant: 404");
    let status = status_of(
        app.clone(),
        post_json(
            &cross,
            &format!("/v1/pm/risks/{risk2_id}/close"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant risk: 404");

    // 补充：跨租户 Blocker ID 写入 → 404，且无状态变化、无 activity。
    let status = status_of(
        app.clone(),
        post_json(
            &cross,
            &format!("/v1/pm/blockers/{blocker2_id}/clear"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-tenant blocker: 404");
    let blocker_status: String =
        sqlx::query_scalar("SELECT status FROM delivery.blocker WHERE id = $1")
            .bind(blocker2_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        blocker_status, "open",
        "cross-tenant blocker denial must not transition state"
    );
    assert_eq!(
        activity_count(&pool, blocker2_id).await,
        1,
        "cross-tenant blocker denial must not append activities"
    );

    // 机器通道（显式成员行可见性放行）→ 人工决策门 403。
    // 补充：Risk / Blocker 机器通道写入 → 403，且无状态变化、无 activity。
    for (channel, token) in machine_tokens("usr-lead") {
        for (name, uri) in [
            (
                "resolve-issue",
                format!("/v1/pm/issues/{issue2_id}/resolve"),
            ),
            ("mitigate-risk", format!("/v1/pm/risks/{risk2_id}/mitigate")),
            (
                "clear-blocker",
                format!("/v1/pm/blockers/{blocker2_id}/clear"),
            ),
        ] {
            let status =
                status_of(app.clone(), post_json(&token, &uri, serde_json::json!({}))).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{channel}/{name} must deny");
        }
    }
    let machine_state: (String, String) = sqlx::query_as(
        "SELECT \
            (SELECT status FROM delivery.risk WHERE id = $1), \
            (SELECT status FROM delivery.blocker WHERE id = $2)",
    )
    .bind(risk2_id)
    .bind(blocker2_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        machine_state,
        ("identified".into(), "open".into()),
        "machine-channel denials must not transition risk/blocker state"
    );
    for (id, label) in [(risk2_id, "risk"), (blocker2_id, "blocker")] {
        assert_eq!(
            activity_count(&pool, id).await,
            1,
            "machine-channel {label} denial must not append activities"
        );
    }

    // 不存在实体 → 统一 404（owning Team 人类）。
    let ghost = Uuid::new_v4();
    let status = status_of(
        app.clone(),
        post_json(
            &browser,
            &format!("/v1/pm/issues/{ghost}/resolve"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nonexistent entity: 404");

    // 补充：Risk / Blocker 幽灵 ID → 统一 404（owning Team 人类）。
    let ghost_risk = Uuid::new_v4();
    let status = status_of(
        app.clone(),
        post_json(
            &browser,
            &format!("/v1/pm/risks/{ghost_risk}/close"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nonexistent risk: 404");
    let ghost_blocker = Uuid::new_v4();
    let status = status_of(
        app.clone(),
        post_json(
            &browser,
            &format!("/v1/pm/blockers/{ghost_blocker}/clear"),
            serde_json::json!({}),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nonexistent blocker: 404");

    // 拒绝副作用检查：零状态迁移、零新增活动落账（对比 ① 前基线）。
    let after_all: (String, String, String) = sqlx::query_as(
        "SELECT \
            (SELECT status FROM delivery.issue WHERE id = $1), \
            (SELECT status FROM delivery.risk WHERE id = $2), \
            (SELECT status FROM delivery.blocker WHERE id = $3)",
    )
    .bind(issue2_id)
    .bind(risk2_id)
    .bind(blocker2_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        after_all,
        ("open".into(), "identified".into(), "open".into()),
        "no denial produced a state transition"
    );
    for (id, created_activities) in [
        (issue2_id, 1i64), // create 即记 1 条 `created` 活动
        (risk2_id, 1),
        (blocker2_id, 1),
    ] {
        assert_eq!(
            activity_count(&pool, id).await,
            created_activities,
            "denials must not append work-item activities"
        );
    }
}

// ───────────────────────────────────────────────── R-04-05 off 模式信任域面

/// off 模式（显式开发/测试配置）人类面不回归：dev-off 人类仍可建 Task
/// （off 环境矩阵的启动期行为见 `auth.rs` 单测
/// `off_mode_env_matrix_is_strict_allowlist`）。
#[sqlx::test(migrations = "../../migrations")]
async fn r0405_off_mode_dev_human_path_unregressed(pool: PgPool) {
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let outcome = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "R1-05".to_string(),
            project_name: "Project R1-05".to_string(),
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
            serde_json::json!({ "title": "off dev task", "project_id": outcome.project_id }),
        ))
        .await
        .unwrap();
    assert_eq!(
        created.status(),
        StatusCode::CREATED,
        "off-mode dev human path intact"
    );
}
