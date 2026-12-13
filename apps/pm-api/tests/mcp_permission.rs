//! MCP endpoint permission gate，方案 A 权限解耦口径（2026-12-03）：
//!
//! - `lmms` 人类 JWT：lmms 1.9.0 起不再签发任何 `PM_*` 业务权限码，`/mcp`
//!   门对人类通道不做权限码校验——L2 授权由 `resolve_principal` +
//!   `require_active` 与工具层 `ensure_member` 承担（无 PM_* claim 的已激活
//!   人类 JWT 必须放行）；
//! - `client-registry`（`cpk_` 设备凭据）：权限真源 = AI-PM DB
//!   `granted_permissions`；只读工具要求 `PM_MCP_READ`，文档写工具要求 READ +
//!   DOCUMENT_WRITE，ACP 报告/命令工具分别只要求其专用能力码（缺码 403）。
//!
//! 其余 API 不受权限 claim 影响（仅 /mcp 有 permission gate）。

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::device_credential;
use pm_domain::SYSTEM_TENANT;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

const INITIALIZE_BODY: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"gate-test","version":"0.1.0"}}}"#;

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn sign(permissions: &[&str]) -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": "usr-1",
            "tid": 1,
            "username": "alice",
            "roles": ["tenant_admin"],
            "purpose": "user_login",
            "aud": "ai-pm",
            "permissions": permissions,
        }),
        Duration::from_secs(300),
    )
    .expect("test token must sign")
}

/// 本文件的 token 都是 `usr-1`；配置成首管理员，使其首次请求即激活，
/// 这样这些用例只考察权限门，不撞上 T-021a 的未激活 fail-closed。
fn sign_api_key() -> String {
    sign_token(
        PRIVATE_PEM,
        &json!({
            "sub": "usr-1",
            "tid": 1,
            "username": "alice",
            "roles": ["tenant_admin"],
            "purpose": "api_key",
            "client_id": "test-api-key",
            "permissions": [],
        }),
        Duration::from_secs(300),
    )
    .expect("test API key token must sign")
}

fn app(pool: PgPool) -> axum::Router {
    router_with_auth_config(
        pool,
        test_jwks(),
        AuthConfig {
            first_admin_tenant: Some("1".to_string()),
            first_admin_subject: Some("usr-1".to_string()),
        },
    )
}

fn mcp_post(token: Option<&str>, body: String) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header("host", "127.0.0.1:8090")
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::from(body)).unwrap()
}

fn rest_post(token: Option<&str>, path: &str, payload: Value) -> Request<Body> {
    let mut builder = Request::builder()
        .method("POST")
        .uri(path)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::from(payload.to_string())).unwrap()
}

fn mcp_request(token: Option<&str>) -> Request<Body> {
    mcp_post(token, INITIALIZE_BODY.to_string())
}

fn mcp_tool_call(token: Option<&str>, tool: &str, arguments: Value) -> Request<Body> {
    mcp_post(
        token,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments }
        })
        .to_string(),
    )
}

async fn body_json(response: axum::response::Response) -> Value {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// ── cpk 夹具：owner 真人 + 设备 + 凭据（granted_permissions 可裁剪）───────
async fn seed_cpk(pool: &PgPool, permissions: &[&str]) -> device_credential::IssuedCredential {
    let principal_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'cpk-gate-owner', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'owner') ON CONFLICT (tenant_id, principal_id) DO NOTHING",
    )
    .bind(SYSTEM_TENANT)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    let device_id: Uuid = sqlx::query_scalar(
        "INSERT INTO devenv.device (id, tenant_id, owner_principal_id, name, platform, status) \
         VALUES ($1, $2, $3, 'gate-runner', 'linux', 'active') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(SYSTEM_TENANT)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let actor = AuditActor::principal(principal_id);
    let owned: Vec<String> = permissions.iter().map(|p| p.to_string()).collect();
    device_credential::set_granted_permissions(pool, SYSTEM_TENANT, device_id, &owned, &actor)
        .await
        .expect("granted permissions must be valid codes");
    device_credential::issue_device_credential(pool, SYSTEM_TENANT, device_id, &actor)
        .await
        .expect("cpk issue must succeed")
}

