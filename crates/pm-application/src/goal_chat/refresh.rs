//! Subject 工作认知刷新（DEV-TASK-119；契约 V0.1 §5，UI 规范 §7.2C 五步）。
//!
//! 刷新 = 用户主动触发的当前 Subject 工作认知维护：权威对象读取（解析器注册表）
//! → 版本比较（与上一次 completed 刷新记录）→ LLM 语义比较（受影响项定位 +
//! digest 重写内容）→ CAS 写回（`cognition.rs::write_digest_cas_tx`）→ 记录持久化。
//!
//! 数据安全边界（Owner 契约 §五，全程不可弱化）：
//! - 只写 `goal_chat.subject.cognition_digest`（当前 Subject 行）；不触碰 KB/PC/
//!   ProjC/正式领域对象任何权威结构；不创建/删除正式对象；不改其他 Subject
//!   （Parent/兄弟 Child）——digest 按行隔离且流程无跨 Subject 路径（验收 6/7/8）。
//! - 刷新失败（模型输出不可解析/租约失效/digest 被并发推进/GoalChat 终态）
//!   一律终态 failed + failure_code，**原认知保留**（验收 11/14）；Alpha 无自动
//!   重试，重新触发 = 新刷新单。
//! - affected 受影响项是 LLM 比较提示，不构成权威判定（契约 R-4）。
//! - LLM 解析 fail-closed（区别于聊天信封的 fail-open）：解析失败不触碰 digest。

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use uuid::Uuid;

use super::cognition::{load_subject_cognition, write_digest_cas_tx};
use super::domain_object::{ensure_subject_in_goal_chat, Availability, ResolverRegistry};
use super::execution::{generate_token, hash_token, FencingError, LEASE_SECS};
use super::orchestration::{strip_code_fences, ModelMeta, TeamReplyModel};
use super::{load_goal_chat, ActingPrincipal, GoalChatError};

/// fenced heartbeat 周期（与 execution 同款：显著小于 lease）。
const HEARTBEAT_SECS: u64 = 60;
/// 刷新历史列表上限（Alpha 固定截断，与 goal-chat 列表口径一致）。
const REFRESH_LIST_CAP: i64 = 200;

/// 刷新比较系统提示（输出契约 fail-closed：解析失败 = 刷新失败，不写 digest）。
pub const COGNITION_REFRESH_SYSTEM_PROMPT: &str = r#"你是 Goal-chat 工作认知刷新助手。输入是：某 Subject 当前的非权威工作认知（cognition_digest）与相关正式领域对象的权威读取结果（含可用性、权威版本与相对上次刷新的变化标注）。任务：比较工作认知与权威对象，定位受影响的认知条目，并产出更新后的工作认知内容。

输出必须是一个 JSON 对象（不要 markdown 代码块包裹），结构如下：
{
  "digest_update": {
    "summary": str|null,
    "objects": [ {"domain": str, "key": str, "title": str, "summary": str, "detail": str, "authoritative": {"kind": str, "id": uuid}|null} ],
    "notes": str|null
  },
  "affected": [ {"ref": str|null, "digest_object_keys": [str], "reason": str} ]
}

规则：
1. 工作认知永远是非权威内容；digest_update 不得宣称权威定义，不得虚构权威版本、来源或激活状态。
2. 只依据输入的权威读取结果描述对象；availability=unavailable 的对象不得编造任何数据。
3. affected 逐项指出受权威变化影响的工作认知条目（用 objects[].key 定位）与原因；无受影响项时为空数组。
4. 权威对象无变化（change=none）时，保留原工作认知相应内容，不无中生有。"#;

/// Worker 激活开关（与 [`super::orchestration::GoalChatExecutionMode`] 同款纪律）：
/// `AI_PM_GOAL_CHAT_COGNITION_REFRESH=off|on`，缺省、空值、拼写错误一律视为 off
///（计费型生产者不得在升级后静默启动）；与聊天执行开关相互独立。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CognitionRefreshMode {
    pub enabled: bool,
}

impl CognitionRefreshMode {
    pub fn from_env() -> Self {
        match std::env::var("AI_PM_GOAL_CHAT_COGNITION_REFRESH").as_deref() {
            Ok("on") => Self { enabled: true },
            other => {
                tracing::info!(
                    raw = other.unwrap_or("<unset>"),
                    "AI_PM_GOAL_CHAT_COGNITION_REFRESH resolves to off (literal 'on' enables)"
                );
                Self { enabled: false }
            }
        }
    }

    pub fn enabled(self) -> bool {
        self.enabled
    }
}

/// LLM 输出 wire 形状（strict 解析；缺 digest_update = 失败）。
#[derive(Debug, Deserialize)]
struct RefreshEnvelopeWire {
    digest_update: Option<DigestUpdateWire>,
    #[serde(default)]
    affected: Vec<AffectedWire>,
}

