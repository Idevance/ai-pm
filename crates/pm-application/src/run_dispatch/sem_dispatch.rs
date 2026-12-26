//! SEM 派发步（SEM 自研执行通道）：worker 主循环对 eligible Run 的执行提交。
//!
//! 职责（迁移 `0060_sem_dispatch.sql` 口径）：
//! - 候选 = `delivery` Run 且 `queued`（waiting）、未被认领（`executor_kind IS NULL`）、
//!   到期（`next_dispatch_at <= now()`）、无调度屏蔽，且任务 `ready`；
//! - **SEM execution 标识 = task_run 主键**（无独立映射列）；
//! - `sem_request_id` 是 SEM 提交幂等键（HTTP `Idempotency-Key`）：首提生成并
//!   持久化，重试**必须复用同一值**（SEM 幂等受理；换键 = 幂等冲突）；
//! - 提交受理（202）后置 `executor_kind='sem'`——**ai-pm 自有通道据此排除**：
//!   派发步候选要求 `executor_kind IS NULL`（不重派已受理 Run），无人值守
//!   worker 的 claim 扫描路径同样排除（不抢占）；MCP 工具层（`pm_claim_task`，
//!   D29-1 / DEV-TASK-163）对 SEM Run **放行 harness 认领**——签发真租约，
//!   六步闭环 claim→progress→submit 在平台账面成立；
//! - 门禁与 claim_core 同款（依赖 / Product / claimability），deny 走同一条
//!   退避回队路径，不判失败；候选发现不加锁，提交前在 `project → run → task`
//!   统一锁序内复核（§5.2 规则 1）。
//!
//! **PLATFORM-001 0.3 迁移（DEV-TASK-154 WP-A；D27-2/3/4/5/10）**：
//! - `prompt_body` = 固定非业务占位文本（§3.2 / D27-4；title/description
//!   不再进入派发路径——查询列已移除，TB-007 业务内容零进命令字段）；
//! - `harness_profile` = 映射配置值（D27-5，缺省 `opencode`，见
//!   [`super::sem_credential`]）；
//! - 新增 `bootstrap`（`bootstrap_reference` = execution_id、
//!   `instruction_profile` = `opencode-cli-bootstrap-v1`、`launch_metadata` =
//!   `{}`）与 `credential`（harness 设备凭据，D27-10）**成对**填充；
//! - 凭据签发失败 → 整个派发跳过（fail-closed，同 env 缺失先例），绝不发
//!   无凭据 bootstrap 派发；
//! - **歧义结局 reconcile（C-1 / §1A-4 / §3）**：凭据每轮轮换（hash-only 明文
//!   不可复现）使同键重试的 canonical payload 必然变化 → SEM 对同键不同载荷
//!   确定性 409。409 不可盲目重试——以 execution_id 读回对账：快照在场 =
//!   此前已被受理（响应丢失的歧义结局）→ 按 ⑦ 落账交 sync_round 驱动；仅
//!   GET 404（SEM 从未受理）才允许下一轮轮换凭据重提；GET 其他失败 → 本轮
//!   跳过、下一轮重试 reconcile。
//!
//! 装配方（worker）负责 port 与载荷配置的有无：任一 SEM/凭据配置缺失 →
//! 不调用本模块（fail-closed，派发步直接跳过）。

use std::collections::BTreeMap;

use super::*;

/// 单轮派发的 Run 数上限（其余由下一轮 worker tick 兜底，避免长事务）。
const DISPATCH_BATCH_LIMIT: i64 = 16;

/// 提交 prompt 的 content type（SEM 按 opaque bytes 传输，不解释内容）。
const PROMPT_CONTENT_TYPE: &str = "text/plain; charset=utf-8";

/// prompt 固定非业务占位文本（PLATFORM-001 0.3 §3.2 / D27-4 迁移定稿）。
/// 任务上下文只经 idevance MCP 按 bootstrap_reference 自取；title/
/// description 等业务内容废弃出派发路径（TB-007）。
const PROMPT_PLACEHOLDER_BODY: &str = "Task context is delivered via the idevance MCP. Use your bootstrap reference to retrieve task context and instructions.";

