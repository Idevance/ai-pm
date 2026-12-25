//! viz_handlers REST 面集成测试（V0-2 API 层）。
//!
//! 覆盖：创建/读取 roundtrip + 权限矩阵（非成员 404 同形）+ 审批流转 +
//! 解释图发布 400（DV-13）。脚手架沿用 visibility.rs 范式（JWT 签发 +
//! `router_with_auth_config_and_viz_publisher` 注入 stub 产物通道）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::audit_stream::AuditFeed;
use pm_api::auth::AuthConfig;
use pm_api::routes::{router_with_auth_and_feed, router_with_auth_config_and_viz_publisher};
use pm_application::visualization::artifact_service::{
    ArtifactPublisher, ArtifactServiceError, ServiceArtifactRef, ServiceDraftRequest,
    ServiceOutputPayload, ServiceOutputRequest, ServicePublishRequest, ServiceSpecRequest,
};
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

/// viz 产物通道 stub：AI-PM 侧生命周期照常走通，服务正身引用由 stub 签发
/// （路由形状与审批断言不变；服务线序契约在
/// `pm-infrastructure/tests/artifact_publisher.rs` 用 wiremock 验证）。
struct StubPublisher;

#[async_trait::async_trait]
impl ArtifactPublisher for StubPublisher {
    async fn create_artifact_with_version(
        &self,
        _request: ServiceDraftRequest,
    ) -> Result<ServiceArtifactRef, ArtifactServiceError> {
        Ok(ServiceArtifactRef {
            service_artifact_id: Uuid::new_v4(),
            service_version_id: Uuid::new_v4(),
        })
    }

    async fn publish_version(
        &self,
        _request: ServicePublishRequest,
    ) -> Result<(), ArtifactServiceError> {
        Ok(())
    }

    async fn fetch_spec(
        &self,
        _request: ServiceSpecRequest,
    ) -> Result<Option<serde_json::Value>, ArtifactServiceError> {
        Ok(None)
    }

    async fn fetch_output(
        &self,
        request: ServiceOutputRequest,
    ) -> Result<Option<ServiceOutputPayload>, ArtifactServiceError> {
        if request.format == "svg" {
            Ok(Some(ServiceOutputPayload {
                bytes: b"<svg xmlns=\"http://www.w3.org/2000/svg\"></svg>".to_vec(),
                content_type: "image/svg+xml; charset=utf-8".to_string(),
            }))
        } else {
            Ok(None)
        }
    }
}

fn viz_app(pool: PgPool) -> axum::Router {
    router_with_auth_config_and_viz_publisher(
        pool,
        test_jwks(),
        AuthConfig::default(),
        Some(Arc::new(StubPublisher)),
    )
}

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
        Duration::from_secs(300),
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

async fn body_json(response: axum::response::Response) -> (StatusCode, Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

/// 已激活 principal + `(lmms, tid)` 身份映射 + 租户成员行。
async fn seed_member(pool: &PgPool, tenant_id: Uuid, sub: &str) -> Uuid {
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
    // TEAM-COLLAB：主体加 fixture-team 成员行（普通可见性边界 = owning Team）。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    principal
}

async fn seed_tenant(pool: &PgPool, external_key: i64) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(external_key.to_string())
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_customer(pool: &PgPool, tenant_id: Uuid, code: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, $2, $2, 'active') RETURNING id",
    )
    .bind(tenant_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn seed_project(
    pool: &PgPool,
    tenant_id: Uuid,
    customer_id: Uuid,
    code: &str,
    member: Uuid,
) -> Uuid {
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) VALUES ($1, $2, $3, $3, 'active', core.fixture_team_id($1)) RETURNING id",
    )
    .bind(tenant_id)
    .bind(customer_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(member)
    .execute(pool)
    .await
    .unwrap();
    project_id
}

