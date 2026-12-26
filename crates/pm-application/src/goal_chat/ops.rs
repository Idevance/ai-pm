//! DEV-TASK-168 T4：Execution/分派读面、Execution 级取消与协作模式切换
//! （API 服务层）。规格：设计 V0.1 修订轮 3 §10.2/§11（D19-2 execution 读
//! 端点、OD-2 AssignmentView 安全子集、OD-3 逐执行取消）；授权每请求经
//! [`load_goal_chat`] → `ensure_scope_access` 重授（IV-ACCESS-001 现行谓词）。
//!
//! 审计：取消 = `goal_chat_execution_cancelled`（actor = 用户
//! AuditActor::identified，API 层注入 identity_id；§10.5）。

use super::member;
use super::{load_goal_chat, ActingPrincipal, GoalChatError};
use crate::actor::AuditActor;
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

/// PATCH 目标模式词表（§11.1）。
pub const COLLABORATION_MODES: [&str; 2] = ["single_lead", "member_team"];

/// Execution 详情视图（GET 端点；append 响应同步携带——§11.2 安全子集增量）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct ExecutionDetailView {
    pub id: Uuid,
    pub status: String,
    pub attempt_count: i32,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
    pub collaboration_mode: String,
    pub failure_code: Option<String>,
    pub failure_detail: Option<String>,
    pub deadline_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// 成员参与视图（OD-2 安全子集：无 instruction / result_payload / plan 原文；
/// summary = result_findings 前 240 个 Unicode 字符截断追加「…」；执行中
/// summary=None）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AssignmentView {
    pub id: Uuid,
    pub seq_no: i32,
    pub member_key: String,
    pub display_name: String,
    pub status: String,
    pub summary: Option<String>,
    pub failure_code: Option<String>,
}

fn slice_summary(findings: Option<&String>) -> Option<String> {
    findings.map(|f| {
        let mut chars = f.chars();
        let cut: String = chars.by_ref().take(240).collect();
        if chars.next().is_some() {
            format!("{cut}…")
        } else {
            cut
        }
    })
}

/// Execution 详情（D19-2）：先经 OwnerScope 授权（load_goal_chat →
/// ensure_scope_access），再按租户读取；不存在（含跨租户）→ 404 同口径。
pub async fn get_execution_detail(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    execution_id: Uuid,
) -> Result<ExecutionDetailView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    sqlx::query_as(
        "SELECT e.id, e.status, e.attempt_count, e.created_at, e.updated_at, \
                COALESCE(g.collaboration_mode, 'single_lead') AS collaboration_mode, \
                e.failure_code, e.failure_detail, e.deadline_at \
           FROM goal_chat.execution e \
           JOIN goal_chat.goal_chat g ON g.tenant_id = e.tenant_id AND g.id = e.goal_chat_id \
          WHERE e.tenant_id = $1 AND e.goal_chat_id = $2 AND e.id = $3",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .fetch_optional(pool)
    .await?
    .ok_or(GoalChatError::NotFound("goal_chat_execution_not_found"))
}

/// 成员参与列表（OD-2）：执行中 summary=None；终态后 summary 为切片。
pub async fn list_assignments(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    execution_id: Uuid,
) -> Result<Vec<AssignmentView>, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let rows: Vec<(
        Uuid,
        i32,
        String,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
    )> = sqlx::query_as(
        "SELECT m.id, m.seq_no, m.member_key, t.display_name, m.status, \
                    m.result_findings, m.failure_code \
               FROM goal_chat.member_assignment m \
               LEFT JOIN goal_chat.team_member t ON t.member_key = m.member_key \
              WHERE m.tenant_id = $1 AND m.goal_chat_id = $2 AND m.execution_id = $3 \
              ORDER BY m.seq_no ASC",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(
            |(id, seq_no, member_key, display, status, findings, failure_code)| {
                let terminal = status == "completed" || status == "failed" || status == "skipped";
                AssignmentView {
                    id,
                    seq_no,
                    display_name: display.unwrap_or_else(|| member_key.clone()),
                    member_key,
                    summary: if terminal {
                        slice_summary(findings.as_ref())
                    } else {
                        None
                    },
                    status,
                    failure_code,
                }
            },
        )
        .collect())
}

