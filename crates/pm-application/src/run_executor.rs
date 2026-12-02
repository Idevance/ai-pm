//! Run 生命周期收尾（原 Slice D3 编排模块的本机执行半边已随 SEM 通道切换删除）。
//!
//! 保留职责：
//! 1. Run 状态回写一律条件 UPDATE（`WHERE status IN ('claimed','running')`）
//!    先到先得，与执行端 `submit_result` / 失联回收竞态时绝不覆盖；
//! 2. 任务状态不经本模块改写——`claimed→running` 由执行端首报 `started` 经
//!    D2 `report_progress` 推进；`failed`/`timed_out` 的任务级裁决归 D5；
//! 3. 收尾与审计同事务，actor 走 `audit_run` 的既有回退链；
//! 4. 终态事务内产生 `RunCompleted` 事实通知事件（[`emit_run_completed`]）。
//!
//! 本机进程执行路径（本机执行器适配器 spawn / poll / terminate）已下线：
//! Run 的执行提交改走 [`crate::sem_execution::SemExecutionPort`]（见
//! [`crate::run_dispatch::sem_dispatch`]），进程证据（executor_session /
//! pid）列仅保留历史事实，不再产生新值。

use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::outbox::OutboxAppend;
use crate::run_dispatch::{audit_run, RunDispatchError};
use crate::sem_execution::{SemExecutionPort, SemReleaseRequest};

/// 用户取消（Q-D3-5：与超时同一条终止管线，终态不同）。
/// Run 不在执行中时返回 `false`。
///
/// T-032 D3 终裁：**先撤销凭据（落终态），执行侧终止作为后续资源清理**——凭据
/// 撤销是 DB 事务（原子且即时），执行侧终止存在竞态。
///
/// SEM 通道（`sem` 为 `Some`）：对 Run 对应的 SEM execution（execution_id =
/// task_run 主键，见迁移 `0060_sem_dispatch.sql`）显式下发 **unbound release**
/// ——任务完成/取消由 Platform 决策后显式下发 release（SEM-AUTHORITY-BOUNDARY）。
/// `sem` 为 `None` 时跳过（仅业务取消：终态 + 撤凭据 + 清理台账登记）。
pub async fn cancel_run(
    pool: &PgPool,
    sem: Option<&dyn SemExecutionPort>,
    run_id: Uuid,
    reason: &str,
) -> Result<bool, RunDispatchError> {
    let row = sqlx::query(
        "SELECT project_id, status, executor_kind, executor_session FROM delivery.task_run WHERE id = $1",
    )
    .bind(run_id)
    .fetch_optional(pool)
    .await?;
    let Some(row) = row else {
        return Ok(false);
    };
    let project_id: Uuid = row.get("project_id");
    let status: String = row.get("status");
    let executor_kind: Option<String> = row.get("executor_kind");
    let session_text: Option<String> = row.get("executor_session");
    let cancellable = matches!(status.as_str(), "claimed" | "running")
        || (status == "queued" && executor_kind.as_deref() == Some("sem"));
    if !cancellable {
        return Ok(false);
    }
    // ① 先落终态 + 撤凭据（原子）+ **登记持久化清理账本**（I1-E，迁移 0035）——
    //    终态与清理是两个生命周期（§9.1）：凭据已撤销，清理失败不影响终态，
    //    但必须可重试、可追溯（I1-031）。
    let confirmed = record_termination(pool, run_id, project_id, reason).await?;
    if !confirmed {
        return Ok(false);
    }
    if let Some(session_text) = &session_text {
        let mut tx = pool.begin().await?;
        crate::run_cleanup::enqueue(&mut tx, run_id, session_text, None).await?;
        tx.commit().await?;
    }
    // ② 后请求执行侧释放（SEM release；资源清理语义，失败不影响已落的终态，
    //    未落 sem_released_at 时由 worker 的 release_terminal_round 兜底重试）。
    if let Some(sem) = sem {
        let request = SemReleaseRequest {
            // SEM execution 标识 = Run 的 SEM execution 映射即 task_run 主键
            //（迁移 0060 的列注释口径）。
            execution_id: run_id,
            expected_binding_epoch: None,
            grace_period_seconds: None,
            correlation_id: Some(run_id),
        };
        match sem.request_release(request).await {
            Ok(_) | Err(crate::sem_execution::SemPortError::NotFound) => {
                let _ = sqlx::query(
                    "UPDATE delivery.task_run SET sem_released_at = now() \
                      WHERE id = $1 AND sem_released_at IS NULL",
                )
                .bind(run_id)
                .execute(pool)
                .await;
            }
            Err(error) => {
                tracing::warn!(
                    run = %run_id,
                    error = %error,
                    "SEM release request failed after business cancellation; worker sweep will retry"
                );
            }
        }
    }
    Ok(true)
}