/// bootstrap 引导指令模板 v1 词表单值（D27-3）——常量定义在
/// [`super::sem_credential`]（协议 crate 常量的本地锚）。
use super::sem_credential::INSTRUCTION_PROFILE_V1;
use crate::sem_execution::{SemExecutionRead, SemPortError};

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
    payload: &SemDispatchPayloadConfig,
) -> Result<usize, RunDispatchError> {
    let candidates: Vec<(Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT r.id, r.project_id, r.task_id, r.tenant_id \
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
    for (run_id, project_id, task_id, tenant_id) in candidates {
        if prepare_and_submit(
            pool, port, cfg, payload, run_id, project_id, task_id, tenant_id,
        )
        .await?
        {
            submitted += 1;
        }
    }
    Ok(submitted)
}

/// 单 Run 的「锁定复核 → 门禁 → 持久化幂等键 → 凭据签发 → 提交 → 受理落账」。
/// 返回是否受理成功（门禁跳过 / 凭据签发失败 / 提交失败均为 `false`）。
#[allow(clippy::too_many_arguments)] // 0.3 迁移显式参数面：四 id（run/project/task/tenant）
                                     // + port/cfg/载荷配置各司其职；收拢 struct 反增间接层
                                     // （pm_write::lock_revision_row 同款先例）
async fn prepare_and_submit(
    pool: &PgPool,
    port: &dyn crate::sem_execution::SemExecutionPort,
    cfg: &RunDispatchConfig,
    payload: &SemDispatchPayloadConfig,
    run_id: Uuid,
    project_id: Uuid,
    task_id: Uuid,
    tenant_id: Uuid,
) -> Result<bool, RunDispatchError> {
    let request_id = {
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
        // 0.3 §3.2 迁移：title/description 不再读取（业务内容零进派发路径）；
        // 元组收窄至三元（C-2 期 type_complexity allow 随五元 legacy 投影删除）。
        let task: Option<(String, bool, Option<String>)> = sqlx::query_as(
            "SELECT status, retry_exhausted, task_type \
                   FROM delivery.task WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(task_id)
        .bind(project_id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((task_status, retry_exhausted, task_type)) = task else {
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
        request_id
    };

    // ⑤.5 载荷装配（0.3 §3.1 / D27-2/3/4/5/10）：prompt 占位文本 + profile 映射值
    // + bootstrap（execution_id 同值 / v1 模板词表 / 空 launch_metadata）+ credential
    // （harness 设备凭据）。凭据签发失败 → fail-closed 跳过整个派发（同 env 缺失
    // 先例），绝不发无凭据 bootstrap 派发；`request_id` 已持久化，下一轮同键重试。
    // （C-2 期的 prompt 业务拼装——含 push('\n') clippy 修——随 D27-4 整体废弃，
    // 占位文本在 ⑥ 请求构造处使用。）
    let bootstrap = crate::sem_execution::SemExecutionBootstrap {
        bootstrap_reference: run_id.to_string(), // D27-2：v1 = execution_id 同值
        instruction_profile: INSTRUCTION_PROFILE_V1.to_string(), // D27-3
        launch_metadata: BTreeMap::new(),        // 0.3 §3.1 字面：空对象 {}
    };
    let issued = match super::sem_credential::issue_execution_credential(
        pool,
        tenant_id,
        run_id,
        &payload.credential,
        &payload.harness_profile,
    )
    .await
    {
        Ok(issued) => issued,
        Err(error) => {
            // 成对纪律：无凭据不发派发。日志只带原因，零明文（TB-013）。
            tracing::warn!(
                run = %run_id,
                error = %error,
                "harness credential issuance failed; dispatch skipped (fail-closed; retry next round with the same request_id)"
            );
            return Ok(false);
        }
    };
    let credential = crate::sem_execution::SemExecutionCredential {
        kind: crate::sem_execution::CREDENTIAL_KIND_CPK_API_KEY.to_string(),
        value: issued.plaintext,
        key_id: payload.credential.key_id.clone(),
        mcp_registration: crate::sem_execution::SemExecutionMcpRegistration {
            server_name: payload.credential.mcp_server_name.clone(),
            url: payload.credential.mcp_url.clone(),
            header_name: payload.credential.mcp_header_name.clone(),
            transport: payload.credential.mcp_transport.clone(),
        },
    };

    // ⑥ 提交（事务外：网络调用）。SEM execution 标识 = task_run 主键。
    let request = crate::sem_execution::SemExecutionRequest {
        execution_id: run_id,
        request_id,
        prompt_content_type: PROMPT_CONTENT_TYPE.to_string(),
        prompt_body: PROMPT_PLACEHOLDER_BODY.to_string(),
        harness_profile: payload.harness_profile.clone(),
        runner_capabilities: Vec::new(),
        supervision_mode: SUPERVISION_MODE.to_string(),
        correlation_id: Some(task_id),
        bootstrap: Some(bootstrap),
        credential: Some(credential),
    };
    // ⑥.5 歧义结局纪律（PLATFORM-001 0.3 §3「Timeout/lost response is an unknown
    // outcome. AI-PM reconciles or retries with the same key」/ §1A-4）：凭据每轮
    // 轮换（明文 hash-only 不可复现）使同键重试的 canonical payload 必然变化——
    // SEM 对「同键不同载荷」确定性 409（幂等哈希覆盖含凭据全量载荷，WP-B 评审
    // §9 观察 1）。因此 409 不可盲目重试：以 execution_id 读回对账（reconcile）——
    // 快照在场 = 此前提交已被 SEM 持久受理（响应丢失/超时的歧义结局）→ 按 ⑦ 同款
    // 落账，交 sync_round 驱动；**仅 GET 404（SEM 从未受理）才允许下一轮轮换凭据
    // 重提**；GET 其他失败 → 本轮跳过，下一轮重试 reconcile，不做轮换决断。
    let (acceptance, reconciled) = match port.submit_execution(request).await {
        Ok(acceptance) => (acceptance, false),
        Err(SemPortError::IdempotencyConflict) => match port.get_execution(run_id, None).await {
            Ok(SemExecutionRead::Modified { snapshot, .. }) => {
                tracing::info!(
                    run = %run_id,
                    request_id = %request_id,
                    "SEM 409 with rotated credential: execution already accepted (ambiguous outcome); reconciling acceptance locally"
                );
                (
                    crate::sem_execution::SemExecutionAcceptance {
                        execution_id: run_id,
                        accepted_at: snapshot.observed_at.clone(),
                    },
                    true,
                )
            }
            Ok(SemExecutionRead::NotModified { etag }) => {
                // 防御分支：无条件读（condition=None）经 adapter 不会产生 304；
                // 若出现，资源在场即视为已受理（时刻未知，审计如实留空）。
                tracing::info!(
                    run = %run_id,
                    request_id = %request_id,
                    etag = %etag,
                    "SEM 409 + conditional read unchanged: execution exists; reconciling acceptance locally"
                );
                (
                    crate::sem_execution::SemExecutionAcceptance {
                        execution_id: run_id,
                        accepted_at: String::new(),
                    },
                    true,
                )
            }
            Err(SemPortError::NotFound) => {
                tracing::info!(
                    run = %run_id,
                    request_id = %request_id,
                    "SEM 409 but execution unknown to SEM (never accepted); rotating credential and resubmitting next round"
                );
                return Ok(false);
            }
            Err(error) => {
                tracing::warn!(
                    run = %run_id,
                    request_id = %request_id,
                    error = %error,
                    "SEM 409 reconcile read failed; skipping round (no rotation decision without reconcile)"
                );
                return Ok(false);
            }
        },
        Err(error) => {
            // 其余失败（传输/拒绝等）：幂等键已持久化，下一轮对同一 Run 复用同一
            // request_id 重试；若此前已被受理，将在 409 reconcile 路径闭环。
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
                "reconciled": reconciled,
                "harness_device_id": issued.device_id,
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
