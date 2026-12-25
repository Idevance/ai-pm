//! PA07-IMP-005：Product 级验收表达与 Completed 门禁（PA-07 V1.0 §13）。
//!
//! 覆盖：多 Product 验收独立保存（A 通过不满足 B）、Completed 与最后一条
//! 必要验收原子一致（单点执法于 apply_task_transition）、rejected 后 approved
//! 翻转放行（取最新一条）、撤回 Product 退出有效范围后不阻塞、无关联任务
//! 行为不变。

use std::sync::Arc;

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::command_executor::{
    ActorKind, CommandSource, ExecutionContext, PgCommandExecutor,
};
use pm_application::task_products::{record_product_acceptance, ProductAcceptanceInput};
use pm_application::PolicyEngine;
use pm_domain::{ProjectCommand, TaskStatus, SYSTEM_TENANT};
use sqlx::PgPool;
use uuid::Uuid;

struct Fx {
    project_id: Uuid,
    actor_id: Uuid,
}

async fn fx(pool: &PgPool, code: &str) -> Fx {
    let o = bootstrap_project(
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
    Fx {
        project_id: o.project_id,
        actor_id: o.human_id,
    }
}

fn actor(fx: &Fx) -> pm_application::actor::AuditActor {
    pm_application::actor::AuditActor {
        principal_id: fx.actor_id,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    }
}

/// 建 Product（归属新 Team）+ 有效 Task-Product 归属。
async fn seed_task_product(pool: &PgPool, fx: &Fx, task_id: Uuid, name: &str) -> Uuid {
    let product_id: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT tenant_id, $1 || '-team' FROM delivery.task WHERE id = $2 RETURNING tenant_id, id \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1, 'normal' FROM t RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(name)
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_product (tenant_id, project_id, task_id, product_id) \
         SELECT tenant_id, project_id, $1, $2 FROM delivery.task WHERE id = $1",
    )
    .bind(task_id)
    .bind(product_id)
    .execute(pool)
    .await
    .unwrap();
    // DR-PA-06 验收守卫（PA06-IMP-001 A1）：验收人须为目标 Product 成员——
    // 夹具把 bootstrap 人类播为该 Product 的 Owner。
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role, granted_by) \
         SELECT p.id, $1, p.tenant_id, 'owner', $1 FROM core.product p WHERE p.id = $2",
    )
    .bind(fx.actor_id)
    .bind(product_id)
    .execute(pool)
    .await
    .unwrap();
    product_id
}

async fn seed_reviewing_task(pool: &PgPool, fx: &Fx, code: &str) -> Uuid {
    let _ = code;
    // DEV-TASK-140: delivery.task 强制 Owner XOR——Project-owned 种子必须带
    // owner_project_id（= project_id）。
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, revision, tenant_id) \
         VALUES ($1, $1, 't', 'reviewing', 1, (SELECT tenant_id FROM core.project WHERE id = $1)) \
         RETURNING id",
    )
    .bind(fx.project_id)
    .fetch_one(pool)
    .await
    .unwrap();
    // DEV-TASK-140: 验收与 Completed 门禁都锚定任务当前 Revision——种子同步建
    // Revision 1 并置为 current_task_revision_id。
    let rev_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_revision (tenant_id, project_id, task_id, revision_no, change_reason) \
         SELECT tenant_id, project_id, $1, 1, 'initial' FROM delivery.task WHERE id = $1 RETURNING id",
    )
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query("UPDATE delivery.task SET current_task_revision_id = $2 WHERE id = $1")
        .bind(task_id)
        .bind(rev_id)
        .execute(pool)
        .await
        .unwrap();
    task_id
}

