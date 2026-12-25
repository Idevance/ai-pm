//! Task→Product 业务服务归属（PA07-IMP-004；PA-07 V1.0 §4.3 / §6.1）。
//!
//! 表达「该 Task 服务哪些 Product 的业务受益归属」，与 Product 门禁的技术依赖
//! 分开建模（§6.1：服务归属 ≠ 依赖某 Product 的代码/接口）。撤回是软删除
//! （withdrawn_by/at），历史保留——§6.4 需求撤回后专属范围经正式处理退出有效
//! 范围，验收与追溯仍可见。新建关联要求 Product 处于 `normal`（业务写入闸，
//! [`crate::product::assert_product_active`]）；执行门禁的判定在 run_dispatch。

use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::AuditActor;
use crate::pm_write::PmWriteError;
use crate::product::ProductError;

/// `GET /v1/pm/tasks/{task_id}/products` 的元素（含已撤回的历史行）。
#[derive(Debug, Clone, Serialize)]
pub struct TaskProductLink {
    pub product_id: Uuid,
    pub product_name: String,
    pub product_status: String,
    pub scope: Option<String>,
    pub withdrawn: bool,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub withdrawn_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug)]
pub enum TaskProductError {
    TaskNotFound,
    ProductNotFound,
    /// Product 存在但不在可承接状态（`normal`）。
    ProductNotActive(&'static str),
    /// 同一对 (task, product) 已有有效关联。
    Duplicate,
    /// 关联不存在或已撤回（幂等删除时也返回该值区分）。
    LinkNotFound,
    /// 调用者非人类 principal 或非该 Product 成员（DR-PA-06 第一轮验收守卫，
    /// PA06-IMP-001 G-04：验收权=人类 Product Member 专属，agent 不得代替）。
    Forbidden(&'static str),
    /// DEV-TASK-140（O-01 Option A）：验收未绑定 Revision / 绑定的 Revision
    /// 不是 Task 当前 Revision（stale）。
    StaleRevision(&'static str),
    Db(sqlx::Error),
}

impl From<ProductError> for TaskProductError {
    fn from(e: ProductError) -> Self {
        match e {
            ProductError::NotFound => TaskProductError::ProductNotFound,
            ProductError::Conflict(code) => TaskProductError::ProductNotActive(code),
            ProductError::Db(err) => TaskProductError::Db(err),
            ProductError::Forbidden(_) | ProductError::Validation(_) => {
                TaskProductError::ProductNotActive("product_forbidden")
            }
            ProductError::RuleRejected(_, _) => {
                TaskProductError::ProductNotActive("product_rule_rejected")
            }
        }
    }
}

impl From<sqlx::Error> for TaskProductError {
    fn from(e: sqlx::Error) -> Self {
        TaskProductError::Db(e)
    }
}

pub async fn list_task_products(
    pool: &PgPool,
    tenant_id: Uuid,
    task_id: Uuid,
) -> Result<Vec<TaskProductLink>, TaskProductError> {
    let exists: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM delivery.task WHERE id = $1 AND tenant_id = $2")
            .bind(task_id)
            .bind(tenant_id)
            .fetch_optional(pool)
            .await?;
    if exists.is_none() {
        return Err(TaskProductError::TaskNotFound);
    }
    #[allow(clippy::type_complexity)]
    // sqlx 行解构元组（Task-Product 关联投影），type alias 反增一处间接
    let rows: Vec<(
        Uuid,
        String,
        String,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
        chrono::DateTime<chrono::Utc>,
        Option<chrono::DateTime<chrono::Utc>>,
    )> = sqlx::query_as(
        "SELECT p.id, p.name, p.status, tp.scope, tp.withdrawn_at, tp.created_at, tp.withdrawn_at \
           FROM delivery.task_product tp \
           JOIN core.product p ON p.id = tp.product_id \
          WHERE tp.task_id = $1 AND tp.tenant_id = $2 \
          ORDER BY tp.created_at, p.id",
    )
    .bind(task_id)
    .bind(tenant_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(product_id, product_name, product_status, scope, withdrawn_at, created_at, _)| {
                TaskProductLink {
                    product_id,
                    product_name,
                    product_status,
                    scope,
                    withdrawn: withdrawn_at.is_some(),
                    created_at,
                    withdrawn_at,
                }
            },
        )
        .collect())
}

/// 建立归属（同事务：Product 业务写入闸 FOR UPDATE → 插行 → 审计）。
pub async fn add_task_product(
    pool: &PgPool,
    tenant_id: Uuid,
    task_id: Uuid,
    product_id: Uuid,
    scope: Option<&str>,
    actor: &AuditActor,
) -> Result<(), TaskProductError> {
    let mut tx = pool.begin().await?;
    // DEV-TASK-140：unbound Product-owned Task 的 beneficiary 登记 provenance
    // 为 NULL（0078 放宽）；owner Product 不自动建 beneficiary 行（V0.15 §2.4）。
    let (project_id,): (Option<Uuid>,) =
        sqlx::query_as("SELECT project_id FROM delivery.task WHERE id = $1 AND tenant_id = $2")
            .bind(task_id)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(TaskProductError::TaskNotFound)?;

    // Product 必须存在且在业务活跃态（含 FOR UPDATE，闸内已锁行）。
    crate::product::assert_product_active(&mut tx, product_id).await?;

    let inserted = sqlx::query(
        "INSERT INTO delivery.task_product \
         (tenant_id, project_id, task_id, product_id, scope, created_by) \
         VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (task_id, product_id) WHERE withdrawn_at IS NULL DO NOTHING",
    )
    .bind(tenant_id)
    .bind(project_id)
    .bind(task_id)
    .bind(product_id)
    .bind(scope)
    .bind(actor.principal_id)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(TaskProductError::Duplicate);
    }

    match project_id {
        Some(project_id) => {
            crate::pm_write::append_audit_with_after(
                &mut tx,
                project_id,
                actor,
                "task.product_linked",
                "task",
                Some(task_id),
                serde_json::json!({ "product_id": product_id, "scope": scope }),
            )
            .await?;
        }
        None => {
            crate::pm_write::append_audit_product_with_after(
                &mut tx,
                tenant_id,
                actor,
                "task.product_linked",
                "task",
                Some(task_id),
                serde_json::json!({ "product_id": product_id, "scope": scope }),
            )
            .await?;
        }
    }
    // PA-05-05/08：业务归属建立 → Timeline 活动（挂 product_id，Product Feed
    // 数据源）；与审计同事务。
    wire_product_activity(
        &mut tx,
        tenant_id,
        project_id,
        task_id,
        Some(product_id),
        "relation_changed",
        "Task linked to product",
        actor.principal_id,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// 撤回归属（软删除 + 原因入审计，审查82 同款纪律）。幂等：已撤回/不存在
/// 返回 `Ok(false)`，不重复写审计。
pub async fn withdraw_task_product(
    pool: &PgPool,
    tenant_id: Uuid,
    task_id: Uuid,
    product_id: Uuid,
    reason: &str,
    actor: &AuditActor,
) -> Result<bool, TaskProductError> {
    let mut tx = pool.begin().await?;
    let (project_id,): (Option<Uuid>,) =
        sqlx::query_as("SELECT project_id FROM delivery.task WHERE id = $1 AND tenant_id = $2")
            .bind(task_id)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(TaskProductError::TaskNotFound)?;

    let updated = sqlx::query(
        "UPDATE delivery.task_product \
            SET withdrawn_by = $3, withdrawn_at = now() \
          WHERE task_id = $1 AND product_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(task_id)
    .bind(product_id)
    .bind(actor.principal_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        tx.commit().await?;
        return Ok(false);
    }

    match project_id {
        Some(project_id) => {
            crate::pm_write::append_audit_with_after(
                &mut tx,
                project_id,
                actor,
                "task.product_withdrawn",
                "task",
                Some(task_id),
                serde_json::json!({ "product_id": product_id, "reason": reason }),
            )
            .await?;
        }
        None => {
            crate::pm_write::append_audit_product_with_after(
                &mut tx,
                tenant_id,
                actor,
                "task.product_withdrawn",
                "task",
                Some(task_id),
                serde_json::json!({ "product_id": product_id, "reason": reason }),
            )
            .await?;
        }
    }
    // PA-05-05/08：撤回也挂 product_id（Product Feed 可见撤回历史活动）。
    wire_product_activity(
        &mut tx,
        tenant_id,
        project_id,
        task_id,
        Some(product_id),
        "relation_changed",
        "Task product withdrawn",
        actor.principal_id,
    )
    .await?;
    tx.commit().await?;
    Ok(true)
}

// ───────────────────────────────────── Run 启动门禁（PA07-IMP-004，PA-07 §5）

/// Product 执行门禁（PA-07 §5.1 门禁 2）：返回第一个阻塞执行的有效关联
/// Product `(product_id, deny_reason)`——`suspended`/`archived` 一律阻塞；
/// `normal`/`resuming` 放行（Resuming 的逐步开放按 Portfolio Review 结论
/// 由 AI-PM 控制，V1 门禁不细分）。行锁 FOR UPDATE 与 lifecycle 写路径
/// 串行化：暂停事务与领取事务不可能交错通过（§16 竞态用行锁/最终检查解决）。
///
/// 锁序说明：claim 现有锁序 project → run → task；本函数在其后追加 product
/// 行锁。lifecycle 事务只持 product 单行锁，无反向持锁，不成环。
pub(crate) async fn product_gate_denied(
    tx: &mut sqlx::PgConnection,
    task_id: Uuid,
) -> Result<Option<(Uuid, &'static str)>, sqlx::Error> {
    // 锁**全部**有效关联行（不按状态过滤）：normal 行也必须持锁，否则
    // 「评估=放行 → 写快照前被并发暂停插入」的交错会让 claim 成功但证据
    // 记录 blocked——行锁保证 claim 事务内看到的 Product 状态到提交为止
    // 不可变（§16 竞态解决方案）。
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT p.id, p.status \
           FROM delivery.task_product tp \
           JOIN core.product p ON p.id = tp.product_id \
          WHERE tp.task_id = $1 AND tp.withdrawn_at IS NULL \
          ORDER BY p.id \
          FOR UPDATE OF p",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(product_id, status)| match status.as_str() {
            "suspended" => Some((product_id, "product_suspended")),
            "archived" => Some((product_id, "product_archived")),
            _ => None,
        })
        .next())
}

/// 领取成功路径的门禁快照落库（同一 claim 事务内调用）：
/// 1. 依赖逐边快照——前置 Task、其当前 Revision、条件、交付物引用、检查结论
///    （成功领取时全部边已通过 [`crate::task_dependency::dependencies_satisfied`]，
///    satisfied 恒 true；行集是「当时为何允许执行」的证据，审查81）；
/// 2. Product 门禁快照——各有效关联 Product 的执行状态与放行结论（jsonb 列，
///    无关联 = 空数组）。
///
/// Probe 模式领取后立即释放，重领会再写一批快照行——按 checked_at 顺序即
/// 评估历史，不做去重。
pub(crate) async fn write_run_gate_snapshots(
    tx: &mut sqlx::PgConnection,
    project_id: Uuid,
    task_id: Uuid,
    run_id: Uuid,
) -> Result<(), sqlx::Error> {
    let edges: Vec<(Uuid, Option<Uuid>, String, Option<serde_json::Value>)> = sqlx::query_as(
        "SELECT d.depends_on_task_id, u.current_task_revision_id, \
                d.required_condition, d.required_deliverable_ref \
           FROM delivery.task_dependency d \
           JOIN delivery.task u ON u.project_id = d.project_id \
                AND u.id = d.depends_on_task_id \
          WHERE d.project_id = $1 AND d.task_id = $2",
    )
    .bind(project_id)
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    for (predecessor_task_id, revision_id, condition, deliverable_ref) in &edges {
        sqlx::query(
            "INSERT INTO delivery.task_run_dependency_snapshot \
             (tenant_id, project_id, run_id, task_id, predecessor_task_id, \
              predecessor_revision_id, required_condition, required_deliverable_ref, \
              satisfied, checked_at) \
             SELECT tenant_id, project_id, $2, $3, $4, $5, $6, $7, TRUE, now() \
               FROM delivery.task WHERE id = $3",
        )
        .bind(project_id)
        .bind(run_id)
        .bind(task_id)
        .bind(predecessor_task_id)
        .bind(revision_id)
        .bind(condition)
        .bind(deliverable_ref)
        .execute(&mut *tx)
        .await?;
    }

    let products: Vec<serde_json::Value> = sqlx::query_as::<_, (Uuid, String)>(
        "SELECT p.id, p.status \
           FROM delivery.task_product tp \
           JOIN core.product p ON p.id = tp.product_id \
          WHERE tp.task_id = $1 AND tp.withdrawn_at IS NULL \
          ORDER BY p.id",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|(product_id, status)| {
        serde_json::json!({
            "product_id": product_id,
            "execution_state": status,
            "allowed": status == "normal" || status == "resuming",
        })
    })
    .collect();
    sqlx::query(
        "UPDATE delivery.task_run SET product_gate_snapshot = $2, \
                product_gate_snapshot_at = now() WHERE id = $1",
    )
    .bind(run_id)
    .bind(serde_json::Value::Array(products))
    .execute(&mut *tx)
    .await?;
    Ok(())
}

// ─────────────────────────────── Product 级验收（PA07-IMP-005，PA-07 §13）

/// Product 级验收记录输入（追加式历史，不覆盖）。
/// DEV-TASK-140（O-01 Option A）：`task_revision_id` 必填且必须等于 Task 当前
/// Revision——`None`/过期一律 [`TaskProductError::StaleRevision`]。
#[derive(Debug)]
pub struct ProductAcceptanceInput {
    pub product_id: Uuid,
    pub task_revision_id: Option<Uuid>,
    pub result: String,
    pub condition_scope: String,
    pub evidence_ref: Option<String>,
    pub source: String,
    pub note: Option<String>,
}

/// 录入一条 Product 级验收（V0.15 §4 全契约，DEV-TASK-140 重写）：
///
/// 1. **Task 根先行锁**（`FOR UPDATE`）——验收、Revision 推进、Completed 迁移
///    三者串行于同一 Task 根行（规划 §5.8 锁序：task → task_revision → acceptance）；
/// 2. actor 身份派生：`accepted_by ≡ actor.principal_id`（删除调用方传入通道，
///    闭环既往 V0.6 m-01/V0.8 m-01 身份不一致缺口）；
/// 3. 人类 + owner/beneficiary Product Member 双闸（V0.15 §3 第四边界）；
/// 4. Revision 必填且必须等于 `current_task_revision_id`（旧 Revision 验收仅是
///    历史证据，不得满足新 Revision 门禁）；
/// 5. 每 Revision 每 Product 一票（0078 `uq_tpa_revision_product`）。
pub async fn record_product_acceptance(
    pool: &PgPool,
    tenant_id: Uuid,
    task_id: Uuid,
    input: ProductAcceptanceInput,
    actor: &AuditActor,
) -> Result<Uuid, TaskProductError> {
    if !["approved", "rejected"].contains(&input.result.as_str()) {
        return Err(TaskProductError::ProductNotActive("invalid_result"));
    }
    if !["common", "product_specific"].contains(&input.condition_scope.as_str()) {
        return Err(TaskProductError::ProductNotActive(
            "invalid_condition_scope",
        ));
    }
    let source = if input.source.is_empty() {
        "human".to_string()
    } else {
        input.source
    };
    // DEV-TASK-140：正式验收仅接受人类面（platform_flow 不再可录入）。
    if source != "human" {
        return Err(TaskProductError::Forbidden(
            "product acceptance requires the human face",
        ));
    }

    // DR-PA-06 验收守卫（PA06-IMP-001 G-04，2026-11-21）：正式产品验收 =
    // 人类 Product Member 专属，Agent 不得代替。① 人类 principal 查库执法
    // （不信任 token 声明）；② accepted_by 恒等于认证主体（调用方不可指名他人）。
    crate::requirement::require_human(pool, actor)
        .await
        .map_err(|e| match e {
            PmWriteError::Forbidden(m) => TaskProductError::Forbidden(m),
            PmWriteError::NotFound(m) => TaskProductError::Forbidden(m),
            PmWriteError::Db(err) => TaskProductError::Db(err),
            _ => TaskProductError::Forbidden("human principal required"),
        })?;
    let accepted_by = actor.principal_id;

    let mut tx = pool.begin().await?;
    // ③ Task 根先行锁 + 当前 Revision 读取（单行，验收新鲜度判定锚）。
    let row = sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>, Option<Uuid>)>(
        "SELECT project_id, owner_product_id, current_task_revision_id \
           FROM delivery.task WHERE id = $1 AND tenant_id = $2 FOR UPDATE",
    )
    .bind(task_id)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TaskProductError::TaskNotFound)?;
    let (project_id, owner_product_id, current_revision_id) = row;

    // ④ Revision 必填 + 新鲜度（V0.15 §4：非空 exact Revision；stale → 409）。
    let revision_id = input
        .task_revision_id
        .ok_or(TaskProductError::StaleRevision(
            "task_revision_id is required for formal product acceptance",
        ))?;
    if current_revision_id != Some(revision_id) {
        return Err(TaskProductError::StaleRevision(
            "task_revision_id is not the task's current revision (re-accept the current revision)",
        ));
    }

    // ⑤ Product 参与资格：owner Product（intrinsic）或 active beneficiary
    //（无合成 owner beneficiary 行，V0.15 §2.4）。
    let participates = Some(input.product_id) == owner_product_id;
    let participates = if participates {
        true
    } else {
        let linked: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM delivery.task_product \
              WHERE task_id = $1 AND product_id = $2 AND withdrawn_at IS NULL",
        )
        .bind(task_id)
        .bind(input.product_id)
        .fetch_optional(&mut *tx)
        .await?;
        linked.is_some()
    };
    if !participates {
        return Err(TaskProductError::LinkNotFound);
    }

    // ⑥ 人类 Product Member 资格（在目标 Product 上）。
    let member: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM core.product_member pm \
         JOIN core.product p ON p.id = pm.product_id \
          WHERE pm.product_id = $1 AND pm.principal_id = $2 AND p.tenant_id = $3",
    )
    .bind(input.product_id)
    .bind(accepted_by)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;
    if member.is_none() {
        return Err(TaskProductError::Forbidden(
            "acceptance requires membership in the target product",
        ));
    }

    // ⑦ 落库（一 Revision 一票；冲突 = 该 Product 已对本 Revision 表态）。
    let acceptance_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO delivery.task_product_acceptance \
         (id, tenant_id, project_id, task_id, task_revision_id, product_id, result, \
          condition_scope, evidence_ref, accepted_by, source, note) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) \
         ON CONFLICT (tenant_id, task_id, product_id, task_revision_id) DO NOTHING",
    )
    .bind(acceptance_id)
    .bind(tenant_id)
    .bind(project_id)
    .bind(task_id)
    .bind(revision_id)
    .bind(input.product_id)
    .bind(&input.result)
    .bind(&input.condition_scope)
    .bind(&input.evidence_ref)
    .bind(accepted_by)
    .bind(&source)
    .bind(&input.note)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(TaskProductError::Duplicate);
    }

    let audit_after = serde_json::json!({
        "product_id": input.product_id,
        "result": input.result,
        "condition_scope": input.condition_scope,
        "task_revision_id": revision_id,
        "accepted_by": accepted_by,
        "acceptance_id": acceptance_id,
    });
    match project_id {
        Some(project_id) => {
            crate::pm_write::append_audit_with_after(
                &mut tx,
                project_id,
                actor,
                "task.product_acceptance_recorded",
                "task",
                Some(task_id),
                audit_after,
            )
            .await?;
        }
        None => {
            crate::pm_write::append_audit_product_with_after(
                &mut tx,
                tenant_id,
                actor,
                "task.product_acceptance_recorded",
                "task",
                Some(task_id),
                audit_after,
            )
            .await?;
        }
    }
    // PA-05-05/07 §8.1：验收是 Timeline 必录活动（挂 product_id）。
    wire_product_activity(
        &mut tx,
        tenant_id,
        project_id,
        task_id,
        Some(input.product_id),
        "acceptance_recorded",
        "Product acceptance recorded",
        actor.principal_id,
    )
    .await?;
    tx.commit().await?;
    Ok(acceptance_id)
}