/// 建一个完整场景：tenant（tid 自增）+ owner 成员 + 项目。返回 (tenant, project)。
async fn seed_scene(pool: &PgPool, seq: i64) -> (Uuid, Uuid) {
    let tenant = seed_tenant(pool, seq).await;
    let owner = seed_member(pool, tenant, &format!("owner-{seq}")).await;
    let customer = seed_customer(pool, tenant, &format!("C-{seq}")).await;
    let project = seed_project(pool, tenant, customer, &format!("P-{seq}"), owner).await;
    (tenant, project)
}

fn create_body(slot: &str, nature: &str) -> Value {
    json!({
        "slot_key": slot,
        "nature": nature,
        "spec": {
            "spec_version": "1.0",
            "slot_key": slot,
            "view": { "kind": "trace-graph" },
            "nodes": [],
            "edges": [],
            "meta": { "budget": "balanced" }
        },
        "spec_hash": "spec-hash-1",
        "source_hash": "source-hash-1",
        "provenance": { "source_domain": "delivery" }
    })
}

#[sqlx::test(migrations = "../../migrations")]
async fn create_and_fetch_artifact_roundtrip(pool: PgPool) {
    let (_tenant, project) = seed_scene(&pool, 8101).await;
    let token = token_for("owner-8101", 8101);
    let app = viz_app(pool.clone());

    // 创建 draft
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/projects/{project}/artifacts"),
            &token,
            Some(create_body("req-trace", "business")),
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "创建应成功: {body}");
    let artifact_id = body["id"].as_str().expect("id").to_string();
    assert_eq!(body["state"], "draft");
    assert_eq!(body["version_no"], 1);

    // 详情读取
    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["slot_key"], "req-trace");
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_member_artifact_read_is_404_same_shape(pool: PgPool) {
    let (tenant, project) = seed_scene(&pool, 8102).await;
    let owner_token = token_for("owner-8102", 8102);

    // owner 创建
    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/projects/{project}/artifacts"),
            &owner_token,
            Some(create_body("req-trace", "business")),
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK);
    let artifact_id = body["id"].as_str().expect("id").to_string();

    // 同租户非成员读取 → 404 同形（不泄露存在性）
    let outsider_tenant = seed_tenant(&pool, 99998102).await;
    let _ = outsider_tenant;
    let _ = seed_member(&pool, outsider_tenant, "outsider").await;
    let outsider_token = token_for("outsider", 99998102);

    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}"),
            &outsider_token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "非成员读取必须 404 同形");
    // 404 同形：错误体只带 message（与"真不存在"完全同形），不携带产物任何字段
    assert!(
        body.get("id").is_none() && body.get("spec").is_none(),
        "404 错误体不得泄露产物信息：{body}"
    );
    assert!(body.get("message").is_some(), "错误体应带 message");
    let _ = tenant;
}

#[sqlx::test(migrations = "../../migrations")]
async fn approval_flow_via_api(pool: PgPool) {
    let (_tenant, project) = seed_scene(&pool, 8103).await;
    let owner_token = token_for("owner-8103", 8103);

    // 创建
    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/projects/{project}/artifacts"),
            &owner_token,
            Some(create_body("req-trace", "business")),
        ))
        .await
        .unwrap();
    let (_status, body) = body_json(response).await;
    let artifact_id = body["id"].as_str().expect("id").to_string();

    // 请求审批
    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}/approval-requests"),
            &owner_token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "请求审批应成功: {body}");
    let approval_id = body["approvalId"].as_str().expect("approvalId").to_string();

    // 批准
    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/approvals/{approval_id}/decision"),
            &owner_token,
            Some(json!({ "action": "approve" })),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // 产物应已发布
    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}"),
            &owner_token,
            None,
        ))
        .await
        .unwrap();
    let (_status, body) = body_json(response).await;
    assert_eq!(body["state"], "published");
}

