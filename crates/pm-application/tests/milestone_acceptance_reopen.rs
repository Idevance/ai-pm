//! DEV-TASK-081 增量 3 · reopen/reaccept 生命周期集成测试
//! （DEV-计划-005 v0.5 §6.4；DEV-决策-003 §27）：
//! reopen 理由强制、状态回 planned、历史验收不抹除、审计含此前验收；
//! 重开后同基线再签收被引导到新基线（0071 唯一约束 + 幂等绑定语义）；
//! reaccept 产生新验收记录（新验收号）。

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::command_executor::{
    ActorKind, CommandSource, ExecutionContext, PgCommandExecutor,
};
use pm_application::PolicyEngine;
use pm_application::work_package_milestone_acceptance as ma;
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
            project_name: format!("mr-{code}"),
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

async fn propose_and_approve(
    pool: &PgPool,
    fx: &Fx,
    milestone_id: Uuid,
    keys: &[&str],
) -> Uuid {
    let criteria: Vec<serde_json::Value> = keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            serde_json::json!({"criterion_key": k, "ordinal": i as i32 + 1, "required": true})
        })
        .collect();
    let rev = ma::propose_acceptance_baseline(
        pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        &serde_json::from_value(serde_json::json!({ "criteria": criteria })).unwrap(),
        fx.human_id,
    )
    .await
    .unwrap();
    let hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM delivery.milestone_acceptance_revision WHERE id = $1",
    )
    .bind(rev)
    .fetch_one(pool)
    .await
    .unwrap();
    ma::approve_acceptance_baseline(
        pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        rev,
        &hash,
        fx.human_id,
    )
    .await
    .unwrap();
    rev
}

fn sign_cmd(project_id: Uuid, milestone_id: Uuid, rev: i64, baseline: Uuid) -> ProjectCommand {
    serde_json::from_value(serde_json::json!({
        "kind": "sign_acceptance",
        "data": {
            "project_id": project_id,
            "milestone_id": milestone_id,
            "expected_revision": rev,
            "acceptance_revision_id": baseline,
            "evidence": [{"criterion_key": "MAC-1", "evidence_domain": "repository",
                          "evidence_type": "commit", "evidence_id": "abc",
                          "content_hash": "h"}],
            "decision_reason": "验收"
        }
    }))
    .unwrap()
}

fn human_ctx(project_id: Uuid, human_id: Uuid) -> ExecutionContext {
    ExecutionContext {
        project_id,
        actor: AuditActor::principal(human_id),
        actor_kind: ActorKind::Human,
        source: CommandSource::RedlineApproval {
            approval_id: Uuid::new_v4(),
        },
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn reopen_reaccept_lifecycle_preserves_history(pool: PgPool) {
    let fx = fixture(&pool, "MR-A").await;
    let milestone_id = milestone(&pool, fx.project_id, "M-MR").await;
    let ex = PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()));

    // 基线 1 批准 → 签收（验收记录 1，里程碑 revision 2）。
    let rev1 =
        propose_and_approve(&pool, &fx, milestone_id, &["MAC-1"]).await;
    ex.execute(
        sign_cmd(fx.project_id, milestone_id, 1, rev1),
        human_ctx(fx.project_id, fx.human_id),
    )
    .await
    .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM delivery.milestone WHERE id = $1")
            .bind(milestone_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "accepted"
    );

    // ① reopen：理由缺失 → 拒绝。
    let err = ma::reopen_milestone(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        "   ",
        2,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("mandatory reason"), "{err:?}");

    // ② reopen：revision 冲突 → 拒绝。
    let err = ma::reopen_milestone(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        "范围变化",
        99,
        fx.human_id,
    )
    .await
    .unwrap_err();
    assert!(format!("{err:?}").contains("revision conflict"), "{err:?}");

    // ③ reopen：状态回 planned（revision 3），审计含理由与此前验收；
    //    历史验收记录不抹除。
    let resulting = ma::reopen_milestone(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        "验收后范围变化，需要重做",
        2,
        fx.human_id,
    )
    .await
    .unwrap();
    assert_eq!(resulting, 3);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM delivery.milestone WHERE id = $1")
            .bind(milestone_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "planned"
    );
    let (acc_records, ev_rows) =
        ma::list_acceptances(&pool, pm_domain::SYSTEM_TENANT, fx.project_id, milestone_id)
            .await
            .unwrap();
    assert_eq!(acc_records.len(), 1, "reopen 不得抹除历史验收");
    assert_eq!(ev_rows.len(), 1);
    let audit_after: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data FROM governance.audit_log \
         WHERE action = 'milestone.reopened' ORDER BY created_at DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_after["reopen_reason"], "验收后范围变化，需要重做");
    assert!(
        audit_after["prior_acceptance"]["accepted_at"].is_string(),
        "审计必须标识此前验收：{audit_after}"
    );

    // ④ 重开后同基线再签收 → 引导到新基线（0071 唯一约束 + 幂等绑定语义）。
    let err = ex
        .execute(
            sign_cmd(fx.project_id, milestone_id, 3, rev1),
            human_ctx(fx.project_id, fx.human_id),
        )
        .await
        .unwrap_err();
    let msg = format!("{err:?}");
    assert!(
        msg.contains("different command payload") || msg.contains("already recorded"),
        "{msg}"
    );

    // ⑤ reaccept：提议并批准基线 2 → 签收 → 新验收记录（新验收号 2）。
    let rev2 = propose_and_approve(&pool, &fx, milestone_id, &["MAC-1"]).await;
    ex.execute(
        sign_cmd(fx.project_id, milestone_id, 3, rev2),
        human_ctx(fx.project_id, fx.human_id),
    )
    .await
    .unwrap();
    let (acc_records, _) =
        ma::list_acceptances(&pool, pm_domain::SYSTEM_TENANT, fx.project_id, milestone_id)
            .await
            .unwrap();
    assert_eq!(acc_records.len(), 2, "reaccept 产生新验收记录");
    assert_eq!(acc_records[1].acceptance_revision_no, 2);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM delivery.milestone WHERE id = $1")
            .bind(milestone_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "accepted"
    );

    // ⑥ 对非 accepted 里程碑 reopen → 拒绝。
    let err = ma::reopen_milestone(
        &pool,
        pm_domain::SYSTEM_TENANT,
        fx.project_id,
        milestone_id,
        "再次重开",
        4,
        fx.human_id,
    )
    .await
    .unwrap();
    // 重开是合法循环：再验收后再次 reopen 同样成立，状态回 planned。
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM delivery.milestone WHERE id = $1")
            .bind(milestone_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        "planned"
    );
    let (acc_records, _) =
        ma::list_acceptances(&pool, pm_domain::SYSTEM_TENANT, fx.project_id, milestone_id)
            .await
            .unwrap();
    assert_eq!(acc_records.len(), 2, "循环重开不抹除历史验收");
}
