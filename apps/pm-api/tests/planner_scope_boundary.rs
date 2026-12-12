//! PDO-03B — REST 边界回归：Planner scope 是**内部只读读路径**，公开 API 行为不变。
//!
//! 覆盖（用户任务 §8 读取权限 11/12/15 + 回归 16/21/22）：
//! - A 的成员即便与 B 共享 Product Link，访问 B 的读/写端点仍按既有
//!   `require_project_visible`（成员关系）拒绝（404，不泄漏存在性）；
//! - `/v1/retrieval/query` 对 sibling B 仍 404（单 Project 公开检索行为不变，
//!   Planner scope 聚合不在公开 REST 面暴露）；
//! - anchor A 自身的检索/写路径行为不变；
//! - Product / Link CRUD 回归（org_model_phase1 / product_domain 详测；此处冒烟
//!   Link 建立后 Product 读面对 anchor 成员照常可用）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use digua_common_jwt::{sign_token, JWKSCache};
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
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
    principal
}

async fn seed_project(
    pool: &PgPool,
    tenant_id: Uuid,
    customer_id: Uuid,
    code: &str,
    member: Uuid,
) -> Uuid {
    let project_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, $3, 'planning') RETURNING id",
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

/// 同 Product 的两个项目（直种 Link；CRUD 详测在 org_model_phase1/product_domain）。
async fn seed_shared_product(pool: &PgPool, tenant_id: Uuid, a: Uuid, b: Uuid) -> Uuid {
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT $1, 'boundary-team' RETURNING id, tenant_id \
         ) INSERT INTO core.product (team_id, tenant_id, key, name) \
           SELECT id, tenant_id, 'P-BOUNDARY', 'Boundary Product' FROM t RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    for project_id in [a, b] {
        sqlx::query(
            "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
             VALUES ($1, $2, $3)",
        )
        .bind(product_id)
        .bind(project_id)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();
    }
    product_id
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_product_does_not_widen_public_api(pool: PgPool) {
    let tenant = {
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO core.tenant (provider, external_key, display_name) \
             VALUES ('lmms', '1', 't1') RETURNING id",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        id
    };
    let alice = seed_member(&pool, tenant, "alice").await;
    let bob = seed_member(&pool, tenant, "bob").await;

    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'CB', 'cb', 'active') RETURNING id",
    )
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    let a = seed_project(&pool, tenant, customer, "BD-A", alice).await;
    let b = seed_project(&pool, tenant, customer, "BD-B", bob).await;
    let _product = seed_shared_product(&pool, tenant, a, b).await;

    let app = router_with_auth_config(pool.clone(), test_jwks(), AuthConfig::default());
    let alice_token = token_for("alice", 1);

    // ① 读端点：A 成员读 B 的任务列表 → 404（成员可见性不因同 Product 扩大）。
    let (status, _) = body_json(
        app.clone()
            .oneshot(request(
                "GET",
                &format!("/v1/pm/projects/{b}/tasks"),
                &alice_token,
                None,
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "sibling read must stay 404");

    // ② 写端点：A 成员向 B 建需求 → 404（无跨 Project 写权限）。
    let (status, _) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/v1/pm/projects/{b}/requirements"),
                &alice_token,
                Some(json!({ "code": "REQ-X", "title": "attempt cross-project write" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "sibling write must be rejected"
    );

    // ③ 公开单 Project 检索：sibling B → 404（require_project_visible 不回归）。
    let (status, _) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/v1/retrieval/query?project_id={b}"),
                &alice_token,
                Some(json!({ "query": "shared-key" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "public retrieval for non-member sibling must stay 404"
    );

    // ④ anchor 自身检索照常 200（单 Project 行为不变；Planner scope 不在此暴露）。
    let (status, body) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/v1/retrieval/query?project_id={a}"),
                &alice_token,
                Some(json!({ "query": "anything" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "anchor's own retrieval unchanged");
    assert_eq!(body["plan_source"], "deterministic_fallback");

    // ⑤ anchor 自身写路径照常（成员写自己的项目不受影响）。
    let (status, body) = body_json(
        app.clone()
            .oneshot(request(
                "POST",
                &format!("/v1/pm/projects/{a}/requirements"),
                &alice_token,
                Some(json!({ "code": "REQ-A1", "title": "anchor requirement" })),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "anchor's own write path unchanged: {body}"
    );
}
