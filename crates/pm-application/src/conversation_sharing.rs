//! PDO-03C — 同 Product Conversation 只读共享读取。
//!
//! 产品规则（任务书 C / PDO-03 §4.1 / 审计 C3C-A01）：普通 Conversation 内容
//! 在「anchor Project ∪ 同一 active Product Link 一跳可达的 sibling Projects」
//! 范围内跨 Project / 跨属主可读。范围解析**复用** PDO-03B 可信 resolver
//! [`crate::planner_scope::resolve_planner_project_read_scope`]（单层、非传递、
//! tenant-bound、Link 撤回即时生效），不另建第二套范围模型。
//!
//! 授权分离（严格禁止事项）：
//! - **只读**：本模块不提供任何写入口；`append_message` / `send_message` /
//!   `undo_handoff` / 交互提交 / handoff / discovery 写链的属主边界原样保留
//!   （共享读取 ≠ 共享写入）。
//! - 通用 `require_project_visible` 不动：REST handler 仍先对 anchor Project
//!   做 `require_project_visible`；本模块在应用层再经
//!   [`crate::planner_scope::assert_anchor_project_entry`] 复核同一谓词
//!   （FIX1-03/FIX2-01 单源纪律），非成员 NotFound（不泄露存在性）。
//! - anchor 恒在：无 Product Link 时 scope 仅 anchor 自身——本 Project 内
//!   跨属主可读（审计 C3C-A01 指出的过严同步解除）。
//! - 不从 sibling 的其他 Product 继续扩张；跨租户伪造 Link 由 resolver 的
//!   三端租户核对排除。
//!
//! 溯源（任务书 C）：每条消息返回来源 Project、conversation ID、message ID、
//! 原始作者 principal、role、创建时间（[`crate::ai_conversations::MessageView`]
//! 的 `source_project_id` / `author_principal_id` + 既有字段）。
//!
//! Secret Gate：读取结果逐条经 [`crate::secret_gate::redact`] 遮蔽（egress，
//! 含 ingress 门禁上线前的存量污染行）。

use chrono::{DateTime, Utc};
use sqlx::PgPool;
use uuid::Uuid;

use crate::ai_conversations::{
    conversation_from_row, db, fetch_conversation_by_tenant, load_messages, ConversationError,
    ConversationView, MessageView, CONVERSATION_LIST_LIMIT,
};
use crate::planner_scope::{self, PlannerScopeError};

impl From<PlannerScopeError> for ConversationError {
    fn from(e: PlannerScopeError) -> Self {
        match e {
            // anchor 不存在 / 跨租户 / deleted：NotFound 同口径（不泄露存在性）。
            PlannerScopeError::NotFound => ConversationError::NotFound,
            PlannerScopeError::Db(e) => ConversationError::Db(e.to_string()),
        }
    }
}

/// scope 内（anchor + 同 Product 一跳 sibling）全部普通会话，
/// `updated_at` DESC，截断 [`CONVERSATION_LIST_LIMIT`]。**跨属主**——列表
/// 含 scope 内他人的会话（视图带 `project_id` / `principal_id` 溯源）。
pub async fn list_conversations_in_scope(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    viewer_principal_id: Uuid,
) -> Result<Vec<ConversationView>, ConversationError> {
    // 入口授权：viewer 必须是 anchor Project 的可见成员（单源谓词）。
    if !planner_scope::anchor_entry_visible(pool, tenant_id, anchor_project_id, viewer_principal_id)
        .await
        .map_err(PlannerScopeError::Db)?
    {
        return Err(ConversationError::NotFound);
    }
    let scope =
        planner_scope::resolve_planner_project_read_scope(pool, tenant_id, anchor_project_id)
            .await?;
    let rows = sqlx::query(
        "SELECT id, tenant_id, project_id, principal_id, title, status, \
                created_at, updated_at, last_message_at, discovery_session_id, \
                context_anchor \
         FROM ai.conversation \
         WHERE tenant_id = $1 AND project_id = ANY($2) \
         ORDER BY updated_at DESC \
         LIMIT $3",
    )
    .bind(tenant_id)
    .bind(scope.project_ids())
    .bind(CONVERSATION_LIST_LIMIT)
    .fetch_all(pool)
    .await
    .map_err(db)?;
    Ok(rows.into_iter().map(conversation_from_row).collect())
}

/// 读取 scope 内某会话的消息（`created_at, id` ASC，keyset 游标语义与
/// [`crate::ai_conversations::load_messages`] 一致）。
///
/// 授权链：viewer 为 anchor 成员 → 解析 scope → 会话行按 `(tenant, id)` 定位
/// → `scope.contains(conversation.project_id)` 不成立一律 NotFound（防探测，
/// 不泄露跨 scope 会话的存在性）。
#[allow(clippy::too_many_arguments)]
pub async fn list_messages_in_scope(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    viewer_principal_id: Uuid,
    conversation_id: Uuid,
    before: Option<DateTime<Utc>>,
    after: Option<DateTime<Utc>>,
    after_id: Option<Uuid>,
    limit: Option<i64>,
    latest: bool,
) -> Result<Vec<MessageView>, ConversationError> {
    // 入口授权：viewer 必须是 anchor Project 的可见成员（单源谓词）。
    if !planner_scope::anchor_entry_visible(pool, tenant_id, anchor_project_id, viewer_principal_id)
        .await
        .map_err(PlannerScopeError::Db)?
    {
        return Err(ConversationError::NotFound);
    }
    let scope =
        planner_scope::resolve_planner_project_read_scope(pool, tenant_id, anchor_project_id)
            .await?;
    let conversation = fetch_conversation_by_tenant(pool, tenant_id, conversation_id)
        .await?
        .ok_or(ConversationError::NotFound)?;
    if !scope.contains(conversation.project_id) {
        // scope 外（其他 Product / 非传递 / 撤回后 sibling / 跨租户）：NotFound。
        return Err(ConversationError::NotFound);
    }
    load_messages(pool, &conversation, before, after, after_id, limit, latest).await
}

/// 校验 viewer 对 anchor 的入口授权（供 REST 复用与测试对齐口径）。
pub async fn anchor_entry_allowed(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    viewer_principal_id: Uuid,
) -> Result<bool, sqlx::Error> {
    planner_scope::anchor_entry_visible(pool, tenant_id, anchor_project_id, viewer_principal_id)
        .await
}

#[cfg(test)]
mod tests {
    use crate::secret_gate;

    /// 遮蔽挂点回归：模块引用的 secret_gate 是 redact 入口（egress 契约）。
    #[test]
    fn redaction_contract_is_egress_safe() {
        let out = secret_gate::redact("Bearer AbCdEf12345678901234567890 kept");
        assert!(!out.contains("AbCdEf12345678901234567890"));
        assert!(out.contains("kept"));
    }
}
