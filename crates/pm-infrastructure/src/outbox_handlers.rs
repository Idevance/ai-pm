//! Outbox 事件的生产 handler（spec §20.5 / §20.6）。
//!
//! 首版只注册一个有真实落点的事件：`TaskReady` → 为本任务创建一条
//! `delivery.task_run(status='queued')`，即「等待调度」的最小真实形态。
//! `queued` 只表示待执行，**不**把任务标记为 Running——执行器在 Slice D 领取。
//!
//! D-2=A 调度决策（V2.0-E ③，迁移 0059）：ready 且未指派的任务先按其
//! `ai_role_version_id` 自动解析承接人（`ai_roles::resolve_role_assignee`）——
//! 命中则同事务写 `task.assignee_id` 并照常建 Run；落空（role 未启用 / 项目无
//! 合格 dev_agent / 角色无执行体）则同事务写 `delivery.task_waiting
//! (reason='no_executor_available')` 活跃等待行并跳过建 Run。**等待恢复语义：
//! 无合格执行者 ≠ 失败**——活跃等待行让 claimability 门③（task_waiting）持续
//! deny；恢复 = 后续 enable 角色 / 新增合格成员后重新触发 TaskReady，或人工介入；
//! **V1 不做自动重试器**（审计 payload `auto_retry: "none_v1"` 同步留痕）。
//!
//! 幂等与并发：在**同一事务**里先对 `delivery.task` 行加锁（`FOR UPDATE`），再
//! 依次校验状态、执行资格与是否已有有效 Run，最后建 Run 并递增计数。行锁把同一
//! 任务的并发消费串行化；「已有 queued/running Run 则跳过」让至少一次投递下的重复
//! 消费坍缩为一次创建；任务已不在可调度态（过期事件）则确认消费但不产生副作用。

use std::sync::Arc;

use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::notification_bridge::{NotificationBridge, NotifyOutcome};
use crate::outbox::ClaimedOutboxEvent;
use crate::outbox_worker::{OutboxHandler, OutboxWorker};

/// `TaskReady` 的消费 handler：为可调度的任务创建一条待执行 Run。
///
/// DEV-TASK-140 纵深防御（V0.15 §2.2）：unbound Product-owned Task 不得获得
/// Run——本 handler 以 `(id, project_id)` 复合寻址取行（`event.project_id` 来自
/// Project 域事件），NULL-project 行不命中 → 视同过期事件确认消费；结构上
/// unbound 任务不可能产生 TaskReady 事件（draft→ready 的全部入口拒绝）。
pub struct TaskReadyHandler {
    pool: PgPool,
}

