//! AUTH-01：知识提案 REST 面的审计主体归因契约。
//!
//! 核心断言：`ai.document_proposal.created_by`（以及红线 confirm 的
//! `redline_confirmed_by`）唯一来源是 JWT 验签后由 `core.principal_identity`
//! 解析出的 `AuthedPrincipal.principal_id`；请求体携带的同名字段一律被忽略
//! （serde 默认忽略未知字段，旧客户端兼容不破坏）。未认证 / 伪造签名 /
//! 未激活主体全部 fail-closed，且不留任何提案行。
//!
//! JWT 基建（tests/keys RSA 对 + `sign_token` + `JWKSCache::from_pem`）与
//! `auth.rs` 相同；种子沿 `valid_token_reaches_the_real_route` 的
//! `(provider, tid, subject)` → principal 映射模式。提案正文契约
//! （frontmatter `source_events` + 标题结构）与 `knowledge_v2.rs` 一致。
//! Handler 经 `KnowledgeRoot::from_env()` 读知识根，所以每个用例先
//! `common::ensure_knowledge_env()`（进程级一次性临时目录）。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use axum::Router;
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::routes::router_with_auth;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_domain::SYSTEM_TENANT;
use serde_json::{json, Value};
use sqlx::PgPool;
use tokio::sync::Mutex;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

/// 进程内串行化触碰共享知识根的提交（`ensure_knowledge_env` 的根是本测试
/// 进程唯一的 Git 仓，并发 commit 会撞 `index.lock`）。用例级 project 锁
/// （write coordinator）挡不住不同 project 对同一 Git 仓的并行写。
static GIT_LOCK: Mutex<()> = Mutex::const_new(());

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn sign(claims: Value, ttl: Duration) -> String {
    sign_token(PRIVATE_PEM, &claims, ttl).expect("test token must sign")
}

/// 项目 + （lmms, tid=1, subject=human_id）→ human principal 的身份映射，
/// 复刻 token-service 登录链在库内的落点。返回 (project_id, human_id)。
async fn seeded_project(pool: &PgPool, code: &str) -> (Uuid, Uuid) {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("{code} project"),
            tenant_id: SYSTEM_TENANT,
        },
    )
    .await
    .unwrap();
    sqlx::query("UPDATE core.tenant SET provider = 'lmms', external_key = '1' WHERE id = $1")
        .bind(SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity \
             (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3)",
    )
    .bind(SYSTEM_TENANT)
    .bind(boot.human_id.to_string())
    .bind(boot.human_id)
    .execute(pool)
    .await
    .unwrap();
    (boot.project_id, boot.human_id)
}

fn token_for(human_id: Uuid) -> String {
    sign(
        json!({
            "sub": human_id.to_string(),
            "tid": 1,
            "username": "alice",
            "roles": ["member"],
            "permissions": [],
        }),
        Duration::from_secs(300),
    )
}

/// 与 `knowledge_v2.rs` 的 `markdown` 同构：frontmatter `source_events` +
/// 标题结构，能过质量门。
fn proposal_body(project_id: Uuid) -> Value {
    json!({
        "project_id": project_id,
        "doc_key": format!("req-auth01-{}", Uuid::new_v4().simple()),
        "doc_type": "requirement",
        "markdown": format!(
            "---\nsource_events:\n  - EVT-{}\n---\n\n# 需求A\n\n## 正文\n\nAUTH-01 归因契约正文。\n",
            Uuid::new_v4().simple()
        ),
        "change_summary": "AUTH-01 归因契约",
        "source_event_id": Uuid::new_v4(),
        "operation_id": format!("auth01-{}", Uuid::new_v4()),
    })
}

async fn post_json(
    app: Router,
    uri: &str,
    token: Option<&str>,
    body: Value,
) -> (StatusCode, Value) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let response = app
        .oneshot(builder.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, body)
}

async fn proposal_created_by(pool: &PgPool, project_id: Uuid, doc_key: &str) -> Option<Uuid> {
    sqlx::query_scalar(
        "SELECT created_by FROM ai.document_proposal WHERE project_id = $1 AND doc_key = $2",
    )
    .bind(project_id)
    .bind(doc_key)
    .fetch_optional(pool)
    .await
    .unwrap()
}