/// Execution 级取消（OD-3）：锁序 GoalChat → Execution → member_assignment；
/// fenced：仅 queued/running 可取消，终态 → 409 `goal_chat_execution_not_active`；
/// 聚合终态 → 409 `goal_chat_not_active`；非终态 assignment 同事务置
/// cancelled + finished_at（§10.2）。审计 goal_chat_execution_cancelled
///（Project scope 走 append_audit；Product scope 走 append_audit_product；
/// actor = API 层注入的用户 [`AuditActor`]）。
pub async fn cancel_execution(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    actor: &AuditActor,
    goal_chat_id: Uuid,
    execution_id: Uuid,
) -> Result<ExecutionDetailView, GoalChatError> {
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let mut tx = pool.begin().await?;
    let owner = member::fetch_owner_context(pool, acting.tenant_id, goal_chat_id).await?;
    // 锁序第一步：GoalChat 行（终态聚合无在途执行可取消）。
    let gc: Option<String> = sqlx::query_scalar(
        "SELECT status FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .fetch_optional(&mut *tx)
    .await?;
    if gc.as_deref() != Some("active") {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    let updated = sqlx::query(
        "UPDATE goal_chat.execution \
            SET status = 'cancelled', finished_at = now(), updated_at = now(), \
                lease_token_hash = NULL, lease_owner = NULL, lease_expires_at = NULL \
          WHERE id = $3 AND tenant_id = $1 AND goal_chat_id = $2 \
            AND status IN ('queued', 'running') \
          RETURNING id",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .execute(&mut *tx)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(GoalChatError::Conflict("goal_chat_execution_not_active"));
    }
    sqlx::query(
        "UPDATE goal_chat.member_assignment \
            SET status = 'cancelled', failure_code = NULL, failure_detail = NULL, \
                finished_at = now(), updated_at = now() \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND execution_id = $3 \
            AND status IN ('pending', 'running')",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(execution_id)
    .execute(&mut *tx)
    .await?;
    match owner.project_id {
        Some(project_id) => {
            crate::pm_write::append_audit(
                &mut tx,
                project_id,
                actor,
                "goal_chat_execution_cancelled",
                "goal_chat_execution",
                Some(execution_id),
            )
            .await?;
        }
        None => {
            crate::pm_write::append_audit_product(
                &mut tx,
                owner.tenant_id,
                actor,
                "goal_chat_execution_cancelled",
                "goal_chat_execution",
                Some(execution_id),
            )
            .await?;
        }
    }
    tx.commit().await?;
    get_execution_detail(pool, acting, goal_chat_id, execution_id).await
}

/// PATCH collaboration-mode（§11.1）：任意时刻可切（影响下一次 Execution；
/// in-flight 按 claim 时读出的模式走完——R7 模式切换语义）；聚合终态 409。
pub async fn set_collaboration_mode(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    goal_chat_id: Uuid,
    mode: &str,
) -> Result<(), GoalChatError> {
    if !COLLABORATION_MODES.contains(&mode) {
        return Err(GoalChatError::Validation("invalid_collaboration_mode"));
    }
    load_goal_chat(pool, acting, goal_chat_id).await?;
    let updated = sqlx::query(
        "UPDATE goal_chat.goal_chat \
            SET collaboration_mode = $3, updated_at = now() \
          WHERE tenant_id = $1 AND id = $2 AND status = 'active'",
    )
    .bind(acting.tenant_id)
    .bind(goal_chat_id)
    .bind(mode)
    .execute(pool)
    .await?;
    if updated.rows_affected() == 0 {
        return Err(GoalChatError::Conflict("goal_chat_not_active"));
    }
    Ok(())
}