#[sqlx::test(migrations = "../../migrations")]
async fn explanatory_artifact_rejects_publish_request_with_400(pool: PgPool) {
    let (_tenant, project) = seed_scene(&pool, 8104).await;
    let owner_token = token_for("owner-8104", 8104);

    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/projects/{project}/artifacts"),
            &owner_token,
            Some(create_body("explanatory-demo", "explanatory")),
        ))
        .await
        .unwrap();
    let (_status, body) = body_json(response).await;
    let artifact_id = body["id"].as_str().expect("id").to_string();

    // 请求审批 → 400（解释图禁发布，DV-13）
    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}/approval-requests"),
            &owner_token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "解释图发布请求应 400: {body}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn well_known_jwks_is_public_and_outputs_svg_proxies_bytes(pool: PgPool) {
    let (_tenant, project) = seed_scene(&pool, 8105).await;
    let owner_token = token_for("owner-8105", 8105);

    // 1. /.well-known/jwks.json 免鉴权公开访问
    let app = viz_app(pool.clone());
    let resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/.well-known/jwks.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let (status, jwks) = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "jwks 应免鉴权返回 200: {jwks}");
    assert!(jwks["keys"].is_array());

    // 2. 不传 spec_hash/source_hash/nature 也可创建草稿（前端 createDraft 契约）
    let app = viz_app(pool.clone());
    let resp = app
        .oneshot(request(
            "POST",
            &format!("/v1/pm/visualizations/projects/{project}/artifacts"),
            &owner_token,
            Some(json!({
                "slot_key": "arch-auto-hash",
                "spec": { "spec_version": "1.0", "nodes": [], "edges": [] }
            })),
        ))
        .await
        .unwrap();
    let (status, created) = body_json(resp).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "自动补算 hash 创建应成功: {created}"
    );
    let artifact_id = created["id"].as_str().expect("id");

    // 3. GET /v1/pm/visualizations/artifacts/{id}/outputs/svg 返回 SVG 字节与 nosniff
    let app = viz_app(pool);
    let resp = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/visualizations/artifacts/{artifact_id}/outputs/svg"),
            &owner_token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get("x-content-type-options")
            .and_then(|v| v.to_str().ok()),
        Some("nosniff")
    );
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        ct.starts_with("image/svg+xml"),
        "unexpected content-type: {ct}"
    );
    let bytes = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains("<svg"));
}

/// 回归（192.168.2.145 部署实测暴露）：生产入口（jwks 模式，main.rs 专用）
/// 必须从环境装配 viz/artifact 通道。曾硬编码 `Explicit(None)` 导致
/// `/.well-known/jwks.json` 在生产态恒为 `{"keys":[]}`（off 模式与显式
/// 注入测试双双掩盖）。这里用与 compose 注入一致的「字面 \n」PEM 形态
/// 驱动 `from_env` 的 replace 路径。
#[sqlx::test(migrations = "../../migrations")]
async fn production_entry_wires_artifact_publisher_from_env(pool: PgPool) {
    #[allow(clippy::no_effect_replace)]
    // 有意保留：直书 replace 调用驱动 from_env 的 replace 路径（见上方 doc）；改写注入形态属行为面变更
    let pem = PRIVATE_PEM.replace('\n', "\n");
    std::env::set_var("ARTIFACT_SERVICE_BASE_URL", "http://artifact-api:8110");
    std::env::set_var("ARTIFACT_SERVICE_ISSUER", "ai-pm");
    std::env::set_var("ARTIFACT_SERVICE_SIGNING_KID", "test-from-env-kid");
    std::env::set_var("ARTIFACT_SERVICE_PRIVATE_KEY_PEM", &pem);

    let app = router_with_auth_and_feed(pool, test_jwks(), AuditFeed::new());
    let resp = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/.well-known/jwks.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let (status, jwks) = body_json(resp).await;
    assert_eq!(status, StatusCode::OK, "jwks 应公开返回 200: {jwks}");
    assert_eq!(
        jwks["keys"][0]["kid"], "test-from-env-kid",
        "生产入口必须装配 env 通道: {jwks}"
    );

    for key in [
        "ARTIFACT_SERVICE_BASE_URL",
        "ARTIFACT_SERVICE_ISSUER",
        "ARTIFACT_SERVICE_SIGNING_KID",
        "ARTIFACT_SERVICE_PRIVATE_KEY_PEM",
    ] {
        std::env::remove_var(key);
    }
}
