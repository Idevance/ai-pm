//! DEV-TASK-075 · 确定性结果评估集成测试（增量 3；DEV-计划-006 §3/§6/§7）。
//!
//! 覆盖点：
//! - 全必需判据有有效支撑证据 → passed → 聚合 outcome_achieved + 指针；
//! - 缺失证据 → failed，状态不变（失败不被静默吞）；
//! - 失效只影响未来评估：失效后重跑 failed，已达成的 outcome 不自动回退（§3.2）；
//! - Reopen（§24）：指针清空、评估历史保留；
//! - operation_id 幂等重放返回原评估。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::work_package::{self, CreateWorkPackageRequest};
use pm_application::work_package_evaluation::{self, RecordEvidenceRequest};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    #[allow(dead_code)] // 0077 换 Product 锚后断言改读 product_id，字段留作上下文
    project_id: Uuid,
    // DEV-TASK-140: WP 聚合 0077 换 Product 锚（根表无 project_id）。
    product_id: Uuid,
    #[allow(dead_code)] // 经 human_id 间接使用，断言不直读
    human: AuditActor,
    human_id: Uuid,
    root: KnowledgeRoot,
}

async fn fixture(pool: &PgPool, code: &str) -> Fx {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("wpev-{code}"),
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
    // 的 tenant），WP create/evidence/evaluation/reopen 服务一律传 product_id。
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
            std::env::temp_dir().join(format!("ai-pm-wpev-{code}-{}", Uuid::new_v4())),
        ),
    }
}

fn one_required(code: &str) -> CreateWorkPackageRequest {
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

async fn current_revision(pool: &PgPool, work_package_id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT revision FROM delivery.work_package WHERE id = $1")
        .bind(work_package_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn criterion_id_of(pool: &PgPool, work_package_id: Uuid) -> Uuid {
    sqlx::query_scalar(
        "SELECT id FROM delivery.work_package_outcome_criterion \
         WHERE work_package_id = $1 ORDER BY ordinal LIMIT 1",
    )
    .bind(work_package_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn evidence_req(work_package_id: Uuid, criterion_id: Uuid, src: &str) -> RecordEvidenceRequest {
    serde_json::from_value(serde_json::json!({
        "work_package_id": work_package_id,
        "outcome_criterion_id": criterion_id,
        "evidence_domain": "ci",
        "evidence_type": "automated_test",
        "evidence_id": src,
        "evidence_revision_id": "build-42",
        "content_hash": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        "authority_status": "published"
    }))
    .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn all_required_evidenced_passes_and_achieves(pool: PgPool) {
    let fx = fixture(&pool, "EVP-PASS").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        one_required("EVP-A"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = criterion_id_of(&pool, wp.id).await;

    work_package_evaluation::record_evidence(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        evidence_req(wp.id, cid, "ci-run-1"),
        fx.human_id,
    )
    .await
    .unwrap();

    let view = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-pass-1",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(view.result, "passed");
    assert_eq!(view.work_package_status_after, "outcome_achieved");

    let (status, ptr): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, current_outcome_evaluation_id FROM delivery.work_package WHERE id = $1",
    )
    .bind(wp.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "outcome_achieved");
    assert_eq!(ptr, Some(view.evaluation_id));
}

#[sqlx::test(migrations = "../../migrations")]
async fn missing_evidence_fails_without_status_change(pool: PgPool) {
    let fx = fixture(&pool, "EVP-FAIL").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        one_required("EVP-B"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();

    let view = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-fail-1",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(view.result, "failed");
    assert_eq!(
        view.work_package_status_after, "draft",
        "failure must not flip status"
    );

    let (status, ptr): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, current_outcome_evaluation_id FROM delivery.work_package WHERE id = $1",
    )
    .bind(wp.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "draft");
    assert_eq!(ptr, None);
}

#[sqlx::test(migrations = "../../migrations")]
async fn invalidation_affects_future_evaluations_only(pool: PgPool) {
    let fx = fixture(&pool, "EVP-INV").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        one_required("EVP-C"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = criterion_id_of(&pool, wp.id).await;
    let eid = work_package_evaluation::record_evidence(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        evidence_req(wp.id, cid, "ci-run-1"),
        fx.human_id,
    )
    .await
    .unwrap();

    let v1 = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-inv-1",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(v1.result, "passed");

    // 失效该证据 → 重跑 failed；已达成的 outcome 不自动回退（§3.2/§7）。
    work_package_evaluation::invalidate_evidence(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        eid,
        "human_invalidated",
        None,
        None,
        "证据对应的构建被发现用了过期基线",
        None,
        "inv-1",
        fx.human_id,
    )
    .await
    .unwrap();
    let v2 = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        current_revision(&pool, wp.id).await,
        "ev-inv-2",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(v2.result, "failed");
    let status: String =
        sqlx::query_scalar("SELECT status FROM delivery.work_package WHERE id = $1")
            .bind(wp.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        status, "outcome_achieved",
        "invalidation must not auto-revert"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn reopen_clears_pointer_and_keeps_history(pool: PgPool) {
    let fx = fixture(&pool, "EVP-REOPEN").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        one_required("EVP-D"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = criterion_id_of(&pool, wp.id).await;
    work_package_evaluation::record_evidence(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        evidence_req(wp.id, cid, "ci-run-1"),
        fx.human_id,
    )
    .await
    .unwrap();
    let v = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-ro-1",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(v.result, "passed");

    work_package_evaluation::reopen(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        "证据失效需返工",
        current_revision(&pool, wp.id).await,
        fx.human_id,
    )
    .await
    .unwrap();

    let (status, ptr): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT status, current_outcome_evaluation_id FROM delivery.work_package WHERE id = $1",
    )
    .bind(wp.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "in_progress");
    assert_eq!(ptr, None, "reopen clears the pointer");

    // 历史保留。
    let n: (i64,) = sqlx::query_as(
        "SELECT count(*) FROM delivery.work_package_outcome_evaluation WHERE work_package_id = $1",
    )
    .bind(wp.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(n.0, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn operation_id_replay_returns_original(pool: PgPool) {
    let fx = fixture(&pool, "EVP-REPLAY").await;
    let wp = work_package::create_work_package(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        one_required("EVP-E"),
        &fx.root,
        fx.human_id,
    )
    .await
    .unwrap();
    let cid = criterion_id_of(&pool, wp.id).await;
    work_package_evaluation::record_evidence(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        evidence_req(wp.id, cid, "ci-run-1"),
        fx.human_id,
    )
    .await
    .unwrap();
    let v1 = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-replay",
        fx.human_id,
    )
    .await
    .unwrap();
    let v2 = work_package_evaluation::run_evaluation(
        &pool,
        SYSTEM_TENANT,
        fx.product_id,
        wp.id,
        wp.revision,
        "ev-replay",
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(
        v1.evaluation_id, v2.evaluation_id,
        "replay returns the original evaluation"
    );
    assert_eq!(v1.snapshot_hash, v2.snapshot_hash);
}
