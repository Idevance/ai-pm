//! Product Membership 与生命周期验收（P4-ORG Phase 3；PA 基线 §2/§3/§4/§5；
//! DR-PA-01/02/03，2026-11-20）。DB 约束 + API 矩阵同文件。
//!
//! 覆盖：创建（Team Owner 独占 / 首位 Owner 指定 / 非 Team 本体 400）·
//! Membership 内部管理（Member 平权加删普通成员 / Team Member 不自动成为
//! Product 成员）· Owner 保护（末位不可移除/降级 · 任命=继任指定 · 降级仅
//! Team Owner · 恢复性任命）· 生命周期（Owner 独占 · abandoned 拦 Link ·
//! noop 409）· 审计 · 业务标识 Key（PA-07 §4.8：name 派生 / 大小写不敏感
//! 冲突后缀 / 无字母数字兜底）。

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

const PUBLIC_PEM: &str = include_str!("keys/public.pem");
const PRIVATE_PEM: &str = include_str!("keys/private.pem");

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
        Duration::from_secs(3600),
    )
    .expect("test token must sign")
}

fn request(method: &str, uri: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            builder.body(Body::from(value.to_string())).unwrap()
        }
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn send(app: &axum::Router, request: Request<Body>) -> (StatusCode, Value) {
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send(app, request(method, uri, token, body)).await
}