impl TaskReadyHandler {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn task_id_of(event: &ClaimedOutboxEvent) -> Option<Uuid> {
    event
        .payload
        .get("task_id")
        .and_then(|value| value.as_str())
        .and_then(|text| Uuid::parse_str(text).ok())
        .or_else(|| Uuid::parse_str(&event.aggregate_id).ok())
}

#[async_trait::async_trait]
impl OutboxHandler for TaskReadyHandler {
    async fn handle(&self, event: &ClaimedOutboxEvent) -> Result<(), String> {
        let task_id = task_id_of(event)
            .ok_or_else(|| "TaskReady payload is missing a task_id".to_string())?;
        let mut tx = self.pool.begin().await.map_err(|e| e.to_string())?;

        // I1-A 归档守卫 + I1-B 锁序：**先锁 Project 行**再锁 Task——
        // 创建与关闭在同一把行锁上串行（I1-012/I1-013）：
        //   创建先拿锁 → 归档随后看到该 Run 并按 queued 条件取消；
        //   归档先拿锁 → 创建随后看到 archived 并合法跳过（不建 Run）。
        match pm_application::project_gate::lock_project_activity_tx(&mut tx, event.project_id)
            .await
        {
            Ok(pm_application::project_gate::ProjectActivity::Closed) => {
                tx.commit().await.map_err(|e| e.to_string())?;
                tracing::info!(%task_id, "TaskReady consumed: project archived, run suppressed");
                return Ok(());
            }
            Ok(pm_application::project_gate::ProjectActivity::Active) => {}
            Err(err) => return Err(err.to_string()),
        }

        let row = sqlx::query(
            "SELECT status, assignee_id, ai_role_version_id, tenant_id FROM delivery.task \
             WHERE id = $1 AND project_id = $2 FOR UPDATE",
        )
        .bind(task_id)
        .bind(event.project_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        let (status, assignee_id, ai_role_version_id, tenant_id) = match row {
            Some(row) => (
                row.get::<String, _>("status"),
                row.get::<Option<Uuid>, _>("assignee_id"),
                row.get::<Option<Uuid>, _>("ai_role_version_id"),
                row.get::<Uuid, _>("tenant_id"),
            ),
            // 任务已不存在：过期事件，确认消费。
            None => {
                tx.commit().await.map_err(|e| e.to_string())?;
                return Ok(());
            }
        };

        // 执行资格：只有仍处于可调度态（ready）的任务才建 Run。状态已变化
        // （过期事件）则确认消费但不产生副作用（留痕，不静默）。
        if status != "ready" {
            tracing::info!(%task_id, reason = "task_not_ready", "TaskReady consumed without scheduling");
            tx.commit().await.map_err(|e| e.to_string())?;
            return Ok(());
        }

        // D-2=A 调度决策：未指派任务先按 Role 版本自动解析承接人（此处已持
        // task 行锁，UPDATE assignee 安全）。两种落空都不产生 Run、不进死信：
        //   · 无 Role 锚（ai_role_version_id 为空）→ 维持现状跳过（no_assignee）；
        //   · 解析落空 → 写 no_executor_available 活跃等待行 + skip 审计。
        // （解析结果只落 task.assignee_id；建 Run 流程本身不消费 assignee。）
        let _resolved_assignee = match (assignee_id, ai_role_version_id) {
            (Some(id), _) => Some(id),
            (None, Some(version_id)) => {
                let resolved = pm_application::ai_roles::resolve_role_assignee(
                    &mut *tx,
                    tenant_id,
                    event.project_id,
                    version_id,
                )
                .await
                .map_err(|e| e.to_string())?;
                match resolved {
                    Some(principal_id) => {
                        sqlx::query(
                            "UPDATE delivery.task \
                                SET assignee_id = $1, updated_at = now() \
                              WHERE id = $2",
                        )
                        .bind(principal_id)
                        .bind(task_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                        // 留痕（与写 assignee 同事务；任何回滚随之消失）。
                        sqlx::query(
                            "INSERT INTO governance.audit_log \
                             (project_id, actor_id, actor_identity_id, actor_client, actor_auth_mode, claimed_device_id, \
                              action, target_type, target_id, after_data, source_kind, tenant_id) \
                             SELECT $1, $2, NULL, NULL, NULL, NULL, \
                                    'task_ready_assignee_resolved', 'task', $3, $4, 'run_dispatch', $5 \
                             WHERE NOT EXISTS ( \
                                 SELECT 1 FROM governance.audit_log \
                                  WHERE target_id = $3 AND action = 'task_ready_assignee_resolved' \
                                    AND project_id = $1)",
                        )
                        .bind(event.project_id)
                        .bind(pm_application::run_dispatch::DISPATCH_SERVICE_PRINCIPAL)
                        .bind(task_id)
                        .bind(serde_json::json!({
                            "ai_role_version_id": version_id,
                            "resolved_assignee": principal_id,
                        }))
                        .bind(tenant_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                        tracing::info!(%task_id, %principal_id, "TaskReady auto-resolved assignee from ai role");
                        Some(principal_id)
                    }
                    None => {
                        // 无合格执行者 ≠ 失败：写活跃等待行（uq_task_waiting_active
                        // 冲突 = 已有等待行，ON CONFLICT DO NOTHING 幂等收敛），
                        // 跳过建 Run。恢复由后续 enable 角色 / 新增成员后重新触发
                        // TaskReady 或人工介入——V1 无自动重试器。
                        sqlx::query(
                            "INSERT INTO delivery.task_waiting \
                               (project_id, task_id, reason, questions, tenant_id) \
                             VALUES ($1, $2, 'no_executor_available', $3, $4) \
                             ON CONFLICT DO NOTHING",
                        )
                        .bind(event.project_id)
                        .bind(task_id)
                        .bind(serde_json::json!([{
                            "reason": "no_executor_available",
                            "note": "等待恢复条件：enable 对应 AI Role 或为项目新增合格 dev_agent 成员后重新触发 TaskReady；或人工指派。V1 无自动重试器。",
                        }]))
                        .bind(tenant_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                        // skip 留痕（幂等锚点：project_id + action + target_id）。
                        sqlx::query(
                            "INSERT INTO governance.audit_log \
                             (project_id, actor_id, actor_identity_id, actor_client, actor_auth_mode, claimed_device_id, \
                              action, target_type, target_id, after_data, source_kind, tenant_id) \
                             SELECT $1, $2, NULL, NULL, NULL, NULL, \
                                    'task_ready_skipped', 'task', $3, $4, 'run_dispatch', $5 \
                             WHERE NOT EXISTS ( \
                                 SELECT 1 FROM governance.audit_log \
                                  WHERE target_id = $3 AND action = 'task_ready_skipped' \
                                    AND project_id = $1)",
                        )
                        .bind(event.project_id)
                        .bind(pm_application::run_dispatch::DISPATCH_SERVICE_PRINCIPAL)
                        .bind(task_id)
                        .bind(serde_json::json!({
                            "reason": "no_executor_available",
                            "ai_role_version_id": version_id,
                            "recovery": "enable role / add qualified dev_agent member, then re-emit TaskReady (or assign manually)",
                            "auto_retry": "none_v1",
                        }))
                        .bind(tenant_id)
                        .execute(&mut *tx)
                        .await
                        .map_err(|e| e.to_string())?;
                        tracing::info!(
                            %task_id,
                            reason = "no_executor_available",
                            "TaskReady consumed without scheduling: no qualified executor, waiting recorded"
                        );
                        tx.commit().await.map_err(|e| e.to_string())?;
                        return Ok(());
                    }
                }
            }
            // 无 Role 锚的未指派任务：维持 D-2 前现状（no_assignee 跳过）。
            (None, None) => {
                tracing::info!(%task_id, reason = "no_assignee", "TaskReady consumed without scheduling");
                tx.commit().await.map_err(|e| e.to_string())?;
                return Ok(());
            }
        };

        // 任务级幂等（L0）：已有活跃 Run 则不再新建。三处口径必须一致：
        // 状态集合复用 run_dispatch 的单一真源（ACTIVE_RUN_STATUSES_SQL），
        // 且**必须带 `run_kind = 'delivery'` 谓词**——收窄后的 uq_task_run_active
        // 只约束 delivery，若计数不带谓词，活跃 review run 会挡住 delivery run。
        let active: i64 = sqlx::query_scalar(&format!(
            "SELECT count(*) FROM delivery.task_run \
             WHERE task_id = $1 AND {} AND status IN ({})",
            pm_application::run_dispatch::DELIVERY_RUN_KIND_SQL,
            pm_application::run_dispatch::ACTIVE_RUN_STATUSES_SQL
        ))
        .bind(task_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        if active > 0 {
            tracing::info!(%task_id, reason = "active_run_exists", "TaskReady consumed: active run exists");
            tx.commit().await.map_err(|e| e.to_string())?;
            return Ok(());
        }

        // L1 事件级幂等 + B3-6 共享封装：把创建它的事件 id 绑定进 Run（此处已持有
        // task 行锁，满足 B2 的 INSERT 顺序要求）。
        match pm_application::run_dispatch::insert_task_run(
            &mut tx,
            event.project_id,
            task_id,
            Some(event.id),
        )
        .await
        {
            Ok(_) => {}
            // L2 冲突降级：uq_task_run_source_event（同一事件已建 Run，如旧事件 replay
            // 而旧 Run 已终态）或 uq_task_run_active（并发先到者已建）冲突 → 幂等成功
            // 确认消费，**不进死信**。冲突时整个事务回滚，计数不会半更新。
            Err(sqlx::Error::Database(db)) if db.code().as_deref() == Some("23505") => {
                tracing::info!(
                    %task_id,
                    event_id = %event.id,
                    "TaskReady consumed: idempotent conflict, run already exists"
                );
                tx.rollback().await.map_err(|e| e.to_string())?;
                return Ok(());
            }
            Err(e) => return Err(e.to_string()),
        }

        tx.commit().await.map_err(|e| e.to_string())?;
        Ok(())
    }
}

/// `DeliverySubmitted` 的消费 handler（D5 拍①）：推进 `submitted→reviewing` 并为
/// 本次交付创建一条 queued review run。
///
/// 幂等由 D5 应用层判据承担（存在锚定 `(task_id, input_manifest_hash)` 的任意
/// review run → 幂等返回），因此重复消费坍缩为一次创建；`23505`（并发先到者已建，
/// `uq_task_review_active` / 锚定冲突）同样降级为幂等成功，**不进死信**。
pub struct DeliverySubmittedHandler {
    pool: PgPool,
}

impl DeliverySubmittedHandler {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait::async_trait]
impl OutboxHandler for DeliverySubmittedHandler {
    async fn handle(&self, event: &ClaimedOutboxEvent) -> Result<(), String> {
        let task_id = task_id_of(event)
            .ok_or_else(|| "DeliverySubmitted payload is missing a task_id".to_string())?;
        match pm_application::review::enqueue_review(&self.pool, event.project_id, task_id).await {
            Ok(outcome) => {
                tracing::info!(%task_id, ?outcome, "DeliverySubmitted consumed");
                Ok(())
            }
            Err(pm_application::review::ReviewError::Db(sqlx::Error::Database(db)))
                if db.code().as_deref() == Some("23505") =>
            {
                tracing::info!(
                    %task_id,
                    "DeliverySubmitted consumed: idempotent conflict, review run already exists"
                );
                Ok(())
            }
            Err(error) => Err(error.to_string()),
        }
    }
}

/// `RunCompleted` 的消费 handler（**记录型**事实通知，T-061 §5.6）。
///
/// 语义：记录「某次 Run 已经结束」这一不可逆业务事实——写一条
/// `governance.audit_log` + 一条 `integration.notification`。
/// **不改 Run 状态、不触发 D5 失败判定、不重新调度 Task**（状态推进权归 D5
/// 失败判定作业，本 handler 不与之争夺）。
///
/// 并发幂等（P0-2）：Outbox 是至少一次投递——租约过期、重复投递会让两个
/// Worker 同时处理同一事件。裸 `WHERE NOT EXISTS` 有「检查—插入」竞态窗口
/// （A、B 同查不存在 → 同插 → 双份），因此用**事务级 advisory lock**（键 =
/// run_id）串行化整个「检查 + 写入」过程。审计与通知**同一事务**原子提交：
/// 任一失败则两项一起回滚，事件不标记 delivered。
pub struct RunCompletedHandler {
    pool: PgPool,
    /// DEV-TASK-188：事件投递桥（`None` = 未配置 / 降级跳过，行为退化为仅记录）。
    /// 桥接在**业务事实事务提交之后**调用，失败返回 `Err` 让 outbox 重试整个
    /// handler（幂等：审计/通知锚点不重复，桥接以 `pm:notification:{id}` 幂等）。
    bridge: Option<Arc<NotificationBridge>>,
}

impl RunCompletedHandler {
    pub fn new(pool: PgPool) -> Self {
        Self { pool, bridge: None }
    }

    /// 装配投递桥（`None` 等价于不装配，用于显式降级 / 测试）。
    pub fn with_bridge(mut self, bridge: Option<Arc<NotificationBridge>>) -> Self {
        self.bridge = bridge;
        self
    }
}

/// 从载荷取 run_id（与生产端同构：payload.run_id 优先，回退 aggregate_id）。
fn run_id_of(event: &ClaimedOutboxEvent) -> Option<Uuid> {
    event
        .payload
        .get("run_id")
        .and_then(|value| value.as_str())
        .and_then(|text| Uuid::parse_str(text).ok())
        .or_else(|| Uuid::parse_str(&event.aggregate_id).ok())
}

#[async_trait::async_trait]
impl OutboxHandler for RunCompletedHandler {
    async fn handle(&self, event: &ClaimedOutboxEvent) -> Result<(), String> {
        let run_id = run_id_of(event)
            .ok_or_else(|| "RunCompleted payload is missing a run_id".to_string())?;
        let mut tx = self.pool.begin().await.map_err(|e| e.to_string())?;

        // ① 事务级 advisory lock：键 = run_id。事务结束自动释放，无需手工归还；
        //    后到的并发 Worker 在此排队，因此「检查 + 写入」窗口被串行化。
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1::text, 0))")
            .bind(run_id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(|e| e.to_string())?;

        // ② 审计事实（幂等锚点：project_id + action + target_id = run_id）。
        //    `governance.audit_log` 无唯一约束 → 靠锁内的条件 INSERT 保证唯一。
        //    T-088：平台动作，真人三列 NULL；`claimed_device_id` 与 Run 领取时落下的
        //    `task_run.executor_id` **同源同值**（设备归因在 claim 时已校验）。
        sqlx::query(
            "INSERT INTO governance.audit_log \
             (project_id, actor_id, actor_identity_id, actor_client, actor_auth_mode, claimed_device_id, \
              action, target_type, target_id, after_data, source_kind, tenant_id) \
             SELECT $1, $2, NULL, NULL, NULL, \
                    (SELECT r.executor_id FROM delivery.task_run r \
                      WHERE r.id = $3 AND EXISTS (SELECT 1 FROM devenv.device d WHERE d.id = r.executor_id)), \
                    'run_completed_event', 'task_run', $3, $4, 'run_dispatch', \
                    (SELECT tenant_id FROM core.project WHERE id = $1) \
             WHERE NOT EXISTS ( \
                 SELECT 1 FROM governance.audit_log \
                  WHERE target_id = $3 AND action = 'run_completed_event' AND project_id = $1)",
        )
        .bind(event.project_id)
        .bind(pm_application::run_dispatch::DISPATCH_SERVICE_PRINCIPAL)
        .bind(run_id)
        .bind(event.payload.clone())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        // ③ 执行完成通知（幂等锚点：project_id + kind + payload->>'run_id'）。
        //    `source_proposal_id` 是 UUID UNIQUE 且此处必须为 NULL（`notify` 现有
        //    实现同样是 NULL）——本通知不来自任何提案。
        sqlx::query(
            "INSERT INTO integration.notification \
             (project_id, source_proposal_id, kind, payload, tenant_id) \
             SELECT $1, NULL, 'run_completed', $2, \
                    (SELECT tenant_id FROM core.project WHERE id = $1) \
             WHERE NOT EXISTS ( \
                 SELECT 1 FROM integration.notification \
                  WHERE project_id = $1 AND kind = 'run_completed' \
                    AND payload->>'run_id' = $3)",
        )
        .bind(event.project_id)
        .bind(event.payload.clone())
        .bind(run_id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        // ③b 取通知行 id（幂等键 `pm:notification:{id}` 的锚点）。重复消费时
        //     已存在同一行（同 project + kind + run_id），拿到的是同一个 id。
        let notification_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM integration.notification \
              WHERE project_id = $1 AND kind = 'run_completed' \
                AND payload->>'run_id' = $2 \
              ORDER BY created_at, id LIMIT 1",
        )
        .bind(event.project_id)
        .bind(run_id.to_string())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;

        // ④ 审计与通知同事务提交：不可能出现「审计成功、通知失败、却 delivered」。
        tx.commit().await.map_err(|e| e.to_string())?;
        tracing::info!(%run_id, %notification_id, "RunCompleted consumed: audit + notification recorded");

        // ⑤ 业务事实已落库后桥接到 notification-service（DEV-TASK-188）。
        //    在事务外调用：不持锁做 HTTP；失败回 Err 由 outbox 退避重试（重入
        //    本 handler 时 ①~④ 幂等、桥接 dedupe_key 不变）。未装配 / 桥接降级
        //    （租户未映射 / 无收件人）不阻塞事件确认。
        if let Some(bridge) = &self.bridge {
            let status = event.payload.get("status").and_then(|value| value.as_str());
            match bridge
                .notify_run_completed(
                    &self.pool,
                    event.project_id,
                    notification_id,
                    run_id,
                    status,
                )
                .await
            {
                Ok(NotifyOutcome::Delivered {
                    announcement_id,
                    created,
                    recipient_count,
                }) => {
                    tracing::info!(
                        %run_id,
                        %notification_id,
                        announcement_id,
                        created,
                        recipient_count,
                        "RunCompleted notified via notification-service"
                    );
                }
                Ok(NotifyOutcome::Skipped(reason)) => {
                    tracing::warn!(
                        %run_id,
                        %notification_id,
                        %reason,
                        "RunCompleted notification bridge skipped"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        %run_id,
                        %notification_id,
                        error = %error,
                        "RunCompleted notification bridge failed; leaving event for outbox retry"
                    );
                    return Err(format!("notification bridge failed: {error}"));
                }
            }
        }
        Ok(())
    }
}

/// **唯一的生产 Handler 装配入口**（T-061 §6.2.1）。
///
/// `pm-worker` 与 `ai-pm-worker` 共享同一张 outbox 表——任一实例抢到的事件都
/// 必须能被正确消费。零 Handler 空壳参与共享队列领取，会把另一 Worker **可正常
/// 处理**的事件经重试误判为死信（**假死信**，非业务失败）。
///
/// 两个 Worker 的运行配置、进程职责与生命周期各自独立；**统一的是 Handler
/// 注册能力**。装配集合必须覆盖 `EventCatalog` 中 `has_handler = true` 的全集
/// ——由 `OutboxWorker::assert_catalog_consistent` 在启动时校验。
///
/// 并发边界：「集合一致」不等于「并发安全」——原子领取（`SKIP LOCKED` + 租约）
/// 与各 Handler 的幂等锚点另行保证（`RunCompletedHandler` 见其 advisory lock）。
/// **Docproc 事件落地 Handler**（0016/TD-02 §4）。
///
/// Document Processing 的完成/失败事件是 Team 级（project_id 可空）审计
/// 与通知契约：本 handler 承担送达语义（标记 delivered），消费面（跨服务
/// 订阅、通知落表）P1 按需扩展——此处只做结构化日志，不假装业务写入。
pub struct DocprocSettleHandler;

#[async_trait::async_trait]
impl OutboxHandler for DocprocSettleHandler {
    async fn handle(&self, event: &ClaimedOutboxEvent) -> Result<(), String> {
        tracing::info!(
            event_type = %event.event_type,
            job = %event.aggregate_id,
            status = event.payload.get("status").and_then(|v| v.as_str()).unwrap_or("?"),
            "Docproc event settled"
        );
        Ok(())
    }
}

/// 统一装配入口：按环境变量构造通知桥（`NOTIFICATION_SERVICE_URL` /
/// `SERVICE_BOOTSTRAP_FILE` / `AI_PM_TOKEN_SERVICE_URL`；缺配置 ⇒ 降级跳过，
/// 仅 warn 不阻塞 outbox）。
pub fn register_all_handlers(worker: OutboxWorker, pool: &PgPool) -> OutboxWorker {
    register_all_handlers_with_bridge(worker, pool, NotificationBridge::from_env())
}

/// 同 [`register_all_handlers`]，但由调用方显式注入通知桥（测试 / 定制装配）。
pub fn register_all_handlers_with_bridge(
    worker: OutboxWorker,
    pool: &PgPool,
    notification_bridge: Option<Arc<NotificationBridge>>,
) -> OutboxWorker {
    worker
        .with_handler("TaskReady", Arc::new(TaskReadyHandler::new(pool.clone())))
        .with_handler(
            "DeliverySubmitted",
            Arc::new(DeliverySubmittedHandler::new(pool.clone())),
        )
        .with_handler(
            "RunCompleted",
            Arc::new(RunCompletedHandler::new(pool.clone()).with_bridge(notification_bridge)),
        )
        .with_handler("DocprocJobCompleted", Arc::new(DocprocSettleHandler))
        .with_handler("DocprocJobFailed", Arc::new(DocprocSettleHandler))
}
