//! DEV-TASK-076 增量 3 · 标准级追溯（WorkPackage 域）REST 端到端：
//! 指向保存（TR5 拒绝/通过）→ 覆盖读模型 → 支撑性标记 → §6 影响清单/按编号查交付。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::requirement::{self, ConfirmRevisionRequest};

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

async fn confirm_revision(
    pool: &PgPool,
    human: &AuditActor,
    root: &KnowledgeRoot,
    req_id: Uuid,
    rev_id: Uuid,
) {
    requirement::submit_revision(pool, pm_domain::SYSTEM_TENANT, req_id, rev_id, human, root)
        .await
        .unwrap();
    let (hash,): (String,) =
        sqlx::query_as("SELECT content_hash FROM delivery.requirement_revision WHERE id = $1")
            .bind(rev_id)
            .fetch_one(pool)
            .await
            .unwrap();
    requirement::confirm_revision(
        pool,
        pm_domain::SYSTEM_TENANT,
        req_id,
        rev_id,
        ConfirmRevisionRequest {
            expected_content_hash: hash,
            expected_current_revision_id: None,
            expected_row_revision: None,
        },
        human,
    )
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn rest_traceability_refs_reads_and_impact(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "TR-REST".to_string(),
            project_name: "tr-rest".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let project_id = boot.project_id;
    common::join_dev(&pool, project_id).await;
    // 服务直调（requirement::*）要求人类主体是项目所属 Team 成员。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(boot.human_id)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();
    let human = AuditActor::principal(boot.human_id);
    let root = KnowledgeRoot::new(std::env::temp_dir().join(format!("tr-rest-{}", Uuid::new_v4())));

    // 已确认需求修订（071 门后，含 AC-1 引用 R-1）。
    let entry = requirement::create_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        serde_json::from_value(serde_json::json!({
            "code": "TRR-1", "title": "需求 TRR-1", "markdown": "# TRR-1\n",
            "items": [
                {"id": "NG-1", "kind": "non_goal", "text": "无"},
                {"id": "R-1", "kind": "rule", "text": "规则", "source": "owner"},
                {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner",
                 "refs": ["R-1"]},
                {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收",
                 "refs": ["R-1"], "verification": "测试"}
            ]
        }))
        .unwrap(),
        &human,
    )
    .await
    .unwrap();
    let rev1: Uuid = entry.latest_revision_id.unwrap();
    confirm_revision(&pool, &human, &root, entry.id, rev1).await;

    // ① REST 创建 WorkPackage（含必需判据 OC-1）。
    // DEV-TASK-140：WP 创建迁移到 Product 面（Product 成员闸授权）；
    // WP criteria upstream-refs 键路由同受 Product 闸（Project membership
    // 不再参与 WP 域授权）。
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             SELECT team_id AS id, tenant_id FROM core.project WHERE id = $1 \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), 'TR Product', 'normal' FROM t RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(project_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.product WHERE id = $1), 'owner')",
    )
    .bind(product_id)
    .bind(pm_api::auth::DEV_OFF_PRINCIPAL)
    .execute(&pool)
    .await
    .unwrap();
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/products/{product_id}/work-packages"),
            serde_json::json!({
                "code": "TRR-W1",
                "markdown": "# WP TRR\n",
                "criteria": [
                    {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                     "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
                ]
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let wp_id: Uuid = body["work_package"]["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let criterion_id: Uuid = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(wp_id)
    .fetch_one(&pool)
    .await
    .unwrap();

    // ② REST 保存上游指向（TR5 通过）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/work-packages/{wp_id}/criteria/{criterion_id}/upstream-refs"),
            serde_json::json!({
                "requirement_id": entry.id,
                "requirement_revision_id": rev1,
                "ac_item_key": "AC-1",
                "change_reason": "076 REST e2e"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");

    // ③ REST 拒绝：不存在的 AC 键（TR5 拒绝即不入库）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/work-packages/{wp_id}/criteria/{criterion_id}/upstream-refs"),
            serde_json::json!({
                "requirement_id": entry.id,
                "requirement_revision_id": rev1,
                "ac_item_key": "AC-99"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");

    // ④ Task + 验收标准（SQL 种子）→ REST 交付指向 + 支撑性标记。
    let task_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, status, tenant_id) \
         SELECT $1, $2, $2, 'tr-rest task', 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(task_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    // DEV-TASK-140（0077）：work_package_task 去 project 列——每 Task 全局
    // 恰一主 WP，锚 (tenant_id, task_id)。
    sqlx::query(
        "INSERT INTO delivery.work_package_task \
         (tenant_id, work_package_id, task_id, assigned_by) \
         SELECT tenant_id, $2, $3, $4 FROM delivery.work_package WHERE id = $2",
    )
    .bind(wp_id)
    .bind(wp_id)
    .bind(task_id)
    .bind(boot.human_id)
    .execute(&pool)
    .await
    .unwrap();
    let tc_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_acceptance_criterion \
         (project_id, task_id, ordinal, text, tenant_id) \
         SELECT project_id, id, 1, 'TC', tenant_id FROM delivery.task WHERE id = $1 \
         RETURNING id",
    )
    .bind(task_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/tasks/{task_id}/criteria/{tc_id}/delivery-refs"),
            serde_json::json!({ "outcome_criterion_id": criterion_id }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/tasks/{task_id}/criteria/{tc_id}/supportive"),
            serde_json::json!({ "supportive": false }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // ⑤ 覆盖读模型：已覆盖未交付（有交付指向、无证据）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/projects/{project_id}/traceability/delivery-status?requirement_id={}",
            entry.id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["ac_status"][0]["state"], "covered_not_delivered");

    // ⑥ TR2 报告：OC-1 已有交付方 → 空列表。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/projects/{project_id}/traceability/tr2?requirement_id={}&work_package_id={}",
            entry.id, wp_id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["tr2_report"].as_array().unwrap().len(), 0);

    // ⑦ §6 影响清单：新确认修订只改 R-1 → AC-1 为待验证影响（referenced）。
    let items = serde_json::json!([
        {"id": "NG-1", "kind": "non_goal", "text": "无"},
        {"id": "R-1", "kind": "rule", "text": "规则（改）", "source": "owner"},
        {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner", "refs": ["R-1"]},
        {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收", "refs": ["R-1"],
         "verification": "测试"}
    ]);
    let view = requirement::create_draft(
        &pool,
        pm_domain::SYSTEM_TENANT,
        entry.id,
        serde_json::from_value(serde_json::json!({ "markdown": "# TRR-1\n", "items": items }))
            .unwrap(),
        &human,
    )
    .await
    .unwrap();
    confirm_revision(&pool, &human, &root, entry.id, view.id).await;
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/projects/{project_id}/traceability/impact"),
            serde_json::json!({
                "requirement_id": entry.id,
                "from_revision_id": rev1,
                "to_revision_id": view.id
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["impact"][0]["item_key"], "AC-1");
    assert_eq!(body["impact"][0]["impact_kind"], "referenced");

    // ⑧ 按编号查交付 + 重指派失配报告（TR4 归属复查面）。
    let (status, body) = send(
        &pool,
        get(&format!(
            "/v1/pm/projects/{project_id}/traceability/deliverers?requirement_id={}&ac_item_key=AC-1",
            entry.id
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(
        body["deliverers"][0]["task_id"],
        serde_json::json!(task_id.to_string())
    );
    let (status, body) = send(
        &pool,
        get(&format!("/v1/pm/tasks/{task_id}/delivery-ref-mismatches")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(body["mismatches"].as_array().unwrap().len(), 0);
}
