//! DEV-TASK-140：Product-owned Task ↔ Project 执行上下文绑定（V0.15 §2.1/§2.2）。
//!
//! 语义（Owner 已裁决，不得改变）：
//! - 绑定不改变 Task Owner（`owner_product_id` 不动）；
//! - 仅 active Product–Project link 可建立新绑定（link 撤回后拒绝，§2.2）；
//! - 幂等：重复绑定同一 Project = 成功 no-op；绑定到另一 Project = 冲突；
//! - unbound Task 在绑定前不可进入 Ready/Run（入口拒绝由
//!   [`crate::command_executor::transition`] 与 PATCH 直写路径执法）。
//!
//! 授权（V0.15 §3 双侧）：Product 侧（Task authority）+ Project 侧（操作授权）
//! 由 REST 层在调用前完成；本服务在**锁内**做 link 有效性核验（撤回竞态由
//! FOR UPDATE 串行化）。锁序（规划 §5.8）：product_project_link FOR UPDATE →
//! delivery.task FOR UPDATE。

use sqlx::PgPool;
use uuid::Uuid;

use crate::actor::AuditActor;

#[derive(Debug)]
pub enum ExecutionBindingError {
    TaskNotFound,
    /// Task 非 Product-owned（Project-owned 无需绑定，语义拒绝）。
    NotProductOwned,
    /// Task 已绑定到另一执行 Project。
    AlreadyBound(Uuid),
    /// active Product–Project link 不存在（撤回后拒绝新绑定）。
    LinkNotActive,
    ProjectNotFound,
    Db(sqlx::Error),
}

impl From<sqlx::Error> for ExecutionBindingError {
    fn from(e: sqlx::Error) -> Self {
        ExecutionBindingError::Db(e)
    }
}

/// 将 Product-owned unbound Task 绑定到执行 Project。返回生效的执行 Project id。
pub async fn bind_product_task_to_project(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    task_id: Uuid,
    target_project_id: Uuid,
    actor: &AuditActor,
) -> Result<Uuid, ExecutionBindingError> {
    let mut tx = pool.begin().await?;
    // ① link 锁内核验（撤回 → 拒绝新绑定；锁行使并发撤回串行化）。
    let linked: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM core.product_project_link \
          WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL \
          FOR UPDATE",
    )
    .bind(product_id)
    .bind(target_project_id)
    .fetch_optional(&mut *tx)
    .await?;
    if linked.is_none() {
        return Err(ExecutionBindingError::LinkNotActive);
    }
    // ② Project 必须存在且同租户（复合锚校验，防跨租户绑定）。
    let project_exists: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM core.project WHERE id = $1 AND tenant_id = $2")
            .bind(target_project_id)
            .bind(tenant_id)
            .fetch_optional(&mut *tx)
            .await?;
    if project_exists.is_none() {
        return Err(ExecutionBindingError::ProjectNotFound);
    }
    // ③ Task 锁内复核：必须 owner = 该 Product 且当前 unbound。
    let row: Option<(Option<Uuid>,)> = sqlx::query_as(
        "SELECT project_id FROM delivery.task \
          WHERE id = $1 AND tenant_id = $2 AND owner_product_id = $3 \
          FOR UPDATE",
    )
    .bind(task_id)
    .bind(tenant_id)
    .bind(product_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (current_project,) = row.ok_or(ExecutionBindingError::TaskNotFound)?;
    match current_project {
        Some(bound) if bound == target_project_id => {
            // 幂等：重复绑定同一 Project = 成功 no-op（不重复写审计）。
            tx.commit().await?;
            return Ok(bound);
        }
        Some(bound) => return Err(ExecutionBindingError::AlreadyBound(bound)),
        None => {}
    }
    sqlx::query("UPDATE delivery.task SET project_id = $2, updated_at = now() WHERE id = $1")
        .bind(task_id)
        .bind(target_project_id)
        .execute(&mut *tx)
        .await?;
    crate::pm_write::append_audit_product_with_after(
        &mut tx,
        tenant_id,
        actor,
        "task.execution_bound",
        "task",
        Some(task_id),
        serde_json::json!({
            "owner_product_id": product_id,
            "execution_project_id": target_project_id,
        }),
    )
    .await?;
    tx.commit().await?;
    Ok(target_project_id)
}
