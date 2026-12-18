//! DEV-TASK-076 · 标准级追溯集成测试（增量 1）：
//! 三种指向的 TR5 保存校验（拒绝/通过）、交付状态三态派生、TR1/TR2 报告。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{BootstrapRequest, bootstrap_project};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::requirement::{self, ConfirmRevisionRequest};
use pm_application::work_package::{self, CreateWorkPackageRequest};
use pm_application::work_package_traceability;
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    project_id: Uuid,
    human: AuditActor,
    human_id: Uuid,
    root: KnowledgeRoot,
}

async fn fixture(pool: &PgPool, code: &str) -> Fx {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("tr076-{code}"),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(boot.human_id)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    Fx {
        project_id: boot.project_id,
        human: AuditActor::principal(boot.human_id),
        human_id: boot.human_id,
        root: KnowledgeRoot::new(
            std::env::temp_dir().join(format!("ai-pm-tr076-{code}-{}", Uuid::new_v4())),
        ),
    }
}

fn wp_create(code: &str) -> CreateWorkPackageRequest {
    serde_json::from_value(serde_json::json!({
        "code": code,
        "markdown": format!("# WP {code}"),
        "criteria": [
            {"criterion_key": "OC-1", "ordinal": 1, "required": true,
             "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
        ]
    }))
    .unwrap()
}

/// 071 门后创建一条已确认需求修订（含 AC-1），返回 (requirement_id, revision_id, ac_key)。
async fn approved_requirement(pool: &PgPool, fx: &Fx, code: &str) -> (Uuid, Uuid, String) {
    let entry = requirement::create_requirement(
        pool,
        SYSTEM_TENANT,
        fx.project_id,
        serde_json::from_value(serde_json::json!({
            "code": code, "title": format!("需求 {code}"), "markdown": format!("# {code}\n"),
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
        &fx.human,
    )
    .await
    .unwrap();
    let rev_id: Uuid = entry.latest_revision_id.unwrap();
    requirement::submit_revision(pool, SYSTEM_TENANT, entry.id, rev_id, &fx.human, &fx.root)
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
        SYSTEM_TENANT,
        entry.id,
        rev_id,
        ConfirmRevisionRequest {
            expected_content_hash: hash,
            expected_current_revision_id: None,
            expected_row_revision: None,
        },
        &fx.human,
    )
    .await
    .unwrap();
    (entry.id, rev_id, "AC-1".to_string())
}

#[sqlx::test(migrations = "../../migrations")]
async fn upstream_ref_save_and_reject_unapproved(pool: PgPool) {
    let fx = fixture(&pool, "UP-A").await;
    let (req_id, rev_id, ac_key) = approved_requirement(&pool, &fx, "UP-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp_create("UP-W1"),
        &fx.root,
        fx.human_id,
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

    // 未确认修订（新建 draft）→ 拒绝。
    let draft_rev: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.requirement_revision \
         (requirement_id, project_id, version, content, state, content_hash, created_by, tenant_id) \
         SELECT id, project_id, 99, '{\"markdown\":\"x\"}'::jsonb, 'draft', 'h99', \
                created_by, tenant_id \
         FROM delivery.requirement WHERE id = $1 RETURNING id",
    )
    .bind(req_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cid,
        req_id,
        draft_rev,
        &ac_key,
        None,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("approved requirement revision"),
        "{err:?}"
    );

    // 不存在的 AC 键（已确认修订）→ 拒绝。
    let err = work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cid,
        req_id,
        rev_id,
        "AC-99",
        None,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("does not exist"), "{err:?}");

    // 已确认修订 + 真实 AC 键 → 保存成功。
    let id = work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cid,
        req_id,
        rev_id,
        &ac_key,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let (pinned_rev, key): (Uuid, String) = sqlx::query_as(
        "SELECT requirement_revision_id, ac_item_key FROM delivery.wp_criterion_upstream_ref \
         WHERE id = $1",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pinned_rev, rev_id);
    assert_eq!(key, "AC-1");
}

#[sqlx::test(migrations = "../../migrations")]
async fn delivery_status_three_states(pool: PgPool) {
    let fx = fixture(&pool, "DS-A").await;
    let (req_id, _rev, _key) = approved_requirement(&pool, &fx, "DS-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp_create("DS-W1"),
        &fx.root,
        fx.human_id,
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

    // ① 未覆盖（无任何指向）。
    let st = work_package_traceability::delivery_status_for_requirement(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
    )
    .await
    .unwrap();
    assert_eq!(st[0].state, "uncovered");

    // ② 上游指向 → 已覆盖未交付（无交付指向/证据）。
    work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cid,
        req_id,
        _rev,
        &_key,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let st = work_package_traceability::delivery_status_for_requirement(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
    )
    .await
    .unwrap();
    assert_eq!(st[0].state, "covered_not_delivered");
    assert!(!st[0].upstream_changed);

    // ③ 交付指向但证据未登记 → 仍"已覆盖未交付"
    //    （§4.3：delivered = 有交付指向且证据未失效；只登记指向不计交付）。
    let task_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, title, status, tenant_id) \
         SELECT $1, $2, 't', 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(task_id)
    .bind(fx.project_id)
    .execute(&pool)
    .await
    .unwrap();
    work_package::assign_primary_task(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        task_id,
        wp.id,
        None,
        fx.human_id,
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
        SYSTEM_TENANT,
        fx.project_id,
        tc_id,
        cid,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let st = work_package_traceability::delivery_status_for_requirement(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
    )
    .await
    .unwrap();
    assert_eq!(st[0].state, "covered_not_delivered");
}

#[sqlx::test(migrations = "../../migrations")]
async fn tr1_tr2_reports(pool: PgPool) {
    let fx = fixture(&pool, "TR-A").await;
    let (req_id, _rev, _key) = approved_requirement(&pool, &fx, "TR-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp_create("TR-W1"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    // 经真实服务路径钉 realizes 链接（TR1 第二分支的前置事实）。
    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp.id,
        &work_package::RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: _rev,
        },
        fx.human_id,
    )
    .await
    .unwrap();

    // TR1： realizes 链接存在但无上游指向 → realizes_no_downstream；AC 未覆盖。
    let tr1 = work_package_traceability::tr1_report(&pool, SYSTEM_TENANT, fx.project_id, req_id)
        .await
        .unwrap();
    assert!(tr1.iter().any(|r| r.kind == "realizes_no_downstream"));
    assert!(tr1.iter().any(|r| r.kind == "ac_uncovered"));

    // TR2：必需判据无交付方。
    let tr2 = work_package_traceability::tr2_report(&pool, SYSTEM_TENANT, fx.project_id, wp.id)
        .await
        .unwrap();
    assert_eq!(tr2.len(), 1, "OC-1 required with no deliverer");
    assert_eq!(tr2[0].criterion_key, "OC-1");
}

#[sqlx::test(migrations = "../../migrations")]
async fn decomposition_ref_requires_live_edge(pool: PgPool) {
    let fx = fixture(&pool, "DC-A").await;
    let parent = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp_create("DC-P"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let child = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        wp_create("DC-C"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let pc: Uuid = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(parent.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    let cc: Uuid = sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(child.id)
    .fetch_one(&pool)
    .await
    .unwrap();

    // 无分解边 → 拒绝。
    let err = work_package_traceability::save_decomposition_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cc,
        pc,
        None,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("live child"), "{err:?}");

    // 建边后 → 通过。
    sqlx::query(
        "INSERT INTO delivery.work_package_decomposition \
         (tenant_id, project_id, parent_work_package_id, child_work_package_id, recorded_by) \
         SELECT tenant_id, project_id, $1, $2, $3 FROM delivery.work_package WHERE id = $1",
    )
    .bind(parent.id)
    .bind(child.id)
    .bind(fx.human_id)
    .execute(&pool)
    .await
    .unwrap();
    work_package_traceability::save_decomposition_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        cc,
        pc,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
}
