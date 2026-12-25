//! DEV-TASK-077 · 缺陷分流集成测试（增量 1）：
//! 类型化缺陷引用的保存校验（TR5 同型拒绝/通过）、判定记录（P6 出处强制、
//! 无引用缺陷显式标记）、OD-05 关闭回填。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::defect_triage;
use pm_application::issue_risk;
use pm_application::knowledge::KnowledgeRoot;
use pm_application::pm_write::PmWriteError;
use pm_application::requirement::{self, ConfirmRevisionRequest};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    project_id: Uuid,
    // DEV-TASK-140: WP 聚合 0077 换 Product 锚（根表无 project_id）。
    product_id: Uuid,
    human: AuditActor,
    human_id: Uuid,
}

async fn fixture(pool: &PgPool, code: &str) -> Fx {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("dt077-{code}"),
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
    // 的 tenant），WP create/pin/assign/upstream 服务传 product_id；defect 引用
    // 与材料聚合保留 project 语义。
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
    }
}

/// 071 门后创建一条已确认需求修订（含 AC-1 引用 R-1、EX-1），返回 (req, rev)。
async fn approved_requirement(pool: &PgPool, fx: &Fx, code: &str) -> (Uuid, Uuid) {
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
    let rev_id = entry.latest_revision_id.unwrap();
    let root =
        KnowledgeRoot::new(std::env::temp_dir().join(format!("dt077-{code}-{}", Uuid::new_v4())));
    requirement::submit_revision(pool, SYSTEM_TENANT, entry.id, rev_id, &fx.human, &root)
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
    (entry.id, rev_id)
}

