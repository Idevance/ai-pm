//! 产品级 Visualizations REST 面集成测试（DEV-TASK-183 Phase B）。
//!
//! 覆盖：Product membership 授权 + 非成员/跨产品/跨租户 404 同形 +
//! 内置服务调用图回退 + 产品级已存快照读取（viz.product_artifact）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config_and_viz_publisher;
use serde_json::{json, Value};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use uuid::Uuid;

const PRIVATE_PEM: &str = include_str!("keys/private.pem");
const PUBLIC_PEM: &str = include_str!("keys/public.pem");

fn test_jwks() -> Arc<JWKSCache> {
    Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("test public key must parse"))
}

fn viz_app(pool: PgPool) -> axum::Router {
    router_with_auth_config_and_viz_publisher(pool, test_jwks(), AuthConfig::default(), None)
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

async fn seed_product(pool: &PgPool, tenant_id: Uuid, owner: Uuid, name: &str) -> Uuid {
    let key = format!(
        "P-{}",
        Uuid::new_v4().simple().to_string()[..8].to_uppercase()
    );
    let product_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (team_id, tenant_id, key, name) \
         VALUES (core.fixture_team_id($1), $1, $2, $3) RETURNING id",
    )
    .bind(tenant_id)
    .bind(key)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(product_id)
    .bind(owner)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_reads_builtin_service_call_graph(pool: PgPool) {
    let tenant = seed_tenant(&pool, 9901001).await;
    let owner = seed_member(&pool, tenant, "owner-9901001").await;
    let product = seed_product(&pool, tenant, owner, "Product One").await;
    let token = token_for("owner-9901001", 9901001);

    let app = viz_app(pool.clone());
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product}/visualizations/service-call-graph"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK, "产品成员读取应成功: {body}");
    assert_eq!(body["source"], "builtin");
    assert_eq!(body["slot_key"], "service-call-graph");
    assert_eq!(body["spec"]["view"]["kind"], "service-call-graph");

    let nodes = body["spec"]["nodes"].as_array().expect("nodes");
    assert!(nodes.iter().any(|n| n["id"] == "ai-pm"));
    assert!(nodes.iter().any(|n| n["id"] == "artifact-service"));
    let edges = body["spec"]["edges"].as_array().expect("edges");
    let edge = edges
        .iter()
        .find(|e| e["id"] == "ai-pm->artifact-service")
        .expect("ai-pm->artifact-service edge");
    assert_eq!(edge["relation"], "calls");
    assert_eq!(edge["metadata"]["protocol"], "HTTP");
    assert_eq!(edge["metadata"]["mode"], "sync");
    assert_eq!(edge["metadata"]["auth"], "service-jwt");
    assert_eq!(edge["metadata"]["status"], "active");

    // 未存产品级快照时 slots 为空；不伪造示例数据。
    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product}/visualizations/slots"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["items"].as_array().expect("items").len(), 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_artifact_is_product_scoped_and_404_for_other_products(pool: PgPool) {
    let tenant = seed_tenant(&pool, 9901002).await;
    let owner = seed_member(&pool, tenant, "owner-9901002").await;
    let product_a = seed_product(&pool, tenant, owner, "Product A").await;
    let product_b = seed_product(&pool, tenant, owner, "Product B").await;
    let token = token_for("owner-9901002", 9901002);

    let stored_spec = json!({
        "spec_version": "1.0",
        "slot_key": "service-call-graph",
        "view": { "kind": "service-call-graph", "focus": ["ai-pm"], "lenses": [] },
        "nodes": [
            { "id": "ai-pm", "label": "AI-PM", "kind": "service" },
            { "id": "artifact-service", "label": "Artifact Service", "kind": "service" }
        ],
        "edges": [{
            "id": "e1",
            "from": "ai-pm",
            "to": "artifact-service",
            "relation": "calls",
            "metadata": { "protocol": "HTTP", "mode": "sync" }
        }],
        "meta": { "budget": "balanced" }
    });
    let artifact_id: Uuid = sqlx::query_scalar(
        "INSERT INTO viz.product_artifact \
            (tenant_id, product_id, slot_key, version_no, state, nature, spec, spec_hash, source_hash, created_by) \
         VALUES ($1, $2, 'service-call-graph', 1, 'published', 'business', $3, 'spec-hash', 'source-hash', $4) \
         RETURNING id",
    )
    .bind(tenant)
    .bind(product_a)
    .bind(stored_spec)
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();

    let app = viz_app(pool);
    let response = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product_a}/visualizations/service-call-graph"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["source"], "product_artifact");
    assert_eq!(body["id"], artifact_id.to_string());
    assert_eq!(body["spec"]["edges"][0]["metadata"]["protocol"], "HTTP");

    let response = app
        .clone()
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product_a}/visualizations/artifacts/{artifact_id}"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["product_id"], product_a.to_string());

    // 同一成员通过产品 B 读取产品 A 的 artifact：跨产品 → 404 同形
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product_b}/visualizations/artifacts/{artifact_id}"),
            &token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.get("spec").is_none(), "404 不得泄露产物: {body}");
    assert!(body.get("message").is_some());
}

#[sqlx::test(migrations = "../../migrations")]
async fn non_product_member_is_404_same_shape(pool: PgPool) {
    let tenant = seed_tenant(&pool, 9901003).await;
    let owner = seed_member(&pool, tenant, "owner-9901003").await;
    let outsider = seed_member(&pool, tenant, "outsider-9901003").await;
    let product = seed_product(&pool, tenant, owner, "Private Product").await;
    // 非产品成员：同时不是 owning Team 成员（require_product_member 对 owning Team
    // 有效人类成员也为真；此处移除 fixture-team 行以构造真正的非成员）。
    sqlx::query("DELETE FROM core.team_member WHERE principal_id = $1")
        .bind(outsider)
        .execute(&pool)
        .await
        .unwrap();
    let outsider_token = token_for("outsider-9901003", 9901003);

    let app = viz_app(pool);
    let response = app
        .oneshot(request(
            "GET",
            &format!("/v1/pm/products/{product}/visualizations/service-call-graph"),
            &outsider_token,
            None,
        ))
        .await
        .unwrap();
    let (status, body) = body_json(response).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "非产品成员必须 404 同形");
    assert!(body.get("spec").is_none(), "404 不得泄露服务调用图: {body}");
    assert!(body.get("message").is_some());
}