/// PA-05 接线辅助：任务自愈注册 + 记一条挂 product_id 的 Timeline 活动。
/// `project_id` 可空（DEV-TASK-140：unbound 任务的 Timeline 无 Project 上下文）。
/// 活动失败不吞（同事务回滚，与审计同一致性）；错误并入本域错误面。
#[allow(clippy::too_many_arguments)]
async fn wire_product_activity(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant_id: Uuid,
    project_id: Option<Uuid>,
    task_id: Uuid,
    product_id: Option<Uuid>,
    activity_type: &str,
    summary: &str,
    actor_id: Uuid,
) -> Result<(), TaskProductError> {
    let item_id = crate::work_item::ensure_work_item_for_target(
        tx,
        tenant_id,
        "task",
        task_id,
        project_id,
        "open",
        Some(actor_id),
    )
    .await
    .map_err(work_item_err)?;
    crate::work_item::record_activity(
        tx,
        tenant_id,
        item_id,
        project_id,
        product_id,
        activity_type,
        "human",
        Some(actor_id),
        summary,
        None,
        None,
    )
    .await
    .map(|_| ())
    .map_err(work_item_err)
}

fn work_item_err(err: crate::work_item::WorkItemError) -> TaskProductError {
    match err {
        crate::work_item::WorkItemError::Db(e) => TaskProductError::Db(e),
        crate::work_item::WorkItemError::NotFound => TaskProductError::TaskNotFound,
        crate::work_item::WorkItemError::Validation(m) => {
            TaskProductError::Db(sqlx::Error::Configuration(m.into()))
        }
    }
}