/// 终止收尾（Q-D3-5 + T-032 D3 终裁）：条件 UPDATE 先到先得 + failure 行 +
/// 审计同事务；**本函数即「撤销凭据」动作**（终态 + 清 lease_token_hash 原子
/// 落库）。`reason_code`：`timeout` → `timed_out`；`user_cancel` → `cancelled`；
/// `agent_heartbeat_lost` / `progress_stalled` → `failed`（执行类失败）；
/// 失联走 B3-2，不落此路径。返回是否命中（Run 确实处于活跃态并被收尾）。
async fn record_termination(
    pool: &PgPool,
    run_id: Uuid,
    project_id: Uuid,
    reason_code: &str,
) -> Result<bool, RunDispatchError> {
    let terminal = match reason_code {
        "timeout" => "timed_out",
        // 用户取消与关闭收口（I1-D/P2）：同一「人为终止」语义 → cancelled。
        "user_cancel" | "project_closed" => "cancelled",
        // 心跳丢失 / 进展停滞：执行类失败（Agent 死锁 / 长期停滞），终态 failed。
        _ => "failed",
    };
    let run_kind_text: Option<String> = sqlx::query_scalar(
        "SELECT run_kind FROM delivery.task_run WHERE id = $1 AND project_id = $2",
    )
    .bind(run_id)
    .bind(project_id)
    .fetch_optional(pool)
    .await?;
    let Some(run_kind_text) = run_kind_text else {
        return Ok(false);
    };
    let run_kind = crate::run_transition_guard::RunKind::parse(&run_kind_text)
        .map_err(|e| RunDispatchError::Transition(e.to_string()))?;
    if run_kind == crate::run_transition_guard::RunKind::Review && reason_code != "project_closed" {
        return Err(RunDispatchError::Transition(
            "Reviewer Run cancellation is only permitted during Project archival".into(),
        ));
    }
    let mut tx = pool.begin().await?;
    let target_status = crate::run_transition_guard::RunStatus::parse(terminal)
        .map_err(|e| RunDispatchError::Transition(e.to_string()))?;
    let from_status = match crate::run_transition_guard::lock_and_validate_transition(
        &mut tx,
        project_id,
        run_id,
        run_kind,
        target_status,
    )
    .await
    {
        Ok(status) => status,
        Err(crate::run_transition_guard::RunTransitionGuardError::NotFound(_))
        | Err(crate::run_transition_guard::RunTransitionGuardError::Invalid(
            crate::run_transition_guard::RunTransitionError::TerminalImmutable(_),
        ))
        | Err(crate::run_transition_guard::RunTransitionGuardError::Invalid(
            crate::run_transition_guard::RunTransitionError::IllegalEdge {
                kind: crate::run_transition_guard::RunKind::Delivery,
                from: crate::run_transition_guard::RunStatus::Queued,
                ..
            },
        )) => {
            tx.commit().await?;
            return Ok(false);
        }
        Err(error) => return Err(RunDispatchError::Transition(error.to_string())),
    };
    let updated = sqlx::query(
        "UPDATE delivery.task_run \
            SET status = $3, outcome = $3, finished_at = now(), terminated_at = now(), \
                termination_reason = $4, \
                lease_owner = NULL, lease_expires_at = NULL, lease_token_hash = NULL \
          WHERE id = $1 AND project_id = $2 AND status = $5 \
         RETURNING task_id",
    )
    .bind(run_id)
    .bind(project_id)
    .bind(terminal)
    .bind(reason_code)
    .bind(from_status.as_str())
    .fetch_optional(&mut *tx)
    .await?;
    let Some(task_id): Option<Uuid> = updated.map(|row| row.get("task_id")) else {
        tx.commit().await?;
        return Ok(false);
    };
    match reason_code {
        "timeout" => {
            sqlx::query(
                "INSERT INTO delivery.task_run_failure \
                 (run_id, project_id, category, retryable, reason_code, timeout_seconds, tenant_id) \
                 SELECT $1, $2, 'execution', false, 'timeout', timeout_seconds, tenant_id \
                   FROM delivery.task_run WHERE id = $1",
            )
            .bind(run_id)
            .bind(project_id)
            .execute(&mut *tx)
            .await?;
        }
        "agent_heartbeat_lost" | "progress_stalled" => {
            sqlx::query(
                "INSERT INTO delivery.task_run_failure \
                 (run_id, project_id, category, retryable, reason_code, tenant_id) \
                 SELECT $1, $2, 'execution', false, $3, tenant_id \
                   FROM delivery.task_run WHERE id = $1 \
                 ON CONFLICT (run_id) DO NOTHING",
            )
            .bind(run_id)
            .bind(project_id)
            .bind(reason_code)
            .execute(&mut *tx)
            .await?;
        }
        _ => {}
    }
    audit_run(
        &mut tx,
        project_id,
        "terminate_task_run",
        run_id,
        serde_json::json!({ "termination_reason": reason_code, "result": terminal }),
    )
    .await?;
    // S05 监控事件面（0013）：人为/监管终止终态落账（同事务）。
    crate::run_events::record_run_event(
        &mut tx,
        run_id,
        crate::run_events::RunEvent {
            event_type: crate::run_events::event_type::RUN_FINISHED,
            generation: None,
            dedupe_tag: "",
            detail: Some(serde_json::json!({
                "outcome": terminal,
                "reason": reason_code,
            })),
        },
    )
    .await?;
    emit_run_completed(&mut tx, project_id, run_id, task_id, terminal, None).await?;
    tx.commit().await?;
    Ok(true)
}

