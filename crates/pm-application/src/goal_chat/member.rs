//! Goal-chat 成员协作执行面（`member_team` 模式；DEV-TASK-168）。
//!
//! 规格真源：设计 V0.1 修订轮 3 §5–§11 + 附录 A/B；授权 DEV-决策-030。
//! fencing 纪律（D5）：`member_assignment` 的全部写语句以父 Execution 的
//! `status='running' AND claim_generation/lease_token_hash/lease_expires_at > now()`
//! **并** `deadline_at IS NULL OR deadline_at > now()` 为前置（§10.1 写入前置校验
//! 内嵌于 EXISTS，零行 = StaleClaim；旧 Worker 的任何写入因谓词失配影响零行）。
//! 锁序：GoalChat → Execution → member_assignment。
//!
//! usage/latency 记账值由 T3 的端口透传填充；本模块写入时保持 NULL（列已由
//! 迁移 0083 备好，不阻塞 T2）。

use super::execution::{hash_token, FencingError};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgPool;
use std::time::Duration;
use uuid::Uuid;

/// 成员状态词表（与迁移 0083 CHECK 一致；cancelled 由 terminalize 写入——本文件常量随 T3 消费）。
#[allow(dead_code)]
pub(crate) mod assignment_status {
    pub const PENDING: &str = "pending";
    pub const RUNNING: &str = "running";
    pub const COMPLETED: &str = "completed";
    pub const FAILED: &str = "failed";
    pub const SKIPPED: &str = "skipped";
    pub const CANCELLED: &str = "cancelled";
}

/// 失败/跳过原因码（设计 §10.4 词表，成员层子集；部分码由 T3 worker/后续路径消费）。
#[allow(dead_code)]
pub(crate) mod failure_code {
    pub const ATTEMPT_BUDGET_EXHAUSTED: &str = "attempt_budget_exhausted";
    pub const CALL_BUDGET_EXHAUSTED: &str = "call_budget_exhausted";
    pub const EXECUTION_DEADLINE_EXCEEDED: &str = "execution_deadline_exceeded";
    pub const MODEL_CONFIGURATION: &str = "model_configuration";
    pub const PROVIDER_DEFINITIVE_REJECTION: &str = "provider_definitive_rejection";
    pub const PROVIDER_TRANSIENT_TIMEOUT: &str = "provider_transient_timeout";
    pub const PROVIDER_TRANSIENT: &str = "provider_transient";
    pub const LLM_OUTPUT_UNPARSEABLE: &str = "llm_output_unparseable";
    pub const MEMBER_DISABLED: &str = "member_disabled";
    pub const UPSTREAM_FAILED: &str = "upstream_failed";
}

/// 成员尝试预算（§7.2：生命周期 2）。
pub(crate) const MAX_MEMBER_ATTEMPTS: i32 = 2;
/// 单 Execution 成员 assignment 数上限（§7.2：应用层 + plan 提示词双重；无 DB 约束）。
pub(crate) const MAX_MEMBER_ASSIGNMENTS: usize = 4;
/// 成员段并发度（§7.1/OD-6：同一波次就绪成员并发执行上限；R-01 落地）。
pub(crate) const MEMBER_CONCURRENCY: usize = 2;

/// 父 Execution 的 fencing 身份（D5：assignment 写入以父租约为围栏）。
#[derive(Clone, Debug)]
pub(crate) struct Fence {
    pub tenant_id: Uuid,
    pub goal_chat_id: Uuid,
    pub execution_id: Uuid,
    pub claim_generation: i64,
    pub lease_token: String,
}

impl Fence {
    pub fn of(
        tenant_id: Uuid,
        goal_chat_id: Uuid,
        execution_id: Uuid,
        claim_generation: i64,
        lease_token: &str,
    ) -> Self {
        Self {
            tenant_id,
            goal_chat_id,
            execution_id,
            claim_generation,
            lease_token: lease_token.to_string(),
        }
    }

    pub(crate) fn token_hash(&self) -> [u8; 32] {
        hash_token(&self.lease_token)
    }
}

/// 计划落库输入（服务端已按 V1–V6 校验后的形态）。
#[derive(Clone, Debug)]
pub(crate) struct PlanAssignmentIn {
    pub member_key: String,
    pub instruction: String,
    pub depends_on: Vec<i32>,
    pub context_spec: String,
}

