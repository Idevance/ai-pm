//! Goal-chat durable Execution 的领取/租约/终态机制（S2）。
//!
//! 依据：实现准备设计 V0.2 §5（G-4）+ S0 物理契约 V0.3 §5。
//!
//! - **锁序不可反向**：任何事务先锁 GoalChat 行，再锁 Execution 行（V0.2 §5.2）。
//! - **claim**：无锁候选预扫描（不构成领取），逐候选独立事务：GoalChat FOR UPDATE →
//!   确认 Active → Execution FOR UPDATE SKIP LOCKED → 复验（状态/租约/DB 时钟）→
//!   running + claim_generation+1 + 新 token hash + attempt_count+1。明文 token 只在
//!   领取返回值出现，不落库/日志（S0 §5）。
//! - **fencing**：每个 worker 写入都以 `status='running' AND claim_generation=… AND
//!   lease_token_hash=… AND lease_expires_at > now()` 为条件；时间判断一律用数据库
//!   时钟。generation 与随机 token 双重校验（V0.2 §5.2）。
//! - **Alpha 承诺**：at-most-one persisted final team reply（不承诺 exactly-once
//!   provider 调用）；Completed 与最终回复同事务提交（V0.2 §3.5/§5.3）。
//! - lease/heartbeat 候选值：lease 300s、fenced heartbeat 60s（S0 §5，对齐现有
//!   Run dispatch 默认；provider timeout 读取与续租证明在 S3 编排接入时复核）。
//!
//! 不在本模块：Goal-chat 生命周期事务（complete/cancel 属 S5，经
//! [`terminalize_for_goal_chat`] 复用本模块的终态语义）；模型调用与 Context
//! Manifest 业务组装（S3 编排；本模块只提供受 fence 保护的 manifest 追加）。

use super::orchestration::EXECUTION_DEADLINE_SECS;
use super::{GoalChatError, MessageView};
use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

/// 租约时长（秒，DB 时钟）。
pub const LEASE_SECS: i64 = 300;
/// fenced heartbeat 周期（秒；显著小于 lease）。
pub const HEARTBEAT_SECS: i64 = 60;
/// 可重试失败的退避上限（秒；S0 §5 候选值）。
pub const BACKOFF_CAP_SECS: i64 = 300;
/// 执行级尝试预算（T0-2 / P0-3）：超过后不再签发新租约，就地终态化
/// `attempt_budget_exhausted`。旧注释称「运行时预算由 Worker 配置裁决」，
/// 但 Worker 从未实现该上限——现以本常量收口（DEV-TASK-168 设计 §7.2）。
pub(crate) const MAX_EXECUTION_ATTEMPTS: i32 = 5;

/// 领取/续租/终态写入的 fencing 失败（零行更新：调用方必须停止一切 DB 写入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FencingError {
    /// claim/token/lease/状态不匹配——旧 Worker 从此不得再写库。
    #[error("stale claim: fencing identity did not match")]
    StaleClaim,
    /// Goal-chat 已进入终态——本执行已被生命周期事务取代，回复不得再写入。
    #[error("goal-chat is no longer active; execution superseded")]
    Superseded,
    #[error("database error")]
    Db,
}

impl From<sqlx::Error> for FencingError {
    fn from(_: sqlx::Error) -> Self {
        FencingError::Db
    }
}

impl From<FencingError> for GoalChatError {
    fn from(e: FencingError) -> Self {
        match e {
            FencingError::StaleClaim => GoalChatError::Conflict("goal_chat_conflict"),
            FencingError::Superseded => GoalChatError::Conflict("goal_chat_not_active"),
            FencingError::Db => GoalChatError::Conflict("goal_chat_conflict"),
        }
    }
}

/// 一次成功领取。
#[derive(Debug, Clone)]
pub struct ClaimedExecution {
    pub tenant_id: Uuid,
    pub goal_chat_id: Uuid,
    pub execution_id: Uuid,
    pub claim_generation: i64,
    /// 明文租约 token（64 hex）；仅存在于本返回值，不落库/日志。
    pub lease_token: String,
    pub lease_expires_at: DateTime<Utc>,
    /// Discussion that owns the source Message.
    pub source_discussion_kind: String,
    pub source_discussion_id: Uuid,
    /// Nil for GoalDiscussion; populated for SubjectDiscussion.
    pub source_subject_id: Uuid,
    pub source_message_id: Uuid,
    pub attempt_count: i32,
    /// claim 事务内锁行读取（T3 TOCTOU 收敛：worker 路由用此值）。
    pub collaboration_mode: String,
}