async fn proposal_count(pool: &PgPool, project_id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ai.document_proposal WHERE project_id = $1")
        .bind(project_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// T1 — 正常身份归因：不带 created_by 的合法 JWT 提案，落库创建者 =
/// JWT 主体解析出的 principal_id。
#[sqlx::test(migrations = "../../migrations")]
async fn t1_proposal_creator_is_the_jwt_principal(pool: PgPool) {
    common::ensure_knowledge_env();
    let (project_id, human_id) = seeded_project(&pool, "AUTH01-T1").await;
    let app = router_with_auth(pool.clone(), test_jwks());
    let body = proposal_body(project_id);
    let doc_key = body["doc_key"].as_str().unwrap().to_string();

    let _git = GIT_LOCK.lock().await;
    let (status, outcome) = post_json(
        app,
        "/v1/pm/documents/proposals",
        Some(&token_for(human_id)),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "outcome: {outcome}");
    assert_eq!(outcome["outcome"], json!("committed"), "outcome: {outcome}");

    let created_by = proposal_created_by(&pool, project_id, &doc_key)
        .await
        .expect("proposal row must exist");
    assert_eq!(created_by, human_id, "creator must be the JWT principal");
}

/// T2 — 伪造身份攻击：请求体携带他人的 created_by 被忽略，落库创建者仍是
/// JWT 主体（旧客户端兼容：未知字段不拒绝，只是不生效）。
#[sqlx::test(migrations = "../../migrations")]
async fn t2_forged_created_by_is_ignored(pool: PgPool) {
    common::ensure_knowledge_env();
    let (project_id, human_id) = seeded_project(&pool, "AUTH01-T2").await;
    let app = router_with_auth(pool.clone(), test_jwks());
    let forged = Uuid::new_v4();
    let mut body = proposal_body(project_id);
    body["created_by"] = json!(forged);
    let doc_key = body["doc_key"].as_str().unwrap().to_string();

    let _git = GIT_LOCK.lock().await;
    let (status, outcome) = post_json(
        app.clone(),
        "/v1/pm/documents/proposals",
        Some(&token_for(human_id)),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "outcome: {outcome}");

    let created_by = proposal_created_by(&pool, project_id, &doc_key)
        .await
        .expect("proposal row must exist");
    assert_eq!(created_by, human_id, "forged created_by must be ignored");
    assert_ne!(created_by, forged);
}

/// T3 — 未认证请求：无 token 一律 401，不产生提案行。
#[sqlx::test(migrations = "../../migrations")]
async fn t3_unauthenticated_request_is_rejected(pool: PgPool) {
    let (project_id, _human_id) = seeded_project(&pool, "AUTH01-T3").await;
    let app = router_with_auth(pool.clone(), test_jwks());

    let (status, body) = post_json(
        app.clone(),
        "/v1/pm/documents/proposals",
        None,
        proposal_body(project_id),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], json!("IAM_AUTH_1005"));
    assert_eq!(
        proposal_count(&pool, project_id).await,
        0,
        "no proposal row may exist"
    );
}

/// T4 — 无效签名 / 未激活主体：fail-closed（401 / 403），不产生提案行。
#[sqlx::test(migrations = "../../migrations")]
async fn t4_invalid_token_and_inactive_principal_are_rejected(pool: PgPool) {
    common::ensure_knowledge_env();
    let (project_id, human_id) = seeded_project(&pool, "AUTH01-T4").await;
    let app = router_with_auth(pool.clone(), test_jwks());

    // 4a：签名不受信（garbage token）→ 401。
    let (status, body) = post_json(
        app.clone(),
        "/v1/pm/documents/proposals",
        Some("not-a-jwt"),
        proposal_body(project_id),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body["code"], json!("IAM_AUTH_1004"));

    // 4b：签名合法但身份三元组从未见过 → provision 为未激活 → 403。
    let ghost = sign(
        json!({ "sub": "usr-ghost", "tid": 1, "username": "ghost" }),
        Duration::from_secs(300),
    );
    let (status, body) = post_json(
        app.clone(),
        "/v1/pm/documents/proposals",
        Some(&ghost),
        proposal_body(project_id),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "body: {body}");
    assert_eq!(body["code"], json!("IAM_PERM_3002"));

    // 合法主体此时提交仍成功，证明拒绝的是主体状态而非端点本身；
    // 全程 count==1 同时证明 4a/4b 都没有留下提案行。
    let _git = GIT_LOCK.lock().await;
    let (status, outcome) = post_json(
        app,
        "/v1/pm/documents/proposals",
        Some(&token_for(human_id)),
        proposal_body(project_id),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "outcome: {outcome}");
    assert_eq!(proposal_count(&pool, project_id).await, 1);
}

/// 治理面回归 — 红线 confirm 的确认人同样取 JWT 主体：携带伪造
/// confirmed_by 的确认请求，落库 `redline_confirmed_by` 仍是 JWT 主体。
#[sqlx::test(migrations = "../../migrations")]
async fn redline_confirm_records_the_jwt_principal(pool: PgPool) {
    common::ensure_knowledge_env();
    let (project_id, human_id) = seeded_project(&pool, "AUTH01-T6").await;
    let app = router_with_auth(pool.clone(), test_jwks());

    let mut body = proposal_body(project_id);
    body["redline_kind"] = json!("external_commitment");
    let _git = GIT_LOCK.lock().await;
    let (status, outcome) = post_json(
        app.clone(),
        "/v1/pm/documents/proposals",
        Some(&token_for(human_id)),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "outcome: {outcome}");
    assert_eq!(outcome["outcome"], json!("redline_pending"));
    let proposal_id = outcome["proposal_id"].as_str().unwrap();
    let forged = Uuid::new_v4();

    let (status, confirmed) = post_json(
        app,
        &format!("/v1/pm/documents/proposals/{proposal_id}/confirm"),
        Some(&token_for(human_id)),
        json!({
            "project_id": project_id,
            "confirmed_by": forged,
            "operation_id": format!("auth01-confirm-{}", Uuid::new_v4()),
        }),
    )
    .await;
    drop(_git);
    assert_eq!(status, StatusCode::OK, "outcome: {confirmed}");
    let revision_id = confirmed["revision_id"].as_str().unwrap();
    let confirmed_by: Uuid =
        sqlx::query_scalar("SELECT redline_confirmed_by FROM ai.document_revision WHERE id = $1")
            .bind(Uuid::parse_str(revision_id).unwrap())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        confirmed_by, human_id,
        "confirmation must be attributed to the JWT principal"
    );
}