/// Product 验收完成门禁（PA07-IMP-005 + DEV-TASK-140 exact-Revision 重写）：
/// required Product 集合 = **owner Product（intrinsic）** ∪ active beneficiary
/// （无合成 owner beneficiary 行，V0.15 §2.4）。每个 required Product 在
/// **当前 Revision 内**的最新 decision 必须为 approved——缺票、拒票、仅对旧
/// Revision 的 approved 一律不满足（O-01 Option A；V0.15 §4）。无 required
/// （Project-owned 无 beneficiary）→ 放行（与既有行为一致）；已撤回 beneficiary
/// 不阻塞（历史保留）。调用点 `apply_task_transition`（Completed 前置）已在
/// 同事务持 Task 根行锁，本读取与 Revision 推进天然串行。
/// 返回 `Err(缺失/未过 Product 列表)` 供迁移入口转 Validation 拒绝。
pub(crate) async fn acceptance_gate(
    tx: &mut sqlx::PgConnection,
    task_id: Uuid,
) -> Result<Result<(), Vec<(Uuid, Option<String>)>>, sqlx::Error> {
    let rows: Vec<(Uuid, Option<String>)> = sqlx::query_as(
        "WITH cur AS ( \
             SELECT owner_product_id, current_task_revision_id \
               FROM delivery.task WHERE id = $1 \
         ), required AS ( \
             SELECT owner_product_id AS product_id FROM cur \
              WHERE owner_product_id IS NOT NULL \
             UNION \
             SELECT tp.product_id FROM delivery.task_product tp \
              WHERE tp.task_id = $1 AND tp.withdrawn_at IS NULL \
         ), decided AS ( \
             SELECT DISTINCT ON (a.product_id) a.product_id, a.result \
               FROM delivery.task_product_acceptance a CROSS JOIN cur c \
              WHERE a.task_id = $1 \
                AND a.task_revision_id = c.current_task_revision_id \
              ORDER BY a.product_id, a.created_at DESC, a.id DESC \
         ) \
         SELECT r.product_id, d.result \
           FROM required r LEFT JOIN decided d ON d.product_id = r.product_id \
          ORDER BY r.product_id",
    )
    .bind(task_id)
    .fetch_all(&mut *tx)
    .await?;
    let unsatisfied: Vec<(Uuid, Option<String>)> = rows
        .into_iter()
        .filter(|(_, result)| result.as_deref() != Some("approved"))
        .collect();
    if unsatisfied.is_empty() {
        Ok(Ok(()))
    } else {
        Ok(Err(unsatisfied))
    }
}

