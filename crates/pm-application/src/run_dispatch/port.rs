use super::*;

/// **共享 Run 创建封装（B3-6）**：创建一条 `queued` Run、递增 `attempt_no` 与
/// `task.attempt_count`。`TaskReadyHandler` 与租约恢复路径**必须**复用本函数，
/// 不得各自实现一套 attempt 计算。
///
/// 前置条件（B2）：调用者必须已在**同一事务**内对 `delivery.task` 对应行加
/// `FOR UPDATE`。新 Run 的 INSERT 必须在取得 task 行锁之后执行。
///
/// `source_event_id`（L1 事件级幂等，`docs/tasks/ai-pm-taskready-idempotency-v1.md` §五）：
/// 由 outbox 事件触发时传入事件行 id，使「一个事件至多创建一条 Run」由
/// `uq_task_run_source_event` 兜底；租约恢复路径（非事件触发）传 `None`。
pub async fn insert_task_run(
    tx: &mut Transaction<'_, Postgres>,
    project_id: Uuid,
    task_id: Uuid,
    source_event_id: Option<Uuid>,
) -> Result<CreatedRun, sqlx::Error> {
    // attempt_no 按 kind 分轨：`uq_task_run_attempt_delivery` 只约束 delivery 行，
    // 因此计数也必须只看 delivery——否则 review run 的序号会把 delivery 的序号顶高。
    let attempt_no: i32 = sqlx::query_scalar(
        "SELECT coalesce(max(attempt_no), 0) + 1 FROM delivery.task_run \
          WHERE task_id = $1 AND run_kind = 'delivery'",
    )
    .bind(task_id)
    .fetch_one(&mut **tx)
    .await?;

    // PA07-IMP-002（审查81）：Run 创建即固定当前生效的 Task Revision——之后
    // 任务的实质变更只产生新快照，不追溯改写本 Run 的执行依据。调用方已按
    // 前置条件持有 task 行 FOR UPDATE，此处读到的是锁定行上的指针。
    // 指针为 NULL = 建任务路径漏接 Revision（接线缺口），fail-closed 拒建 Run。
    let task_revision_id: Uuid =
        sqlx::query_scalar("SELECT current_task_revision_id FROM delivery.task WHERE id = $1")
            .bind(task_id)
            .fetch_one(&mut **tx)
            .await?;

    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run \
         (project_id, task_id, attempt_no, status, stage, next_dispatch_at, source_event_id, \
          run_kind, tenant_id, task_revision_id) \
         VALUES ($1, $2, $3, 'queued', 'dispatch', now(), $4, 'delivery', \
                 (SELECT tenant_id FROM core.project WHERE id = $1), $5) RETURNING id",
    )
    .bind(project_id)
    .bind(task_id)
    .bind(attempt_no)
    .bind(source_event_id)
    .bind(task_revision_id)
    .fetch_one(&mut **tx)
    .await?;

    // Q9：attempt_count 是 Task 生命周期内 Run 创建总数。
    sqlx::query("UPDATE delivery.task SET attempt_count = attempt_count + 1 WHERE id = $1")
        .bind(task_id)
        .execute(&mut **tx)
        .await?;

    Ok(CreatedRun { run_id, attempt_no })
}

/// R6：固定的工作区路径算法。`repos/<safe-name>-<repository_id>`——`repository_id`
/// 后缀保证唯一与可复现；仓库改名不改变既有映射；`safe_name` 只保留 `[a-z0-9-]`，
/// 从字符层杜绝非法字符与路径穿越（`..`、`/`、`\`）。
pub fn workspace_path_for(repository_id: Uuid, name: &str) -> String {
    let mut safe = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            safe.push(ch.to_ascii_lowercase());
        } else if (ch == '-' || ch == '_' || ch == ' ') && !safe.ends_with('-') {
            safe.push('-');
        }
    }
    let safe = safe.trim_matches('-');
    let safe = if safe.is_empty() { "repo" } else { safe };
    format!("repos/{safe}-{repository_id}")
}
