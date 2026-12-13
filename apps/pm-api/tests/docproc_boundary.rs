//! Document Processing 读取边界（F3，TEAM-COLLAB-GREENFIELD-002 / DEV-TASK-030）。
//!
//! 原缺陷：Documents / Versions / Jobs / Reports / Artifacts 的列表与详情只校验
//! Tenant——`project_id` 缺省时列表退化为 Tenant-wide，子对象（Version / Job /
//! Artifact）可按猜测 ID 越权读取，compare 的 right artifact 完全未校验。
//!
//! 本文件证明（服务端边界，REST 层）：
//! - 缺省 project 列表 = 调用者授权集（owning Team 项目文档 + 本人无项目文档），
//!   不再 Tenant-wide；
//! - 子对象沿父链（Artifact→Job→Version→Document→Project）授权，ID 猜测一律
//!   404 不泄露存在性；
//! - API Key 机器凭据通道保持 ExplicitGrant（无显式授权行不可见，有则遵循既有
//!   策略）；
//! - 无项目文档（D-01 平台级）仅上传者本人可读。
//!
//! 环境说明：测试进程未配置 file-service（`SERVICE_BOOTSTRAP_FILE`），
//! `docproc_store` 未装配——需要存储的端点（上传 / artifact 详情）在**通过授权
//! 检查后**返回 503（fail-closed 诚实降级）；越权请求在存储解析**之前**被 404，
//! 因此 503/404 的分野本身就是边界检查的断言。

use std::sync::Arc;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::routes::router_with_auth_config_and_feed;
use serde_json::{json, Value};
use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn sign(claims: serde_json::Value) -> String {
    sign_token(PRIVATE_PEM, &claims, Duration::from_secs(300)).expect("token must sign")
}

fn human_token(tid: u64, subject: &str) -> String {
    sign(json!({ "sub": subject, "tid": tid, "purpose": "user_login" }))
}

fn api_key_token(tid: u64, subject: &str) -> String {
    sign(json!({
        "sub": subject, "tid": tid, "purpose": "api_key", "client_id": "key-f3"
    }))
}

fn request(method: &str, uri: String, token: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    if let Some(body) = &body {
        builder = builder.header("content-type", "application/json");
        builder.body(Body::from(body.to_string())).unwrap()
    } else {
        builder.body(Body::empty()).unwrap()
    }
}

