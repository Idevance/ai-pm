//! DEV-TASK-076 · 标准级追溯集成测试（增量 1/2）：
//! 三种指向的 TR5 保存校验（拒绝/通过）、交付状态三态派生、TR1/TR2 报告、
//! TR3 ready 门禁与支撑性标记、TR2 计划提交阻止面。

use std::sync::Arc;

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::requirement::{self, ConfirmRevisionRequest};
use pm_application::work_package::{self, CreateWorkPackageRequest};
use pm_application::work_package_traceability;
use pm_application::{pm_write, PgCommandExecutor, PolicyEngine};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    project_id: Uuid,
    // DEV-TASK-140: WP 聚合 0077 换 Product 锚（根表无 project_id）。
    product_id: Uuid,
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
    // DEV-TASK-140: 夹具先建 Product（归属项目 owning Team，复用既有 team 夹具
    // 的 tenant），WP create/pin/assign/upstream/decomposition/tr2 服务传
    // product_id；Task·Requirement·milestone 侧服务保留 project 语义。
    let product_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.product (team_id, tenant_id, key, name, status) \
         SELECT team_id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $2, 'normal' \
           FROM core.project WHERE id = $1 RETURNING id",
    )
    .bind(boot.project_id)
    .bind(code)
    .fetch_one(pool)
    .await
    .unwrap();
    Fx {
        project_id: boot.project_id,
        product_id,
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
        fx.product_id,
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
        fx.product_id,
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
        fx.product_id,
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
        fx.product_id,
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
        fx.product_id,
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
        fx.product_id,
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
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, status, tenant_id) \
         SELECT $1, $2, $2, 't', 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(task_id)
    .bind(fx.project_id)
    .execute(&pool)
    .await
    .unwrap();
    work_package::assign_primary_task(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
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
        fx.product_id,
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
        fx.product_id,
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
    // DEV-TASK-140: tr2_report 报告换 WP 侧 product 锚（判据 project_id 已删，0077）。
    let tr2 = work_package_traceability::tr2_report(&pool, SYSTEM_TENANT, fx.product_id, wp.id)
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
        fx.product_id,
        wp_create("DC-P"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let child = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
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
        fx.product_id,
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
        // DEV-TASK-140: work_package_decomposition 0077 已删 project_id（Product 锚化）。
        "INSERT INTO delivery.work_package_decomposition \
         (tenant_id, parent_work_package_id, child_work_package_id, recorded_by) \
         SELECT tenant_id, $1, $2, $3 FROM delivery.work_package WHERE id = $1",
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
        fx.product_id,
        cc,
        pc,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
}

/// 建一个带主 WorkPackage 归属与 n 条验收标准的 Task（TR3 测试夹具）。
async fn task_with_criteria(
    pool: &PgPool,
    fx: &Fx,
    wp_id: Uuid,
    code: &str,
    criteria: usize,
) -> (Uuid, Vec<Uuid>) {
    let task_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, status, tenant_id) \
         SELECT $1, $2, $2, $3, 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(task_id)
    .bind(fx.project_id)
    .bind(format!("task {code}"))
    .execute(pool)
    .await
    .unwrap();
    work_package::assign_primary_task(
        pool,
        SYSTEM_TENANT,
        fx.product_id,
        task_id,
        wp_id,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let mut ids = Vec::new();
    for ordinal in 1..=criteria {
        let tc: Uuid = sqlx::query_scalar(
            "INSERT INTO delivery.task_acceptance_criterion \
             (project_id, task_id, ordinal, text, tenant_id) \
             SELECT project_id, id, $3, $4, tenant_id FROM delivery.task WHERE id = $1 \
             RETURNING id",
        )
        .bind(task_id)
        .bind(fx.project_id)
        .bind(ordinal as i32)
        .bind(format!("TC-{ordinal}"))
        .fetch_one(pool)
        .await
        .unwrap();
        ids.push(tc);
    }
    (task_id, ids)
}

async fn outcome_criterion_of(pool: &PgPool, wp_id: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         JOIN delivery.work_package w ON w.id = c.work_package_id \
         WHERE c.work_package_revision_id = w.current_revision_id AND w.id = $1",
    )
    .bind(wp_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn tr3_ready_gate_and_supportive_marking(pool: PgPool) {
    let fx = fixture(&pool, "T3-A").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp_create("T3-W1"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = outcome_criterion_of(&pool, wp.id).await;
    let (task_id, tcs) = task_with_criteria(&pool, &fx, wp.id, "T3", 2).await;
    let executor = PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()));

    // ① 两条判据都无交付指向、无支撑性 → ready 阻止（命令通道入口）。
    let err = pm_write::mark_task_batch_ready(
        &pool,
        &executor,
        SYSTEM_TENANT,
        fx.project_id,
        &[task_id],
        &fx.human,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("TR3 task contract incomplete"),
        "{err:?}"
    );

    // ② 支撑性不带理由 → 拒绝标记。
    let err = work_package_traceability::mark_criterion_supportive(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tcs[1],
        true,
        None,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("require a non-empty supportive_reason"),
        "{err:?}"
    );

    // ③ TC-2 标为支撑性并写明理由；仍无交付指向 → ready 继续阻止。
    work_package_traceability::mark_criterion_supportive(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tcs[1],
        true,
        Some("支撑性：仅辅助 TC-1 的验证准备"),
        fx.human_id,
    )
    .await
    .unwrap();
    let err = pm_write::mark_task_batch_ready(
        &pool,
        &executor,
        SYSTEM_TENANT,
        fx.project_id,
        &[task_id],
        &fx.human,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("TR3 task contract incomplete"),
        "{err:?}"
    );

    // ④ TC-1 登记交付指向 → 契约完整，ready 通过（UI 直写路径同检，
    //    此处经命令通道验证主入口）。
    work_package_traceability::save_delivery_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tcs[0],
        cid,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    pm_write::mark_task_batch_ready(
        &pool,
        &executor,
        SYSTEM_TENANT,
        fx.project_id,
        &[task_id],
        &fx.human,
    )
    .await
    .unwrap();
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "ready");

    // ⑤ 无主 WorkPackage 的 Task 不在交付链上 → 不受 TR3 约束。
    let bare = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, owner_project_id, title, status, tenant_id) \
         SELECT $1, $2, $2, 'bare', 'draft', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(bare)
    .bind(fx.project_id)
    .execute(&pool)
    .await
    .unwrap();
    let executor2 = PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()));
    pm_write::mark_task_batch_ready(
        &pool,
        &executor2,
        SYSTEM_TENANT,
        fx.project_id,
        &[bare],
        &fx.human,
    )
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn tr2_blocks_plan_submit_and_tr1_audited(pool: PgPool) {
    let fx = fixture(&pool, "T2-A").await;
    let (req_id, rev_id, _key) = approved_requirement(&pool, &fx, "T2-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp_create("T2-W1"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = outcome_criterion_of(&pool, wp.id).await;
    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        &work_package::RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: rev_id,
        },
        fx.human_id,
    )
    .await
    .unwrap();

    // 建计划（含 1 条任务建议）→ 首次提交：尚无物化任务，TR1/TR2 均无对象，放行。
    let plan = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        serde_json::from_value(serde_json::json!({
            "title": "计划 T2",
            "tasks": [
                {"key": "T1", "title": "任务 T1", "acceptance_criteria": ["c1"]}
            ]
        }))
        .unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let plan_id = plan.plan.id;
    let rev1: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    pm_application::task_plan::submit_plan_revision(&pool, SYSTEM_TENANT, plan_id, rev1, &fx.human)
        .await
        .unwrap();

    // SQL 钉批准（走既有审批链超测试范围；materialize 只看状态字段），
    // 物化后把计划带回 draft 以便再次提交同一修订。
    sqlx::query("UPDATE plan.task_plan SET status = 'approved' WHERE id = $1")
        .bind(plan_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE plan.task_plan_revision SET state = 'approved' WHERE id = $1")
        .bind(rev1)
        .execute(&pool)
        .await
        .unwrap();
    let materialized = pm_application::task_plan::materialize_plan(
        &pool,
        SYSTEM_TENANT,
        plan_id,
        serde_json::from_value(serde_json::json!({})).unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let task_id: Uuid = materialized["created"][0]["task_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    work_package::assign_primary_task(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        task_id,
        wp.id,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let tc: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_acceptance_criterion \
         (project_id, task_id, ordinal, text, tenant_id) \
         SELECT project_id, id, 1, 'TC', tenant_id FROM delivery.task WHERE id = $1 \
         RETURNING id",
    )
    .bind(task_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE plan.task_plan SET status = 'draft' WHERE id = $1")
        .bind(plan_id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE plan.task_plan_revision SET state = 'draft', submitted_at = NULL WHERE id = $1",
    )
    .bind(rev1)
    .execute(&pool)
    .await
    .unwrap();

    // 再次提交：OC-1 必需且无交付方 → TR2 阻止。
    let err = pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_id,
        rev1,
        &fx.human,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("TR2: required outcome criteria without a deliverer"),
        "{err:?}"
    );

    // 登记交付指向后 → 提交通过；TR1 报告（realizes 无下游指向）随提交审计呈现。
    work_package_traceability::save_delivery_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tc,
        cid,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    pm_application::task_plan::submit_plan_revision(&pool, SYSTEM_TENANT, plan_id, rev1, &fx.human)
        .await
        .unwrap();
    let after: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data FROM governance.audit_log \
         WHERE action = 'task_plan.submitted' ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let tr1 = after["tr1_report"].as_array().expect("tr1_report in audit");
    assert!(
        tr1.iter().any(|r| r["kind"] == "realizes_no_downstream"),
        "{tr1:?}"
    );
}

/// 经 071 门创建一条已确认修订（指定条目集），返回修订 id。
async fn new_approved_revision(
    pool: &PgPool,
    fx: &Fx,
    req_id: Uuid,
    items: serde_json::Value,
) -> Uuid {
    let view = requirement::create_draft(
        pool,
        SYSTEM_TENANT,
        req_id,
        serde_json::from_value(serde_json::json!({ "markdown": "# 需求\n", "items": items }))
            .unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    requirement::submit_revision(pool, SYSTEM_TENANT, req_id, view.id, &fx.human, &fx.root)
        .await
        .unwrap();
    let (hash,): (String,) =
        sqlx::query_as("SELECT content_hash FROM delivery.requirement_revision WHERE id = $1")
            .bind(view.id)
            .fetch_one(pool)
            .await
            .unwrap();
    requirement::confirm_revision(
        pool,
        SYSTEM_TENANT,
        req_id,
        view.id,
        ConfirmRevisionRequest {
            expected_content_hash: hash,
            expected_current_revision_id: None,
            expected_row_revision: None,
        },
        &fx.human,
    )
    .await
    .unwrap();
    view.id
}

fn base_items() -> serde_json::Value {
    serde_json::json!([
        {"id": "NG-1", "kind": "non_goal", "text": "无"},
        {"id": "R-1", "kind": "rule", "text": "规则", "source": "owner"},
        {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner", "refs": ["R-1"]},
        {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收", "refs": ["R-1"],
         "verification": "测试"}
    ])
}

#[sqlx::test(migrations = "../../migrations")]
async fn impact_list_and_lookup(pool: PgPool) {
    let fx = fixture(&pool, "IM-A").await;
    let (req_id, rev1, _key) = approved_requirement(&pool, &fx, "IM-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp_create("IM-W1"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = outcome_criterion_of(&pool, wp.id).await;
    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        &work_package::RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: rev1,
        },
        fx.human_id,
    )
    .await
    .unwrap();
    work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        cid,
        req_id,
        rev1,
        "AC-1",
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let (task_id, tcs) = task_with_criteria(&pool, &fx, wp.id, "IM", 1).await;
    work_package_traceability::save_delivery_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tcs[0],
        cid,
        None,
        fx.human_id,
    )
    .await
    .unwrap();

    // rev2：只改 R-1 文本。AC-1（引用 R-1、自身未变）→ 待验证影响（referenced）；
    // EX-1 同为 referenced 但无上游指向 → 不出现在清单。
    let mut items_r1 = base_items();
    items_r1[1]["text"] = serde_json::json!("规则（已澄清边界）");
    let rev2 = new_approved_revision(&pool, &fx, req_id, items_r1).await;
    let rows = work_package_traceability::impact_of_requirement_revision_change(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
        rev1,
        rev2,
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].item_key, "AC-1");
    assert_eq!(rows[0].impact_kind, "referenced");
    assert_eq!(rows[0].change_kind, "referenced");
    assert_eq!(rows[0].work_package_code, "IM-W1");
    assert_eq!(rows[0].criterion_key, "OC-1");
    assert_eq!(rows[0].task_id, Some(task_id));
    assert_eq!(rows[0].task_status.as_deref(), Some("draft"));
    assert_eq!(rows[0].evidence_count, 0);
    assert_eq!(rows[0].latest_verdict, None);
    assert!(rows[0].milestone_refs.is_empty());
    assert_eq!(rows[0].pending_decision, None);

    // rev3：AC-1 文本也改 → 确定影响（direct / content_changed）。
    let mut items_ac = base_items();
    items_ac[1]["text"] = serde_json::json!("规则（已澄清边界）");
    items_ac[3]["text"] = serde_json::json!("验收（含边界用例）");
    let rev3 = new_approved_revision(&pool, &fx, req_id, items_ac.clone()).await;
    let rows3 = work_package_traceability::impact_of_requirement_revision_change(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
        rev1,
        rev3,
    )
    .await
    .unwrap();
    assert_eq!(rows3.len(), 1, "{rows3:?}");
    assert_eq!(rows3[0].impact_kind, "direct");
    assert_eq!(rows3[0].change_kind, "content_changed");

    // rev4 与 rev3 条目全同 → 闭包为空 → 空清单。
    let items_same = items_ac.clone();
    let rev4 = new_approved_revision(&pool, &fx, req_id, items_same).await;
    let rows4 = work_package_traceability::impact_of_requirement_revision_change(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
        rev3,
        rev4,
    )
    .await
    .unwrap();
    assert!(rows4.is_empty(), "{rows4:?}");

    // 按编号查交付：给出钉住修订、交付 Task 与证据集合。
    let lk = work_package_traceability::lookup_deliverers_by_item_key(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        req_id,
        "AC-1",
    )
    .await
    .unwrap();
    assert_eq!(lk.len(), 1, "{lk:?}");
    assert_eq!(lk[0].requirement_revision_id, rev1);
    assert_eq!(lk[0].work_package_code, "IM-W1");
    assert_eq!(lk[0].task_id, Some(task_id));
    assert!(lk[0].evidence_ids.is_empty());
    assert_eq!(lk[0].criterion_key, "OC-1");
}