/// 在 Run 终态事务里产生 `RunCompleted` 事实通知事件（T-061 §5）。
///
/// 语义：**有消费者的事实通知事件**——消费者是 `RunCompletedHandler`，消费动作
/// 是记审计 + 生成执行完成通知；**不改 Run 状态、不触发 D5 失败判定、不重新
/// 调度 Task**（状态推进权归 D5 失败判定作业）。
///
/// 幂等键 `run_completed:<run_id>`：一个 Run 只可能有一次终态（条件 UPDATE
/// `WHERE status IN ('claimed','running')` 先到先得，第二个到达者直接返回，
/// **不写事件**），run_id 同时是生产端与消费端的幂等锚点。
///
/// 与终态、审计**同事务**追加——「状态已变、事件没写」不可表示。
async fn emit_run_completed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    project_id: Uuid,
    run_id: Uuid,
    task_id: Uuid,
    status: &str,
    attempt_no: Option<i32>,
) -> Result<(), RunDispatchError> {
    if !crate::outbox::event_is_enabled("RunCompleted") {
        return Ok(());
    }
    let aggregate_id = run_id.to_string();
    let idempotency_key = format!("run_completed:{run_id}");
    let mut payload = serde_json::json!({
        "run_id": run_id,
        "task_id": task_id,
        "status": status,
        "outcome": status,
    });
    if let Some(attempt_no) = attempt_no {
        payload["attempt_no"] = serde_json::json!(attempt_no);
    }
    crate::outbox::PgOutboxAppend
        .append(
            tx,
            crate::outbox::OutboxEvent {
                project_id,
                event_type: "RunCompleted",
                aggregate_type: "TaskRun",
                aggregate_id: &aggregate_id,
                payload,
                idempotency_key: &idempotency_key,
            },
        )
        .await?;
    Ok(())
}