/// 任务当前 Revision（DEV-TASK-140：验收必须精确绑定 current Revision）。
async fn current_revision(pool: &PgPool, task_id: Uuid) -> Uuid {
    sqlx::query_scalar("SELECT current_task_revision_id FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn record(pool: &PgPool, f: &Fx, task_id: Uuid, product_id: Uuid, result: &str) {
    let rev = current_revision(pool, task_id).await;
    record_product_acceptance(
        pool,
        SYSTEM_TENANT,
        task_id,
        ProductAcceptanceInput {
            product_id,
            task_revision_id: Some(rev),
            result: result.to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &actor(f),
    )
    .await
    .unwrap();
}

fn executor(pool: &PgPool) -> PgCommandExecutor {
    PgCommandExecutor::new(pool.clone(), Arc::new(PolicyEngine::for_tests()))
}

async fn try_complete(
    pool: &PgPool,
    f: &Fx,
    task_id: Uuid,
) -> Result<pm_application::command_executor::ExecutionReceipt, pm_domain::CommandError> {
    executor(pool)
        .execute(
            ProjectCommand::UpdateTaskStatus {
                task_id,
                expected_revision: 1,
                new_status: TaskStatus::Completed,
            },
            ExecutionContext {
                project_id: f.project_id,
                actor: actor(f),
                actor_kind: ActorKind::Human,
                source: CommandSource::HumanAction,
            },
        )
        .await
}

async fn task_status(pool: &PgPool, task_id: Uuid) -> String {
    sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

/// reviewing → completed：无 Product 关联 = 门禁空过（既有行为不变）。
#[sqlx::test(migrations = "../../migrations")]
async fn completed_without_products_is_unchanged(pool: PgPool) {
    let f = fx(&pool, "AC-N1").await;
    let task = seed_reviewing_task(&pool, &f, "N1").await;
    try_complete(&pool, &f, task).await.unwrap();
    assert_eq!(task_status(&pool, task).await, "completed");
}

/// 双 Product：A approved 而 B 无记录 → Completed 被拒；B approved 后放行。
#[sqlx::test(migrations = "../../migrations")]
async fn completed_requires_every_active_product_approved(pool: PgPool) {
    let f = fx(&pool, "AC-D1").await;
    let task = seed_reviewing_task(&pool, &f, "D1").await;
    let a = seed_task_product(&pool, &f, task, "prod-a").await;
    let b = seed_task_product(&pool, &f, task, "prod-b").await;
    record(&pool, &f, task, a, "approved").await;

    let err = try_complete(&pool, &f, task).await.unwrap_err();
    assert!(
        err.to_string().contains("product acceptance incomplete"),
        "got {err:?}"
    );
    assert_eq!(task_status(&pool, task).await, "reviewing");

    record(&pool, &f, task, b, "approved").await;
    try_complete(&pool, &f, task).await.unwrap();
    assert_eq!(task_status(&pool, task).await, "completed");
}

/// 最新一条生效：B rejected → 拒；B 在新 Revision 上再 approved → 放行
/// （追加式历史不覆盖）。
///
/// DEV-TASK-140: 一票一 Revision——同 (tenant,task,product,revision) 二次表态
/// 是 `Duplicate`，rejected→approved 翻转必须经过 Revision 推进（0050/0078
/// 语义）；门禁取 current Revision 内最新 decision。
#[sqlx::test(migrations = "../../migrations")]
async fn latest_acceptance_record_decides(pool: PgPool) {
    let f = fx(&pool, "AC-L1").await;
    let task = seed_reviewing_task(&pool, &f, "L1").await;
    let b = seed_task_product(&pool, &f, task, "prod-b").await;
    record(&pool, &f, task, b, "rejected").await;
    assert!(try_complete(&pool, &f, task).await.is_err());

    // 同 Revision 二次表态 → Duplicate（一票一 Revision）。
    let dup = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        task,
        ProductAcceptanceInput {
            product_id: b,
            task_revision_id: Some(current_revision(&pool, task).await),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &actor(&f),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            dup,
            pm_application::task_products::TaskProductError::Duplicate
        ),
        "got {dup:?}"
    );

    // 推进 Revision 后再 approved → 翻转放行。
    let rev2: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_revision (tenant_id, project_id, task_id, revision_no, change_reason) \
         SELECT tenant_id, project_id, $1, 2, 'rework' FROM delivery.task WHERE id = $1 RETURNING id",
    )
    .bind(task)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE delivery.task SET current_task_revision_id = $2 WHERE id = $1")
        .bind(task)
        .bind(rev2)
        .execute(&pool)
        .await
        .unwrap();
    record(&pool, &f, task, b, "approved").await;
    try_complete(&pool, &f, task).await.unwrap();

    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_product_acceptance WHERE task_id = $1",
    )
    .bind(task)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 2, "history is append-only");
}

/// 撤回 Product 退出有效范围：其未通过验收不再阻塞 Completed（历史保留）。
#[sqlx::test(migrations = "../../migrations")]
async fn withdrawn_product_exits_completed_gate(pool: PgPool) {
    let f = fx(&pool, "AC-W1").await;
    let task = seed_reviewing_task(&pool, &f, "W1").await;
    let a = seed_task_product(&pool, &f, task, "prod-a").await;
    let gone = seed_task_product(&pool, &f, task, "prod-gone").await;
    record(&pool, &f, task, a, "approved").await;
    record(&pool, &f, task, gone, "rejected").await;

    sqlx::query(
        "UPDATE delivery.task_product SET withdrawn_at = now(), withdrawn_by = $3 \
          WHERE task_id = $1 AND product_id = $2",
    )
    .bind(task)
    .bind(gone)
    .bind(f.actor_id)
    .execute(&pool)
    .await
    .unwrap();

    try_complete(&pool, &f, task).await.unwrap();
    assert_eq!(task_status(&pool, task).await, "completed");
    let gone_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_product_acceptance WHERE product_id = $1",
    )
    .bind(gone)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(gone_rows, 1, "acceptance history preserved");
}