/// 071 §9 形态的条目集：AC 只指向例子，例子检查规则（AC→EX→R）。
fn via_example_items(rule_text: &str) -> serde_json::Value {
    serde_json::json!([
        {"id": "NG-1", "kind": "non_goal", "text": "无"},
        {"id": "R-1", "kind": "rule", "text": rule_text, "source": "owner"},
        {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner", "refs": ["R-1"]},
        {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收", "refs": ["EX-1"],
         "verification": "测试"}
    ])
}

/// U-1d（DEV-决策-012）：影响闭包沿条目引用传递——规则文本变更经例子
/// 到达覆盖它的验收标准（其上游指向、交付 Task 进影响清单）。
/// 只走一跳的旧实现会给空清单。
#[sqlx::test(migrations = "../../migrations")]
async fn impact_closure_reaches_ac_through_example(pool: PgPool) {
    let fx = fixture(&pool, "IM-B").await;
    // rev1：经 C9 门提交确认（AC→EX→R）。
    let entry = requirement::create_requirement(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        serde_json::from_value(serde_json::json!({
            "code": "IM-2", "title": "需求 IM-2", "markdown": "# IM-2\n",
            "items": via_example_items("规则原文")
        }))
        .unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let rev1 = entry.latest_revision_id.unwrap();
    requirement::submit_revision(&pool, SYSTEM_TENANT, entry.id, rev1, &fx.human, &fx.root)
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
        SYSTEM_TENANT,
        entry.id,
        rev1,
        ConfirmRevisionRequest {
            expected_content_hash: hash,
            expected_current_revision_id: None,
            expected_row_revision: None,
        },
        &fx.human,
    )
    .await
    .unwrap();

    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp_create("IM-W2"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = outcome_criterion_of(&pool, wp.id).await;
    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        &work_package::RealizesPin {
            requirement_id: entry.id,
            requirement_revision_id: rev1,
        },
        fx.human_id,
    )
    .await
    .unwrap();
    work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        cid,
        entry.id,
        rev1,
        "AC-1",
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    let (task_id, tcs) = task_with_criteria(&pool, &fx, wp.id, "IM2", 1).await;
    work_package_traceability::save_delivery_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        tcs[0],
        cid,
        None,
        fx.human_id,
    )
    .await
    .unwrap();

    // rev2：只改规则文本。EX-1、AC-1 自身未变——闭包须沿引用传递：
    // R-1(direct) → EX-1(referenced) → AC-1(referenced)。
    let rev2 =
        new_approved_revision(&pool, &fx, entry.id, via_example_items("规则原文（修订）")).await;
    let rows = work_package_traceability::impact_of_requirement_revision_change(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        entry.id,
        rev1,
        rev2,
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].item_key, "AC-1");
    assert_eq!(rows[0].impact_kind, "referenced");
    assert_eq!(rows[0].task_id, Some(task_id));
    assert_eq!(rows[0].work_package_code, "IM-W2");

    // rev3 与 rev2 条目全同 → 空闭包 → 空清单。
    let rev3 =
        new_approved_revision(&pool, &fx, entry.id, via_example_items("规则原文（修订）")).await;
    let rows3 = work_package_traceability::impact_of_requirement_revision_change(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        entry.id,
        rev2,
        rev3,
    )
    .await
    .unwrap();
    assert!(rows3.is_empty(), "{rows3:?}");
}

