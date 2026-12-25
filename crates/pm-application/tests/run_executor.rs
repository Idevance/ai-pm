//! Run 收尾业务测试（本机执行协议已下线；编排进程断言随本机执行器适配器删除）。
//!
//! 保留面：claim 业务半边（B3-1 同 Run 重领）与 `cancel_run` 的业务取消语义
//! （条件 UPDATE 先到先得 + 撤凭据 + 清理台账登记；SEM port 为 None = 仅业务取消）。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::run_dispatch::{claim_once, ClaimKind, DispatchMode, RunDispatchConfig};
use pm_application::run_executor::cancel_run;
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

// ------------------------------------------------------------------ fixtures

struct Fx {
    #[allow(dead_code)] // 夹具记账字段，断言不读
    task_id: Uuid,
    run_id: Uuid,
}

fn cfg() -> RunDispatchConfig {
    RunDispatchConfig {
        lease_secs: 300,
        backoff_cap_secs: 300,
        max_run_attempts: 3,
        max_infrastructure_attempts: 5,
        timeout_secs: 1800,
        deadline_default_secs: 3600,
        agent_heartbeat_stale_secs: 900,
        progress_stale_secs: 3600,
        exclude_projects: vec![],
    }
}

async fn seed(pool: &PgPool, code: &str) -> Fx {
    let outcome = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('dev_agent', $1) RETURNING id",
    )
    .bind(format!("dev {code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, revision, assignee_id, tenant_id) \
         VALUES ($1, $1, 't', 'ready', 1, $2, (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(agent)
    .fetch_one(pool)
    .await
    .unwrap();
    // PA07-IMP-002：直种任务也要落初始 Revision——B3 失联回收重建 Run 走
    // insert_task_run，对无指针任务 fail-closed。
    let revision_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_revision (tenant_id, project_id, task_id, revision_no) \
         SELECT tenant_id, project_id, $1, 1 FROM delivery.task WHERE id = $1 RETURNING id",
    )
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE delivery.task SET current_task_revision_id = $2 WHERE id = $1")
        .bind(task_id)
        .bind(revision_id)
        .execute(pool)
        .await
        .unwrap();
    // 可领取性判定 4~6：已指派 dev_agent + 至少一个可写且 verified 仓库。
    let repo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO integration.project_repository \
         (project_id, name, url, status, head_commit_sha, tenant_id) \
         VALUES ($1, 'repo', $2, 'verified', 'headsha', \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(format!("git@host:{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository \
         (task_id, project_id, repository_id, write_access, base_ref, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', (SELECT tenant_id FROM core.project WHERE id = $2))",
    )
    .bind(task_id)
    .bind(outcome.project_id)
    .bind(repo_id)
    .execute(pool)
    .await
    .unwrap();
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, timeout_seconds, tenant_id) \
         VALUES ($1, $2, 1, 'queued', NULL, (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    Fx { task_id, run_id }
}

// ---------------------------------------------------------------- B3-1 回归

/// 领取侧回归：Model B（claim_once）在无执行器场景下的 B3-1 语义——
/// 未确认启动的租约过期重领**同一** Run（业务半边，不涉进程执行）。
#[sqlx::test(migrations = "../../migrations")]
async fn claim_once_regression_unstarted_lease_expiry_requeues_same_run(pool: PgPool) {
    let fx = seed(&pool, "RE-RC3").await;
    let cfg = cfg();
    // 直接领取一次（无人启动），把租约拨过期 → B3-1 重领同一 Run。
    let first = claim_once(&pool, "w1", &cfg, DispatchMode::On)
        .await
        .unwrap()
        .expect("candidate exists");
    assert_eq!(first.kind, ClaimKind::Claimed);
    sqlx::query(
        "UPDATE delivery.task_run \
            SET lease_expires_at = now() - interval '1 second' \
          WHERE id = $1",
    )
    .bind(fx.run_id)
    .execute(&pool)
    .await
    .unwrap();

    let second = claim_once(&pool, "w2", &cfg, DispatchMode::On)
        .await
        .unwrap()
        .expect("reclaim candidate exists");
    assert_eq!(second.run_id, fx.run_id, "B3-1 must reuse the same run");
}

// ---------------------------------------------------------------- cancel_run

/// 业务取消（SEM port = None）：claimed → cancelled 终态 + 凭据撤销 +
/// 清理台账登记。第二个取消者不覆盖终态。
#[sqlx::test(migrations = "../../migrations")]
async fn cancel_run_business_semantics_first_writer_wins(pool: PgPool) {
    let fx = seed(&pool, "RE-CANCEL1").await;
    // 直接种成 claimed + 凭据（不经领取路径——本机执行半边已下线）。
    sqlx::query(
        "UPDATE delivery.task_run \
            SET status = 'claimed', lease_owner = 'w1', \
                lease_expires_at = now() + interval '5 minutes', \
                lease_token_hash = 'deadbeef', executor_session = 'fake:1' \
          WHERE id = $1",
    )
    .bind(fx.run_id)
    .execute(&pool)
    .await
    .unwrap();

    let first = cancel_run(&pool, None, fx.run_id, "user_cancel")
        .await
        .unwrap();
    assert!(first, "claimed run must be cancellable");

    // 终态 + 凭据撤销。
    let (status, lease_owner, lease_token_hash): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT status, lease_owner, lease_token_hash FROM delivery.task_run WHERE id = $1",
        )
        .bind(fx.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");
    assert_eq!(lease_owner, None);
    assert_eq!(lease_token_hash, None);

    // 清理台账登记（I1-E）。
    let cleanup: Option<(String, String)> =
        sqlx::query_as("SELECT session, status FROM delivery.task_run_cleanup WHERE run_id = $1")
            .bind(fx.run_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(
        cleanup,
        Some(("fake:1".into(), "pending".into())),
        "cancel must register the persisted cleanup ledger entry"
    );

    // 第二个取消者：终态不可覆盖。
    let second = cancel_run(&pool, None, fx.run_id, "user_cancel")
        .await
        .unwrap();
    assert!(!second, "terminal run must not be re-cancelled");
}

/// 非 claimed/running 的 Run 不可取消（queued 归关闭路径、终态不可覆盖）。
#[sqlx::test(migrations = "../../migrations")]
async fn cancel_run_rejects_non_active_run(pool: PgPool) {
    let fx = seed(&pool, "RE-CANCEL2").await;
    let cancelled = cancel_run(&pool, None, fx.run_id, "user_cancel")
        .await
        .unwrap();
    assert!(!cancelled, "queued run is not cancellable via cancel_run");
}