/// 录入面：未关联 Product 的验收 → 拒绝。
#[sqlx::test(migrations = "../../migrations")]
async fn acceptance_requires_active_link(pool: PgPool) {
    let f = fx(&pool, "AC-R1").await;
    let task = seed_reviewing_task(&pool, &f, "R1").await;
    let stranger: Uuid = sqlx::query_scalar(
        "WITH t AS ( \
             INSERT INTO core.team (tenant_id, name) \
             SELECT tenant_id, 'stranger-team' FROM delivery.task WHERE id = $1 RETURNING tenant_id, id \
         ), p AS ( \
             INSERT INTO core.product (team_id, tenant_id, key, name, status) \
             SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1, 'normal' FROM t RETURNING id \
         ) SELECT id FROM p",
    )
    .bind(task)
    .fetch_one(&pool)
    .await
    .unwrap();

    // DEV-TASK-140: 验收必须携带任务当前 Revision（None → StaleRevision）。
    let rev = current_revision(&pool, task).await;
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        task,
        ProductAcceptanceInput {
            product_id: stranger,
            task_revision_id: Some(rev),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &actor(&f),
    )
    .await
    .unwrap_err();
    // DEV-TASK-140: 录入资格检查顺序改为「Task 参与（owner ∪ active
    // beneficiary）」先于「Product Membership」——非 owner 且非 beneficiary
    // 的 Product 一律 LinkNotFound（总表语义 1）；原「Membership 先于关联
    // 存在性」的 Forbidden 断言随旧检查顺序退役。
    assert!(
        matches!(
            err,
            pm_application::task_products::TaskProductError::LinkNotFound
        ),
        "got {err:?}"
    );
}

/// DR-PA-06 验收守卫（PA06-IMP-001 A1，2026-11-21）：正式产品验收=目标
/// Product 成员专属——人类但非该 Product 成员 → Forbidden；agent 主体 →
/// Forbidden（PA-06-05 §7.2：agent 不得代替业务验收，与 DR-PA-06 衔接见
/// PA06-IMP-001 §3 分层）。
#[sqlx::test(migrations = "../../migrations")]
async fn acceptance_requires_target_product_membership(pool: PgPool) {
    let f = fx(&pool, "AC-G1").await;
    let task = seed_reviewing_task(&pool, &f, "G1").await;
    let product = seed_task_product(&pool, &f, task, "prod-g").await;

    // 同项目人类成员但未加入该 Product → 拒。
    let outsider = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'human', 'Outsider')",
    )
    .bind(outsider)
    .execute(&pool)
    .await
    .unwrap();
    let outsider_actor = pm_application::actor::AuditActor {
        principal_id: outsider,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    };
    // DEV-TASK-140: 验收必须携带任务当前 Revision（None → StaleRevision）。
    let rev = current_revision(&pool, task).await;
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        task,
        ProductAcceptanceInput {
            product_id: product,
            task_revision_id: Some(rev),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &outsider_actor,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::task_products::TaskProductError::Forbidden(_)
        ),
        "got {err:?}"
    );

    // agent 主体即使被播为成员也不得代替验收。
    let agent = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'ai_pm', 'AI PM')",
    )
    .bind(agent)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         SELECT $2, $1, p.tenant_id, 'member' FROM core.product p WHERE p.id = $2",
    )
    .bind(agent)
    .bind(product)
    .execute(&pool)
    .await
    .unwrap();
    let agent_actor = pm_application::actor::AuditActor {
        principal_id: agent,
        identity_id: None,
        client: None,
        auth_mode: None,
        claimed_device_id: None,
    };
    let err = record_product_acceptance(
        &pool,
        SYSTEM_TENANT,
        task,
        ProductAcceptanceInput {
            product_id: product,
            task_revision_id: Some(rev),
            result: "approved".to_string(),
            condition_scope: "product_specific".to_string(),
            evidence_ref: None,
            source: "human".to_string(),
            note: None,
        },
        &agent_actor,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::task_products::TaskProductError::Forbidden(_)
        ),
        "got {err:?}"
    );
}