/// U-1 后续（DEV-TASK-080；072 §7 指向列）：任务书“指向”列使命名 WP 后，
/// TR2 在首次提交即真实检查（076 记录的“首次提交空放行”残余闭合）；
/// 指向列的交付承诺在该时点计为交付方；无效指向 TR5 式拒绝。
#[sqlx::test(migrations = "../../migrations")]
async fn tr2_first_submission_blocking_via_plan_pointers(pool: PgPool) {
    let fx = fixture(&pool, "PP-A").await;
    let (_req_id, _rev_id, _key) = approved_requirement(&pool, &fx, "PP-1").await;

    // WP 两条必需结果标准。
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        serde_json::from_value(serde_json::json!({
            "code": "PP-W1", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"},
                {"criterion_key": "OC-2", "ordinal": 2, "required": true,
                 "verification_kind": "manual", "criterion_definition_hash": "h2"}
            ]
        }))
        .unwrap(),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let wp_rev: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM delivery.work_package WHERE id = $1")
            .bind(wp.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let crit: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, criterion_key FROM delivery.work_package_outcome_criterion \
         WHERE work_package_revision_id = $1 ORDER BY ordinal",
    )
    .bind(wp_rev)
    .fetch_all(&pool)
    .await
    .unwrap();
    let cid1 = crit.iter().find(|(_, k)| k == "OC-1").unwrap().0;
    let cid2 = crit.iter().find(|(_, k)| k == "OC-2").unwrap().0;

    let mk_plan = |code: &str, deliveries: serde_json::Value| {
        // 部分指向场景：c2 支撑性（TR3 满足），让 TR2 的 OC-2 缺口单独暴露。
        let supportive = if deliveries.as_array().map(|a| a.len()).unwrap_or(0) == 1 {
            serde_json::json!([{ "criterion_index": 1, "reason": "支撑性：验证准备" }])
        } else {
            serde_json::json!([])
        };
        serde_json::from_value::<pm_application::task_plan::CreatePlanRequest>(serde_json::json!({
            "title": format!("计划 {code}"),
            "tasks": [{
                "key": "T1",
                "title": "任务 T1",
                "acceptance_criteria": ["c1", "c2"],
                "deliveries": deliveries,
                "supportive_criteria": supportive
            }]
        }))
        .unwrap()
    };
    fn assert_err_contains(body: &str, needle: &str) {
        assert!(body.contains(needle), "{body}");
    }

    // ① 无指向：计划未连接任何 WP → 如实放行（非本任务残余）。
    let plan_a = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan("PP-A", serde_json::json!([])),
        &fx.human,
    )
    .await
    .unwrap();
    let rev_a: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_a.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_a.plan.id,
        rev_a,
        &fx.human,
    )
    .await
    .unwrap();

    // ② 指向只覆盖 OC-1 → 命名 WP 进作用域，OC-2 无交付方 → 首次提交阻止。
    let plan_b = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PP-B",
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid1,
                                 "work_package_revision_id": wp_rev }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let rev_b: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_b.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let err = pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_b.plan.id,
        rev_b,
        &fx.human,
    )
    .await
    .unwrap_err();
    assert_err_contains(&format!("{err:?}"), "OC-2");

    // ③ 指向补齐 OC-1+OC-2 → 提交放行（指向列计为交付方承诺）。
    let plan_c = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PP-C",
            serde_json::json!([
                { "criterion_index": 0, "outcome_criterion_id": cid1,
                  "work_package_revision_id": wp_rev },
                { "criterion_index": 1, "outcome_criterion_id": cid2,
                  "work_package_revision_id": wp_rev }
            ]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let rev_c: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_c.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_c.plan.id,
        rev_c,
        &fx.human,
    )
    .await
    .unwrap();

    // ④ 指向不存在的结果标准 → TR5 式拒绝。
    let plan_d = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PP-D",
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": Uuid::new_v4(),
                                 "work_package_revision_id": wp_rev }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let rev_d: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_d.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let err = pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_d.plan.id,
        rev_d,
        &fx.human,
    )
    .await
    .unwrap_err();
    assert_err_contains(
        &format!("{err:?}"),
        "does not exist on work package revision",
    );

    // ⑤ criterion_index 越界 → 拒绝。
    let plan_e = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        serde_json::from_value(serde_json::json!({
            "title": "计划 PP-E",
            "tasks": [{
                "key": "T1",
                "title": "任务 T1",
                "acceptance_criteria": ["c1"],
                "deliveries": [{ "criterion_index": 1, "outcome_criterion_id": cid1,
                                 "work_package_revision_id": wp_rev }]
            }]
        }))
        .unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let rev_e: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_e.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let err = pm_application::task_plan::submit_plan_revision(
        &pool,
        SYSTEM_TENANT,
        plan_e.plan.id,
        rev_e,
        &fx.human,
    )
    .await
    .unwrap_err();
    assert_err_contains(&format!("{err:?}"), "criterion index");
}

