//! SEM 派发步（SEM 自研执行通道）：worker 主循环对 eligible Run 的执行提交。
//!
//! 职责（迁移 `0060_sem_dispatch.sql` 口径）：
//! - 候选 = `delivery` Run 且 `queued`（waiting）、未被认领（`executor_kind IS NULL`）、
//!   到期（`next_dispatch_at <= now()`）、无调度屏蔽，且任务 `ready`；
//! - **SEM execution 标识 = task_run 主键**（无独立映射列）；
//! - `sem_request_id` 是 SEM 提交幂等键（HTTP `Idempotency-Key`）：首提生成并
//!   持久化，重试**必须复用同一值**（SEM 幂等受理；换键 = 幂等冲突）；
//! - 提交受理（202）后置 `executor_kind='sem'`——claim 路径据此排除，runner
//!   不得认领 SEM 已提交的 Run；
//! - 门禁与 claim_core 同款（依赖 / Product / claimability），deny 走同一条
//!   退避回队路径，不判失败；候选发现不加锁，提交前在 `project → run → task`
//!   统一锁序内复核（§5.2 规则 1）。
//!
//! 装配方（worker）负责 port 的有无：任一 SEM 配置缺失 → 不调用本模块
//! （fail-closed，派发步直接跳过）。

use super::*;

/// 单轮派发的 Run 数上限（其余由下一轮 worker tick 兜底，避免长事务）。
const DISPATCH_BATCH_LIMIT: i64 = 16;

/// 提交 prompt 的 content type（SEM 按 opaque bytes 传输，不解释内容）。
const PROMPT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// Harness 配置档标识（由 Runner 侧解释）。
const HARNESS_PROFILE: &str = "codex";

/// 监管模式（Runner 默认 unattended）。
const SUPERVISION_MODE: &str = "unattended";

/// 对本轮候选 Run 执行一次 SEM 提交。返回受理成功的 Run 数。
///
/// 提交失败（传输/拒绝/幂等冲突）只告警：`sem_request_id` 已持久化，
/// 下一轮对同一 Run 复用同一 request_id 重试。
pub async fn dispatch_round(
    pool: &PgPool,
    port: &dyn crate::sem_execution::SemExecutionPort,
    cfg: &RunDispatchConfig,
) -> Result<usize, RunDispatchError> {
    let candidates: Vec<(Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.id, r.project_id, r.task_id \
           FROM delivery.task_run r \
           JOIN delivery.task t ON t.id = r.task_id \
          WHERE r.run_kind = 'delivery' \
            AND r.status = 'queued' \
            AND r.executor_kind IS NULL \
            AND r.next_dispatch_at <= now() \
            AND r.scheduling_shield = 'none' \
            AND t.status = 'ready' \
          ORDER BY r.next_dispatch_at, r.created_at \
          LIMIT $1",
    )
    .bind(DISPATCH_BATCH_LIMIT)
    .fetch_all(pool)
    .await?;

    let mut submitted = 0usize;
    for (run_id, project_id, task_id) in candidates {
        if prepare_and_submit(pool, port, cfg, run_id, project_id, task_id).await? {
            submitted += 1;
        }
    }
    Ok(submitted)
}