#[sqlx::test(migrations = "../../migrations")]
async fn mcp_without_token_is_unauthorized(pool: PgPool) {
    let response = app(pool).oneshot(mcp_request(None)).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

// ── lmms 人类通道：无 PM_* claim 也必须放行（方案 A）────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn human_jwt_without_pm_claims_passes_the_gate(pool: PgPool) {
    // lmms 1.9.0 签发的人类 JWT 已无任何 PM_* 权限码（方案 A 解耦）；
    // 门禁不再读 JWT permissions，授权下沉到成员关系/激活态。
    let token = sign(&[]);
    let response = app(pool).oneshot(mcp_request(Some(&token))).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "activated human JWT must reach /mcp without PM_* claims"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn mcp_with_mcp_read_passes_the_gate(pool: PgPool) {
    let token = sign(&["PM_MCP_READ"]);
    let response = app(pool).oneshot(mcp_request(Some(&token))).await.unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "rmcp initialize must reach the service unchanged behind the gate"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn human_jwt_write_tool_passes_gate_without_document_write(pool: PgPool) {
    // 人类通道不做工具级权限码校验（授权在工具层 ensure_member）。
    let token = sign(&[]);
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&token),
            "pm_submit_technical_design",
            json!({
                "project_id": Uuid::new_v4(),
                "task_ref": Uuid::new_v4().to_string(),
                "idempotency_key": "human-gate-1",
                "fixture": "design-v1",
                "summary": "gate test"
            }),
        ))
        .await
        .unwrap();
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_mcp_routes_ignore_the_permission_claim(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "MCP-1".to_string(),
            project_name: "mcp project".to_string(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // Permissionless token: the gate must only touch /mcp. SEC-P0-5 修复后，
    // 无项目成员关系的主体按可见性口径 404（不是 403 权限拒绝）——本断言仍证明
    // 业务路由不受权限码门控（仅 /mcp 有 permission gate）。
    let token = sign(&[]);
    let response = app(pool)
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!(
                    "/api/v1/projects/{}/notifications",
                    boot.project_id
                ))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

// ── cpk 设备凭据通道：granted_permissions 精确门禁 ──────────────────────────

fn submit_arguments() -> Value {
    json!({
        "project_id": Uuid::new_v4(),
        "task_ref": Uuid::new_v4().to_string(),
        "idempotency_key": "tool-gate-1",
        "fixture": "design-v1",
        "summary": "gate test"
    })
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_without_mcp_read_cannot_call_read_tool(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_DOCUMENT_WRITE"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_get_task_context",
            json!({ "project_id": Uuid::new_v4(), "task_ref": Uuid::new_v4().to_string() }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = body_json(response).await;
    assert_eq!(body["code"], json!("IAM_PERM_3001"), "forbidden code");
    assert!(body["message"].as_str().unwrap().contains("PM_MCP_READ"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_with_mcp_read_passes_the_gate(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    let response = app(pool)
        .oneshot(mcp_request(Some(&issued.plaintext)))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "cpk with PM_MCP_READ must reach /mcp"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_write_tool_without_document_write_is_forbidden(pool: PgPool) {
    // PM_MCP_READ alone must not open the document-write tool.
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_submit_technical_design",
            submit_arguments(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = body_json(response).await;
    assert_eq!(body["code"], json!("IAM_PERM_3001"));
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("PM_MCP_DOCUMENT_WRITE"),
        "message must name the missing tool permission: {body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_write_tool_with_document_write_passes_the_gate(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ", "PM_MCP_DOCUMENT_WRITE"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_submit_technical_design",
            submit_arguments(),
        ))
        .await
        .unwrap();
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
    // The tool itself may answer isError (unknown project), but the gate is open.
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_read_tool_needs_only_mcp_read(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_get_task_context",
            json!({ "project_id": Uuid::new_v4(), "task_ref": Uuid::new_v4().to_string() }),
        ))
        .await
        .unwrap();
    assert_ne!(response.status(), StatusCode::FORBIDDEN);
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_document_write_tool_requires_document_write(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_submit_document",
            json!({
                "project_id": Uuid::new_v4(),
                "doc_key": "ARCH-1",
                "doc_type": "architecture",
                "markdown": "# 架构约束",
                "change_summary": null
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = body_json(response).await;
    assert!(
        body["message"]
            .as_str()
            .unwrap()
            .contains("PM_MCP_DOCUMENT_WRITE"),
        "message must name the write permission: {body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_cannot_call_formal_confirmation_or_veto_tools(pool: PgPool) {
    // The credential owner is a real, active human principal with both legacy
    // MCP permissions, but the cpk device credential is not interactive human auth.
    let issued = seed_cpk(&pool, &["PM_MCP_READ", "PM_MCP_DOCUMENT_WRITE"]).await;
    for tool in ["pm_confirm_document_proposal", "pm_veto_document_revision"] {
        let response = app(pool.clone())
            .oneshot(mcp_tool_call(Some(&issued.plaintext), tool, json!({})))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "{tool} must fail closed for a cpk owner-human credential"
        );
        let body = body_json(response).await;
        assert_eq!(body["code"], json!("IAM_PERM_3001"));
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("trusted interactive human credential required"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn lmms_api_key_cannot_call_formal_confirmation_or_veto_tools(pool: PgPool) {
    // API-key JWTs bypass the cpk permission-code gate by provider design;
    // the tool-specific gate must still reject their non-interactive auth mode.
    let token = sign_api_key();
    for tool in ["pm_confirm_document_proposal", "pm_veto_document_revision"] {
        let response = app(pool.clone())
            .oneshot(mcp_tool_call(Some(&token), tool, json!({})))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = body_json(response).await;
        assert_eq!(body["code"], json!("IAM_PERM_3001"));
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("trusted interactive human credential required"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_agent_report_capability_does_not_require_mcp_read(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_AGENT_REPORT"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_report_interaction",
            json!({}),
        ))
        .await
        .unwrap();
    assert_ne!(
        response.status(),
        StatusCode::FORBIDDEN,
        "PM_MCP_AGENT_REPORT must authorize its own tool without PM_MCP_READ"
    );
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_command_capability_does_not_require_mcp_read(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_COMMAND"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_poll_commands",
            json!({}),
        ))
        .await
        .unwrap();
    assert_ne!(
        response.status(),
        StatusCode::FORBIDDEN,
        "PM_MCP_COMMAND must authorize its own tool without PM_MCP_READ"
    );
    assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_document_write_still_requires_mcp_read(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_DOCUMENT_WRITE"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_submit_document",
            json!({
                "project_id": Uuid::new_v4(),
                "doc_key": "DOC-1",
                "doc_type": "architecture",
                "markdown": "# doc"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let body = body_json(response).await;
    assert!(body["message"].as_str().unwrap().contains("PM_MCP_READ"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_discovery_write_tools_require_document_write(pool: PgPool) {
    // These were previously omitted from MCP_TOOL_PERMISSIONS and therefore
    // fell through to the outer permission gate. They are now explicit writes.
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    for tool in [
        "pm_discovery_submit_findings",
        "pm_discovery_submit_answers",
        "pm_discovery_submit_proposal",
        "pm_discovery_complete",
    ] {
        let response = app(pool.clone())
            .oneshot(mcp_tool_call(Some(&issued.plaintext), tool, json!({})))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::FORBIDDEN,
            "{tool} must require DOCUMENT_WRITE in addition to READ"
        );
        let body = body_json(response).await;
        assert!(body["message"]
            .as_str()
            .unwrap()
            .contains("PM_MCP_DOCUMENT_WRITE"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn lmms_interactive_human_can_reach_kb_confirmation_tools(pool: PgPool) {
    // The product contract keeps KB red-line confirmation/veto on MCP for
    // human-side interactive credentials; this is distinct from S02 requirement
    // confirmation, which has no MCP tool.
    let token = sign(&[]);
    for tool in ["pm_confirm_document_proposal", "pm_veto_document_revision"] {
        let response = app(pool.clone())
            .oneshot(mcp_tool_call(Some(&token), tool, json!({})))
            .await
            .unwrap();
        assert_ne!(
            response.status(),
            StatusCode::FORBIDDEN,
            "{tool} should accept an interactive human JWT"
        );
        assert_ne!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_submit_evidence_retains_runner_read_capability(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ"]).await;
    let response = app(pool)
        .oneshot(mcp_tool_call(
            Some(&issued.plaintext),
            "pm_submit_evidence",
            json!({}),
        ))
        .await
        .unwrap();
    assert_ne!(
        response.status(),
        StatusCode::FORBIDDEN,
        "pm_submit_evidence retains the Runner READ capability contract"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn lmms_api_key_cannot_call_rest_kb_confirmation_or_veto(pool: PgPool) {
    let token = sign_api_key();
    let calls = [
        (
            format!("/v1/pm/documents/proposals/{}/confirm", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "confirmed_by": Uuid::new_v4(),
                "operation_id": "api-key-confirm"
            }),
        ),
        (
            format!("/v1/pm/documents/revisions/{}/veto", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "vetoed_by": Uuid::new_v4(),
                "reason": "api-key veto attempt",
                "operation_id": "api-key-veto"
            }),
        ),
    ];
    for (path, payload) in calls {
        let response = app(pool.clone())
            .oneshot(rest_post(Some(&token), &path, payload))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
        let body = body_json(response).await;
        assert_eq!(body["code"], json!("IAM_PERM_3001"));
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn interactive_human_jwt_can_reach_rest_kb_confirmation_or_veto(pool: PgPool) {
    let token = sign(&[]);
    let calls = [
        (
            format!("/v1/pm/documents/proposals/{}/confirm", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "confirmed_by": Uuid::new_v4(),
                "operation_id": "interactive-confirm"
            }),
        ),
        (
            format!("/v1/pm/documents/revisions/{}/veto", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "vetoed_by": Uuid::new_v4(),
                "reason": "interactive veto attempt",
                "operation_id": "interactive-veto"
            }),
        ),
    ];
    for (path, payload) in calls {
        let response = app(pool.clone())
            .oneshot(rest_post(Some(&token), &path, payload))
            .await
            .unwrap();
        // Auth mode passed; the deliberately nonexistent project is then hidden.
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn cpk_cannot_call_rest_kb_confirmation_or_veto(pool: PgPool) {
    let issued = seed_cpk(&pool, &["PM_MCP_READ", "PM_MCP_DOCUMENT_WRITE"]).await;
    let calls = [
        (
            format!("/v1/pm/documents/proposals/{}/confirm", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "confirmed_by": Uuid::new_v4(),
                "operation_id": "cpk-confirm"
            }),
        ),
        (
            format!("/v1/pm/documents/revisions/{}/veto", Uuid::new_v4()),
            json!({
                "project_id": Uuid::new_v4(),
                "vetoed_by": Uuid::new_v4(),
                "reason": "cpk veto attempt",
                "operation_id": "cpk-veto"
            }),
        ),
    ];
    for (path, payload) in calls {
        let response = app(pool.clone())
            .oneshot(rest_post(Some(&issued.plaintext), &path, payload))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }
}

// ── KB red-line confirm/veto 审计 Actor 端到端（PR48-REVIEW TEST-01/02/03）──
//
// 复审报告（docs/dev/reports/PR48-REVIEW-mcp-trusted-human-independent-review-
// 2026-12-07.md §E）指出：既有测试止步于认证门/项目隐藏，从未断言持久化审计
// Actor = 认证主体而非 body/args 伪造的 confirmed_by/vetoed_by。以下用例走
// 完整 REST/MCP → application service → DB 链，直接核对落库值。
//
// 链路约束（读源于代码，勿凭记忆改）：
// - `KnowledgeRoot::from_env()` 在**每次请求/工具调用时**读
//   `AI_PM_KNOWLEDGE_ROOT`（documents.rs handler 内、pm-mcp server.rs 各 KB
//   工具体内）；KB 根必须是独立 Git 目录（ensure_ready 拒绝仓库内路径）。
// - confirm 服务链：require_human → proposal `redline_pending` → 写
//   `ai.document_proposal.redline_confirmed_by` → Git 提交 → finalize_committed
//   落 `ai.document_revision(status='published', redline_confirmed_by)` +
//   `governance.audit_log(action='commit_document_revision')`。
// - veto 服务链：published 修订在否决窗内 → Git revert → status='rolled_back'
//   + `governance.audit_log(action='veto_document_revision')`。
// - 交互式真人 principal 走生产 provision 路径预热（首管理员激活），不手插
//   identity 行，保证 `(provider, tenant, subject)` 三元组与真实请求一致。

/// `from_env` 是进程级 env；三个用例共用一把锁串行化 env 写入与 KB Git 操作
/// （git index / HEAD 不容忍并发）。
static KB_ROOT_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// 每用例独立 KB 根（temp 下唯一目录；Windows 权限下 ensure_ready 可直接
/// git init）。必须在发请求**之前**调用。
fn set_kb_root_env(case: &str) {
    let dir = std::env::temp_dir().join(format!("pr48-kb-{case}-{}", Uuid::new_v4()));
    std::env::set_var("AI_PM_KNOWLEDGE_ROOT", &dir);
}

/// 预热：发一个受保护的 GET 触发 `resolve_or_provision`（首管理员 → active
/// owner），返回 (principal_id, tenant_id)。响应状态不影响本函数（中间件已
/// 完成 provision）。
async fn provision_interactive_usr1(pool: &PgPool) -> (Uuid, Uuid) {
    let token = sign(&[]);
    let warmup_uri = format!("/v1/pm/documents/proposals?project_id={}", Uuid::new_v4());
    let warmup = app(pool.clone())
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(warmup_uri.as_str())
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let _ = warmup.status();
    sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT principal_id, tenant_id FROM core.principal_identity \
          WHERE provider = 'lmms' AND subject = 'usr-1' LIMIT 1",
    )
    .fetch_one(pool)
    .await
    .expect("warm-up must provision the interactive principal")
}

/// 种子：customer + owning team + project + project_member(owner) +
/// `redline_pending` 提案。列名与 NOT NULL 约束对齐当前 migrations（#55 起
/// `core.project.team_id` NOT NULL；`ai.document_proposal` doc_type 值域含
/// 'knowledge'）。
struct RedlineFixture {
    project_id: Uuid,
    proposal_id: Uuid,
}

async fn seed_redline_fixture(
    pool: &PgPool,
    tenant_id: Uuid,
    principal_id: Uuid,
) -> RedlineFixture {
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name) VALUES ($1, 'kb-actor-e2e') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    // #55 起 `core.project.team_id` NOT NULL：夹具种子 owning team 并挂到项目上。
    let team_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'kb-actor-e2e-team') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, team_id, code, name, status) \
         VALUES ($1, $2, $3, 'KB-ACTOR-E2E', 'kb audit actor e2e', 'planning') RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    // #55 起 Team-wide 可见性 = owning Team 成员；可见性校验走 Team 关系。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(team_id)
    .bind(principal_id)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
    let proposal_id: Uuid = sqlx::query_scalar(
        "INSERT INTO ai.document_proposal \
         (project_id, doc_key, doc_type, canonical_path, proposed_markdown, \
          proposed_content_hash, status, created_by, tenant_id) \
         VALUES ($2, 'kb-actor-e2e', 'knowledge', 'docs/kb/kb-actor-e2e.md', \
                 '# kb audit actor e2e', 'seed-hash', 'redline_pending', $3, $1) \
         RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .unwrap();
    RedlineFixture {
        project_id,
        proposal_id,
    }
}

/// TEST-01：REST confirm 的持久化审计 Actor = 认证主体，body 伪造值永不落库。
#[sqlx::test(migrations = "../../migrations")]
async fn rest_confirm_persists_the_authenticated_principal_as_audit_actor(pool: PgPool) {
    let (principal_id, tenant_id) = provision_interactive_usr1(&pool).await;
    let fixture = seed_redline_fixture(&pool, tenant_id, principal_id).await;
    let forged = Uuid::new_v4();
    let token = sign(&[]);

    let _kb = KB_ROOT_LOCK.lock().await;
    set_kb_root_env("rest-confirm");
    let response = app(pool.clone())
        .oneshot(rest_post(
            Some(&token),
            &format!("/v1/pm/documents/proposals/{}/confirm", fixture.proposal_id),
            json!({
                "project_id": fixture.project_id,
                "confirmed_by": forged,
                "operation_id": "rest-confirm-audit-1"
            }),
        ))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::OK,
        "interactive human confirm must complete the full service chain"
    );
    drop(_kb);

    let (proposal_actor, resulting_revision): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT redline_confirmed_by, resulting_revision_id \
           FROM ai.document_proposal WHERE id = $1",
    )
    .bind(fixture.proposal_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        proposal_actor,
        Some(principal_id),
        "proposal audit actor must be the authenticated principal"
    );
    assert_ne!(
        proposal_actor,
        Some(forged),
        "the body-confirmed_by UUID must never become the audit actor"
    );
    let revision_id = resulting_revision.expect("confirmed red-line must publish a revision");

    let (revision_actor, revision_status): (Option<Uuid>, String) = sqlx::query_as(
        "SELECT redline_confirmed_by, status FROM ai.document_revision WHERE id = $1",
    )
    .bind(revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(revision_actor, Some(principal_id));
    assert_eq!(revision_status, "published");

    let audit_actor: Uuid = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM governance.audit_log \
          WHERE action = 'commit_document_revision' \
            AND target_type = 'document_revision' AND target_id = $1",
    )
    .bind(revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    // Actor 判据 = actor_id（服务层 `AuditActor::principal()` 的 auth_mode 列
    // 按设计为 NULL，Principal UUID 是唯一审计身份）。
    assert_eq!(audit_actor, principal_id);
    assert_ne!(audit_actor, forged);
}

/// TEST-02：REST veto（confirm→veto 全链）的持久化审计 Actor = 认证主体。
#[sqlx::test(migrations = "../../migrations")]
async fn rest_veto_persists_the_authenticated_principal_as_audit_actor(pool: PgPool) {
    let (principal_id, tenant_id) = provision_interactive_usr1(&pool).await;
    let fixture = seed_redline_fixture(&pool, tenant_id, principal_id).await;
    let forged = Uuid::new_v4();
    let token = sign(&[]);

    // 锁内只做 env 写入与两次 HTTP 请求（Git 操作）；一切断言在锁外，
    // 避免毒化共享锁拖垮并行的兄弟用例。
    let _kb = KB_ROOT_LOCK.lock().await;
    set_kb_root_env("rest-veto");
    let confirmed_status = app(pool.clone())
        .oneshot(rest_post(
            Some(&token),
            &format!("/v1/pm/documents/proposals/{}/confirm", fixture.proposal_id),
            json!({
                "project_id": fixture.project_id,
                "confirmed_by": Uuid::new_v4(),
                "operation_id": "rest-veto-chain-confirm"
            }),
        ))
        .await
        .unwrap()
        .status();
    let revision_id: Option<Uuid> = if confirmed_status == StatusCode::OK {
        Some(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT resulting_revision_id FROM ai.document_proposal WHERE id = $1",
            )
            .bind(fixture.proposal_id)
            .fetch_one(&pool)
            .await
            .expect("confirm must have recorded the resulting revision"),
        )
    } else {
        None
    };
    let veto_status = match revision_id {
        Some(revision_id) => app(pool.clone())
            .oneshot(rest_post(
                Some(&token),
                &format!("/v1/pm/documents/revisions/{}/veto", revision_id),
                json!({
                    "project_id": fixture.project_id,
                    "vetoed_by": forged,
                    "reason": "audit actor e2e",
                    "operation_id": "rest-veto-audit-1"
                }),
            ))
            .await
            .unwrap()
            .status(),
        None => StatusCode::INTERNAL_SERVER_ERROR,
    };
    drop(_kb);

    assert_eq!(
        confirmed_status,
        StatusCode::OK,
        "chain prerequisite: confirm must succeed"
    );
    let revision_id = revision_id.expect("confirm must have recorded the resulting revision");
    assert_eq!(
        veto_status,
        StatusCode::OK,
        "interactive human veto must complete the full service chain"
    );

    let revision_status: String =
        sqlx::query_scalar("SELECT status FROM ai.document_revision WHERE id = $1")
            .bind(revision_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        revision_status, "rolled_back",
        "veto must roll the revision back"
    );
    let audit_actor: Uuid = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM governance.audit_log \
          WHERE action = 'veto_document_revision' \
            AND target_type = 'document_revision' AND target_id = $1",
    )
    .bind(revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_actor, principal_id);
    assert_ne!(audit_actor, forged);
}

/// TEST-03：MCP 侧同构覆盖——interactive human JWT 走 /mcp tools/call，
/// `confirmed_by`/`vetoed_by` 参数伪造，落库 Actor 必须是认证主体。
#[sqlx::test(migrations = "../../migrations")]
async fn mcp_confirmation_persists_the_authenticated_principal_as_audit_actor(pool: PgPool) {
    let (principal_id, tenant_id) = provision_interactive_usr1(&pool).await;
    let fixture = seed_redline_fixture(&pool, tenant_id, principal_id).await;
    let forged = Uuid::new_v4();
    let token = sign(&[]);

    // 锁内只做 env 写入与两次 HTTP 请求（Git 操作）；一切断言在锁外。
    let _kb = KB_ROOT_LOCK.lock().await;
    set_kb_root_env("mcp-confirm");
    let confirmed_response = app(pool.clone())
        .oneshot(mcp_tool_call(
            Some(&token),
            "pm_confirm_document_proposal",
            json!({
                "project_id": fixture.project_id,
                "proposal_id": fixture.proposal_id,
                "confirmed_by": forged,
                "operation_id": "mcp-confirm-audit-1"
            }),
        ))
        .await
        .unwrap();
    let confirmed_status = confirmed_response.status();
    let confirmed_body = body_json(confirmed_response).await;
    let revision_id: Option<Uuid> = if confirmed_status == StatusCode::OK {
        Some(
            sqlx::query_scalar::<_, Uuid>(
                "SELECT resulting_revision_id FROM ai.document_proposal WHERE id = $1",
            )
            .bind(fixture.proposal_id)
            .fetch_one(&pool)
            .await
            .expect("MCP confirm must publish a revision"),
        )
    } else {
        None
    };
    let vetoed_body = match revision_id {
        Some(revision_id) => {
            let response = app(pool.clone())
                .oneshot(mcp_tool_call(
                    Some(&token),
                    "pm_veto_document_revision",
                    json!({
                        "project_id": fixture.project_id,
                        "revision_id": revision_id,
                        "vetoed_by": forged,
                        "reason": "audit actor e2e (mcp)",
                        "operation_id": "mcp-veto-audit-1"
                    }),
                ))
                .await
                .unwrap();
            (response.status(), body_json(response).await)
        }
        None => (StatusCode::INTERNAL_SERVER_ERROR, Value::Null),
    };
    drop(_kb);

    assert_eq!(confirmed_status, StatusCode::OK);
    assert_ne!(
        confirmed_body["result"]["isError"],
        json!(true),
        "MCP confirm must not fail: {confirmed_body}"
    );
    let revision_id = revision_id.expect("MCP confirm must publish a revision");

    let (proposal_actor, revision_actor): (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT p.redline_confirmed_by, r.redline_confirmed_by \
           FROM ai.document_proposal p \
           JOIN ai.document_revision r ON r.id = p.resulting_revision_id \
          WHERE p.id = $1",
    )
    .bind(fixture.proposal_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(proposal_actor, Some(principal_id));
    assert_ne!(proposal_actor, Some(forged));
    assert_eq!(revision_actor, Some(principal_id));

    let (veto_status, vetoed_body) = vetoed_body;
    assert_eq!(veto_status, StatusCode::OK);
    assert_ne!(
        vetoed_body["result"]["isError"],
        json!(true),
        "MCP veto must not fail: {vetoed_body}"
    );
    let veto_actor: Uuid = sqlx::query_scalar::<_, Uuid>(
        "SELECT actor_id FROM governance.audit_log \
          WHERE action = 'veto_document_revision' AND target_id = $1",
    )
    .bind(revision_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(veto_actor, principal_id);
    assert_ne!(veto_actor, forged);
}