/// plan 输出的 wire 形态（附录 A.1 第 2 条结构；未知键宽容，必填键严格）。
#[derive(Debug, Deserialize)]
pub(crate) struct PlanWire {
    #[serde(rename = "need_members", alias = "needMembers")]
    pub need_members: bool,
    /// 附录 A.1 的契约线字段（模型被要求输出的一句话理由）；解析期宽容保留，
    /// 当前不落库、不参与校验（WP-F：显式标注未读，避免 dead_code 告警）。
    #[allow(dead_code)]
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub assignments: Vec<PlanAssignmentWire>,
    /// 受控只读请求（DEV-TASK-187 §6：plan 调用放行一轮；原始 JSON 数组，
    /// V1–V12 校验在服务端执行。D8 不变：成员段 / synthesis 段不接受）。
    #[serde(default)]
    pub context_reads: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct PlanAssignmentWire {
    #[serde(rename = "member_key", alias = "memberKey")]
    pub member_key: String,
    #[serde(default = "default_empty")]
    pub instruction: String,
    #[serde(
        rename = "depends_on",
        alias = "dependsOn",
        default = "default_empty_vec"
    )]
    pub depends_on: Vec<i32>,
    #[serde(default = "default_context")]
    pub context: String,
}

fn default_empty() -> String {
    String::new()
}

fn default_empty_vec() -> Vec<i32> {
    Vec::new()
}

fn default_context() -> String {
    "history".to_string()
}

/// 成员输出的 wire 形态（附录 A.2 第 2 条结构）。
#[derive(Debug, Deserialize)]
pub(crate) struct MemberOutputWire {
    #[serde(rename = "findings_markdown", alias = "findingsMarkdown")]
    pub findings_markdown: String,
    #[serde(rename = "key_points", alias = "keyPoints", default)]
    pub key_points: Vec<String>,
    #[serde(rename = "open_questions", alias = "openQuestions", default)]
    pub open_questions: Vec<String>,
    #[serde(default)]
    pub confidence: Option<String>,
    #[serde(default)]
    pub citations: Vec<i64>,
}