/// 单 Run 的「锁定复核 → 门禁 → 持久化幂等键 → 提交 → 受理落账」。
/// 返回是否受理成功（门禁跳过 / 提交失败均为 `false`）。
async fn prepare_and_submit(
    pool: &PgPool,
    port: &dyn crate::sem_execution::SemExecutionPort,
    cfg: &RunDispatchConfig,
    run_id: Uuid,
    project_id: Uuid,
    task_id: Uuid,
) -> Result<bool, RunDispatchError> {
    let (prompt_body, request_id) = {
        let mut tx = pool.begin().await?;

        // ① 锁 Project 行（统一锁序第一把锁：project → run → task；与 claim 一致）。
        // 仅 closed 跳过（planning/initializing 是导入流水线过程态，放行）。
        let project_status: Option<String> =
            sqlx::query_scalar("SELECT status FROM core.project WHERE id = $1 FOR UPDATE")
                .bind(project_id)
                .fetch_optional(&mut *tx)
                .await?;
        if project_status.as_deref() == Some("closed") {
            // 归档收口后不该再派发。
            tx.commit().await?;
            return Ok(false);
        }
        if project_status.is_none() {
            // Project 不存在（脏候选）：跳过。
            tx.commit().await?;
            return Ok(false);
        }

        // ② 锁内复核 Run 候选态（§5.2 规则 1：不用发现阶段的结果直接提交）。
        let row: Option<(Option<Uuid>, i32)> = sqlx::query_as(
            "SELECT r.sem_request_id, r.dispatch_attempts \
               FROM delivery.task_run r \
              WHERE r.id = $1 AND r.project_id = $2 AND r.run_kind = 'delivery' \
                AND r.status = 'queued' AND r.executor_kind IS NULL \
                AND r.scheduling_shield = 'none' \
              FOR UPDATE OF r SKIP LOCKED",
        )
        .bind(run_id)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((sem_request_id, dispatch_attempts)) = row else {
            // 已被认领 / 已提交 / 被屏蔽：本轮出局。
            tx.commit().await?;
            return Ok(false);
        };

        // ③ 锁 Task 行 + 复核 ready（派发语义的「waiting」前置）。
        #[allow(clippy::type_complexity)]
        // sqlx 行解构元组（Task 派发投影），type alias 反增一处间接
        let task: Option<(String, bool, Option<String>, String, Option<String>)> = sqlx::query_as(
            "SELECT status, retry_exhausted, task_type, title, description \
                   FROM delivery.task WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(task_id)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((task_status, retry_exhausted, task_type, title, description)) = task else {
            tx.commit().await?;
            return Ok(false);
        };
        if task_status != "ready" {
            tx.commit().await?;
            return Ok(false);
        }

        // ④ 门禁与 claim_core 同款：deny → 同一条退避回队路径（不判失败）。
        if !crate::task_dependency::dependencies_satisfied(&mut tx, project_id, task_id).await? {
            requeue_with_backoff(&mut tx, run_id, dispatch_attempts, cfg, "dependency_unmet")
                .await?;
            audit_run(
                &mut tx,
                project_id,
                "skip_task_run",
                run_id,
                serde_json::json!({
                    "release_reason": "dependency_unmet",
                    "dispatch_attempts": dispatch_attempts + 1,
                    "channel": "sem",
                }),
            )
            .await?;
            tx.commit().await?;
            return Ok(false);
        }
        if let Some((blocked_product, deny_reason)) =
            crate::task_products::product_gate_denied(&mut tx, task_id).await?
        {
            requeue_with_backoff(&mut tx, run_id, dispatch_attempts, cfg, deny_reason).await?;
            audit_run(
                &mut tx,
                project_id,
                "skip_task_run",
                run_id,
                serde_json::json!({
                    "release_reason": deny_reason,
                    "blocked_product_id": blocked_product,
                    "dispatch_attempts": dispatch_attempts + 1,
                    "channel": "sem",
                }),
            )
            .await?;
            tx.commit().await?;
            return Ok(false);
        }
        let assessment = claimability_assessment(
            &mut tx,
            project_id,
            task_id,
            retry_exhausted,
            task_type.as_deref(),
        )
        .await?;
        if let Some(reason) = assessment.deny {
            requeue_with_backoff(&mut tx, run_id, dispatch_attempts, cfg, reason).await?;
            audit_run(
                &mut tx,
                project_id,
                "skip_task_run",
                run_id,
                serde_json::json!({
                    "release_reason": reason,
                    "dispatch_attempts": dispatch_attempts + 1,
                    "channel": "sem",
                }),
            )
            .await?;
            tx.commit().await?;
            return Ok(false);
        }

        // ⑤ 幂等键：首提生成并持久化；已有则复用（崩溃 / 失败重试同一键）。
        let request_id = sem_request_id.unwrap_or_else(Uuid::new_v4);
        if sem_request_id.is_none() {
            sqlx::query(
                "UPDATE delivery.task_run SET sem_request_id = $2 \
                  WHERE id = $1 AND sem_request_id IS NULL",
            )
            .bind(run_id)
            .bind(request_id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;

        let mut prompt = format!("# {}\n", title);
        if let Some(description) = description {
            prompt.push('\n');
            prompt.push_str(&description);
        }
        (prompt, request_id)
    };

    // ⑥ 提交（事务外：网络调用）。SEM execution 标识 = task_run 主键。
    let request = crate::sem_execution::SemExecutionRequest {
        execution_id: run_id,
        request_id,
        prompt_content_type: PROMPT_CONTENT_TYPE.to_string(),
        prompt_body,
        harness_profile: HARNESS_PROFILE.to_string(),
        runner_capabilities: Vec::new(),
        supervision_mode: SUPERVISION_MODE.to_string(),
        correlation_id: Some(task_id),
    };
    let acceptance = match port.submit_execution(request).await {
        Ok(acceptance) => acceptance,
        Err(error) => {
            // 幂等键已持久化：下一轮对同一 Run 复用同一 request_id 重试。
            tracing::warn!(
                run = %run_id,
                request_id = %request_id,
                error = %error,
                "SEM submit_execution failed; retry next round with the same request_id"
            );
            return Ok(false);
        }
    };

    // ⑦ 受理落账：以持久化 request_id 绑定受理结果。Run 状态可能已在网络请求期间变化；
    // 只要 request_id 仍匹配且尚未记录 SEM 所有权，就必须记录受理，保留后续补偿能力。
    let mut tx = pool.begin().await?;
    let updated = sqlx::query(
        "UPDATE delivery.task_run SET executor_kind = 'sem' \
          WHERE id = $1 AND project_id = $2 AND sem_request_id = $3 \
            AND executor_kind IS NULL",
    )
    .bind(run_id)
    .bind(project_id)
    .bind(request_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 1 {
        audit_run(
            &mut tx,
            project_id,
            "sem_dispatch_submitted",
            run_id,
            serde_json::json!({
                "execution_id": run_id,
                "request_id": request_id,
                "accepted_at": acceptance.accepted_at,
                "channel": "sem",
            }),
        )
        .await?;
        // S05 监控事件面（0013）：SEM 派发受理落账（同事务；同 Run 至少一条）。
        crate::run_events::record_run_event(
            &mut tx,
            run_id,
            crate::run_events::RunEvent {
                event_type: crate::run_events::event_type::RUN_STAGE_CHANGED,
                generation: None,
                dedupe_tag: "sem_submitted",
                detail: Some(serde_json::json!({
                    "channel": "sem",
                    "request_id": request_id,
                })),
            },
        )
        .await?;
    }
    tx.commit().await?;
    Ok(updated == 1)
}

/// 单轮 SEM 状态同步 / 释放补偿的批上限。
const SEM_SYNC_BATCH_LIMIT: i64 = 32;

/// SEM 基础设施状态到 AI-PM Run 生命周期的同步意图。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SemSyncAction {
    NoOp,
    MarkClaimed,
    MarkRunning,
    MarkFailed(&'static str, bool),
}

fn classify_sem_state(raw_state: &str) -> SemSyncAction {
    let normalized = raw_state.trim().to_ascii_lowercase().replace('_', "");
    match normalized.as_str() {
        "bound" | "delivering" | "deliveryreceived" | "starting" => SemSyncAction::MarkClaimed,
        "running" => SemSyncAction::MarkRunning,
        "deliveryfailed" => SemSyncAction::MarkFailed("sem_delivery_failed", false),
        "startfailed" => SemSyncAction::MarkFailed("sem_start_failed", false),
        "released" | "releasedunbound" => {
            SemSyncAction::MarkFailed("sem_released_externally", true)
        }
        _ => SemSyncAction::NoOp,
    }
}

/// 轮询活跃 SEM Run（`executor_kind='sem' AND status IN ('queued','claimed','running')`），
/// 经 `get_execution` 拉取最新基础设施快照并将状态推进回 `delivery.task_run`。
/// 返回本轮产生状态推进的 Run 数。
pub async fn sync_round(
    pool: &PgPool,
    port: &dyn crate::sem_execution::SemExecutionPort,
) -> Result<usize, RunDispatchError> {
    let active: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, project_id, status \
           FROM delivery.task_run \
          WHERE run_kind = 'delivery' \
            AND executor_kind = 'sem' \
            AND status IN ('queued', 'claimed', 'running') \
          ORDER BY created_at ASC \
          LIMIT $1",
    )
    .bind(SEM_SYNC_BATCH_LIMIT)
    .fetch_all(pool)
    .await?;

    let mut progressed = 0usize;
    for (run_id, project_id, current_status) in active {
        let snapshot = match port.get_execution(run_id, None).await {
            Ok(crate::sem_execution::SemExecutionRead::Modified { snapshot, .. }) => snapshot,
            Ok(crate::sem_execution::SemExecutionRead::NotModified { .. }) => continue,
            Err(crate::sem_execution::SemPortError::NotFound) => {
                tracing::warn!(run = %run_id, "SEM execution not found during sync_round");
                continue;
            }
            Err(error) => {
                tracing::warn!(run = %run_id, error = %error, "SEM get_execution failed during sync_round");
                continue;
            }
        };

        let action = classify_sem_state(&snapshot.infrastructure_state);
        if apply_sem_sync_action(pool, run_id, project_id, &current_status, action, &snapshot)
            .await?
        {
            progressed += 1;
        }
    }
    Ok(progressed)
}

async fn apply_sem_sync_action(
    pool: &PgPool,
    run_id: Uuid,
    project_id: Uuid,
    current_status: &str,
    action: SemSyncAction,
    snapshot: &crate::sem_execution::SemExecutionSnapshot,
) -> Result<bool, RunDispatchError> {
    use crate::run_transition_guard::{lock_and_validate_transition, RunKind, RunStatus};

    match action {
        SemSyncAction::NoOp => Ok(false),
        SemSyncAction::MarkClaimed => {
            if current_status != run_status::QUEUED {
                return Ok(false);
            }
            let mut tx = pool.begin().await?;
            let Ok(from) = lock_and_validate_transition(
                &mut tx,
                project_id,
                run_id,
                RunKind::Delivery,
                RunStatus::Claimed,
            )
            .await
            else {
                tx.commit().await?;
                return Ok(false);
            };
            let rows = sqlx::query(
                "UPDATE delivery.task_run \
                    SET status = 'claimed', claimed_at = COALESCE(claimed_at, now()) \
                  WHERE id = $1 AND project_id = $2 AND status = $3",
            )
            .bind(run_id)
            .bind(project_id)
            .bind(from.as_str())
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if rows == 1 {
                audit_run(
                    &mut tx,
                    project_id,
                    "sem_execution_claimed",
                    run_id,
                    serde_json::json!({
                        "infrastructure_state": snapshot.infrastructure_state,
                        "binding_epoch": snapshot.binding_epoch,
                        "runner_id": snapshot.runner_id,
                        "version": snapshot.version,
                    }),
                )
                .await?;
            }
            tx.commit().await?;
            Ok(rows == 1)
        }
        SemSyncAction::MarkRunning => {
            if current_status == run_status::RUNNING {
                return Ok(false);
            }
            let mut tx = pool.begin().await?;
            // delivery 状态机要求 queued → claimed → running，如从 queued 直达 Running 先过 claimed。
            if current_status == run_status::QUEUED {
                let Ok(from) = lock_and_validate_transition(
                    &mut tx,
                    project_id,
                    run_id,
                    RunKind::Delivery,
                    RunStatus::Claimed,
                )
                .await
                else {
                    tx.commit().await?;
                    return Ok(false);
                };
                sqlx::query(
                    "UPDATE delivery.task_run \
                        SET status = 'claimed', claimed_at = COALESCE(claimed_at, now()) \
                      WHERE id = $1 AND project_id = $2 AND status = $3",
                )
                .bind(run_id)
                .bind(project_id)
                .bind(from.as_str())
                .execute(&mut *tx)
                .await?;
            }
            let Ok(from) = lock_and_validate_transition(
                &mut tx,
                project_id,
                run_id,
                RunKind::Delivery,
                RunStatus::Running,
            )
            .await
            else {
                tx.commit().await?;
                return Ok(false);
            };
            let rows = sqlx::query(
                "UPDATE delivery.task_run \
                    SET status = 'running', stage = 'started', \
                        started_at = COALESCE(started_at, now()) \
                  WHERE id = $1 AND project_id = $2 AND status = $3",
            )
            .bind(run_id)
            .bind(project_id)
            .bind(from.as_str())
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if rows == 1 {
                audit_run(
                    &mut tx,
                    project_id,
                    "sem_execution_running",
                    run_id,
                    serde_json::json!({
                        "infrastructure_state": snapshot.infrastructure_state,
                        "binding_epoch": snapshot.binding_epoch,
                        "runner_id": snapshot.runner_id,
                        "version": snapshot.version,
                    }),
                )
                .await?;
            }
            tx.commit().await?;
            Ok(rows == 1)
        }
        SemSyncAction::MarkFailed(reason_code, already_released) => {
            let mut tx = pool.begin().await?;
            let Ok(from) = lock_and_validate_transition(
                &mut tx,
                project_id,
                run_id,
                RunKind::Delivery,
                RunStatus::Failed,
            )
            .await
            else {
                tx.commit().await?;
                return Ok(false);
            };
            let rows = sqlx::query(
                "UPDATE delivery.task_run \
                    SET status = 'failed', outcome = 'failed', \
                        finished_at = now(), terminated_at = now(), \
                        termination_reason = $4, \
                        sem_released_at = CASE WHEN $5 THEN COALESCE(sem_released_at, now()) ELSE sem_released_at END \
                  WHERE id = $1 AND project_id = $2 AND status = $3",
            )
            .bind(run_id)
            .bind(project_id)
            .bind(from.as_str())
            .bind(reason_code)
            .bind(already_released)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if rows == 1 {
                sqlx::query(
                    "INSERT INTO delivery.task_run_failure \
                     (run_id, project_id, category, retryable, reason_code, tenant_id) \
                     SELECT $1, $2, 'infrastructure', true, $3, tenant_id \
                       FROM delivery.task_run WHERE id = $1 \
                     ON CONFLICT (run_id) DO NOTHING",
                )
                .bind(run_id)
                .bind(project_id)
                .bind(reason_code)
                .execute(&mut *tx)
                .await?;
                audit_run(
                    &mut tx,
                    project_id,
                    "sem_execution_failed",
                    run_id,
                    serde_json::json!({
                        "reason_code": reason_code,
                        "infrastructure_state": snapshot.infrastructure_state,
                        "binding_epoch": snapshot.binding_epoch,
                        "version": snapshot.version,
                    }),
                )
                .await?;
            }
            tx.commit().await?;
            Ok(rows == 1)
        }
    }
}

/// 终态 SEM Run 释放补偿扫表：
/// 覆盖 REST `pm-api` 取消/项目归档（无 `SemExecutionPort`）或首次 release 瞬态失败的场景。
/// 扫描 `executor_kind='sem' AND status IN 终态 AND sem_released_at IS NULL`，先查
/// `get_execution` 获取实时 `binding_epoch`（bound/unbound），再显式下发 `request_release`，
/// 成功后标记 `sem_released_at = now()`（幂等收敛）。
pub async fn release_terminal_round(
    pool: &PgPool,
    port: &dyn crate::sem_execution::SemExecutionPort,
) -> Result<usize, RunDispatchError> {
    let pending: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "SELECT id, project_id \
           FROM delivery.task_run \
          WHERE run_kind = 'delivery' \
            AND executor_kind = 'sem' \
            AND sem_released_at IS NULL \
            AND status IN ('cancelled', 'failed', 'timed_out', 'succeeded') \
          ORDER BY created_at ASC \
          LIMIT $1",
    )
    .bind(SEM_SYNC_BATCH_LIMIT)
    .fetch_all(pool)
    .await?;

    let mut released = 0usize;
    for (run_id, project_id) in pending {
        let expected_epoch = match port.get_execution(run_id, None).await {
            Ok(crate::sem_execution::SemExecutionRead::Modified { snapshot, .. }) => {
                let norm = snapshot
                    .infrastructure_state
                    .trim()
                    .to_ascii_lowercase()
                    .replace('_', "");
                if matches!(norm.as_str(), "released" | "releasedunbound") {
                    mark_sem_released(pool, run_id, project_id, "already_released").await?;
                    released += 1;
                    continue;
                }
                snapshot.binding_epoch
            }
            Ok(crate::sem_execution::SemExecutionRead::NotModified { .. }) => None,
            Err(crate::sem_execution::SemPortError::NotFound) => {
                mark_sem_released(pool, run_id, project_id, "not_found_on_sem").await?;
                released += 1;
                continue;
            }
            Err(error) => {
                tracing::warn!(run = %run_id, error = %error, "SEM get_execution failed before release; retry next round");
                continue;
            }
        };

        let request = crate::sem_execution::SemReleaseRequest {
            execution_id: run_id,
            expected_binding_epoch: expected_epoch,
            grace_period_seconds: None,
            correlation_id: Some(run_id),
        };
        match port.request_release(request).await {
            Ok(acc) => {
                mark_sem_released(pool, run_id, project_id, &acc.release_disposition).await?;
                released += 1;
            }
            Err(crate::sem_execution::SemPortError::NotFound) => {
                mark_sem_released(pool, run_id, project_id, "not_found_on_sem").await?;
                released += 1;
            }
            Err(error) => {
                tracing::warn!(
                    run = %run_id,
                    expected_epoch = ?expected_epoch,
                    error = %error,
                    "SEM release_terminal_round failed; will retry"
                );
            }
        }
    }
    Ok(released)
}

async fn mark_sem_released(
    pool: &PgPool,
    run_id: Uuid,
    project_id: Uuid,
    disposition: &str,
) -> Result<(), RunDispatchError> {
    let mut tx = pool.begin().await?;
    let rows = sqlx::query(
        "UPDATE delivery.task_run SET sem_released_at = now() \
          WHERE id = $1 AND sem_released_at IS NULL",
    )
    .bind(run_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if rows == 1 {
        audit_run(
            &mut tx,
            project_id,
            "sem_release_completed",
            run_id,
            serde_json::json!({
                "execution_id": run_id,
                "disposition": disposition,
                "channel": "sem",
            }),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