async fn item_ref(
    kind: &str,
    req_id: Uuid,
    rev_id: Uuid,
    key: &str,
) -> defect_triage::RegisterDefectRefRequest {
    serde_json::from_value(serde_json::json!({
        "ref_kind": kind, "item_key": key,
        "requirement_id": req_id, "requirement_revision_id": rev_id
    }))
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn defect_ref_register_and_reject(pool: PgPool) {
    let fx = fixture(&pool, "DR-A").await;
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "缺陷 A",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();
    let (req_id, rev_id) = approved_requirement(&pool, &fx, "DR-1").await;

    // ① AC 引用（钉住已确认修订，键存在）→ 通过。
    let id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("ac", req_id, rev_id, "AC-1").await,
        fx.human_id,
    )
    .await
    .unwrap();
    let refs = defect_triage::list_defect_refs(&pool, SYSTEM_TENANT, fx.project_id, issue_id)
        .await
        .unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].id, id);
    assert_eq!(refs[0].item_key, "AC-1");

    // ② 键不存在 → 拒绝。
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("ac", req_id, rev_id, "AC-99").await,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("does not exist"), "{err:?}");

    // ③ 缺修订 → 拒绝。
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "ac", "item_key": "AC-1", "requirement_id": req_id
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("must pin"), "{err:?}");

    // ④ 未知 ref_kind → 拒绝。
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "milestone", "item_key": "M-1"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("ref_kind"), "{err:?}");

    // ⑤ 同载体同修订同编号重复 → 唯一约束拒绝。
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("ac", req_id, rev_id, "AC-1").await,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("Db("), "{err:?}");

    // ⑥ 规则引用 → 通过。
    defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("rule", req_id, rev_id, "R-1").await,
        fx.human_id,
    )
    .await
    .unwrap();
    let refs = defect_triage::list_defect_refs(&pool, SYSTEM_TENANT, fx.project_id, issue_id)
        .await
        .unwrap();
    assert_eq!(refs.len(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn outcome_and_task_criterion_refs(pool: PgPool) {
    let fx = fixture(&pool, "DR-B").await;
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "缺陷 B",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();

    // ① outcome_criterion：先建 WP（当前修订），键存在 → 通过；错键 → 拒绝。
    let wp = pm_application::work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        serde_json::from_value(serde_json::json!({
            "code": "DR-W1", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
            ]
        }))
        .unwrap(),
        &KnowledgeRoot::new(std::env::temp_dir().join(format!("dt077b-{}", Uuid::new_v4()))),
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
    defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "outcome_criterion", "item_key": "OC-1",
            "work_package_id": wp.id, "work_package_revision_id": wp_rev
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "outcome_criterion", "item_key": "OC-99",
            "work_package_id": wp.id, "work_package_revision_id": wp_rev
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("does not exist"), "{err:?}");

    // ② task_criterion：判据行存在 → 通过；缺行 id → 拒绝。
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
    defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "task_criterion", "item_key": tc_id.to_string(),
            "task_id": task_id, "task_criterion_id": tc_id
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let err = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "task_criterion", "item_key": Uuid::new_v4().to_string()
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("task_criterion_id"), "{err:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn triage_verdict_and_close_backfill(pool: PgPool) {
    let fx = fixture(&pool, "DR-C").await;
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "缺陷 C",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();
    let (req_id, rev_id) = approved_requirement(&pool, &fx, "DR-2").await;
    let ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("ac", req_id, rev_id, "AC-1").await,
        fx.human_id,
    )
    .await
    .unwrap();

    // ① P6：出处为空 → 拒绝。
    let err = defect_triage::record_triage_verdict(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "defect_ref_id": ref_id, "verdict": "implementation_deviation",
            "c1_source": "", "c2_source": "AC-1@" , "c3_source": "Owner 陈述",
            "route": "交付评审 changes_requested"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("c1_source is required"),
        "{err:?}"
    );

    // ② 非法判定 → 拒绝。
    let err = defect_triage::record_triage_verdict(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "defect_ref_id": ref_id, "verdict": "maybe_bug",
            "c1_source": "AC-1@rev1", "c2_source": "AC-1@rev1", "c3_source": "Owner",
            "route": "x"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("verdict must be"), "{err:?}");

    // ③ 带完整出处 → 记录成功；OD-05：关闭须证据。
    let tid = defect_triage::record_triage_verdict(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "defect_ref_id": ref_id, "verdict": "implementation_deviation",
            "c1_source": format!("AC-1@{rev_id}: 验收"),
            "c2_source": format!("R-1@{rev_id}: 规则"),
            "c3_source": "Owner 确认意图与上游一致",
            "route": "交付评审 changes_requested 后返工"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();

    // OD-05 挂载在真实 transition_issue 路径：无证据 → 拒绝；带证据 →
    // 关闭并回填（同事务原子）。
    let err = issue_risk::transition_issue(
        &pool,
        SYSTEM_TENANT,
        issue_id,
        "resolved",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("OD-05"), "{err:?}");
    issue_risk::transition_issue(
        &pool,
        SYSTEM_TENANT,
        issue_id,
        "resolved",
        None,
        Some("返工交付：重验证据 + 对照 AC-1 通过"),
        &fx.human,
    )
    .await
    .unwrap();
    let tri = defect_triage::list_triage_records(&pool, SYSTEM_TENANT, fx.project_id, issue_id)
        .await
        .unwrap();
    assert_eq!(tri.len(), 1);
    assert_eq!(tri[0].id, tid);
    assert!(tri[0].closed_at.is_some());
    assert!(tri[0]
        .closure_evidence
        .as_deref()
        .unwrap()
        .contains("对照 AC-1"));
    // 状态已 resolved；再迁移拒绝（终态）。
    assert!(issue_risk::transition_issue(
        &pool,
        SYSTEM_TENANT,
        issue_id,
        "cancelled",
        Some("late"),
        None,
        &fx.human,
    )
    .await
    .is_err());

    // ④ 无引用缺陷：显式标 unreferenced（走 Phase F/规划路径）→ 通过；
    //    unref=non_defect 必须配 verdict=non_defect → 否则拒绝。
    defect_triage::record_triage_verdict(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "verdict": "spec_gap", "unref_kind": "unreferenced",
            "c1_source": "不适用：无可归属判据",
            "c2_source": "不适用", "c3_source": "Owner 确认需要新条目",
            "route": "071 新候选修订"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let err = defect_triage::record_triage_verdict(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "verdict": "spec_gap", "unref_kind": "non_defect",
            "c1_source": "x", "c2_source": "x", "c3_source": "x", "route": "x"
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("requires verdict = non_defect"),
        "{err:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn issue_close_without_triage_unchanged(pool: PgPool) {
    let fx = fixture(&pool, "DR-D").await;
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "普通 Issue",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();
    // 无判定记录的 Issue 关闭行为不变（既有流程，无需证据）。
    issue_risk::transition_issue(
        &pool,
        SYSTEM_TENANT,
        issue_id,
        "resolved",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();
}

#[sqlx::test(migrations = "../../migrations")]
async fn triage_materials_three_way(pool: PgPool) {
    use pm_application::work_package;
    use pm_application::work_package_traceability;

    let fx = fixture(&pool, "DR-E").await;
    let (req_id, rev_id) = approved_requirement(&pool, &fx, "DR-3").await;

    // WP + 上游指向（AC-1）+ Task 交付指向 + 任务书判据。
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        serde_json::from_value(serde_json::json!({
            "code": "DR-W2", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
            ]
        }))
        .unwrap(),
        &KnowledgeRoot::new(std::env::temp_dir().join(format!("dt077e-{}", Uuid::new_v4()))),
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
        "SELECT c.id FROM delivery.work_package_outcome_criterion c \
         WHERE c.work_package_revision_id = $1 AND c.criterion_key = 'OC-1'",
    )
    .bind(wp_rev)
    .fetch_one(&pool)
    .await
    .unwrap();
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
    work_package_traceability::save_upstream_ref(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        cid,
        req_id,
        rev_id,
        "AC-1",
        None,
        fx.human_id,
    )
    .await
    .unwrap();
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

    // ① AC 引用材料：C1 = 交付 Task 的任务书原文（非空）；C2 = 上游条目原文。
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "缺陷 E",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();
    let ac_ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("ac", req_id, rev_id, "AC-1").await,
        fx.human_id,
    )
    .await
    .unwrap();
    let m = defect_triage::triage_materials_for_ref(&pool, SYSTEM_TENANT, fx.project_id, ac_ref_id)
        .await
        .unwrap();
    assert_eq!(m.c1_task_criteria.len(), 1, "{m:?}");
    assert_eq!(m.c1_task_criteria[0].task_id, task_id);
    assert!(m.c1_task_criteria[0].text.contains("TC"));
    let c2 = m.c2_upstream.as_ref().unwrap();
    assert_eq!(c2.text, "验收");
    assert_eq!(c2.refs, vec!["R-1".to_string()]);
    assert!(c2.source.contains(&rev_id.to_string()));

    // ② 规则引用材料：C1 经引用链取指向 R-1 的 AC 的交付方（同一 Task）。
    let rule_ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("rule", req_id, rev_id, "R-1").await,
        fx.human_id,
    )
    .await
    .unwrap();
    let m2 =
        defect_triage::triage_materials_for_ref(&pool, SYSTEM_TENANT, fx.project_id, rule_ref_id)
            .await
            .unwrap();
    assert_eq!(m2.c1_task_criteria.len(), 1, "{m2:?}");
    assert_eq!(m2.c2_upstream.as_ref().unwrap().text, "规则");

    // ③ outcome_criterion 引用材料：C1 = 交付指向下的任务书判据原文。
    let oc_ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "outcome_criterion", "item_key": "OC-1",
            "work_package_id": wp.id, "work_package_revision_id": wp_rev
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let m3 =
        defect_triage::triage_materials_for_ref(&pool, SYSTEM_TENANT, fx.project_id, oc_ref_id)
            .await
            .unwrap();
    assert_eq!(m3.c1_task_criteria.len(), 1, "{m3:?}");
    assert!(m3.c2_upstream.as_ref().unwrap().source.contains("OC-1"));

    // ④ task_criterion 引用材料：C1 = 该判据原文；C2 = 其交付指向的上游标准。
    let tc_ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &serde_json::from_value(serde_json::json!({
            "ref_kind": "task_criterion", "item_key": tc_id.to_string(),
            "task_id": task_id, "task_criterion_id": tc_id
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let m4 =
        defect_triage::triage_materials_for_ref(&pool, SYSTEM_TENANT, fx.project_id, tc_ref_id)
            .await
            .unwrap();
    assert_eq!(m4.c1_task_criteria[0].text, "TC");
    assert!(m4.c2_upstream.as_ref().unwrap().source.contains("OC-1"));
}

/// U-1d（DEV-决策-012）：缺陷引用规则时，C1 材料按覆盖关系取交付方——
/// 直接指向该规则的验收标准，或经检查该规则的例子（071 §9 的 AC→EX→R
/// 形态下，旧实现只认直接指向会取到空集）。
#[sqlx::test(migrations = "../../migrations")]
async fn rule_ref_materials_via_covering_example(pool: PgPool) {
    let fx = fixture(&pool, "DR-F").await;
    let issue_id = issue_risk::create_issue(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        "缺陷 F",
        None,
        None,
        &fx.human,
    )
    .await
    .unwrap();

    // 已确认修订（经 C9 门）：AC 只指向例子，例子检查 R-1。
    let entry = requirement::create_requirement(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        serde_json::from_value(serde_json::json!({
            "code": "DR-4", "title": "需求 DR-4", "markdown": "# DR-4\n",
            "items": [
                {"id": "NG-1", "kind": "non_goal", "text": "无"},
                {"id": "R-1", "kind": "rule", "text": "规则", "source": "owner"},
                {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner",
                 "refs": ["R-1"]},
                {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收",
                 "refs": ["EX-1"], "verification": "测试"}
            ]
        }))
        .unwrap(),
        &fx.human,
    )
    .await
    .unwrap();
    let rev1 = entry.latest_revision_id.unwrap();
    let root = KnowledgeRoot::new(std::env::temp_dir().join(format!("dt077f-{}", Uuid::new_v4())));
    requirement::submit_revision(&pool, SYSTEM_TENANT, entry.id, rev1, &fx.human, &root)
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

    // WP + 上游指向（AC-1）+ Task 交付指向 + 任务书判据。
    let wp = pm_application::work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        serde_json::from_value(serde_json::json!({
            "code": "DR-W3", "markdown": "# WP\n",
            "criteria": [
                {"criterion_key": "OC-1", "ordinal": 1, "required": true,
                 "verification_kind": "automated_test", "criterion_definition_hash": "h1"}
            ]
        }))
        .unwrap(),
        &KnowledgeRoot::new(std::env::temp_dir().join(format!("dt077f-wp-{}", Uuid::new_v4()))),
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
    pm_application::work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        &pm_application::work_package::RealizesPin {
            requirement_id: entry.id,
            requirement_revision_id: rev1,
        },
        fx.human_id,
    )
    .await
    .unwrap();
    pm_application::work_package_traceability::save_upstream_ref(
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
    pm_application::work_package::assign_primary_task(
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
    pm_application::work_package_traceability::save_delivery_ref(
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

    // 规则引用：材料经 EX-1 找到覆盖它的 AC-1 及其交付任务。
    let rule_ref_id = defect_triage::register_defect_ref(
        &pool,
        SYSTEM_TENANT,
        fx.project_id,
        issue_id,
        &item_ref("rule", entry.id, rev1, "R-1").await,
        fx.human_id,
    )
    .await
    .unwrap();
    let m =
        defect_triage::triage_materials_for_ref(&pool, SYSTEM_TENANT, fx.project_id, rule_ref_id)
            .await
            .unwrap();
    assert_eq!(m.c1_task_criteria.len(), 1, "{m:?}");
    assert_eq!(m.c1_task_criteria[0].task_id, task_id);
    assert_eq!(m.c2_upstream.as_ref().unwrap().text, "规则");
}