impl MemberOutputWire {
    pub fn to_payload(&self) -> Value {
        serde_json::json!({
            "key_points": self.key_points,
            "open_questions": self.open_questions,
            "confidence": self.confidence,
            "citations": self.citations,
        })
    }
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct MemberAssignmentRow {
    pub id: Uuid,
    pub member_key: String,
    pub seq_no: i32,
    pub depends_on: Vec<i32>,
    pub context_spec: String,
    pub instruction: String,
    pub status: String,
    pub attempt_count: i32,
    pub result_findings: Option<String>,
    pub failure_code: Option<String>,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub(crate) struct MemberCatalogRow {
    pub member_key: String,
    pub display_name: String,
    pub role_contract: Value,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnerContext {
    pub tenant_id: Uuid,
    pub project_id: Option<Uuid>,
    pub created_by: Uuid,
}

// ───────────────────────── 计划校验（设计 §6.3 V1–V6）─────────────────────────

/// 返回 Ok(()) 或违反规则的人话原因（用于修正 turn 的错误摘要）。
pub(crate) fn validate_plan(
    wire: &PlanWire,
    catalog: &[MemberCatalogRow],
) -> Result<Vec<PlanAssignmentIn>, String> {
    if wire.need_members && wire.assignments.is_empty() {
        return Err("need_members=true 但 assignments 为空数组".to_string());
    }
    if !wire.need_members && !wire.assignments.is_empty() {
        return Err("need_members=false 时 assignments 必须为空数组".to_string());
    }
    if !wire.need_members {
        return Ok(Vec::new());
    }
    if wire.assignments.len() > MAX_MEMBER_ASSIGNMENTS {
        return Err(format!(
            "assignments 数量 {} 超过上限 {MAX_MEMBER_ASSIGNMENTS}",
            wire.assignments.len()
        ));
    }
    let mut out = Vec::with_capacity(wire.assignments.len());
    for (idx, item) in wire.assignments.iter().enumerate() {
        let seq_no = (idx + 1) as i32;
        let member_key = item.member_key.trim();
        let Some(row) = catalog.iter().find(|c| c.member_key == member_key) else {
            return Err(format!(
                "assignments[{idx}].member_key \"{member_key}\" 不在成员目录或已禁用"
            ));
        };
        if !row.enabled {
            return Err(format!("成员 \"{member_key}\" 已禁用"));
        }
        if out
            .iter()
            .any(|a: &PlanAssignmentIn| a.member_key == member_key)
        {
            return Err(format!("成员 \"{member_key}\" 重复出现"));
        }
        let instruction = item.instruction.trim();
        if instruction.is_empty() || instruction.chars().count() > 2000 {
            return Err(format!("assignments[{idx}].instruction 非空且 ≤2000 字符"));
        }
        for dep in &item.depends_on {
            if *dep <= 0 || *dep >= seq_no {
                return Err(format!(
                    "assignments[{idx}].depends_on 元素 {dep} 必须是更早序号（1..={}）",
                    seq_no - 1
                ));
            }
        }
        let mut unique = item.depends_on.clone();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() != item.depends_on.len() {
            return Err(format!(
                "assignments[{idx}].depends_on 含重复序号（R-04：不归一化，走修正重试）"
            ));
        }
        let deduped = unique;
        let context_spec = item.context.trim();
        if context_spec != "history" && context_spec != "history+upstream" {
            return Err(format!(
                "assignments[{idx}].context 只能是 \"history\" 或 \"history+upstream\""
            ));
        }
        if context_spec == "history+upstream" && deduped.is_empty() {
            return Err(format!(
                "assignments[{idx}].context=\"history+upstream\" 需要 depends_on 非空"
            ));
        }
        out.push(PlanAssignmentIn {
            member_key: member_key.to_string(),
            instruction: instruction.to_string(),
            depends_on: deduped,
            context_spec: context_spec.to_string(),
        });
    }
    Ok(out)
}

// ───────────────────────── fenced 写入面 ─────────────────────────

/// 计划落库（V6：INSERT 以父 fencing + deadline 前置；幂等回读——已存在则零插入）。
/// 返回是否实际写入（false = 重放）。
pub(crate) async fn insert_plan_assignments_tx(
    tx: &mut sqlx::PgConnection,
    fence: &Fence,
    assignments: &[PlanAssignmentIn],
) -> Result<bool, FencingError> {
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM goal_chat.member_assignment \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND execution_id = $3)",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    if exists {
        return Ok(false);
    }
    for (idx, item) in assignments.iter().enumerate() {
        let seq_no = (idx + 1) as i32;
        let result = sqlx::query(
            "INSERT INTO goal_chat.member_assignment \
               (tenant_id, goal_chat_id, execution_id, member_key, seq_no, instruction, \
                depends_on, context_spec) \
             SELECT $1, $2, $3, $4, $5, $6, $7, $8 \
             WHERE EXISTS ( \
                 SELECT 1 FROM goal_chat.execution e \
                  WHERE e.id = $3 AND e.tenant_id = $1 AND e.goal_chat_id = $2 \
                    AND e.status = 'running' AND e.claim_generation = $9 \
                    AND e.lease_token_hash = $10 AND e.lease_expires_at > now() \
                    AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
        )
        .bind(fence.tenant_id)
        .bind(fence.goal_chat_id)
        .bind(fence.execution_id)
        .bind(&item.member_key)
        .bind(seq_no)
        .bind(&item.instruction)
        .bind(&item.depends_on)
        .bind(&item.context_spec)
        .bind(fence.claim_generation)
        .bind(fence.token_hash().as_slice())
        .execute(&mut *tx)
        .await
        .map_err(|_| FencingError::Db)?;
        if result.rows_affected() == 0 {
            return Err(FencingError::StaleClaim);
        }
    }
    Ok(true)
}

/// 重领恢复步（§7.3）：先以 fencing 触碰 Execution 行（校验本 worker 仍持有效
/// 租约且未过 deadline），随后 `running → pending` 与预算耗尽终态化。
pub(crate) async fn resume_assignments_tx(
    tx: &mut sqlx::PgConnection,
    fence: &Fence,
) -> Result<(), FencingError> {
    let touched = sqlx::query(
        "UPDATE goal_chat.execution SET updated_at = now() \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status = 'running' AND claim_generation = $4 \
            AND lease_token_hash = $5 AND lease_expires_at > now() \
            AND (deadline_at IS NULL OR deadline_at > now())",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    if touched.rows_affected() == 0 {
        return Err(FencingError::StaleClaim);
    }
    // 恢复步 1：running → pending（attempt_count 不变；终态行永不触碰）。
    sqlx::query(
        "UPDATE goal_chat.member_assignment \
            SET status = 'pending', updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND execution_id = $3 \
            AND status = 'running'",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    // 恢复步 2：退回后已超尝试预算的节点直接终态化（不重跑）。
    sqlx::query(
        "UPDATE goal_chat.member_assignment \
            SET status = 'failed', \
                failure_code = 'attempt_budget_exhausted', \
                failure_detail = 'attempt budget exhausted before resume', \
                finished_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND execution_id = $3 \
            AND status = 'pending' AND attempt_count >= $4",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(MAX_MEMBER_ATTEMPTS)
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    Ok(())
}

/// pending → running（attempt_count + 1）。前置：上游全部 completed（调用方已验）。
pub(crate) async fn start_assignment(
    pool: &PgPool,
    fence: &Fence,
    assignment_id: Uuid,
) -> Result<(), FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET status = 'running', attempt_count = attempt_count + 1, updated_at = now() \
          WHERE m.id = $4 AND m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status = 'pending' AND m.attempt_count < $5 \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $6 \
                   AND e.lease_token_hash = $7 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(assignment_id)
    .bind(MAX_MEMBER_ATTEMPTS)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(pool)
    .await
    .map_err(|_| FencingError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(FencingError::StaleClaim);
    }
    Ok(())
}

/// 同任务内重试的第二跳：attempt_count + 1（保持行状态为 running）。
pub(crate) async fn bump_assignment_attempt(
    pool: &PgPool,
    fence: &Fence,
    assignment_id: Uuid,
) -> Result<(), FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET attempt_count = attempt_count + 1, updated_at = now() \
          WHERE m.id = $4 AND m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status = 'running' AND m.attempt_count < $5 \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $6 \
                   AND e.lease_token_hash = $7 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(assignment_id)
    .bind(MAX_MEMBER_ATTEMPTS)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(pool)
    .await
    .map_err(|_| FencingError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(FencingError::StaleClaim);
    }
    Ok(())
}

/// running → completed（结果 + usage/latency 记账落行——R-02：0083 列全链路
/// 写入者；此前申报「由 T3 透传」与实际代码不符，本提交真正落地）。
#[allow(clippy::too_many_arguments)]
pub(crate) async fn complete_assignment(
    pool: &PgPool,
    fence: &Fence,
    assignment_id: Uuid,
    findings: &str,
    payload: &Value,
    provider_name: &str,
    model_name: &str,
    usage_prompt_tokens: Option<i64>,
    usage_completion_tokens: Option<i64>,
    latency_ms: Option<i64>,
) -> Result<(), FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET status = 'completed', result_findings = $5, result_payload = $6, \
                provider_name = $7, model_name = $8, \
                usage_prompt_tokens = $9, usage_completion_tokens = $10, latency_ms = $11, \
                finished_at = now(), updated_at = now() \
          WHERE m.id = $4 AND m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status = 'running' \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $12 \
                   AND e.lease_token_hash = $13 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(assignment_id)
    .bind(findings)
    .bind(payload)
    .bind(provider_name)
    .bind(model_name)
    .bind(usage_prompt_tokens)
    .bind(usage_completion_tokens)
    .bind(latency_ms)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(pool)
    .await
    .map_err(|_| FencingError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(FencingError::StaleClaim);
    }
    Ok(())
}

/// running/pending → failed（同事务审计由调用方在 commit 前追加）。
pub(crate) async fn fail_assignment_tx(
    tx: &mut sqlx::PgConnection,
    fence: &Fence,
    assignment_id: Uuid,
    failure_code: &str,
    failure_detail: Option<&str>,
) -> Result<(), FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET status = 'failed', failure_code = $5, failure_detail = $6, \
                finished_at = now(), updated_at = now() \
          WHERE m.id = $4 AND m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status IN ('pending', 'running') \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $7 \
                   AND e.lease_token_hash = $8 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(assignment_id)
    .bind(failure_code)
    .bind(failure_detail)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    if updated.rows_affected() == 0 {
        return Err(FencingError::StaleClaim);
    }
    Ok(())
}

