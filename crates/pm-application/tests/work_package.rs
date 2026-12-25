//! DEV-TASK-075 · WorkPackage 聚合服务集成测试（增量 2）。
//!
//! 覆盖点：
//! - 创建：聚合 + 首版 Git 钉修订 + 判据投影 + 视图；
//! - §30：零必需判据的修订被拒（空集不视为满足）；
//! - OD-02：判据键跨修订稳定（丢键拒绝）；
//! - realizes：钉住已确认 Requirement 修订；重钉 = 关旧开新；未确认修订被拒；
//! - 主归属：三列 PK 至多一个；换包冲突；同包幂等。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::requirement::{self, ConfirmRevisionRequest};
use pm_application::work_package::{
    self, CreateWorkPackageRequest, OutcomeCriterionInput, RealizesPin,
};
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
            project_name: format!("wp075-{code}"),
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
    // 的 tenant），WP create/revision/pin/assign 服务一律传 product_id。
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
            std::env::temp_dir().join(format!("ai-pm-wp075-{code}-{}", Uuid::new_v4())),
        ),
    }
}

fn criteria() -> Vec<OutcomeCriterionInput> {
    serde_json::from_value(serde_json::json!([
        {"id": "x", "criterion_key": "OC-1", "ordinal": 1, "required": true,
         "text": "占位", "verification_kind": "automated_test",
         "criterion_definition_hash": "h1"},
        {"id": "x", "criterion_key": "OC-2", "ordinal": 2, "required": false,
         "text": "可选", "verification_kind": "manual"}
    ]))
    .unwrap()
}

fn req_create(code: &str) -> CreateWorkPackageRequest {
    serde_json::from_value(serde_json::json!({
        "code": code,
        "markdown": format!("# WP {code}\n\n目标与判据正文"),
        "criteria": criteria(),
    }))
    .unwrap()
}

/// 071 收敛门之后：创建一条已确认的需求修订（供 realizes 钉住）。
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
                {"id": "EX-1", "kind": "example", "text": "例子", "origin": "owner", "refs": ["R-1"]},
                {"id": "AC-1", "kind": "acceptance_criterion", "text": "验收", "refs": ["R-1"], "verification": "测试"}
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
    // S02D-16：content_hash 在提交绑定后收敛为 sha256(markdown)，从库面取值。
    let (hash,): (String,) =
        sqlx::query_as("SELECT content_hash FROM delivery.requirement_revision WHERE id = $1")
            .bind(rev_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let view = requirement::confirm_revision(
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
    .unwrap_or_else(|_| panic!("confirm"));
    let _ = view;
    (entry.id, rev_id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn create_creates_aggregate_revision_and_criteria(pool: PgPool) {
    let fx = fixture(&pool, "WP-CREATE").await;
    let view = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req_create("WP-A"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(view.status, "draft");
    assert_eq!(
        view.revision, 2,
        "aggregate optimistic revision bumped by the cursor update"
    );
    assert_eq!(view.current_revision_no, Some(1));

    let n: (i64,) = sqlx::query_as(
        "SELECT count(*) FROM delivery.work_package_outcome_criterion \
         WHERE work_package_id = $1",
    )
    .bind(view.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n.0, 2, "criteria projected onto revision 1");

    // Git 钉存在：修订行有 sha/hash，知识文档已建。
    let (sha, hash): (String, String) = sqlx::query_as(
        "SELECT git_commit_sha, content_hash FROM delivery.work_package_revision \
         WHERE work_package_id = $1 AND revision_no = 1",
    )
    .bind(view.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!sha.is_empty() && !hash.is_empty());
}

#[sqlx::test(migrations = "../../migrations")]
async fn zero_required_criteria_rejected(pool: PgPool) {
    let fx = fixture(&pool, "WP-S30").await;
    let req: CreateWorkPackageRequest = serde_json::from_value(serde_json::json!({
        "code": "WP-NO-REQ",
        "markdown": "# WP\n",
        "criteria": [
            {"criterion_key": "OC-1", "ordinal": 1, "required": false, "text": "可选"}
        ]
    }))
    .unwrap();
    let err = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req,
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("at least one required outcome criterion"),
        "must cite §30"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn criterion_keys_must_carry_forward(pool: PgPool) {
    let fx = fixture(&pool, "WP-CONT").await;
    let view = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req_create("WP-B"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();

    // 丢键（只带 OC-1）→ 拒绝。
    let dropped: Vec<OutcomeCriterionInput> = serde_json::from_value(serde_json::json!([
        {"criterion_key": "OC-1", "ordinal": 1, "required": true, "text": "x"}
    ]))
    .unwrap();
    let err = work_package::create_revision(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        view.id,
        "# WP-B r2",
        Some("丢键"),
        &dropped,
        view.revision,
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("must be carried forward"),
        "{err:?}"
    );

    // 全键携带 → 通过，修订号 2。
    let (rev2_id, no2) = work_package::create_revision(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        view.id,
        "# WP-B r2",
        Some("全键"),
        &criteria(),
        view.revision,
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(no2, 2);
    let cur: (Option<Uuid>,) =
        sqlx::query_as("SELECT current_revision_id FROM delivery.work_package WHERE id = $1")
            .bind(view.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(cur.0, Some(rev2_id));
}

#[sqlx::test(migrations = "../../migrations")]
async fn realizes_pin_repin_and_reject_unapproved(pool: PgPool) {
    let fx = fixture(&pool, "WP-RZ").await;
    let view = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req_create("WP-C"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let (req_id, rev1) = approved_requirement(&pool, &fx, "RZ-1").await;

    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        view.id,
        &RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: rev1,
        },
        fx.human_id,
    )
    .await
    .unwrap();

    // 重钉（同需求再次显式重钉，钉同一修订 → 幂等开新行关旧行）。
    work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        view.id,
        &RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: rev1,
        },
        fx.human_id,
    )
    .await
    .unwrap();

    let rows: Vec<(Option<chrono::DateTime<chrono::Utc>>,)> = sqlx::query_as(
        "SELECT valid_to FROM delivery.work_package_requirement \
         WHERE work_package_id = $1 ORDER BY created_at",
    )
    .bind(view.id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2, "old link closed, new link opened");
    assert!(rows[0].0.is_some(), "first link must be closed");
    assert!(rows[1].0.is_none(), "second link must be active");

    // 未确认的修订 → 拒绝。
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
    let err = work_package::pin_realizes(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        view.id,
        &RealizesPin {
            requirement_id: req_id,
            requirement_revision_id: draft_rev,
        },
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("approved requirement revision"),
        "{err:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn primary_task_unique_conflict_and_idempotent(pool: PgPool) {
    let fx = fixture(&pool, "WP-TASK").await;
    let w1 = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req_create("WP-T1"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let w2 = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        req_create("WP-T2"),
        &fx.root,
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
        w1.id,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    // 同包幂等。
    work_package::assign_primary_task(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        task_id,
        w1.id,
        None,
        fx.human_id,
    )
    .await
    .unwrap();
    // 换包冲突。
    let err = work_package::assign_primary_task(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        task_id,
        w2.id,
        None,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(
        format!("{err:?}").contains("different primary work package"),
        "{err:?}"
    );
}