#[derive(Debug, Deserialize)]
struct DigestUpdateWire {
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    objects: serde_json::Value,
    #[serde(default)]
    notes: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AffectedWire {
    #[serde(rename = "ref", default)]
    r#ref: Option<String>,
    #[serde(default, rename = "digest_object_keys")]
    digest_object_keys: Vec<String>,
    #[serde(default)]
    reason: Option<String>,
}

/// 一次成功领取。
#[derive(Debug, Clone)]
pub struct ClaimedCognitionRefresh {
    pub tenant_id: Uuid,
    pub goal_chat_id: Uuid,
    pub refresh_id: Uuid,
    pub subject_id: Uuid,
    pub claim_generation: i64,
    /// 明文租约 token（64 hex）；仅存在于本返回值，不落库/日志。
    pub lease_token: String,
    pub lease_expires_at: DateTime<Utc>,
    /// 领取事务内读到的 digest 版本（与 GoalChat 行锁串行，finalize 无法并发推进；
    /// CAS 依据，验收 14）。
    pub digest_version_before: i64,
    pub attempt_count: i32,
}

/// 刷新记录视图（Owner 契约 §四的最小字段全集）。
#[derive(Debug, Clone, Serialize)]
pub struct RefreshView {
    pub id: Uuid,
    pub goal_chat_id: Uuid,
    pub subject_id: Uuid,
    pub status: String,
    pub digest_version_before: Option<i64>,
    pub digest_version_after: Option<i64>,
    pub compared_objects: Option<serde_json::Value>,
    pub result: Option<serde_json::Value>,
    pub failure_code: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// runner 结果（worker 日志用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshOutcome {
    Completed,
    /// 终态失败（failure_code 已落记录）。
    Failed,
    /// 租约失效/被取代：本 Worker 从此不得写库。
    Stale,
}

// ───────────────────────────────────────────── REST 面

/// 用户主动触发刷新（建单）。每 Subject 至多一条在途（0078 部分唯一索引）。
pub async fn request_cognition_refresh(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<RefreshView, GoalChatError> {
    let record = load_goal_chat(pool, acting, goal_chat_id).await?;
    // 终态聚合不接受新刷新单（fork_subject 同款语义；否则记录将永远滞留 queued）。
    if record.status != "active" {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    let row: (Uuid, String, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
        "INSERT INTO goal_chat.cognition_refresh \
             (tenant_id, goal_chat_id, subject_id, created_by) \
         VALUES ($1, $2, $3, $4) \
         RETURNING id, status, created_at, updated_at",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(acting.principal_id)
    .fetch_one(pool)
    .await
    .map_err(|e| {
        if is_active_per_subject_violation(&e) {
            GoalChatError::Conflict("refresh_already_in_progress")
        } else {
            GoalChatError::from(e)
        }
    })?;
    Ok(RefreshView {
        id: row.0,
        goal_chat_id,
        subject_id,
        status: row.1,
        digest_version_before: None,
        digest_version_after: None,
        compared_objects: None,
        result: None,
        failure_code: None,
        created_at: row.2,
        updated_at: row.3,
        finished_at: None,
    })
}

fn is_active_per_subject_violation(e: &sqlx::Error) -> bool {
    e.as_database_error()
        .and_then(|db| db.constraint())
        .is_some_and(|c| c == "uq_cognition_refresh_one_active_per_subject")
}

/// 刷新历史（LIST_CAP 截断；验收追踪面）。
pub async fn list_cognition_refreshes(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<Vec<RefreshView>, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    query_refresh_views(
        pool,
        acting.tenant_id,
        goal_chat_id,
        subject_id,
        None,
        REFRESH_LIST_CAP,
    )
    .await
}

/// 单条刷新记录（差异/受影响项/失败原因；验收 11/14 的可追踪面）。
pub async fn get_cognition_refresh(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    refresh_id: Uuid,
) -> Result<RefreshView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    ensure_subject_in_goal_chat(pool, acting.tenant_id, goal_chat_id, subject_id).await?;
    let mut views = query_refresh_views(
        pool,
        acting.tenant_id,
        goal_chat_id,
        subject_id,
        Some(refresh_id),
        1,
    )
    .await?;
    views
        .pop()
        .ok_or(GoalChatError::NotFound("cognition_refresh_not_found"))
}

async fn query_refresh_views(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    refresh_id: Option<Uuid>,
    limit: i64,
) -> Result<Vec<RefreshView>, GoalChatError> {
    // 刷新记录查询行（id, status, before, after, compared, result, failure_code,
    // created_at, updated_at, finished_at）。
    type RefreshRow = (
        Uuid,
        String,
        Option<i64>,
        Option<i64>,
        Option<serde_json::Value>,
        Option<serde_json::Value>,
        Option<String>,
        DateTime<Utc>,
        DateTime<Utc>,
        Option<DateTime<Utc>>,
    );
    let rows: Vec<RefreshRow> = sqlx::query_as(
        "SELECT id, status, digest_version_before, digest_version_after, compared_objects, \
                result, failure_code, created_at, updated_at, finished_at \
           FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
            AND ($4::uuid IS NULL OR id = $4) \
          ORDER BY created_at DESC, id \
          LIMIT $5",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .bind(refresh_id)
    .bind(limit)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, status, before, after, compared, result, failure, created, updated, finished)| {
                RefreshView {
                    id,
                    goal_chat_id,
                    subject_id,
                    status,
                    digest_version_before: before,
                    digest_version_after: after,
                    compared_objects: compared,
                    result,
                    failure_code: failure,
                    created_at: created,
                    updated_at: updated,
                    finished_at: finished,
                }
            },
        )
        .collect())
}

// ───────────────────────────────────────────── Worker 面

/// 无锁候选预扫描（不构成领取；execution 同款）。
async fn scan_claimable(pool: &PgPool, limit: i64) -> Result<Vec<(Uuid, Uuid, Uuid)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT tenant_id, goal_chat_id, id FROM goal_chat.cognition_refresh \
          WHERE status = 'queued' \
             OR (status = 'running' AND lease_expires_at <= now()) \
          ORDER BY created_at, id LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// 领取一批候选（execution 同款锁序：GoalChat 行 → 刷新行 SKIP LOCKED → 复验 →
/// 授租约 + 记录 digest_version_before——该读取在 GoalChat 行锁下与 finalize
/// 串行，构成后续 CAS 的版本基线）。
pub async fn claim_next_cognition_refresh(
    pool: &PgPool,
    lease_owner: &str,
    limit: i64,
) -> Result<Vec<ClaimedCognitionRefresh>, GoalChatError> {
    let candidates = scan_claimable(pool, limit).await?;
    let mut claimed = Vec::new();
    for (tenant_id, goal_chat_id, refresh_id) in candidates {
        if let Some(c) =
            try_claim_refresh_one(pool, tenant_id, goal_chat_id, refresh_id, lease_owner).await?
        {
            claimed.push(c);
        }
    }
    Ok(claimed)
}

async fn try_claim_refresh_one(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    refresh_id: Uuid,
    lease_owner: &str,
) -> Result<Option<ClaimedCognitionRefresh>, GoalChatError> {
    let mut tx = pool.begin().await?;
    // 锁序第一步：GoalChat 行。非 Active 放弃（不给终态聚合的刷新授租约）。
    let gc_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if gc_status.as_deref() != Some("active") {
        // 终态收敛（独立复核 R1）：GoalChat 已非 active 且刷新记录仍 queued →
        // 就地终结为 failed，不留永久滞留单（否则 worker 扫描每轮都再遇它）。
        // 并发安全：本事务已持有 GoalChat 行锁（claim/finalize 同锁序，天然串行
        // ——其他 worker 的 claim 必须先在本锁上排队）；UPDATE 以 status='queued'
        // 为唯一写入条件——已被领取（running）或已终态（completed/failed）的记录
        // 零行不覆盖；零行 = 记录已被其他事务处理，安全返回（不视为错误）。
        // failure_code 沿用现有词表 goal_chat_not_active；租约字段清理 +
        // finished_at/updated_at 落值，满足 0078 failed 状态 CHECK 矩阵。
        let _terminalized: Option<Uuid> = sqlx::query_scalar(
            "UPDATE goal_chat.cognition_refresh \
                SET status = 'failed', \
                    failure_code = 'goal_chat_not_active', \
                    finished_at = now(), updated_at = now(), \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status = 'queued' \
             RETURNING id",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .bind(refresh_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        return Ok(None);
    }
    // 锁序第二步：刷新行（SKIP LOCKED）。
    let cand: Option<(String,)> = sqlx::query_as(
        "SELECT status FROM goal_chat.cognition_refresh \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
          FOR UPDATE SKIP LOCKED",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(refresh_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((status,)) = cand else {
        return Ok(None);
    };
    let reclaimable = match status.as_str() {
        "queued" => true,
        "running" => {
            let expired: bool = sqlx::query_scalar(
                "SELECT lease_expires_at <= now() FROM goal_chat.cognition_refresh \
                  WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2",
            )
            .bind(tenant_id)
            .bind(goal_chat_id)
            .bind(refresh_id)
            .fetch_one(&mut *tx)
            .await?;
            expired
        }
        _ => false,
    };
    if !reclaimable {
        return Ok(None);
    }
    let lease_token = generate_token()?;
    let token_hash = hash_token(&lease_token);
    // 授租约；digest_version_before = 当前认知版本（GoalChat 行锁保证与 finalize
    // 串行，同一事务内读取即基线）。运行期不再重读内容：内容与版本在此原子定格。
    // 领取返回行（claim_generation, lease_expires_at, subject_id, attempt_count,
    // digest_version_before）。
    type RefreshClaimRow = (i64, DateTime<Utc>, Uuid, i32, Option<i64>);
    let updated: Option<RefreshClaimRow> = sqlx::query_as(
        "UPDATE goal_chat.cognition_refresh \
            SET status = 'running', \
                claim_generation = claim_generation + 1, \
                lease_token_hash = $4, \
                lease_owner = $5, \
                lease_expires_at = now() + make_interval(secs => $6), \
                attempt_count = attempt_count + 1, \
                digest_version_before = (SELECT s.cognition_digest_version \
                                           FROM goal_chat.subject s \
                                          WHERE s.tenant_id = $1 AND s.goal_chat_id = $2 \
                                            AND s.id = goal_chat.cognition_refresh.subject_id), \
                updated_at = now() \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status IN ('queued', 'running') \
         RETURNING claim_generation, lease_expires_at, subject_id, attempt_count, \
                   digest_version_before",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(refresh_id)
    .bind(token_hash.as_slice())
    .bind(lease_owner)
    .bind(LEASE_SECS)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((generation, expires_at, subject_id, attempt, version_before)) = updated else {
        return Ok(None);
    };
    let Some(digest_version_before) = version_before else {
        // Subject 行不存在（不该发生：FK 已兜底）；放弃领取。
        return Ok(None);
    };
    tx.commit().await?;
    Ok(Some(ClaimedCognitionRefresh {
        tenant_id,
        goal_chat_id,
        refresh_id,
        subject_id,
        claim_generation: generation,
        lease_token,
        lease_expires_at: expires_at,
        digest_version_before,
        attempt_count: attempt,
    }))
}

/// fenced heartbeat（只延长租约；execution::heartbeat 同款语义）。
pub async fn heartbeat_cognition_refresh(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    refresh_id: Uuid,
    claim_generation: i64,
    lease_token: &str,
) -> Result<DateTime<Utc>, FencingError> {
    let token_hash = hash_token(lease_token);
    let new_expiry: Option<DateTime<Utc>> = sqlx::query_scalar(
        "UPDATE goal_chat.cognition_refresh \
            SET lease_expires_at = now() + make_interval(secs => $5), updated_at = now() \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status = 'running' AND claim_generation = $4 \
            AND lease_token_hash = $6 AND lease_expires_at > now() \
         RETURNING lease_expires_at",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(refresh_id)
    .bind(claim_generation)
    .bind(LEASE_SECS)
    .bind(token_hash.as_slice())
    .fetch_optional(pool)
    .await?;
    new_expiry.ok_or(FencingError::StaleClaim)
}

/// 终态写回（fenced；completed/failed 二选一，零行 = StaleClaim）。
async fn finish_refresh(
    pool: &PgPool,
    claimed: &ClaimedCognitionRefresh,
    completed: bool,
    digest_version_after: Option<i64>,
    compared_objects: Option<serde_json::Value>,
    result: Option<serde_json::Value>,
    failure_code: Option<&str>,
) -> Result<(), FencingError> {
    let token_hash = hash_token(&claimed.lease_token);
    let outcome: Option<Uuid> = if completed {
        sqlx::query_scalar(
            "UPDATE goal_chat.cognition_refresh \
                SET status = 'completed', \
                    digest_version_after = $4, \
                    compared_objects = $5, \
                    result = $6, \
                    finished_at = now(), updated_at = now(), \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status = 'running' AND claim_generation = $7 \
                AND lease_token_hash = $8 AND lease_expires_at > now() \
             RETURNING id",
        )
        .bind(claimed.tenant_id)
        .bind(claimed.goal_chat_id)
        .bind(claimed.refresh_id)
        .bind(digest_version_after)
        .bind(compared_objects)
        .bind(result)
        .bind(claimed.claim_generation)
        .bind(token_hash.as_slice())
        .fetch_optional(pool)
        .await?
    } else {
        sqlx::query_scalar(
            "UPDATE goal_chat.cognition_refresh \
                SET status = 'failed', \
                    failure_code = $4, \
                    compared_objects = $5, \
                    finished_at = now(), updated_at = now(), \
                    lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
              WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
                AND status = 'running' AND claim_generation = $6 \
                AND lease_token_hash = $7 AND lease_expires_at > now() \
             RETURNING id",
        )
        .bind(claimed.tenant_id)
        .bind(claimed.goal_chat_id)
        .bind(claimed.refresh_id)
        .bind(failure_code)
        .bind(compared_objects)
        .bind(claimed.claim_generation)
        .bind(token_hash.as_slice())
        .fetch_optional(pool)
        .await?
    };
    outcome.ok_or(FencingError::StaleClaim).map(|_| ())
}

/// 上一次 completed 刷新的 compared_objects（按 canonical ref 索引），用于
/// previous_authority_version 推导（change=first_observation 的依据）。
async fn load_previous_compared(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
) -> Result<std::collections::HashMap<String, serde_json::Value>, GoalChatError> {
    let previous: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT compared_objects FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
            AND status = 'completed' \
          ORDER BY finished_at DESC, created_at DESC LIMIT 1",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_optional(pool)
    .await?;
    let mut map = std::collections::HashMap::new();
    if let Some(serde_json::Value::Array(items)) = previous {
        for item in items {
            // 快照条目：ref 为三元组对象，canonical 字符串在 canonical_ref 字段。
            let canonical = item
                .get("canonical_ref")
                .and_then(|r| r.as_str())
                .map(str::to_string);
            if let Some(canonical) = canonical {
                map.insert(canonical, item.clone());
            }
        }
    }
    Ok(map)
}

/// 比较对象快照构造（解析 + change 判定；契约 §5.1）。**OwnerScope 归属约束
/// 与列表/详情同一 choke point**（P1）：现取 GoalChat OwnerScope 构造
/// [`DomainObjectScope`]，所有 ref 经 scope-aware resolve——跨 Project、未关联
/// Product 或调用者未授权的 Project 对象，在比较快照中只有 ref 身份与
/// unavailable/not-found 原因；任何权威字段（标题/状态/版本/时间）不进入本
/// 快照，故也不进入 LLM payload。
///
/// P1-01：worker 无 acting principal——以刷新单创建者身份提供调用者授权
/// 上下文（`created_by` 由请求路径强制写入；与编排层受控发现
/// `run_authorized_discovery` 同款「请求时 principal」口径）。关联 Project 的
/// 对象读取前独立执行该创建者的服务端 Project 授权。
async fn build_compared_objects(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
    subject_id: Uuid,
    creator: super::domain_object::ProductScopeCaller,
    registry: &ResolverRegistry,
) -> Result<serde_json::Value, GoalChatError> {
    let scope = super::domain_object::DomainObjectScope::load_for_goal_chat(
        pool,
        tenant_id,
        goal_chat_id,
        Some(creator),
    )
    .await?;
    let refs: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT authority, object_type, object_id \
           FROM goal_chat.subject_domain_object_activation \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND subject_id = $3 \
            AND state = 'active' \
          ORDER BY updated_at DESC, id",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .bind(subject_id)
    .fetch_all(pool)
    .await?;
    let previous = load_previous_compared(pool, tenant_id, goal_chat_id, subject_id).await?;
    let mut items = Vec::with_capacity(refs.len());
    for (authority, object_type, object_id) in refs {
        let r#ref = super::domain_object::DomainObjectRef {
            authority,
            object_type,
            object_id,
        };
        let canonical = r#ref.canonical();
        let prev = previous.get(&canonical);
        let prev_version = prev
            .and_then(|p| p.get("authority_version"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let prev_available = prev
            .map(|p| p.get("availability").and_then(|v| v.as_str()) == Some("available"))
            .unwrap_or(false);
        let (availability, authority_version, unavailable_reason) =
            match registry.resolve(pool, tenant_id, &scope, &r#ref).await {
                Ok(resolved) if resolved.availability == Availability::Available => {
                    ("available", resolved.authority_version, None)
                }
                Ok(resolved) => ("unavailable", None, resolved.unavailable_reason),
                Err(_) => (
                    "unavailable",
                    None,
                    Some(super::domain_object::REASON_UNRESOLVABLE),
                ),
            };
        // R2 泄漏修复：**当前解析不可用（跨 Scope/权威源未接通/通道故障）时，
        // 历史快照中的 previous_authority_version 一律置 null**——旧快照可能在
        // 越权读取时期生成，其携带的外部 Project 版本号不得经新快照或 LLM
        // payload 再次出现（不走旧快照 fallback、不走任何旁路）。可解析对象的
        // 版本比较行为不变（prev_version 仅在 available 分支参与判定与输出）。
        let previous_authority_version = if availability == "available" {
            prev_version.clone()
        } else {
            None
        };
        // change 判定：本次不可用 → unavailable；上次不可用/无记录 → first_observation；
        // 版本相同 → none；版本不同 → changed。
        let change = if availability == "unavailable" {
            "unavailable"
        } else if !prev_available {
            "first_observation"
        } else if prev_version == authority_version {
            "none"
        } else {
            "changed"
        };
        items.push(serde_json::json!({
            "ref": {
                "authority": r#ref.authority,
                "object_type": r#ref.object_type,
                "object_id": r#ref.object_id,
            },
            "canonical_ref": canonical,
            "authority_version": authority_version,
            "previous_authority_version": previous_authority_version,
            "availability": availability,
            "unavailable_reason": unavailable_reason,
            "change": change,
        }));
    }
    Ok(serde_json::Value::Array(items))
}

/// 读取刷新单创建者（P1-01 worker 路径调用者身份）。created_by 由
/// `request_cognition_refresh` 强制写入；缺失 = 持久化完整性故障，fail-closed。
async fn load_refresh_creator(
    pool: &PgPool,
    tenant_id: Uuid,
    refresh_id: Uuid,
) -> Result<super::domain_object::ProductScopeCaller, GoalChatError> {
    let creator: Option<Uuid> = sqlx::query_scalar(
        "SELECT created_by FROM goal_chat.cognition_refresh \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(refresh_id)
    .fetch_optional(pool)
    .await?
    .flatten();
    creator
        .map(|principal_id| super::domain_object::ProductScopeCaller {
            principal_id,
            // 刷新创建者经请求路径核验为 active human 且 Product scope 仅开放
            // 交互人类通道；worker 代行授权沿用可信交互人类口径（与受控发现
            // run_authorized_discovery 一致）。
            caller_scope: crate::authz::CallerScope::TrustedHuman,
        })
        .ok_or(GoalChatError::NotFound("refresh_creator_missing"))
}

/// 执行一次已领取的刷新（worker 入口）。
pub async fn run_cognition_refresh(
    pool: &PgPool,
    claimed: &ClaimedCognitionRefresh,
    meta: &ModelMeta,
    model: &dyn TeamReplyModel,
    registry: &ResolverRegistry,
) -> Result<RefreshOutcome, GoalChatError> {
    // ⓪ P1-01：以刷新单创建者身份执行比较路径的独立 Project 授权。
    //    创建者缺失（完整性故障）→ 终态 failed，不执行任何模型调用。
    let creator = match load_refresh_creator(pool, claimed.tenant_id, claimed.refresh_id).await {
        Ok(creator) => creator,
        Err(_) => {
            finish_refresh(
                pool,
                claimed,
                false,
                None,
                None,
                None,
                Some("refresh_creator_missing"),
            )
            .await?;
            return Ok(RefreshOutcome::Failed);
        }
    };
    // ① 当前认知内容（版本已在领取时定格；内容在此事务外读取仅作 LLM 输入，
    // 写回时的 CAS 才是正确性保证）。
    let cognition = load_subject_cognition(
        pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.subject_id,
    )
    .await?;
    // 比较快照（scope-aware + 调用者独立 Project 授权，P1-01）。前置 Err
    //（GoalChat 行缺失/OwnerScope 不变量破坏——FK/CHECK 下不可达）必须收敛为
    // 终态 failed，不得让 running 单孤儿化（租约到期重领循环）。
    let compared = match build_compared_objects(
        pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.subject_id,
        creator,
        registry,
    )
    .await
    {
        Ok(compared) => compared,
        Err(e) => {
            let code = if matches!(e, GoalChatError::NotFound(_)) {
                "owner_scope_missing"
            } else {
                "compared_objects_query_failed"
            };
            finish_refresh(pool, claimed, false, None, None, None, Some(code)).await?;
            return Ok(RefreshOutcome::Failed);
        }
    };

    // P1-02：legacy digest 隔离（fail-closed）。旧版本（本修复前）写入的
    //    digest 无 [`super::cognition::DIGEST_CONTEXT_POLICY`] 信任标记，无法
    //    证明其内容均来源于授权读取（可能包含历史越权读取时期写入的跨 Project
    //    内容）——**不得作为 current_digest 进入 LLM payload**。
    //    处理策略（不静默清数据）：
    //    - 隔离：payload 中 current_digest 置 null + 显式 quarantine 状态标注，
    //      并指示模型仅依据权威读取结果重建；
    //    - 保留：原 digest 原样留在库中（本流程不删除/不覆写原值）；
    //    - 重建：本次刷新成功即以当前授权 scope 数据重写 digest（chat_finalize
    //      路径同理全量重写并携带信任标记）——重建成功后隔离自然解除；
    //    - 失败：刷新终态 failed，原 digest 保留不变（验收 11/14）。
    let digest_quarantined = cognition
        .raw
        .as_ref()
        .map(|raw| !super::cognition::is_digest_trusted(raw))
        .unwrap_or(false);
    let current_digest = if digest_quarantined {
        serde_json::Value::Null
    } else {
        cognition.raw.clone().unwrap_or(serde_json::Value::Null)
    };
    let mut payload = serde_json::json!({
        "subject_id": claimed.subject_id,
        "current_digest": current_digest,
        "compared_objects": compared,
        "digest_version_before": claimed.digest_version_before,
    });
    let quarantine_note = if digest_quarantined {
        payload["current_digest_status"] = serde_json::json!({
            "quarantined": true,
            "reason": "legacy_digest_unverified",
        });
        "\n\n当前工作认知因来源不可验证已被隔离（不可用）：请仅依据权威读取结果重建工作认知内容，不要引用、复述或保留任何被隔离的旧认知内容。"
    } else {
        ""
    };
    // ② LLM 比较（fenced heartbeat 看护，execution 同款）。
    let turns = vec![
        super::orchestration::ModelTurn {
            role: "system".to_string(),
            content: COGNITION_REFRESH_SYSTEM_PROMPT.to_string(),
        },
        super::orchestration::ModelTurn {
            role: "user".to_string(),
            content: format!(
                "权威读取结果与当前工作认知如下（JSON）：\n\n{payload}\n\n请按系统提示输出 JSON。{quarantine_note}"
            ),
        },
    ];
    let lease_alive = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let hb_pool = pool.clone();
    let hb_claimed = claimed.clone();
    let alive_flag = lease_alive.clone();
    let hb_task = tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(HEARTBEAT_SECS)).await;
            match heartbeat_cognition_refresh(
                &hb_pool,
                hb_claimed.tenant_id,
                hb_claimed.goal_chat_id,
                hb_claimed.refresh_id,
                hb_claimed.claim_generation,
                &hb_claimed.lease_token,
            )
            .await
            {
                Ok(_) => {}
                Err(_) => {
                    alive_flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            }
        }
    });
    let model_result = model.complete(turns, meta.timeout).await;
    if !lease_alive.load(std::sync::atomic::Ordering::SeqCst) {
        hb_task.abort();
        // 租约失效：不写任何终态（新持有者拥有该单）。
        return Ok(RefreshOutcome::Stale);
    }
    hb_task.abort();

    // ③ 模型失败/解析失败 → 终态 failed，原认知不动（验收 11）。
    let raw = match model_result {
        Ok(raw) => raw,
        Err(failure) => {
            let code = match failure {
                super::orchestration::ModelFailure::Configuration(_) => "model_configuration",
                _ => "model_unavailable",
            };
            finish_refresh(pool, claimed, false, None, None, None, Some(code)).await?;
            return Ok(RefreshOutcome::Failed);
        }
    };
    let wire: RefreshEnvelopeWire = match serde_json::from_str(strip_code_fences(&raw)) {
        Ok(wire) => wire,
        Err(_) => {
            finish_refresh(
                pool,
                claimed,
                false,
                None,
                Some(compared),
                None,
                Some("llm_output_unparseable"),
            )
            .await?;
            return Ok(RefreshOutcome::Failed);
        }
    };
    let Some(digest_update) = wire.digest_update else {
        finish_refresh(
            pool,
            claimed,
            false,
            None,
            Some(compared),
            None,
            Some("llm_output_missing_digest_update"),
        )
        .await?;
        return Ok(RefreshOutcome::Failed);
    };
    if !digest_update.objects.is_array() {
        finish_refresh(
            pool,
            claimed,
            false,
            None,
            Some(compared),
            None,
            Some("llm_output_invalid_digest_update"),
        )
        .await?;
        return Ok(RefreshOutcome::Failed);
    }

    // ④ fenced 终态：GoalChat 行锁 → CAS 写回 digest → 记录 completed。
    //    任何一步零行/冲突 → failed，原认知保留。
    let affected: Vec<serde_json::Value> = wire
        .affected
        .into_iter()
        .map(|a| {
            serde_json::json!({
                "ref": a.r#ref,
                "digest_object_keys": a.digest_object_keys,
                "reason": a.reason,
            })
        })
        .collect();
    let content = serde_json::json!({
        "summary": digest_update.summary,
        "objects": digest_update.objects,
        "notes": digest_update.notes,
    });
    let result_json = serde_json::json!({ "affected": affected });
    let mut tx = pool.begin().await?;
    let gc_status: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(claimed.tenant_id)
    .bind(claimed.goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if gc_status.as_deref() != Some("active") {
        drop(tx);
        finish_refresh(
            pool,
            claimed,
            false,
            None,
            Some(compared),
            None,
            Some("goal_chat_not_active"),
        )
        .await?;
        return Ok(RefreshOutcome::Failed);
    }
    let new_version = match write_digest_cas_tx(
        &mut tx,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.subject_id,
        claimed.refresh_id,
        &content,
        claimed.digest_version_before,
    )
    .await
    {
        Ok(v) => v,
        Err(GoalChatError::Conflict("digest_superseded")) => {
            drop(tx);
            finish_refresh(
                pool,
                claimed,
                false,
                None,
                Some(compared),
                None,
                Some("digest_superseded"),
            )
            .await?;
            return Ok(RefreshOutcome::Failed);
        }
        Err(e) => return Err(e),
    };
    let token_hash = hash_token(&claimed.lease_token);
    let finalized: Option<Uuid> = sqlx::query_scalar(
        "UPDATE goal_chat.cognition_refresh \
            SET status = 'completed', \
                digest_version_after = $4, \
                compared_objects = $5, \
                result = $6, \
                finished_at = now(), updated_at = now(), \
                lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status = 'running' AND claim_generation = $7 \
            AND lease_token_hash = $8 AND lease_expires_at > now() \
         RETURNING id",
    )
    .bind(claimed.tenant_id)
    .bind(claimed.goal_chat_id)
    .bind(claimed.refresh_id)
    .bind(new_version)
    .bind(&compared)
    .bind(&result_json)
    .bind(claimed.claim_generation)
    .bind(token_hash.as_slice())
    .fetch_optional(&mut *tx)
    .await?;
    match finalized {
        Some(_) => {
            tx.commit().await?;
            Ok(RefreshOutcome::Completed)
        }
        None => {
            // 租约已易主/失效：本事务回滚（digest CAS 写入一并撤销）。
            Ok(RefreshOutcome::Stale)
        }
    }
}

/// 将已领取的刷新置为终态失败（装配层用：模型解析失败等 runner 前置错误）。
/// 零行（租约已易主）时静默忽略——旧持有者不得再写库。
pub async fn fail_claimed_cognition_refresh(
    pool: &PgPool,
    claimed: &ClaimedCognitionRefresh,
    failure_code: &str,
) {
    let _ = finish_refresh(pool, claimed, false, None, None, None, Some(failure_code)).await;
}

// ───────────────────── OwnerScope 解析（独立复核 R1：错误处理可追踪化）

/// OwnerScope 查询的三分类结果（纯分类，无副作用；独立可测）。
#[derive(Debug)]
pub enum OwnerScopeOutcome {
    /// 查询成功且 OwnerScope 有效（XOR 至少一侧）。
    Scope(Option<Uuid>, Option<Uuid>),
    /// 查询成功但 GoalChat 行缺失，或行存在而双空 scope——FK/XOR CHECK 下的
    /// 数据完整性异常。
    Missing,
    /// 查询本身失败（连接/基础设施故障）。
    QueryFailed(sqlx::Error),
}

/// 领取单 OwnerScope 分类：区分「查询成功但无记录」与「查询本身失败」
///（独立复核 R1 §四.1；不把 DB 错误伪装成 None）。
pub async fn classify_refresh_owner_scope(
    pool: &PgPool,
    claimed: &ClaimedCognitionRefresh,
) -> OwnerScopeOutcome {
    match sqlx::query_as::<_, (Option<Uuid>, Option<Uuid>)>(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(claimed.tenant_id)
    .bind(claimed.goal_chat_id)
    .fetch_optional(pool)
    .await
    {
        Ok(Some((project, product))) if project.is_some() || product.is_some() => {
            OwnerScopeOutcome::Scope(project, product)
        }
        Ok(_) => OwnerScopeOutcome::Missing,
        Err(e) => OwnerScopeOutcome::QueryFailed(e),
    }
}

/// worker 装配层入口：解析已领取刷新的 OwnerScope。
/// - [`OwnerScopeOutcome::Scope`] → 返回 scope（调用方继续模型解析）；
/// - Missing / QueryFailed → **终态 failed**（`owner_scope_missing` /
///   `owner_scope_query_failed`，可追踪）并返回 None，调用方立即停止。
///
/// fail-closed 不变：无有效 scope 的任务不执行任何模型调用；QueryFailed 时
/// fail 写入通常同样失败（DB 故障），记录由日志追踪、租约到期重领后重新
/// 分类，DB 恢复即收敛。
pub async fn resolve_refresh_owner_scope_or_fail(
    pool: &PgPool,
    claimed: &ClaimedCognitionRefresh,
) -> Option<(Option<Uuid>, Option<Uuid>)> {
    match classify_refresh_owner_scope(pool, claimed).await {
        OwnerScopeOutcome::Scope(project, product) => Some((project, product)),
        OwnerScopeOutcome::Missing => {
            tracing::warn!(
                refresh = %claimed.refresh_id,
                "cognition refresh owner scope missing; failing refresh"
            );
            fail_claimed_cognition_refresh(pool, claimed, "owner_scope_missing").await;
            None
        }
        OwnerScopeOutcome::QueryFailed(e) => {
            tracing::warn!(
                error = %e,
                refresh = %claimed.refresh_id,
                "cognition refresh owner-scope query failed; failing refresh"
            );
            fail_claimed_cognition_refresh(pool, claimed, "owner_scope_query_failed").await;
            None
        }
    }
}