async fn call(
    app: axum::Router,
    method: &str,
    uri: String,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let response = app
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

// ── 种子 ─────────────────────────────────────────────────────────────────

struct Actor {
    principal_id: Uuid,
    project_id: Uuid,
}

async fn seed_tenant(pool: &PgPool, tid: u64) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, 'f3 world') RETURNING id",
    )
    .bind(tid.to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 人类主体 + identity 映射 + Team（可选成员行）+ 该 Team 拥有的项目。
async fn seed_actor(pool: &PgPool, tenant_id: Uuid, subject: &str, team_member: bool) -> Actor {
    let principal_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(subject)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, $2, $3)",
    )
    .bind(tenant_id)
    .bind(subject)
    .bind(principal_id)
    .execute(pool)
    .await
    .unwrap();
    let team_id: Uuid =
        sqlx::query_scalar("INSERT INTO core.team (tenant_id, name) VALUES ($1, $2) RETURNING id")
            .bind(tenant_id)
            .bind(format!("f3-team-{subject}"))
            .fetch_one(pool)
            .await
            .unwrap();
    if team_member {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, 'member')",
        )
        .bind(team_id)
        .bind(principal_id)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();
    }
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) VALUES ($1, $2, 'active') RETURNING id",
    )
    .bind(tenant_id)
    .bind(format!("f3-cust-{subject}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, $3, $3, 'planning', $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(format!("F3-{subject}"))
    .bind(team_id)
    .fetch_one(pool)
    .await
    .unwrap();
    Actor {
        principal_id,
        project_id,
    }
}

/// 文档（project 可空）。返回 (document_id, current_version_id)。
async fn seed_document(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Option<Uuid>,
    created_by: Uuid,
    name: &str,
) -> (Uuid, Uuid) {
    let document_id: Uuid = sqlx::query_scalar(
        "INSERT INTO docproc.document \
             (tenant_id, project_id, filename, mime_type, file_extension, created_by) \
         VALUES ($1, $2, $3, 'text/markdown', 'md', $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(name)
    .bind(created_by)
    .fetch_one(pool)
    .await
    .unwrap();
    let version_id: Uuid = sqlx::query_scalar(
        "INSERT INTO docproc.document_version \
             (tenant_id, document_id, version_number, storage_key, file_size, checksum, uploaded_by) \
         VALUES ($1, $2, 1, $3, 32, $4, $5) RETURNING id",
    )
    .bind(tenant_id)
    .bind(document_id)
    .bind(format!("fs-key-{name}"))
    .bind(format!("chk-{name}"))
    .bind(created_by)
    .fetch_one(pool)
    .await
    .unwrap();
    (document_id, version_id)
}

/// 解析任务（parse）。返回 job_id。
async fn seed_job(pool: &PgPool, tenant_id: Uuid, version_id: Uuid, created_by: Uuid) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO docproc.processing_job \
             (tenant_id, document_version_id, processing_type, config_version, config_fingerprint, \
              created_by) \
         VALUES ($1, $2, 'parse', 'v1', $3, $4) RETURNING id",
    )
    .bind(tenant_id)
    .bind(version_id)
    .bind(Uuid::new_v4().to_string())
    .bind(created_by)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 产物。返回 artifact_id。
async fn seed_artifact(pool: &PgPool, tenant_id: Uuid, job_id: Uuid, artifact_type: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO docproc.artifact \
             (tenant_id, processing_job_id, artifact_type, storage_key, mime_type, checksum) \
         VALUES ($1, $2, $3, $4, 'text/markdown', $5) RETURNING id",
    )
    .bind(tenant_id)
    .bind(job_id)
    .bind(artifact_type)
    .bind(format!("fs-out-{artifact_type}-{job_id}"))
    .bind(format!("chk-out-{artifact_type}-{job_id}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

fn app(pool: &PgPool) -> axum::Router {
    router_with_auth_config_and_feed(pool.clone(), jwks(), Default::default(), Default::default())
}

// ── 列表边界 ─────────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn list_documents_without_project_is_scoped_to_authorized_set(pool: PgPool) {
    // 缺省 project_id：人类只看到自己 Team 的项目文档 + 本人上传的无项目文档；
    // 同租户他 Team 的文档不再出现（原缺陷：Tenant-wide）。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (doc_a_project, _) = seed_document(
        &pool,
        tenant,
        Some(a.project_id),
        a.principal_id,
        "doc-a-proj",
    )
    .await;
    let (doc_a_bare, _) = seed_document(&pool, tenant, None, a.principal_id, "doc-a-bare").await;
    let (doc_b_project, _) = seed_document(
        &pool,
        tenant,
        Some(b.project_id),
        b.principal_id,
        "doc-b-proj",
    )
    .await;

    let app = app(&pool);
    let (status, body) = call(
        app.clone(),
        "GET",
        "/v1/document-processing/documents".into(),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = visible_ids(&body);
    assert!(ids.contains(&doc_a_project), "own project doc visible");
    assert!(ids.contains(&doc_a_bare), "own project-less doc visible");
    assert!(
        !ids.contains(&doc_b_project),
        "other-team doc must not leak"
    );

    let (status, body) = call(
        app,
        "GET",
        "/v1/document-processing/documents".into(),
        &human_token(1, "usr-b"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let ids = visible_ids(&body);
    assert!(ids.contains(&doc_b_project), "b sees own project doc");
    assert!(
        !ids.contains(&doc_a_project),
        "a's project doc must not leak"
    );
    assert!(!ids.contains(&doc_a_bare), "a's bare doc must not leak");
}

fn visible_ids(body: &Value) -> Vec<Uuid> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| {
            item["document_id"]
                .as_str()
                .expect("document_id")
                .parse()
                .expect("uuid")
        })
        .collect()
}

#[sqlx::test(migrations = "../../migrations")]
async fn list_documents_with_other_team_project_is_404(pool: PgPool) {
    // 显式他 Team project 过滤：check_project 不可见 → 404。
    let tenant = seed_tenant(&pool, 1).await;
    let _a = seed_actor(&pool, tenant, "usr-a", true).await;
    let b = seed_actor(&pool, tenant, "usr-b", true).await;
    let app = app(&pool);
    let (status, _) = call(
        app,
        "GET",
        format!(
            "/v1/document-processing/documents?project_id={}",
            b.project_id
        ),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn machine_channel_lists_only_explicit_grants(pool: PgPool) {
    // API Key 通道：无显式授权行 → 即使同租户也看不到任何项目文档；
    // 补上 project_member 行 → 遵循既有 ExplicitGrant 策略。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let (doc_a_project, _) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let key_principal: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'usr-key', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.principal_identity (provider, tenant_id, subject, principal_id) \
         VALUES ('lmms', $1, 'usr-key', $2)",
    )
    .bind(tenant)
    .bind(key_principal)
    .execute(&pool)
    .await
    .unwrap();

    let app = app(&pool);
    let (status, body) = call(
        app.clone(),
        "GET",
        "/v1/document-processing/documents".into(),
        &api_key_token(1, "usr-key"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        visible_ids(&body).is_empty(),
        "machine channel without explicit grant must see nothing"
    );

    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(a.project_id)
    .bind(key_principal)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();

    let (status, body) = call(
        app,
        "GET",
        "/v1/document-processing/documents".into(),
        &api_key_token(1, "usr-key"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        visible_ids(&body),
        vec![doc_a_project],
        "explicit grant follows existing policy"
    );
}

// ── 子对象父链边界 ────────────────────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn versions_of_other_team_document_are_404(pool: PgPool) {
    // Version 是 Document 子对象：父文档不可见 → 404（防猜测 document_id）。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (doc_a, _) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let _ = b;
    let app = app(&pool);
    let (status, _) = call(
        app,
        "GET",
        format!("/v1/document-processing/documents/{doc_a}/versions"),
        &human_token(1, "usr-b"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_less_document_readable_only_by_uploader(pool: PgPool) {
    // D-01 平台级（无项目）文档：仅上传者可读子对象；同租户他 Team 成员 404。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let _b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (doc_a_bare, _) = seed_document(&pool, tenant, None, a.principal_id, "doc-bare").await;
    let app = app(&pool);
    let (status, _) = call(
        app.clone(),
        "GET",
        format!("/v1/document-processing/documents/{doc_a_bare}/versions"),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "uploader keeps access");
    let (status, _) = call(
        app,
        "GET",
        format!("/v1/document-processing/documents/{doc_a_bare}/versions"),
        &human_token(1, "usr-b"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn job_and_report_of_other_team_document_are_404(pool: PgPool) {
    // Job 详情与报告走父链授权（Job→Version→Document→Project）。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let _b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (_, version_a) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let job = seed_job(&pool, tenant, version_a, a.principal_id).await;
    let app = app(&pool);
    let token_b = human_token(1, "usr-b");

    for uri in [
        format!("/v1/document-processing/jobs/{job}"),
        format!("/v1/document-processing/jobs/{job}/report"),
    ] {
        let (status, _) = call(app.clone(), "GET", uri.clone(), &token_b, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "job path {uri}");
    }
    let (status, _) = call(
        app,
        "GET",
        format!("/v1/document-processing/jobs/{job}/report"),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "owning-team member sees report");
}

#[sqlx::test(migrations = "../../migrations")]
async fn create_job_on_other_team_document_is_404(pool: PgPool) {
    // 建任务入口同一文档边界：他 Team 文档不可建 Job。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (doc_b, _) =
        seed_document(&pool, tenant, Some(b.project_id), b.principal_id, "doc-b").await;
    let _ = a;
    let app = app(&pool);
    let (status, _) = call(
        app,
        "POST",
        format!("/v1/document-processing/documents/{doc_b}/process"),
        &human_token(1, "usr-a"),
        Some(json!({ "target_format": "markdown" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = "../../migrations")]
async fn artifact_detail_requires_parent_visibility(pool: PgPool) {
    // Artifact 详情（含下载 presign 入口）：越权 → 404（先于存储解析）；
    // 授权通过后因测试环境未配置 file-service 而诚实 503（fail-closed）。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let _b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (_, version_a) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let job = seed_job(&pool, tenant, version_a, a.principal_id).await;
    let artifact = seed_artifact(&pool, tenant, job, "markdown").await;
    let app = app(&pool);
    let token_b = human_token(1, "usr-b");

    let (status, _) = call(
        app.clone(),
        "GET",
        format!("/v1/document-processing/artifacts/{artifact}"),
        &token_b,
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "guessing artifact id must 404"
    );

    let (status, _) = call(
        app,
        "GET",
        format!("/v1/document-processing/artifacts/{artifact}"),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "authorized caller passes the boundary and hits honest storage degradation"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn compare_rejects_foreign_right_artifact(pool: PgPool) {
    // compare 的 right artifact 原先完全未校验——现在两个产物都必须在授权集内。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (_, version_a) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let (_, version_b) =
        seed_document(&pool, tenant, Some(b.project_id), b.principal_id, "doc-b").await;
    let job_a = seed_job(&pool, tenant, version_a, a.principal_id).await;
    let job_b = seed_job(&pool, tenant, version_b, b.principal_id).await;
    let left = seed_artifact(&pool, tenant, job_a, "markdown").await;
    let foreign_right = seed_artifact(&pool, tenant, job_b, "markdown").await;
    let app = app(&pool);
    let token_a = human_token(1, "usr-a");

    let (status, _) = call(
        app.clone(),
        "POST",
        "/v1/document-processing/compare".into(),
        &token_a,
        Some(json!({
            "left_artifact_id": left.to_string(),
            "right_artifact_id": foreign_right.to_string()
        })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "foreign right artifact must 404"
    );

    // 正向对照：left+right 都是本 Team 产物 → 通过边界（后续语义行为不受本
    // 任务影响；compare 任务创建本身不依赖存储）。
    let own_right = seed_artifact(&pool, tenant, job_a, "extracted_text").await;
    let (status, _) = call(
        app,
        "POST",
        "/v1/document-processing/compare".into(),
        &token_a,
        Some(json!({
            "left_artifact_id": left.to_string(),
            "right_artifact_id": own_right.to_string()
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "own artifacts pass the boundary");
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancel_and_retry_require_parent_visibility(pool: PgPool) {
    // Job 写操作（取消/重试）同一父链授权：他 Team 成员 404，owning 成员放行。
    let tenant = seed_tenant(&pool, 1).await;
    let a = seed_actor(&pool, tenant, "usr-a", true).await;
    let _b = seed_actor(&pool, tenant, "usr-b", true).await;
    let (_, version_a) =
        seed_document(&pool, tenant, Some(a.project_id), a.principal_id, "doc-a").await;
    let job = seed_job(&pool, tenant, version_a, a.principal_id).await;
    let app = app(&pool);
    let token_b = human_token(1, "usr-b");

    let (status, _) = call(
        app.clone(),
        "POST",
        format!("/v1/document-processing/jobs/{job}/cancel"),
        &token_b,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-team cancel must 404");
    let (status, _) = call(
        app.clone(),
        "POST",
        format!("/v1/document-processing/jobs/{job}/retry"),
        &token_b,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "cross-team retry must 404");

    let (status, _) = call(
        app,
        "POST",
        format!("/v1/document-processing/jobs/{job}/cancel"),
        &human_token(1, "usr-a"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "owning-team member can cancel");
}

#[sqlx::test(migrations = "../../migrations")]
async fn explicit_grant_cannot_access_deleted_project_document_chain(pool: PgPool) {
    // A surviving Project Member row is not sufficient after Project soft deletion.
    // Exercise the same principal through the API-key channel (ExplicitGrant).
    let tenant = seed_tenant(&pool, 1).await;
    let actor = seed_actor(&pool, tenant, "usr-deleted-grant", true).await;
    let (document_id, version_id) = seed_document(
        &pool,
        tenant,
        Some(actor.project_id),
        actor.principal_id,
        "deleted-project-document",
    )
    .await;
    let job_id = seed_job(&pool, tenant, version_id, actor.principal_id).await;
    let artifact_id = seed_artifact(&pool, tenant, job_id, "markdown").await;

    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(actor.project_id)
    .bind(actor.principal_id)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();

    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE id = $1 AND tenant_id = $2")
        .bind(actor.project_id)
        .bind(tenant)
        .execute(&pool)
        .await
        .unwrap();

    let token = api_key_token(1, "usr-deleted-grant");
    let app = app(&pool);

    // The unfiltered list uses the same shared predicate and must omit the document.
    let (status, body) = call(
        app.clone(),
        "GET",
        "/v1/document-processing/documents".into(),
        &token,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        visible_ids(&body).is_empty(),
        "deleted Project documents must be absent even when an explicit grant row survives"
    );

    let job_count_before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM docproc.processing_job WHERE tenant_id = $1")
            .bind(tenant)
            .fetch_one(&pool)
            .await
            .unwrap();
    let job_status_before: String =
        sqlx::query_scalar("SELECT status FROM docproc.processing_job WHERE id = $1")
            .bind(job_id)
            .fetch_one(&pool)
            .await
            .unwrap();

    let denied = [
        (
            "GET",
            format!("/v1/document-processing/documents/{document_id}/versions"),
            None,
        ),
        (
            "POST",
            format!("/v1/document-processing/documents/{document_id}/process"),
            Some(json!({ "target_format": "markdown" })),
        ),
        (
            "GET",
            format!("/v1/document-processing/jobs/{job_id}"),
            None,
        ),
        (
            "GET",
            format!("/v1/document-processing/jobs/{job_id}/report"),
            None,
        ),
        (
            "POST",
            format!("/v1/document-processing/jobs/{job_id}/cancel"),
            None,
        ),
        (
            "POST",
            format!("/v1/document-processing/jobs/{job_id}/retry"),
            None,
        ),
        (
            "GET",
            format!("/v1/document-processing/artifacts/{artifact_id}"),
            None,
        ),
        (
            "POST",
            "/v1/document-processing/compare".into(),
            Some(json!({
                "left_artifact_id": artifact_id,
                "right_artifact_id": artifact_id
            })),
        ),
        (
            "POST",
            "/v1/document-processing/export".into(),
            Some(json!({ "artifact_id": artifact_id, "target_format": "html" })),
        ),
    ];

    for (method, uri, body) in denied {
        let (status, response) = call(app.clone(), method, uri.clone(), &token, body).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "{method} {uri} must hide deleted Project resources; response={response}"
        );
    }

    let job_count_after: i64 =
        sqlx::query_scalar("SELECT count(*) FROM docproc.processing_job WHERE tenant_id = $1")
            .bind(tenant)
            .fetch_one(&pool)
            .await
            .unwrap();
    let job_status_after: String =
        sqlx::query_scalar("SELECT status FROM docproc.processing_job WHERE id = $1")
            .bind(job_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        job_count_after, job_count_before,
        "denied writes must not create jobs"
    );
    assert_eq!(
        job_status_after, job_status_before,
        "denied cancel/retry must not mutate the existing job"
    );
}