/// 32 字节随机 → 小写 hex（与 run_context::generate_lease_token 同管线，
/// 独立实现以免绑定其错误类型）。
pub(crate) fn generate_token() -> Result<String, FencingError> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| FencingError::Db)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// SHA-256(明文 token) 的 32 字节原值（库内 `lease_token_hash bytea`）。
pub(crate) fn hash_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

/// 无锁候选预扫描：queued（到期）或 lease 过期 running，稳定顺序限量。
/// 预扫描结果**不构成领取**（V0.2 §5.2）。
async fn scan_claimable(pool: &PgPool, limit: i64) -> Result<Vec<(Uuid, Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT tenant_id, goal_chat_id, id FROM goal_chat.execution \
          WHERE (status = 'queued' AND available_at <= now()) \
             OR (status = 'running' AND lease_expires_at <= now()) \
          ORDER BY available_at, created_at, id LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// 领取一批候选（逐候选独立事务；同一 Goal-chat 的候选由 GoalChat 行锁自然串行，
/// 单事务不跨候选持多把 GoalChat 锁）。返回真正领取成功的执行；复验失败/
/// SKIP LOCKED 未取得一律跳过，不把预扫描结果当作已领取。
pub async fn claim_next(
    pool: &PgPool,
    lease_owner: &str,
    limit: i64,
) -> Result<Vec<ClaimedExecution>, GoalChatError> {
    let candidates = scan_claimable(pool, limit).await?;
    let mut claimed = Vec::new();
    for (tenant_id, goal_chat_id, execution_id) in candidates {
        if let Some(c) =
            try_claim_one(pool, tenant_id, goal_chat_id, execution_id, lease_owner).await?
        {
            claimed.push(c);
        }
    }
    Ok(claimed)
}

/// 单候选领取事务：GoalChat 行锁 → Execution SKIP LOCKED → 复验 → 授租约。
async fn try_claim_one(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    lease_owner: &str,
) -> Result<Option<ClaimedExecution>, GoalChatError> {
    let mut tx = pool.begin().await?;
    // 锁序第一步：GoalChat 行。非 Active 放弃（不给终态聚合的工作授租约）。
    let gc_row: Option<(String, String)> = sqlx::query_as(
        "SELECT status, collaboration_mode FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((gc_status, collaboration_mode)) = gc_row else {
        return Ok(None);
    };
    if gc_status != "active" {
        return Ok(None);
    }
    // 锁序第二步：Execution 行（SKIP LOCKED：被并发 worker 持锁则拿不到行）。
    let cand: Option<(String, Option<Vec<u8>>, i32)> = sqlx::query_as(
        "SELECT status, lease_token_hash, attempt_count FROM goal_chat.execution \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
          FOR UPDATE SKIP LOCKED",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status, _old_hash, attempt_now)) = cand else {
        return Ok(None);
    };
    // 复验（数据库时钟）：queued 已到期，或 running 租约已过期。
    let reclaimable = match status.as_str() {
        "queued" => {
            let due: bool = sqlx::query_scalar(
                "SELECT available_at <= now() FROM goal_chat.execution \
                  WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2",
            )
            .bind(tenant_id)
            .bind(goal_chat_id)
            .bind(execution_id)
            .fetch_one(&mut *tx)
            .await?;
            due
        }
        "running" => {
            let expired: bool = sqlx::query_scalar(
                "SELECT lease_expires_at <= now() FROM goal_chat.execution \
                  WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2",
            )
            .bind(tenant_id)
            .bind(goal_chat_id)
            .bind(execution_id)
            .fetch_one(&mut *tx)
            .await?;
            expired
        }
        _ => false,
    };
    if !reclaimable {
        return Ok(None);
    }
    // 复验 1（T3 / §10.1）：member_team 总账过期 → 不授租约，直接终态化
    //（行锁在手；queued/running 两态统一收敛，重领不重置总账）。
    let deadline_passed: bool = sqlx::query_scalar(
        "SELECT COALESCE(deadline_at <= now(), false) FROM goal_chat.execution \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .fetch_one(&mut *tx)
    .await?;
    if deadline_passed {
        sqlx::query(
            "UPDATE goal_chat.execution \
                SET status = 'failed', finished_at = now(), \
                    failure_code = 'execution_deadline_exceeded', \
                    failure_detail = 'execution deadline exceeded; no new lease granted', \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL, \
                    updated_at = now() \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status IN ('queued', 'running')",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(execution_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    }
    // 尝试预算（T0-2）：预算耗尽不签发新租约，就地终态化（事务持行锁，谓词按状态收敛）。
    if attempt_now >= MAX_EXECUTION_ATTEMPTS {
        sqlx::query(
            "UPDATE goal_chat.execution \
                SET status = 'failed', finished_at = now(), \
                    failure_code = 'attempt_budget_exhausted', \
                    failure_detail = 'execution attempt budget exhausted; no new lease granted', \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL, \
                    updated_at = now() \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status IN ('queued', 'running')",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(execution_id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    }

    // 复验通过才签发新 token/hash（明文只在领取返回值中）。
    let lease_token = generate_token()?;
    let token_hash = hash_token(&lease_token);
    // collaboration_mode 属于 goal_chat.goal_chat（上方 SELECT 已读入本地变量）；
    // 本 UPDATE 目标是 goal_chat.execution，其上无该列，不得进入 RETURNING。
    let updated: Option<(i64, DateTime<Utc>, String, Uuid, Option<Uuid>, Uuid, i32)> = sqlx::query_as(
        "UPDATE goal_chat.execution \
            SET status = 'running', \
                claim_generation = claim_generation + 1, \
                lease_token_hash = $4, \
                lease_owner = $5, \
                lease_expires_at = now() + make_interval(secs => $6), \
                attempt_count = attempt_count + 1, \
                deadline_at = COALESCE( \
                    deadline_at, \
                    CASE WHEN $7 = 'member_team' \
                         THEN now() + make_interval(secs => $8) \
                         ELSE NULL END), \
                updated_at = now() \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status IN ('queued', 'running') \
          RETURNING claim_generation, lease_expires_at, source_discussion_kind, \
                    source_discussion_id, source_subject_discussion_id, \
                    source_message_id, attempt_count",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(token_hash.as_slice())
    .bind(lease_owner)
    .bind(LEASE_SECS)
    .bind(&collaboration_mode)
    .bind(i64::from(EXECUTION_DEADLINE_SECS))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((generation, expires_at, discussion_kind, discussion_id, subject_discussion_id, message_id, attempt)) = updated else {
        return Ok(None);
    };
    let source_subject_id = if let Some(subject_discussion_id) = subject_discussion_id {
        sqlx::query_scalar(
            "SELECT subject_id FROM goal_chat.subject_discussion \
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(subject_discussion_id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        Uuid::nil()
    };
    tx.commit().await?;
    Ok(Some(ClaimedExecution {
        tenant_id,
        goal_chat_id,
        execution_id,
        claim_generation: generation,
        lease_token,
        lease_expires_at: expires_at,
        source_discussion_kind: discussion_kind.clone(),
        source_discussion_id: discussion_id,
        source_subject_id,
        source_message_id: message_id,
        attempt_count: attempt,
        collaboration_mode: if discussion_kind == "goal" {
            "single_lead".to_string()
        } else {
            collaboration_mode.clone()
        },
    }))
}

/// fenced heartbeat：只延长租约（不代表业务进展）；当前租约必须未过期。
/// 返回新到期时间；零行更新 = [`FencingError::StaleClaim`]（旧 Worker 立即停写）。
pub async fn heartbeat(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
) -> Result<DateTime<Utc>, FencingError> {
    let token_hash = hash_token(lease_token);
    let new_expiry: Option<DateTime<Utc>> = sqlx::query_scalar(
        "UPDATE goal_chat.execution \
            SET lease_expires_at = now() + make_interval(secs => $5), updated_at = now() \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status = 'running' AND claim_generation = $4 \
            AND lease_token_hash = $6 AND lease_expires_at > now() \
          RETURNING lease_expires_at",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(LEASE_SECS)
    .bind(token_hash.as_slice())
    .fetch_optional(pool)
    .await?;
    new_expiry.ok_or(FencingError::StaleClaim)
}

/// 受 fence 保护的 Context Manifest 追加（每次实际 provider 调用一条；不可变，
/// 重试产生新 call_no，不覆盖既有行）。返回 (id, call_no, created_at)。
/// fencing 谓词挂在 Execution 行上：终态/过期/换手后零行插入。
/// `member_key`（DEV-TASK-168 §8.3）：member 调用填成员键；plan/synthesis 填
/// `goal_chat_team_lead`；single_lead 现状调用填 NULL。usage/latency 列由 T3
/// 端口透传后填充（本层写 NULL）。
#[allow(clippy::too_many_arguments)] // manifest 写入面字段齐写（S0 §5 契约），打包结构反增映射层
pub async fn append_context_manifest(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
    provider_name: &str,
    model_name: &str,
    member_key: Option<&str>,
    usage_prompt_tokens: Option<i64>,
    usage_completion_tokens: Option<i64>,
    latency_ms: Option<i64>,
    manifest: serde_json::Value,
    fingerprint: [u8; 32],
) -> Result<(Uuid, i32, DateTime<Utc>), FencingError> {
    let token_hash = hash_token(lease_token);
    let row: Option<(Uuid, i32, DateTime<Utc>)> = sqlx::query_as(
        "INSERT INTO goal_chat.context_manifest \
             (tenant_id, goal_chat_id, execution_id, call_no, provider_name, \
              model_name, member_key, usage_prompt_tokens, usage_completion_tokens, \
              latency_ms, manifest, fingerprint) \
         SELECT $1, $2, $3, \
                COALESCE((SELECT MAX(m.call_no) FROM goal_chat.context_manifest m \
                          WHERE m.tenant_id = $1 AND m.execution_id = $3), 0) + 1, \
                $6, $7, $8, $9, $10, $11, $12, $13 \
         WHERE EXISTS ( \
             SELECT 1 FROM goal_chat.execution e \
              WHERE e.id = $3 AND e.tenant_id = $1 AND e.goal_chat_id = $2 \
                AND e.status = 'running' AND e.claim_generation = $4 \
                AND e.lease_token_hash = $5 AND e.lease_expires_at > now()) \
         RETURNING id, call_no, created_at",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(token_hash.as_slice())
    .bind(provider_name)
    .bind(model_name)
    .bind(member_key)
    .bind(usage_prompt_tokens)
    .bind(usage_completion_tokens)
    .bind(latency_ms)
    .bind(manifest)
    .bind(fingerprint.as_slice())
    .fetch_optional(pool)
    .await?;
    row.ok_or(FencingError::StaleClaim)
}

/// 预算门控版 manifest 追加（N-01 / T3T4 复核）：member 段波次并发下，
/// 「预检 → 调用 → 落账」的 check-then-act 在两个并发成员间不再原子——
/// 可能超出 §7.2 非合成上限 1 次，且并发 `MAX(call_no)+1` 双读同值会撞
/// `uq_context_manifest_call` 唯一约束。本变体把预算判定并入落账语句本身：
/// 事务内先 `FOR UPDATE` 锁 Execution 行（串行化同执行的并发落账，后续
/// INSERT 的 MAX 读因此总看到已提交最新值），再以 `MAX(call_no) < budget_floor`
/// 条件插入。返回 `Ok(None)` = 预算止步（§10.4：调用方按 call_budget_exhausted
/// 处理该分派）；fence 失效仍返回 [`FencingError::StaleClaim`]；fence 谓词与
/// [`append_context_manifest`] 完全一致。
#[allow(clippy::too_many_arguments)]
pub async fn append_context_manifest_gated(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
    provider_name: &str,
    model_name: &str,
    member_key: Option<&str>,
    usage_prompt_tokens: Option<i64>,
    usage_completion_tokens: Option<i64>,
    latency_ms: Option<i64>,
    manifest: serde_json::Value,
    fingerprint: [u8; 32],
    budget_floor: i64,
) -> Result<Option<(Uuid, i32, DateTime<Utc>)>, FencingError> {
    let token_hash = hash_token(lease_token);
    let mut tx = pool.begin().await?;
    // 锁 Execution 行：fence 失效 → StaleClaim；并发落账在此串行化。
    let fenced: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM goal_chat.execution \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status = 'running' AND claim_generation = $4 \
            AND lease_token_hash = $5 AND lease_expires_at > now() \
          FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    if fenced.is_none() {
        return Err(FencingError::StaleClaim);
    }
    let row: Option<(Uuid, i32, DateTime<Utc>)> = sqlx::query_as(
        "INSERT INTO goal_chat.context_manifest \
             (tenant_id, goal_chat_id, execution_id, call_no, provider_name, \
              model_name, member_key, usage_prompt_tokens, usage_completion_tokens, \
              latency_ms, manifest, fingerprint) \
         SELECT $1, $2, $3, \
                COALESCE((SELECT MAX(m.call_no) FROM goal_chat.context_manifest m \
                          WHERE m.tenant_id = $1 AND m.execution_id = $3), 0) + 1, \
                $4, $5, $6, $7, $8, $9, $10, $11 \
         WHERE COALESCE((SELECT MAX(m2.call_no) FROM goal_chat.context_manifest m2 \
                         WHERE m2.tenant_id = $1 AND m2.execution_id = $3), 0) < $12 \
         RETURNING id, call_no, created_at",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(provider_name)
    .bind(model_name)
    .bind(member_key)
    .bind(usage_prompt_tokens)
    .bind(usage_completion_tokens)
    .bind(latency_ms)
    .bind(manifest)
    .bind(fingerprint.as_slice())
    .bind(budget_floor)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row)
}

/// 最终团队回复内容（S2 机制层只承载内容；S3 编排负责由模型调用产出）。
#[derive(Debug, Clone, Default)]
pub struct FinalReply {
    pub content: String,
    pub metadata: serde_json::Value,
    /// 用户自然语言明确保留（AC-19）时由编排层带来的待建 Outputs；
    /// 本事务内创建 + 保留；lineage 校验失败者记入 metadata.retain_rejected
    ///（不因单条校验失败回滚整次回复——保留动作逐条独立）。
    pub retain_outputs: Vec<super::workspace::CreateOutputRequest>,
    /// LLM 维护的当前源 Subject 工作认知摘要（设计基线 §2.6；None/Null = 不更新）。
    pub cognition_digest: Option<serde_json::Value>,
}

/// Worker finalize：先锁 GoalChat 并确认 Active，再锁 Execution 并验证
/// generation/token/lease；**同事务**追加最终 team_reply + Execution → completed
///（V0.2 §3.5：Completed 必须与最终回复同事务；DB 唯一索引保证至多一条）。
/// Goal-chat 终态 → [`FencingError::Superseded`]（影响零行，回复不得写入）。
pub async fn finalize_completed(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
    reply: FinalReply,
) -> Result<MessageView, FencingError> {
    let token_hash = hash_token(lease_token);
    let mut tx = pool.begin().await?;

    // First lock: GoalChat lifecycle fence.
    let gc_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    match gc_status.as_deref() {
        Some("active") => {}
        Some(_) => return Err(FencingError::Superseded),
        None => return Err(FencingError::StaleClaim),
    }

    // Read immutable source anchors, then lock in the domain order:
    // GoalChat -> Subject (when applicable) -> Discussion -> Execution.
    let source: Option<(String, Uuid, Option<Uuid>)> = sqlx::query_as(
        "SELECT source_discussion_kind, source_discussion_id, source_subject_discussion_id \\
           FROM goal_chat.execution \\
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \\
            AND status = 'running' AND claim_generation = $4 \\
            AND lease_token_hash = $5 AND lease_expires_at > now()",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((discussion_kind, discussion_id, subject_discussion_id)) = source else {
        return Err(FencingError::StaleClaim);
    };

    let source_subject_id = if let Some(sd_id) = subject_discussion_id {
        let subject_id: Option<Uuid> = sqlx::query_scalar(
            "SELECT s.id FROM goal_chat.subject s \\
               JOIN goal_chat.subject_discussion sd \\
                 ON sd.tenant_id = s.tenant_id AND sd.goal_chat_id = s.goal_chat_id \\
                AND sd.subject_id = s.id \\
              WHERE s.tenant_id = $1 AND s.goal_chat_id = $2 AND sd.id = $3 \\
                AND s.status = 'active' AND sd.status = 'active' \\
              FOR UPDATE OF s",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(sd_id)
        .fetch_optional(&mut *tx)
        .await?;
        let subject_id = subject_id.ok_or(FencingError::Superseded)?;
        sqlx::query(
            "SELECT id FROM goal_chat.subject_discussion \\
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(sd_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(FencingError::Superseded)?;
        subject_id
    } else {
        sqlx::query(
            "SELECT id FROM goal_chat.goal_discussion \\
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(discussion_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(FencingError::StaleClaim)?;
        Uuid::nil()
    };

    // Lock and revalidate Execution after the discussion anchor locks.
    let locked: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM goal_chat.execution \\
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \\
            AND status = 'running' AND claim_generation = $4 \\
            AND lease_token_hash = $5 AND lease_expires_at > now() FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    if locked.is_none() {
        return Err(FencingError::StaleClaim);
    }

    let sequence: i64 = if discussion_kind == "goal" {
        sqlx::query_scalar(
            "UPDATE goal_chat.goal_discussion SET next_sequence = next_sequence + 1 \\
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 \\
              RETURNING next_sequence",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(discussion_id)
        .fetch_one(&mut *tx)
        .await?
    } else {
        sqlx::query_scalar(
            "UPDATE goal_chat.subject_discussion SET next_sequence = next_sequence + 1 \\
              WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3 AND status = 'active' \\
              RETURNING next_sequence",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(discussion_id)
        .fetch_one(&mut *tx)
        .await?
    };

    let mut metadata = reply.metadata;
    // GoalDiscussion does not own Subject-scoped cognition or Subject-provenance
    // Output. Keep those effects out of this first worker slice rather than
    // misattributing them to a synthetic Root Subject.
    if discussion_kind == "goal"
        && (!reply.retain_outputs.is_empty()
            || matches!(&reply.cognition_digest, Some(value) if !value.is_null()))
    {
        return Err(FencingError::Db);
    }

    if !reply.retain_outputs.is_empty() {
        let mut retained_ids = Vec::new();
        let mut rejected = Vec::new();
        for (index, request) in reply.retain_outputs.iter().enumerate() {
            match super::workspace::create_output_tx(&mut tx, tenant_id, goal_chat_id, request)
                .await
            {
                Ok(output_id) => {
                    super::workspace::retain_output_tx(&mut tx, tenant_id, goal_chat_id, output_id)
                        .await
                        .map_err(|_| FencingError::Db)?;
                    retained_ids.push(serde_json::json!(output_id));
                }
                Err(super::GoalChatError::Validation(code)) => {
                    rejected.push(serde_json::json!({"index": index, "reason": code}));
                }
                Err(_) => return Err(FencingError::Db),
            }
        }
        if let Some(obj) = metadata.as_object_mut() {
            obj.insert("retained_output_ids".to_string(), serde_json::json!(retained_ids));
            if !rejected.is_empty() {
                obj.insert("retain_rejected".to_string(), serde_json::json!(rejected));
            }
        }
    }

    if matches!(&reply.cognition_digest, Some(value) if !value.is_null()) {
        let digest = reply.cognition_digest.clone().unwrap_or_default();
        super::cognition::write_digest_bump_tx(
            &mut tx, tenant_id, goal_chat_id, source_subject_id, &digest,
        )
        .await
        .map_err(|_| FencingError::Db)?;
    }

    let message_id = Uuid::new_v4();
    let timeline_entry_id = Uuid::new_v4();
    let (goal_discussion_id, subject_discussion_id) = if discussion_kind == "goal" {
        (Some(discussion_id), None)
    } else {
        (None, Some(discussion_id))
    };

    sqlx::query(
        "INSERT INTO goal_chat.discussion_timeline_entry \\
             (id, tenant_id, goal_chat_id, discussion_kind, discussion_id, \\
              goal_discussion_id, subject_discussion_id, sequence, entry_kind, message_id) \\
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'message', $9)",
    )
    .bind(timeline_entry_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(&discussion_kind)
    .bind(discussion_id)
    .bind(goal_discussion_id)
    .bind(subject_discussion_id)
    .bind(sequence)
    .bind(message_id)
    .execute(&mut *tx)
    .await?;

    let created_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO goal_chat.message \\
             (id, tenant_id, goal_chat_id, goal_discussion_id, subject_discussion_id, \\
              timeline_discussion_kind, timeline_discussion_id, timeline_entry_id, sequence, \\
              speaker, message_kind, content, metadata, attachments, execution_id) \\
          VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, 'assistant', 'team_reply', $10, $11, '[]'::jsonb, $12) \\
          RETURNING created_at",
    )
    .bind(message_id)
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(goal_discussion_id)
    .bind(subject_discussion_id)
    .bind(&discussion_kind)
    .bind(discussion_id)
    .bind(timeline_entry_id)
    .bind(sequence)
    .bind(&reply.content)
    .bind(&metadata)
    .bind(execution_id)
    .fetch_one(&mut *tx)
    .await?;

    let completed: Option<Uuid> = sqlx::query_scalar(
        "UPDATE goal_chat.execution \\
            SET status = 'completed', finished_at = now(), updated_at = now(), \\
                lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \\
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \\
            AND status = 'running' AND claim_generation = $4 AND lease_token_hash = $5 \\
          RETURNING id",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .bind(claim_generation)
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    if completed.is_none() {
        return Err(FencingError::StaleClaim);
    }

    tx.commit().await?;
    Ok(MessageView {
        id: message_id,
        sequence,
        subject_id: source_subject_id,
        speaker: "assistant".to_string(),
        message_kind: "team_reply".to_string(),
        content: reply.content,
        metadata,
        attachments: serde_json::json!([]),
        actor_principal_id: None,
        created_at,
    })
}

/// 可重试失败处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureDisposition {
    /// 回 queued，按退避延迟下次可领取；原 claim 失效（旧 Worker 停写）。
    Requeued,
    /// 终态 failed（stable failure code 必填）。
    Failed,
}

/// Worker 失败路径（fenced）：按失败分类回退或终态化（V0.2 §5.4）。
/// `retryable` = Pre-call transient / Provider transient / Post-provider uncertain；
/// `terminal` = Provider definitive rejection / 预算耗尽。
#[allow(clippy::too_many_arguments)] // 失败分类面字段齐写（V0.2 §5.4 契约），打包结构反增映射层
pub async fn fail_execution(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    execution_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
    failure_code: &str,
    failure_detail: Option<&str>,
    retryable: bool,
    backoff_secs: i64,
) -> Result<FailureDisposition, FencingError> {
    let token_hash = hash_token(lease_token);
    let backoff_secs = backoff_secs.clamp(1, BACKOFF_CAP_SECS);
    let disposition = if retryable {
        FailureDisposition::Requeued
    } else {
        FailureDisposition::Failed
    };
    let updated = if retryable {
        sqlx::query(
            "UPDATE goal_chat.execution \
                SET status = 'queued', \
                    available_at = now() + make_interval(secs => $6), \
                    failure_code = $7, failure_detail = $8, \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL, \
                    updated_at = now() \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status = 'running' AND claim_generation = $4 AND lease_token_hash = $5 \
                AND lease_expires_at > now()",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(execution_id)
        .bind(claim_generation)
        .bind(token_hash.as_slice())
        .bind(backoff_secs)
        .bind(failure_code)
        .bind(failure_detail)
        .execute(pool)
        .await?
        .rows_affected()
    } else {
        sqlx::query(
            "UPDATE goal_chat.execution \
                SET status = 'failed', finished_at = now(), \
                    failure_code = $7, failure_detail = $8, \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL, \
                    updated_at = now() \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status = 'running' AND claim_generation = $4 AND lease_token_hash = $5 \
                AND lease_expires_at > now()",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(execution_id)
        .bind(claim_generation)
        .bind(token_hash.as_slice())
        .bind(0i64)
        .bind(failure_code)
        .bind(failure_detail)
        .execute(pool)
        .await?
        .rows_affected()
    };
    if updated == 0 {
        return Err(FencingError::StaleClaim);
    }
    Ok(disposition)
}

/// Goal-chat 生命周期事务内嵌的执行终态化（complete/cancel 复用；V0.2 §3.7：
/// 用户终态路径锁 GoalChat 后按稳定 ID 顺序终态化 queued/running 并清租约，
/// 使迟到 Worker 从此 fencing 全部失败）。
/// DEV-TASK-168 §10.2：同事务把非终态成员分派一并置 cancelled（finished_at
/// 必填，满足 chk_ma_terminal_shape）。
/// 必须在**已持有 GoalChat 行锁**的事务中调用。
pub async fn terminalize_for_goal_chat(
    tx: &mut sqlx::PgConnection,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
) -> Result<Vec<Uuid>, GoalChatError> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE goal_chat.execution \
            SET status = 'cancelled', finished_at = now(), updated_at = now(), \
                lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND status IN ('queued', 'running') \
          RETURNING id",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .fetch_all(&mut *tx)
    .await?;
    // 同事务：非终态成员分派 → cancelled（DEV-TASK-168 设计 §10.2）。
    sqlx::query(
        "UPDATE goal_chat.member_assignment \
            SET status = 'cancelled', failure_code = NULL, failure_detail = NULL, \
                finished_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 \
            AND status IN ('pending', 'running')",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .execute(&mut *tx)
    .await?;
    Ok(ids)
}