/// 认领建团 + provision/激活/入团成员。返回 (app, tenant_id, team_id, owner_id)。
async fn team_world(pool: PgPool) -> (axum::Router, Uuid, Uuid, Uuid) {
    std::env::set_var("AI_PM_SECRET_KEY", "product-domain-test-secret");
    let app = router_with_auth_config(
        pool.clone(),
        test_jwks(),
        AuthConfig {
            first_admin_tenant: Some("1".to_string()),
            first_admin_subject: Some("usr-owner".to_string()),
        },
    );
    let owner_token = token_for("usr-owner", 1);
    let (_, me) = call(&app, "GET", "/v1/pm/me", &owner_token, None).await;
    let tenant_id = Uuid::parse_str(me["tenant_id"].as_str().unwrap()).unwrap();
    let owner_id = Uuid::parse_str(me["principal_id"].as_str().unwrap()).unwrap();
    let (st, body) = call(
        &app,
        "POST",
        "/v1/pm/teams",
        &owner_token,
        Some(json!({ "name": "PA Team" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let team_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    (app, tenant_id, team_id, owner_id)
}

/// provision + 激活 + 入 Team 名册（两步 helper 的 Pool 版）。
async fn seed_member(
    app: &axum::Router,
    _pool: &PgPool,
    team_id: Uuid,
    owner_token: &str,
    sub: &str,
) -> Uuid {
    let (_, me) = call(app, "GET", "/v1/pm/me", &token_for(sub, 1), None).await;
    let id = Uuid::parse_str(me["principal_id"].as_str().unwrap()).unwrap();
    let (st, body) = call(
        app,
        "PATCH",
        &format!("/v1/pm/principals/{id}"),
        owner_token,
        Some(json!({ "is_active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = call(
        app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/members"),
        owner_token,
        Some(json!({ "principal_id": id, "role": "member" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    id
}

struct ProductWorld {
    app: axum::Router,
    #[allow(dead_code)]
    tenant_id: Uuid,
    team_id: Uuid,
    owner_id: Uuid,
    /// Product Owner（= Team Owner 兼任首位 Owner）。
    product_id: Uuid,
    /// Product Member（普通成员）。
    #[allow(dead_code)] // 夹具记账字段，断言经 token 角色间接覆盖
    member_id: Uuid,
    /// Team Member 但**不是** Product Member（DR-PA-01 关键断言用）。
    outsider_id: Uuid,
}

/// 认领建团 + Product（首位 Owner = Team Owner）+ 一个普通 Product Member
/// + 一个仅 Team Member 的 outsider。
async fn product_world(pool: PgPool) -> ProductWorld {
    let (app, tenant_id, team_id, owner_id) = team_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &owner_token,
        Some(json!({
            "name": "Alpha",
            "description": "first product",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let product_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    let member_id = seed_member(&app, &pool, team_id, &owner_token, "usr-member").await;
    let outsider_id = seed_member(&app, &pool, team_id, &owner_token, "usr-out").await;

    // Product Member 平权：owner 把 usr-member 加为普通成员。
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/products/{product_id}/members"),
        &owner_token,
        Some(json!({ "principal_id": member_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    ProductWorld {
        app,
        tenant_id,
        team_id,
        owner_id,
        product_id,
        member_id,
        outsider_id,
    }
}

fn members_uri(product_id: Uuid) -> String {
    format!("/v1/pm/products/{product_id}/members")
}

// ═══════════════════════════════════════════════════════════ 创建

/// TEAM-COLLAB：任意有效 Team Member 可创建（创建者即首位 Owner——责任记录）；
/// 非 Team 成员恒 403。
#[sqlx::test(migrations = "../../migrations")]
async fn create_requires_team_membership(pool: PgPool) {
    let (app, _t, team_id, owner_token) = {
        let (app, _t, team_id, _owner) = team_world(pool.clone()).await;
        (app, _t, team_id, token_for("usr-owner", 1))
    };
    // Team Member（owner 授予 member 行）→ 201，且创建者落 Owner 行。
    let member = seed_member(&app, &pool, team_id, &owner_token, "usr-member").await;
    let member_token = token_for("usr-member", 1);
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &member_token,
        Some(json!({ "name": "By Member" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let product_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    let owner_role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.product_member \
          WHERE product_id = $1 AND principal_id = $2",
    )
    .bind(product_id)
    .bind(member)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner_role.as_deref(), Some("owner"));

    // 已激活但**不在 Team 内**的主体 → 403（team member required）。
    let outsider_token = token_for("usr-lone", 1);
    let (_, me) = call(&app, "GET", "/v1/pm/me", &outsider_token, None).await;
    let lone_id = Uuid::parse_str(me["principal_id"].as_str().unwrap()).unwrap();
    let (st, body) = call(
        &app,
        "PATCH",
        &format!("/v1/pm/principals/{lone_id}"),
        &owner_token,
        Some(json!({ "is_active": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &outsider_token,
        Some(json!({ "name": "Bad" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["message"], json!("team member required"));
}

/// 旧契约字段 `first_owner_principal_id` 已删除：未知字段被忽略（serde 默认），
/// 创建者即 Owner——保留本用例锁定「契约不再接受指定 Owner」的语义事实。
#[sqlx::test(migrations = "../../migrations")]
async fn create_ignores_legacy_first_owner_field(pool: PgPool) {
    let (app, _t, team_id, owner_id) = team_world(pool.clone()).await;
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &token_for("usr-owner", 1),
        Some(json!({
            "name": "Legacy Field",
            "first_owner_principal_id": Uuid::new_v4(),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let product_id = Uuid::parse_str(body["id"].as_str().unwrap()).unwrap();
    let owner_role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM core.product_member \
          WHERE product_id = $1 AND principal_id = $2",
    )
    .bind(product_id)
    .bind(owner_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        owner_role.as_deref(),
        Some("owner"),
        "creator becomes owner"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn create_seeds_first_owner_and_audit(pool: PgPool) {
    let (app, tenant, team_id, owner_id) = team_world(pool.clone()).await;
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &token_for("usr-owner", 1),
        Some(json!({
            "name": "Audit",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.product_member WHERE principal_id = $1 AND role = 'owner'",
    )
    .bind(owner_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(rows >= 1, "first owner row must exist");
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE tenant_id = $1 AND action IN ('product.created','product_member.added')",
    )
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(audits >= 2, "product.created + product_member.added audits");
}

// ═══════════════════════════════════════════════════════════ 业务标识 Key（PA-07 §4.8）

#[sqlx::test(migrations = "../../migrations")]
async fn product_key_generated_from_name(pool: PgPool) {
    let (app, _t, team_id, owner_id) = team_world(pool).await;
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &token_for("usr-owner", 1),
        Some(json!({
            "name": "World View",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    // 派生规则：非字母数字序列折叠为 '-' → 大写（PA-07 §4.8）。
    assert_eq!(body["key"], json!("WORLD-VIEW"));
    // 列表同样携带 key（UI name / KEY 展示的数据源）。
    let (st, list) = call(
        &app,
        "GET",
        &format!("/v1/pm/teams/{team_id}/products"),
        &token_for("usr-owner", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{list}");
    assert_eq!(list["items"][0]["key"], json!("WORLD-VIEW"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_key_dedupes_case_insensitively(pool: PgPool) {
    let (app, _t, team_id, owner_id) = team_world(pool).await;
    let token = token_for("usr-owner", 1);
    let uri = format!("/v1/pm/teams/{team_id}/products");
    let (st, first) = call(
        &app,
        "POST",
        &uri,
        &token,
        Some(json!({
            "name": "Auth Service",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{first}");
    assert_eq!(first["key"], json!("AUTH-SERVICE"));
    // 同基名（大小写/空白差异）→ 唯一索引口径为 lower(key) → 追加序号。
    let (st, second) = call(
        &app,
        "POST",
        &uri,
        &token,
        Some(json!({
            "name": "auth   service",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{second}");
    assert_eq!(second["key"], json!("AUTH-SERVICE-2"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_key_falls_back_when_name_not_derivable(pool: PgPool) {
    let (app, _t, team_id, owner_id) = team_world(pool).await;
    let (st, body) = call(
        &app,
        "POST",
        &format!("/v1/pm/teams/{team_id}/products"),
        &token_for("usr-owner", 1),
        Some(json!({
            "name": "!!!",
            "first_owner_principal_id": owner_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    // name 无字母数字 → `P-` + id 前 8 位十六进制兜底，仍满足格式约束。
    let key = body["key"].as_str().expect("key must be a string");
    assert_eq!(key.len(), 10, "fallback key shape: {key}");
    assert!(key.starts_with("P-"), "fallback key shape: {key}");
}

// ═══════════════════════════════════════════════════════════ Membership 内部管理

#[sqlx::test(migrations = "../../migrations")]
async fn team_member_reads_without_product_membership(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    // TEAM-COLLAB：usr-out 是 Team Member 但没有 Product Membership——档案与
    // 名册 Team-wide 可读；product_member 行仍不含他（责任记录不自动扩散）。
    let (st, _) = call(
        &w.app,
        "GET",
        &format!("/v1/pm/products/{}", w.product_id),
        &token_for("usr-out", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, body) = call(
        &w.app,
        "GET",
        &members_uri(w.product_id),
        &token_for("usr-out", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let roster = body["items"].as_array().unwrap();
    assert!(
        !roster
            .iter()
            .any(|m| m["principal_id"] == json!(w.outsider_id.to_string())),
        "no automatic product_member row for team members"
    );
    // Team-wide 列表：Team Member 可见 Team 全部 Product（含他人创建的）。
    let (st, body) = call(
        &w.app,
        "GET",
        &format!("/v1/pm/teams/{}/products", w.team_id),
        &token_for("usr-out", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["items"].as_array().unwrap().len(), 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_matrix_and_owner_last(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    let member_token = token_for("usr-member", 1);

    // Product Member（usr-member）可读名册、可添加/移除普通成员（平权）。
    let new_id = seed_member(&w.app, &pool, w.team_id, &owner_token, "usr-new").await;
    let (st, body) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &member_token,
        Some(json!({ "principal_id": new_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = call(
        &w.app,
        "DELETE",
        &format!("{}/{new_id}", members_uri(w.product_id)),
        &member_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // 非成员不可添加。
    let (st, body) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &token_for("usr-out", 1),
        Some(json!({ "principal_id": new_id })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["message"], json!("not a product member"));

    // 移除末位 Owner → 409 last_owner（即便发起者是 Team Owner 本人）。
    let (st, body) = call(
        &w.app,
        "DELETE",
        &format!("{}/{}", members_uri(w.product_id), w.owner_id),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], json!("last_owner"));
    let _ = body;
}

// ═══════════════════════════════════════════════════════════ Owner 变更

#[sqlx::test(migrations = "../../migrations")]
async fn appointment_and_demote_matrix(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    let new_id = seed_member(&w.app, &pool, w.team_id, &owner_token, "usr-new").await;
    let (st, body) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &owner_token,
        Some(json!({ "principal_id": new_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // Product Owner 任命继任者（多 Owner 并存）。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("{}/{new_id}/appoint-owner", members_uri(w.product_id)),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");

    // 任命后：新 Owner（usr-new）任命他人 → 多 Owner 并存（任意有效 Owner 可）。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("{}/{}/appoint-owner", members_uri(w.product_id), new_id),
        &token_for("usr-new", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], json!("already_owner"));

    // 普通 Member 任命/降级 Owner → 403（OPEN-3：第一轮仅 Owner 任命 + Team Owner 降级）。
    let plain_id = seed_member(&w.app, &pool, w.team_id, &owner_token, "usr-plain").await;
    let (st, body) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &token_for("usr-member", 1),
        Some(json!({ "principal_id": plain_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("{}/{plain_id}/demote-owner", members_uri(w.product_id)),
        &token_for("usr-member", 1),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    let _ = body;

    // Team Owner 降级 Product Owner → 200；降末位 → 409 last_owner。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("{}/{new_id}/demote-owner", members_uri(w.product_id)),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("{}/{}/demote-owner", members_uri(w.product_id), w.owner_id),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["code"], json!("last_owner"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn team_owner_restore_when_no_owner(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    // Team Owner 先移除唯一的 Owner（自己）——owner_count=1 时被 OWNER_LAST 拦，
    // 因此先任命继任者再移除，之后降级继任者制造无 Owner 态，最后恢复性任命。
    let new_id = seed_member(&w.app, &pool, w.team_id, &owner_token, "usr-new").await;
    let (st, _) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &owner_token,
        Some(json!({ "principal_id": new_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(
        &w.app,
        "POST",
        &format!("{}/{new_id}/appoint-owner", members_uri(w.product_id)),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(
        &w.app,
        "POST",
        &format!("{}/{}/demote-owner", members_uri(w.product_id), w.owner_id),
        &owner_token,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    // 模拟「特殊情况导致暂时没有 Owner」（PA §4）：直接移除剩余 Owner 行——
    // 正常路径被 OWNER_LAST 拦，异常态由 Team Owner 恢复性任命兜底。
    sqlx::query("DELETE FROM core.product_member WHERE product_id = $1 AND role = 'owner'")
        .bind(w.product_id)
        .execute(&pool)
        .await
        .unwrap();
    let owners: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.product_member WHERE product_id = $1 AND role = 'owner'",
    )
    .bind(w.product_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owners, 0);
    let (st, body) = call(
        &w.app,
        "POST",
        &members_uri(w.product_id),
        &owner_token,
        Some(json!({ "principal_id": new_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let role: String = sqlx::query_scalar(
        "SELECT role FROM core.product_member WHERE product_id = $1 AND principal_id = $2",
    )
    .bind(w.product_id)
    .bind(new_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(role, "owner", "restore appointment must grant owner");
}

// ═══════════════════════════════════════════════════════════ 生命周期

#[sqlx::test(migrations = "../../migrations")]
async fn lifecycle_owner_only_and_link_gate(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    let member_token = token_for("usr-member", 1);

    // Member（普通成员）不可 abandon。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("/v1/pm/products/{}/lifecycle", w.product_id),
        &member_token,
        Some(json!({ "action": "abandon" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(body["message"], json!("product_owner_required"));

    // Owner abandon → abandoned；重复 abandon → 409 noop。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("/v1/pm/products/{}/lifecycle", w.product_id),
        &owner_token,
        Some(json!({ "action": "abandon" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("archived"));
    let (st, _) = call(
        &w.app,
        "POST",
        &format!("/v1/pm/products/{}/lifecycle", w.product_id),
        &owner_token,
        Some(json!({ "action": "abandon" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // abandoned 拦 Link 建立（fail-closed）；active 时允许。
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("/v1/pm/products/{}/links", w.product_id),
        &owner_token,
        Some(json!({ "project_id": Uuid::new_v4() })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["message"], json!("product_abandoned"));

    // PA-07 §12: Archived is not ordinarily restorable. The legacy
    // restart alias is valid only from Resuming -> Normal.
    let (st, body) = call(
        &w.app,
        "POST",
        &format!("/v1/pm/products/{}/lifecycle", w.product_id),
        &owner_token,
        Some(json!({ "action": "restart" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["message"],
        json!("product_lifecycle_transition_invalid")
    );

    // 生命周期审计。
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE action = 'product.lifecycle_changed' AND target_id = $1",
    )
    .bind(w.product_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1, "only the accepted abandon transition is audited");
}

#[sqlx::test(migrations = "../../migrations")]
async fn lifecycle_requires_suspended_resuming_normal_sequence(pool: PgPool) {
    let w = product_world(pool.clone()).await;
    let owner_token = token_for("usr-owner", 1);
    let endpoint = format!("/v1/pm/products/{}/lifecycle", w.product_id);

    for (action, expected_status) in [
        ("suspend", "suspended"),
        ("resume", "resuming"),
        ("complete_resume", "normal"),
    ] {
        let (status, body) = call(
            &w.app,
            "POST",
            &endpoint,
            &owner_token,
            Some(json!({ "action": action })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
        assert_eq!(body["status"], json!(expected_status));
    }

    // A second resume cannot skip the Suspended state.
    let (status, body) = call(
        &w.app,
        "POST",
        &endpoint,
        &owner_token,
        Some(json!({ "action": "resume" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["message"],
        json!("product_lifecycle_transition_invalid")
    );

    // Legacy restart remains a compatibility alias only after Portfolio Review
    // has placed the Product in Resuming; it cannot skip the intermediate state.
    for (action, expected_status) in [
        ("suspend", "suspended"),
        ("resume", "resuming"),
        ("restart", "normal"),
    ] {
        let (status, body) = call(
            &w.app,
            "POST",
            &endpoint,
            &owner_token,
            Some(json!({ "action": action })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
        assert_eq!(body["status"], json!(expected_status));
    }

    // Archived is terminal for ordinary lifecycle actions.
    let (status, body) = call(
        &w.app,
        "POST",
        &endpoint,
        &owner_token,
        Some(json!({ "action": "abandon" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], json!("archived"));

    let (status, body) = call(
        &w.app,
        "POST",
        &endpoint,
        &owner_token,
        Some(json!({ "action": "complete_resume" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["message"],
        json!("product_lifecycle_transition_invalid")
    );

    let final_status: String = sqlx::query_scalar("SELECT status FROM core.product WHERE id = $1")
        .bind(w.product_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(final_status, "archived");

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE action = 'product.lifecycle_changed' AND target_id = $1",
    )
    .bind(w.product_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 7, "invalid transitions must not write audit rows");
}