/// 单遍跳过：pending 且直接依赖存在 failed/skipped 的节点 → skipped。
/// 调用方循环至零行（DAG 深度 ≤ 4，传递闭包最多 3 遍）。
pub(crate) async fn skip_pending_dependents_tx(
    tx: &mut sqlx::PgConnection,
    fence: &Fence,
    failure_code: &str,
) -> Result<u64, FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET status = 'skipped', failure_code = $4, \
                failure_detail = 'skipped: ' || $4, \
                finished_at = now(), updated_at = now() \
          WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status = 'pending' \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.member_assignment d \
                 WHERE d.tenant_id = m.tenant_id AND d.goal_chat_id = m.goal_chat_id \
                   AND d.execution_id = m.execution_id \
                   AND m.depends_on @> ARRAY[d.seq_no] \
                   AND d.status IN ('failed', 'skipped')) \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $5 \
                   AND e.lease_token_hash = $6 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(failure_code)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    Ok(updated.rows_affected())
}

/// 调用预算触发的批量跳过：全部剩余 pending → skipped。
pub(crate) async fn skip_all_pending_tx(
    tx: &mut sqlx::PgConnection,
    fence: &Fence,
) -> Result<u64, FencingError> {
    let updated = sqlx::query(
        "UPDATE goal_chat.member_assignment m \
            SET status = 'skipped', failure_code = 'call_budget_exhausted', \
                failure_detail = 'lifetime call budget exhausted before member start', \
                finished_at = now(), updated_at = now() \
          WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
            AND m.status = 'pending' \
            AND EXISTS ( \
                SELECT 1 FROM goal_chat.execution e \
                 WHERE e.id = m.execution_id AND e.tenant_id = m.tenant_id \
                   AND e.goal_chat_id = m.goal_chat_id \
                   AND e.status = 'running' AND e.claim_generation = $4 \
                   AND e.lease_token_hash = $5 AND e.lease_expires_at > now() \
                   AND (e.deadline_at IS NULL OR e.deadline_at > now()))",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .bind(fence.claim_generation)
    .bind(fence.token_hash().as_slice())
    .execute(&mut *tx)
    .await
    .map_err(|_| FencingError::Db)?;
    Ok(updated.rows_affected())
}

// ───────────────────────── 读取面 ─────────────────────────

/// 按 seq_no 升序取该 Execution 的全部分派行。
pub(crate) async fn fetch_assignments(
    pool: &PgPool,
    fence: &Fence,
) -> Result<Vec<MemberAssignmentRow>, super::GoalChatError> {
    sqlx::query_as(
        "SELECT id, member_key, seq_no, depends_on, context_spec, instruction, \
                status, attempt_count, result_findings, failure_code \
           FROM goal_chat.member_assignment \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND execution_id = $3 \
          ORDER BY seq_no ASC",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .fetch_all(pool)
    .await
    .map_err(Into::into)
}

/// 成员目录（全局表，无租户列——设计 §5；禁用行为在 plan 校验阶段拒绝）。
pub(crate) async fn fetch_member_catalog(
    pool: &PgPool,
) -> Result<Vec<MemberCatalogRow>, super::GoalChatError> {
    sqlx::query_as(
        "SELECT member_key, display_name, role_contract, enabled \
           FROM goal_chat.team_member \
          ORDER BY member_key",
    )
    .fetch_all(pool)
    .await
    .map_err(Into::into)
}

/// 归属与审计主体（audit actor = goal_chat.created_by，设计 §10.5）。
pub(crate) async fn fetch_owner_context(
    pool: &PgPool,
    tenant_id: Uuid,
    goal_chat_id: Uuid,
) -> Result<OwnerContext, super::GoalChatError> {
    let row: Option<(Option<Uuid>, Uuid)> = sqlx::query_as(
        "SELECT owner_project_id, created_by \
           FROM goal_chat.goal_chat \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(pool)
    .await?;
    row.map(|(project_id, created_by)| OwnerContext {
        tenant_id,
        project_id,
        created_by,
    })
    .ok_or(super::GoalChatError::NotFound("goal_chat_not_found"))
}

/// 生命周期账（member_team 专属总账）：是否已过期。
pub(crate) async fn execution_deadline_passed(
    pool: &PgPool,
    fence: &Fence,
) -> Result<bool, super::GoalChatError> {
    let passed: bool = sqlx::query_scalar(
        "SELECT COALESCE(deadline_at <= now(), false) \
           FROM goal_chat.execution \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2",
    )
    .bind(fence.tenant_id)
    .bind(fence.goal_chat_id)
    .bind(fence.execution_id)
    .fetch_one(pool)
    .await
    .map_err(super::GoalChatError::Db)?;
    Ok(passed)
}

/// 生命周期调用预算口径（§7.2：call_no = 成功调用数）。
pub(crate) async fn max_call_no(pool: &PgPool, fence: &Fence) -> Result<i64, super::GoalChatError> {
    let max: Option<i64> = sqlx::query_scalar(
        "SELECT MAX(call_no)::bigint FROM goal_chat.context_manifest \
          WHERE tenant_id = $1 AND execution_id = $2",
    )
    .bind(fence.tenant_id)
    .bind(fence.execution_id)
    .fetch_one(pool)
    .await
    .map_err(super::GoalChatError::Db)?;
    Ok(max.unwrap_or(0))
}

/// 成员调用的可接受等待（同任务内 transient 重试退避；attempt 预算 2 下
/// 至多一次重试——§10.3 的 8s 次轮退避随预算不可达，R-06 已移除，设计侧
/// 随 T3 派发澄清口径）。
pub(crate) const MEMBER_RETRY_BACKOFF_FIRST: Duration = Duration::from_secs(2);
