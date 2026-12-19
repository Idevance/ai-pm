//! DEV-TASK-081 增量 2 · SignAcceptance 单事务扩展集成测试
//! （DEV-计划-005 v0.5 §6.3/§6.4；DEV-计划-006 §8）：
//! 红线闸（Human + RedlineApproval source）下，验收记录 + 判据-证据映射 +
//! 状态翻转 + 审计同一事务；幂等重放先于 revision 校验；载荷不符拒绝；
//! 必需判据证据缺口拒绝；存量路径（无基线引用）保持仅状态翻转。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::command_executor::{
    ActorKind, CommandSource, ExecutionContext, PgCommandExecutor,
};
use pm_application::work_package_milestone_acceptance as ma;
use pm_application::PolicyEngine;
use pm_domain::ProjectCommand;
use sqlx::PgPool;
use std::sync::Arc;
use uuid::Uuid;

struct Fx {
    project_id: Uuid,
    human_id: Uuid,
}

async fn fixture(pool: &PgPool, code: &str) -> Fx {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("msa-{code}"),
            tenant_id: pm_domain::SYSTEM_TENANT,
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
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    Fx {
        project_id: boot.project_id,
        human_id: boot.human_id,
    }
}

async fn milestone(pool: &PgPool, project_id: Uuid, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO delivery.milestone (project_id, name, tenant_id) \
         VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(project_id)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn milestone_state(pool: &PgPool, milestone_id: Uuid) -> (String, i64) {
    sqlx::query_as("SELECT status, revision FROM delivery.milestone WHERE id = $1")
        .bind(milestone_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "../../migrations")]
async fn sign_acceptance_full_flow_with_baseline_and_idempotency(pool: PgPool) {
    let fx = fixture(&pool, "SG-A").await;
    let milestone_id = milestone(&pool, fx.project_id, "M-SG").await;

    // 提议并批准基线（两条必需判据）。
    let rev1 = ma::propose_acceptance_baseline(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &serde_json::from_value(serde_json::json!({
            "criteria": [
                {"criterion_key": "MAC-1", "ordinal": 1, "required": true},
                {"criterion_key": "MAC-2", "ordinal": 2, "required": true}
            ]
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM delivery.milestone_acceptance_revision WHERE id = $1",
    )
    .bind(rev1)
    .fetch_one(&pool)
    .await
    .unwrap();
    ma::approve_acceptance_baseline(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev1,
        &hash,
        fx.human_id,
    )
    .await
    .unwrap();

    let ex = PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()));
    let evidence = serde_json::json!([
        {"criterion_key": "MAC-1", "evidence_domain": "wp_outcome_evaluation",
         "evidence_type": "evaluation", "evidence_id": Uuid::new_v4().to_string(),
         "content_hash": "eval-snapshot-hash"},
        {"criterion_key": "MAC-2", "evidence_domain": "repository",
         "evidence_type": "commit", "evidence_id": "abc123",
         "content_hash": "commit-hash"}
    ]);
    let mk_cmd = |rev: i64, evidence: serde_json::Value, reason: &str| {
        serde_json::from_value::<ProjectCommand>(serde_json::json!({
            "kind": "sign_acceptance",
            "data": {
                "project_id": fx.project_id,
                "milestone_id": milestone_id,
                "expected_revision": rev,
                "acceptance_revision_id": rev1,
                "evidence": evidence,
                "decision_reason": reason
            }
        }))
        .unwrap()
    };
    let ctx = ExecutionContext {
        project_id: fx.project_id,
        actor: AuditActor::principal(fx.human_id),
        actor_kind: ActorKind::Human,
        source: CommandSource::RedlineApproval {
            approval_id: Uuid::new_v4(),
        },
    };

    // ① 证据缺口（MAC-2 无证据）→ 拒绝，状态不变。
    let err = ex
        .execute(
            mk_cmd(1, serde_json::json!([evidence[0].clone()]), "缺证据"),
            ctx.clone(),
        )
        .await
        .unwrap_err();
    assert!(format!("{err:?}").contains("without evidence"), "{err:?}");
    assert_eq!(
        milestone_state(&pool, milestone_id).await,
        ("planned".to_string(), 1)
    );

    // ② 完整证据 → 单事务写入：验收记录 + 证据 + 状态翻转。
    let receipt = ex
        .execute(
            mk_cmd(1, evidence.clone(), "证据齐备，正式验收"),
            ctx.clone(),
        )
        .await
        .unwrap();
    assert_eq!(receipt.resulting_revision, 2);
    assert_eq!(
        milestone_state(&pool, milestone_id).await,
        ("accepted".to_string(), 2)
    );
    let (acc_id, reason): (Uuid, Option<String>) = sqlx::query_as(
        "SELECT id, decision_reason FROM delivery.milestone_acceptance \
          WHERE milestone_id = $1 AND acceptance_revision_id = $2",
    )
    .bind(milestone_id)
    .bind(rev1)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reason.as_deref(), Some("证据齐备，正式验收"));
    let (ev_count, crit_covered): (i64, i64) = sqlx::query_as(
        "SELECT count(*), count(DISTINCT criterion_key) \
          FROM delivery.milestone_acceptance_evidence \
          WHERE milestone_acceptance_id = $1",
    )
    .bind(acc_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((ev_count, crit_covered), (2, 2));

    // ③ 幂等重放（expected_revision 过期仍返回原结果；§6.3 第 2/5 条）。
    let replay = ex
        .execute(
            mk_cmd(1, evidence.clone(), "证据齐备，正式验收"),
            ctx.clone(),
        )
        .await
        .unwrap();
    assert_eq!(replay.resulting_revision, 2);
    let acc_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.milestone_acceptance WHERE milestone_id = $1",
    )
    .bind(milestone_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(acc_count, 1);

    // ④ 同基线不同载荷 → 拒绝。
    let err = ex
        .execute(mk_cmd(2, evidence.clone(), "另一条理由"), ctx.clone())
        .await
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("different command payload"),
        "{err:?}"
    );

    // ⑤ 新基线 + 再次验收（reaccept 形态）：新验收记录、状态推进。
    let rev2 = ma::propose_acceptance_baseline(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &serde_json::from_value(serde_json::json!({
            "criteria": [{"criterion_key": "MAC-1", "ordinal": 1, "required": true}]
        }))
        .unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let hash2: String = sqlx::query_scalar(
        "SELECT content_hash FROM delivery.milestone_acceptance_revision WHERE id = $1",
    )
    .bind(rev2)
    .fetch_one(&pool)
    .await
    .unwrap();
    ma::approve_acceptance_baseline(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev2,
        &hash2,
        fx.human_id,
    )
    .await
    .unwrap();
    let receipt2 = ex
        .execute(
            serde_json::from_value::<ProjectCommand>(serde_json::json!({
                "kind": "sign_acceptance",
                "data": {
                    "project_id": fx.project_id,
                    "milestone_id": milestone_id,
                    "expected_revision": 2,
                    "acceptance_revision_id": rev2,
                    "evidence": [{"criterion_key": "MAC-1", "evidence_domain": "repository",
                                  "evidence_type": "commit", "evidence_id": "def456",
                                  "content_hash": "commit-hash-2"}],
                    "decision_reason": "重开后再次验收"
                }
            }))
            .unwrap(),
            ctx.clone(),
        )
        .await
        .unwrap();
    assert_eq!(receipt2.resulting_revision, 3);
    let acc_total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.milestone_acceptance WHERE milestone_id = $1",
    )
    .bind(milestone_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(acc_total, 2);
}

/// 存量路径（无基线引用，None 载荷）：仅状态翻转，不产生验收记录——
/// 既有流程行为不变（DEV-计划-005 §6.3 的完整契约在新流程激活）。
#[sqlx::test(migrations = "../../migrations")]
async fn legacy_sign_acceptance_without_baseline_unchanged(pool: PgPool) {
    let fx = fixture(&pool, "SG-B").await;
    let milestone_id = milestone(&pool, fx.project_id, "M-LEGACY").await;
    let ex = PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()));
    let ctx = ExecutionContext {
        project_id: fx.project_id,
        actor: AuditActor::principal(fx.human_id),
        actor_kind: ActorKind::Human,
        source: CommandSource::RedlineApproval {
            approval_id: Uuid::new_v4(),
        },
    };
    ex.execute(
        serde_json::from_value::<ProjectCommand>(serde_json::json!({
            "kind": "sign_acceptance",
            "data": {
                "project_id": fx.project_id,
                "milestone_id": milestone_id,
                "expected_revision": 1
            }
        }))
        .unwrap(),
        ctx,
    )
    .await
    .unwrap();
    assert_eq!(
        milestone_state(&pool, milestone_id).await,
        ("accepted".to_string(), 2)
    );
    let acc_bare: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.milestone_acceptance WHERE milestone_id = $1",
    )
    .bind(milestone_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(acc_bare, 0);
}
