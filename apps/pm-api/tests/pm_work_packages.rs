//! DEV-TASK-075 · WorkPackage REST 端到端（增量 5）：
//! REST 创建 → 证据登记 → 确定性评估 → outcome_achieved。
//! DEV-TASK-140：WP 创建迁移到 Product 面（`POST
//! /v1/pm/products/{product_id}/work-packages`）；WP 键路由（详情/证据/评估）
//! 授权从 Project 可见性改为 Product 成员闸——跨 Project membership 合法。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};

use sqlx::PgPool;
use tower::ServiceExt;
use uuid::Uuid;

mod common;

fn post_json(uri: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method("POST")
        .uri(uri)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

fn get(uri: &str) -> Request<Body> {
    Request::builder()
        .method("GET")
        .uri(uri)
        .body(Body::empty())
        .unwrap()
}

#[allow(dead_code)] // 夹具备用路径，本文件用例暂未接线
async fn body_json(response: axum::response::Response) -> (StatusCode, serde_json::Value) {
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

async fn send(pool: &PgPool, request: Request<Body>) -> (StatusCode, serde_json::Value) {
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let res = app.oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), usize::MAX).await.unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

/// DEV-TASK-140：建 Product（归属项目 owning Team）+ 挂 dev-off 为
/// Product 成员（WP 路由授权 = Product 成员闸）。
async fn seed_product(pool: &PgPool, project_id: Uuid, name: &str) -> Uuid {
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             SELECT team_id AS id, tenant_id FROM core.project WHERE id = $2 \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1, 'normal' FROM t RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(name)
    .bind(project_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.product WHERE id = $1), 'owner')",
    )
    .bind(product_id)
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

#[sqlx::test(migrations = "../../migrations")]
async fn rest_create_evidence_evaluate_achieves(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "WP-REST".to_string(),
            project_name: "wp-rest".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // DEV-TASK-140：WP 根锚 = Product；Project 侧仅提供 owning Team 上下文。
    let product_id = seed_product(&pool, boot.project_id, "WP REST Product").await;

    // ① 创建（含必需判据）——Product 面。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/products/{product_id}/work-packages"),
            serde_json::json!({
                "code": "WP-R1",
                "markdown": "# WP REST\n",
                "criteria": [
                    {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                     "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
                ]
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let wp: serde_json::Value = body["work_package"].clone();
    let wp_id: Uuid = wp["id"].as_str().unwrap().parse().unwrap();
    // 视图带 Product 锚（project 键退场）。
    assert_eq!(wp["product_id"], serde_json::json!(product_id));
    assert!(
        wp.get("project_id").is_none(),
        "project key must be retired"
    );

    // ② 视图带判据投影。
    let (status, body) = send(&pool, get(&format!("/v1/pm/work-packages/{wp_id}"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["criteria"].as_array().unwrap().len(), 1);

    // ③ 证据登记。
    let criterion_id: Uuid = body["criteria"][0]["criterion_key"]
        .as_str()
        .map(|_| ())
        .and(Option::None)
        .unwrap_or_default();
    let _ = criterion_id;
    // 通过判据 key 找 criterion id：服务层 record_evidence 接收 criterion UUID，
    // REST 侧测试直接从 DB 取（判据投影行在 GET 中未透出 id——后续 UI 增量再透出）。
    let criterion_id: Uuid = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(wp_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/work-packages/{wp_id}/evidence"),
            serde_json::json!({
                "outcome_criterion_id": criterion_id,
                "evidence_domain": "ci",
                "evidence_type": "automated_test",
                "evidence_id": "ci-run-9",
                "content_hash": "abc",
                "authority_status": "published"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");

    // ④ 确定性评估 → passed → outcome_achieved。
    let expected: i64 =
        sqlx::query_scalar("SELECT revision FROM delivery.work_package WHERE id = $1")
            .bind(wp_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/work-packages/{wp_id}/evaluations"),
            serde_json::json!({
                "expected_aggregate_revision": expected,
                "operation_id": "ev-rest-1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["evaluation"]["result"], "passed");
    assert_eq!(
        body["evaluation"]["work_package_status_after"],
        "outcome_achieved"
    );

    // ⑤ operation_id 重放 → 同一评估。
    let expected =
        sqlx::query_scalar::<_, i64>("SELECT revision FROM delivery.work_package WHERE id = $1")
            .bind(wp_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (status, body2) = send(
        &pool,
        post_json(
            &format!("/v1/pm/work-packages/{wp_id}/evaluations"),
            serde_json::json!({
                "expected_aggregate_revision": expected,
                "operation_id": "ev-rest-1"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["evaluation"]["evaluation_id"],
        body2["evaluation"]["evaluation_id"]
    );
}

// DEV-TASK-140：旧「跨项目 WP 404」语义退役——WP 根锚换 Product 后，WP 键
// 路由授权 = Product 成员闸：Product membership 单独即可达（不需要任何
// Project membership，跨 Project membership 合法）；非 Product 成员一律 404。
#[sqlx::test(migrations = "../../migrations")]
async fn wp_access_gated_by_product_membership_not_project(pool: PgPool) {
    let boot1 = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "WP-X1".to_string(),
            project_name: "wp-x1".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let boot2 = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "WP-X2".to_string(),
            project_name: "wp-x2".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // dev-off 不带任何 project_member 行（无 Project membership）。
    let product_id = seed_product(&pool, boot1.project_id, "WP Gate Product").await;

    let (_, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/products/{product_id}/work-packages"),
            serde_json::json!({
                "code": "WP-X", "markdown": "# X\n",
                "criteria": [
                    {"criterion_key": "OC-1", "ordinal": 1, "required": true}
                ]
            }),
        ),
    )
    .await;
    let wp_id: Uuid = body["work_package"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // ① 仅 Product 成员（无任何 Project membership）即可达 WP 详情——
    //    Project 侧可见性不再参与 WP 路由授权。
    let (status, body) = send(&pool, get(&format!("/v1/pm/work-packages/{wp_id}"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(
        body["work_package"]["product_id"],
        serde_json::json!(product_id)
    );

    // ② 失去 Product 成员身份（成员行删除 + 归属 Team 换为无关 Team）→
    //    Product 闸 fail-closed 404，即便调用者可见两个关联 Project。
    sqlx::query("DELETE FROM core.product_member WHERE product_id = $1")
        .bind(product_id)
        .execute(&pool)
        .await
        .unwrap();
    let other_team: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'wp-gate-other') RETURNING id",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE core.product SET team_id = $2 WHERE id = $1")
        .bind(product_id)
        .bind(other_team)
        .execute(&pool)
        .await
        .unwrap();
    let (status, _) = send(&pool, get(&format!("/v1/pm/work-packages/{wp_id}"))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let _ = boot2;
}