/// 某任务的 Product 验收历史（追加式，按时间升序）。
#[derive(Debug, sqlx::FromRow, Serialize)]
pub struct ProductAcceptanceRow {
    pub id: Uuid,
    pub product_id: Uuid,
    pub task_revision_id: Option<Uuid>,
    pub result: String,
    pub condition_scope: String,
    pub evidence_ref: Option<String>,
    pub accepted_by: Option<Uuid>,
    pub source: String,
    pub note: Option<String>,
    pub created_at: chrono::DateTime<chrono::Utc>,
}

pub async fn list_product_acceptances(
    pool: &PgPool,
    tenant_id: Uuid,
    task_id: Uuid,
) -> Result<Vec<ProductAcceptanceRow>, TaskProductError> {
    let exists: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM delivery.task WHERE id = $1 AND tenant_id = $2")
            .bind(task_id)
            .bind(tenant_id)
            .fetch_optional(pool)
            .await?;
    if exists.is_none() {
        return Err(TaskProductError::TaskNotFound);
    }
    Ok(sqlx::query_as(
        "SELECT id, product_id, task_revision_id, result, condition_scope, evidence_ref, \
                accepted_by, source, note, created_at \
           FROM delivery.task_product_acceptance \
          WHERE task_id = $1 AND tenant_id = $2 \
          ORDER BY created_at, id",
    )
    .bind(task_id)
    .bind(tenant_id)
    .fetch_all(pool)
    .await?)
}
