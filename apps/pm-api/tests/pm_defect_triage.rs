//! DEV-TASK-077 增量 3 · 缺陷分流 REST 端到端：
//! 引用登记（TR5 拒绝/通过）→ 判定记录（P6 出处强制）→ 三次对照材料 →
//! OD-05 关闭（resolve 无证据 400 / 带证据 204 + 回填可见）。

use axum::body::{to_bytes, Body};
use axum::http::{Request, StatusCode};
use pm_api::routes::router_with_feed_and_knowledge;
use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::requirement::{self, ConfirmRevisionRequest};
use pm_application::work_package;
use pm_application::work_package_traceability;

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

#[sqlx::test(migrations = "../../migrations")]
async fn rest_defect_triage_flow(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "DT-REST".to_string(),
            project_name: "dt-rest".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let project_id = boot.project_id;
    common::join_dev(&pool, project_id).await;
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
    let root = KnowledgeRoot::new(std::env::temp_dir().join(format!("dt-rest-{}", Uuid::new_v4())));

    // 已确认需求（AC-1 引用 R-1）+ WP + 上游指向 + Task 交付指向。
    let entry = requirement::create_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        serde_json::from_value(serde_json::json!({
            "code": "DTR-1", "title": "需求 DTR-1", "markdown": "# DTR-1\n",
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
    let rev1 = entry.latest_revision_id.unwrap();
    requirement::submit_revision(
        &pool,
        pm_domain::SYSTEM_TENANT,
        entry.id,
        rev1,
        &human,
        &root,
    )
    .await
    .unwrap();
    let (hash,): (String,) =
        sqlx::query_as("SELECT content_hash FROM delivery.requirement_revision WHERE id = $1")
            .bind(rev1)
            .fetch_one(&pool)
            .await
            .unwrap();
    requirement::confirm_revision(
        &pool,
        pm_domain::SYSTEM_TENANT,
        entry.id,
        rev1,
        ConfirmRevisionRequest {
            expected_content_hash: hash,
            expected_current_revision_id: None,
            expected_row_revision: None,
        },
        &human,
    )
    .await
    .unwrap();
    // DEV-TASK-140：WP 族服务签名 project→product（WP 根 Product 锚）。
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             SELECT team_id AS id, tenant_id FROM core.project WHERE id = $1 \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), 'DTR Product', 'normal' FROM t RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(project_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let wp = work_package::create_work_package(
        &pool,
        pm_domain::SYSTEM_TENANT,
        product_id,
        serde_json::from_value(serde_json::json!({
            "code": "DTR-W1", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
            ]
        }))
        .unwrap(),
        &KnowledgeRoot::new(std::env::temp_dir().join(format!("dt-rest-wp-{}", Uuid::new_v4()))),
        boot.human_id,
    )
    .await
    .unwrap();
    let cid: Uuid = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(wp.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    work_package::pin_realizes(
        &pool,
        pm_domain::SYSTEM_TENANT,
        product_id,
        wp.id,
        &work_package::RealizesPin {
            requirement_id: entry.id,
            requirement_revision_id: rev1,
        },
        boot.human_id,
    )
    .await
    .unwrap();
    work_package_traceability::save_upstream_ref(
        &pool,
        pm_domain::SYSTEM_TENANT,
        product_id,
        cid,
        entry.id,
        rev1,
        "AC-1",
        None,
        boot.human_id,
    )
    .await
    .unwrap();
    let task_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, status, tenant_id) \
         SELECT $1, $2, $2, 't', 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(task_id)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    work_package::assign_primary_task(
        &pool,
        pm_domain::SYSTEM_TENANT,
        product_id,
        task_id,
        wp.id,
        None,
        boot.human_id,
    )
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
    work_package_traceability::save_delivery_ref(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        tc_id,
        cid,
        None,
        boot.human_id,
    )
    .await
    .unwrap();

    // ① REST 建 Issue。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/projects/{project_id}/issues"),
            serde_json::json!({ "title": "AC-1 未按验收标准行为" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {body}");
    let issue_id: Uuid = body["id"].as_str().unwrap().parse().unwrap();

    // ② REST 登记缺陷引用：AC-1（201）；错键（400）。
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/issues/{issue_id}/defect-refs"),
            serde_json::json!({
                "ref_kind": "ac", "item_key": "AC-1",
                "requirement_id": entry.id, "requirement_revision_id": rev1,
                "task_id": task_id
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/issues/{issue_id}/defect-refs"),
            serde_json::json!({
                "ref_kind": "ac", "item_key": "AC-99",
                "requirement_id": entry.id, "requirement_revision_id": rev1
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    let (status, body) = send(&pool, get(&format!("/v1/pm/issues/{issue_id}/defect-refs"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    let ref_id: Uuid = body["items"][0]["id"].as_str().unwrap().parse().unwrap();

    // ③ REST 三次对照材料：C1 = 任务书原文；C2 = 上游条目原文。
    let (status, body) = send(
        &pool,
        get(&format!("/v1/pm/defect-refs/{ref_id}/materials")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert_eq!(
        body["materials"]["c1_task_criteria"][0]["task_id"],
        serde_json::json!(task_id.to_string())
    );
    assert_eq!(body["materials"]["c2_upstream"]["text"], "验收");

    // ④ REST 判定记录：出处缺失（400）；完整（201）。
    let (status, body) = send(
        &pool,
        post_json(
            &format!("/v1/pm/issues/{issue_id}/triage"),
            serde_json::json!({
                "defect_ref_id": ref_id, "verdict": "implementation_deviation",
                "c1_source": "", "c2_source": "x", "c3_source": "x", "route": "x"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {body}");
    let (status, _) = send(
        &pool,
        post_json(
            &format!("/v1/pm/issues/{issue_id}/triage"),
            serde_json::json!({
                "defect_ref_id": ref_id, "verdict": "implementation_deviation",
                "c1_source": format!("AC-1@{rev1}: 验收"),
                "c2_source": format!("R-1@{rev1}: 规则"),
                "c3_source": "Owner 确认意图与上游一致",
                "route": "交付评审 changes_requested 后返工"
            }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // ⑤ OD-05：resolve 无证据 → 400；带证据（query 参数）→ 204 + 回填可见。
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/v1/pm/issues/{issue_id}/resolve"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        res.status(),
        StatusCode::BAD_REQUEST,
        "OD-05 无证据关闭必须被拒"
    );
    let app = router_with_feed_and_knowledge(
        pool.clone(),
        pm_api::audit_stream::AuditFeed::new(),
        pm_api::mcp_hosts::McpHosts::default(),
        common::knowledge_root(),
    );
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/v1/pm/issues/{issue_id}/resolve?closure_evidence={}",
                    urlencoding_form("返工交付：重验证据 + 对照 AC-1 通过")
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT,);
    let (status, body) = send(&pool, get(&format!("/v1/pm/issues/{issue_id}/triage"))).await;
    assert_eq!(status, StatusCode::OK, "body: {body}");
    assert!(body["items"][0]["closed_at"].is_string());
    assert!(body["items"][0]["closure_evidence"]
        .as_str()
        .unwrap()
        .contains("对照 AC-1"));
}

fn urlencoding_form(s: &str) -> String {
    // 仅测试用途：中文查询参数按 UTF-8 百分号编码。
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-.".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