/// 081 增量 1：验收基线提议/批准（DEV-计划-005 §6.4 一次人类确认；0071 指针同事务）。
#[sqlx::test(migrations = "../../migrations")]
async fn milestone_acceptance_baseline_propose_and_approve(pool: PgPool) {
    use pm_application::work_package_milestone_acceptance as ma;

    let fx = fixture(&pool, "MA-A").await;
    let milestone_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.milestone (id, project_id, name, tenant_id) \
         SELECT $1, $2, 'M-1', tenant_id FROM core.project WHERE id = $2",
    )
    .bind(milestone_id)
    .bind(fx.project_id)
    .execute(&pool)
    .await
    .unwrap();

    let req1 = serde_json::from_value::<ma::ProposeAcceptanceBaselineRequest>(serde_json::json!({
        "criteria": [
            {"criterion_key": "MAC-1", "ordinal": 1, "required": true,
             "criterion_ref": "AC-1"},
            {"criterion_key": "MAC-2", "ordinal": 2, "required": true}
        ],
        "change_reason": "首版验收基线"
    }))
    .unwrap();
    // ① 提议 → draft，修订号 1，判据随修订冻结。
    let rev1 = ma::propose_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &req1,
        fx.human_id,
    )
    .await
    .unwrap();
    let (revs, crits) =
        ma::list_acceptance_baselines(&pool, SYSTEM_TENANT, fx.project_id, milestone_id)
            .await
            .unwrap();
    assert_eq!(revs.len(), 1);
    assert_eq!(revs[0].acceptance_revision_no, 1);
    assert_eq!(revs[0].baseline_status, "draft");
    assert_eq!(crits.len(), 2);

    // ② 哈希不符 → Conflict（不得以错误内容批准）。
    let err = ma::approve_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev1,
        "wrong-hash",
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("content hash mismatch"),
        "{err:?}"
    );

    // ③ 正确哈希 → approved + 指针切换（同事务）。
    let hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM delivery.milestone_acceptance_revision WHERE id = $1",
    )
    .bind(rev1)
    .fetch_one(&pool)
    .await
    .unwrap();
    ma::approve_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev1,
        &hash,
        fx.human_id,
    )
    .await
    .unwrap();
    let pointer: Option<Uuid> = sqlx::query_scalar(
        "SELECT current_acceptance_revision_id FROM delivery.milestone WHERE id = $1",
    )
    .bind(milestone_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pointer, Some(rev1));

    // ④ 重复批准同基线（哈希相符）→ 幂等成功；修订号 2 提议并批准 → 指针迁移。
    ma::approve_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev1,
        &hash,
        fx.human_id,
    )
    .await
    .unwrap();
    let rev2 = ma::propose_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &serde_json::from_value(serde_json::json!({
            "criteria": [{"criterion_key": "MAC-1", "ordinal": 1, "required": true}],
            "change_reason": "收紧基线"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let (revs, _) =
        ma::list_acceptance_baselines(&pool, SYSTEM_TENANT, fx.project_id, milestone_id)
            .await
            .unwrap();
    assert_eq!(revs.len(), 2);
    assert_eq!(revs[1].acceptance_revision_no, 2);
    let hash2: String = sqlx::query_scalar(
        "SELECT content_hash FROM delivery.milestone_acceptance_revision WHERE id = $1",
    )
    .bind(rev2)
    .fetch_one(&pool)
    .await
    .unwrap();
    ma::approve_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev2,
        &hash2,
        fx.human_id,
    )
    .await
    .unwrap();
    let pointer: Option<Uuid> = sqlx::query_scalar(
        "SELECT current_acceptance_revision_id FROM delivery.milestone WHERE id = $1",
    )
    .bind(milestone_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(pointer, Some(rev2));

    // ⑤ 空判据集 → 拒绝。
    let err = ma::propose_acceptance_baseline(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &serde_json::from_value(serde_json::json!({"criteria": []})).unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("at least one criterion"),
        "{err:?}"
    );
}

/// 086：计划级 TR3（072 §5 计划提交时机）+ 支撑性标注物化。
/// 交付类任务建议（有指向）的每条判据要么有指向、要么支撑性（理由强制）；
/// 物化把支撑性写入判据行，与 ready 点 TR3 口径一致。
#[sqlx::test(migrations = "../../migrations")]
async fn plan_level_tr3_and_supportive_materialization(pool: PgPool) {
    let fx = fixture(&pool, "PT-A").await;
    let (_req_id, _rev_id, _key) = approved_requirement(&pool, &fx, "PT-1").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        serde_json::from_value(serde_json::json!({
            "code": "PT-W1", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
            ]
        }))
        .unwrap(),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let wp_rev: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM delivery.work_package WHERE id = $1")
            .bind(wp.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let cid: Uuid = sqlx::query_scalar(
        "SELECT id FROM delivery.work_package_outcome_criterion \
         WHERE work_package_revision_id = $1 AND criterion_key = 'OC-1'",
    )
    .bind(wp_rev)
    .fetch_one(&pool)
    .await
    .unwrap();

    let mk_plan = |code: &str,
                   criteria: usize,
                   deliveries: serde_json::Value,
                   supportive: serde_json::Value| {
        let mut criteria_json = Vec::new();
        for i in 0..criteria {
            criteria_json.push(serde_json::json!(format!("c{}", i + 1)));
        }
        serde_json::from_value::<pm_application::task_plan::CreatePlanRequest>(serde_json::json!({
            "title": format!("计划 {code}"),
            "tasks": [{
                "key": "T1",
                "title": "任务 T1",
                "acceptance_criteria": criteria_json,
                "deliveries": deliveries,
                "supportive_criteria": supportive
            }]
        }))
        .unwrap()
    };
    async fn submit(
        pool: &PgPool,
        human: &AuditActor,
        plan_id: Uuid,
    ) -> Result<
        pm_application::task_plan::TaskPlanRevisionView,
        pm_application::pm_write::PmWriteError,
    > {
        let rev: Uuid =
            sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
                .bind(plan_id)
                .fetch_one(pool)
                .await
                .unwrap();
        pm_application::task_plan::submit_plan_revision(pool, SYSTEM_TENANT, plan_id, rev, human)
            .await
    }

    // ① 交付类任务（有指向）但 c2 既无指向又无支撑性 → 计划级 TR3 阻止。
    let plan_a = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PT-A",
            2,
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid,
                                 "work_package_revision_id": wp_rev }]),
            serde_json::json!([]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let err = submit(&pool, &fx.human, plan_a.plan.id).await.unwrap_err();
    assert!(
        format!("{err:?}").contains("neither a delivery pointer nor a supportive mark"),
        "{err:?}"
    );

    // ② 同一判据既指向又支撑 → 互斥拒绝。
    let plan_b = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PT-B",
            2,
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid,
                                 "work_package_revision_id": wp_rev }]),
            serde_json::json!([{ "criterion_index": 0, "reason": "双重标注" }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let err = submit(&pool, &fx.human, plan_b.plan.id).await.unwrap_err();
    assert!(format!("{err:?}").contains("mutually exclusive"), "{err:?}");

    // ③ 交付类任务（有指向）的支撑性理由缺失 → 拒绝
    //    （无指向任务不受检——非交付链，见 DEV-TASK-086 设计）。
    let plan_c = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PT-C",
            2,
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid,
                                 "work_package_revision_id": wp_rev }]),
            serde_json::json!([{ "criterion_index": 1, "reason": "  " }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let err = submit(&pool, &fx.human, plan_c.plan.id).await.unwrap_err();
    assert!(
        format!("{err:?}").contains("supportive mark needs a reason"),
        "{err:?}"
    );

    // ④ 越界下标 → 拒绝。
    let plan_d = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PT-D",
            1,
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid,
                                 "work_package_revision_id": wp_rev }]),
            serde_json::json!([{ "criterion_index": 5, "reason": "r" }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    let err = submit(&pool, &fx.human, plan_d.plan.id).await.unwrap_err();
    assert!(format!("{err:?}").contains("criterion index"), "{err:?}");

    // ⑤ 合法组合（c1 指向 + c2 支撑性）→ 提交放行。
    let plan_e = pm_application::task_plan::create_plan(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        mk_plan(
            "PT-E",
            2,
            serde_json::json!([{ "criterion_index": 0, "outcome_criterion_id": cid,
                                 "work_package_revision_id": wp_rev }]),
            serde_json::json!([{ "criterion_index": 1, "reason": "支撑性：验证准备" }]),
        ),
        &fx.human,
    )
    .await
    .unwrap();
    submit(&pool, &fx.human, plan_e.plan.id).await.unwrap();

    // ⑥ 物化（SQL 钉批准）→ 支撑性随判据写入，与 ready 点 TR3 口径一致。
    let rev_e: Uuid =
        sqlx::query_scalar("SELECT current_revision_id FROM plan.task_plan WHERE id = $1")
            .bind(plan_e.plan.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE plan.task_plan SET status = 'approved' WHERE id = $1")
        .bind(plan_e.plan.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE plan.task_plan_revision SET state = 'approved' WHERE id = $1")
        .bind(rev_e)
        .execute(&pool)
        .await
        .unwrap();
    let materialized = pm_application::task_plan::materialize_plan(
        &pool,
        SYSTEM_TENANT,
        plan_e.plan.id,
        serde_json::from_value(serde_json::json!({})).unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let task_id: Uuid = materialized["created"][0]["task_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let (supportive_count, with_reason): (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER (WHERE supportive), \
                count(*) FILTER (WHERE supportive AND supportive_reason IS NOT NULL) \
          FROM delivery.task_acceptance_criterion WHERE task_id = $1",
    )
    .bind(task_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        (supportive_count, with_reason),
        (1, 1),
        "c2 支撑性随物化落库"
    );
}
