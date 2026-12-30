//! 跨 Subject / Goal-chat 成果发现（S4；HCI-01 基线 §2.5/§2.13/§2.14）。
//!
//! 红线（实现准备设计 V0.2 §4.2 / S0 V0.3 §6）：
//! - **先授权过滤，后匹配**：discovery 查询在数据库层先应用 tenant + 精确
//!   OwnerScope 授权 + retained 资格，再返回最小 metadata——不得全局检索后
//!   由 LLM 过滤（OUT-01/02/04）。
//! - **最小披露**：「找一下」只返回完成匹配所需的最小信息（标题/摘要切片/
//!   来源/匹配理由）；完整正文须通过详情读取，且详情读取**再次**走
//!   `get_output` 的请求时授权（OUT-03：引用不是授权 token）。
//! - retained 资格仅由 `retained_at IS NOT NULL` 判定；maturity 不是门槛。
//! - 授权/DB 错误 fail-closed；无权对象不泄露存在性（连标题都不出现——
//!   因为它们根本不进入候选集）。

use super::{ActingPrincipal, GoalChatError};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

/// 摘要切片长度（最小披露；完整内容只在详情读取）。
pub const SUMMARY_SLICE: usize = 160;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct DiscoveryItem {
    pub output_id: Uuid,
    pub goal_chat_id: Uuid,
    pub source_subject_id: Uuid,
    pub subject_title: Option<String>,
    pub title: String,
    /// 内容摘要切片（最小披露；非完整正文）。
    pub summary: String,
    pub maturity: String,
    /// 匹配理由（title/content——discovery 查询透明的最小说明）。
    pub matched_on: String,
}

/// 授权前置的 retained Outputs 发现（自然语言「找一下」的服务端实现；
/// 编排层的受控 `discovery_query` 与 REST discover 共用本入口）。
///
/// `q` 以包含匹配（ILIKE，转义 %/_/\）应用于 title/content；返回按保留时间
/// 倒序限量条目。调用方无权访问的 Goal-chat/Output **根本不进入候选集**。
pub async fn discover_outputs(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    query: &str,
    limit: i64,
) -> Result<Vec<DiscoveryItem>, GoalChatError> {
    {
        let mut conn = pool.acquire().await?;
        if !super::is_active_human(&mut conn, acting.principal_id).await? {
            return Err(GoalChatError::Forbidden(
                "goal_chat_requires_active_human_principal",
            ));
        }
    }
    let pattern = format!(
        "%{}%",
        query
            .trim()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let limit = limit.clamp(1, 50);
    let scope = pm_application_authz_scope(acting.auth_mode);
    // Project 谓词复用既有 project_visibility_predicate（TrustedHuman =
    // owning-Team 有效人类成员；ExplicitGrant = 显式 project_member 行）。
    // Product 谓词 = active human + product_member(owner|member) + normal。
    let project_pred =
        crate::authz::project_visibility_predicate(scope, "g.owner_project_id", "$3");
    let sql = format!(
        "SELECT o.id AS output_id, o.goal_chat_id, \
                COALESCE(s.id, '00000000-0000-0000-0000-000000000000'::uuid) AS source_subject_id, \
                s.title AS subject_title, o.title AS title, \
                left(o.content, {SUMMARY_SLICE}) AS summary, o.maturity, \
                CASE WHEN o.title ILIKE $2 THEN 'title' ELSE 'content' END AS matched_on \
           FROM goal_chat.output o \
           LEFT JOIN goal_chat.subject_discussion sd \
             ON sd.tenant_id = o.tenant_id AND sd.goal_chat_id = o.goal_chat_id \
            AND sd.id = o.provenance_subject_discussion_id \
           LEFT JOIN goal_chat.subject s \
             ON s.tenant_id = sd.tenant_id AND s.goal_chat_id = sd.goal_chat_id \
            AND s.id = sd.subject_id \
           JOIN goal_chat.goal_chat g \
             ON g.tenant_id = o.tenant_id AND g.id = o.goal_chat_id \
          WHERE o.tenant_id = $1 \
            AND o.retained_at IS NOT NULL \
            AND ( \
                (g.owner_project_id IS NOT NULL AND ({project_pred})) \
             OR (g.owner_product_id IS NOT NULL AND EXISTS ( \
                    SELECT 1 FROM core.product p \
                    JOIN core.product_member pm \
                      ON pm.product_id = p.id AND pm.tenant_id = p.tenant_id \
                    JOIN core.principal pr ON pr.id = pm.principal_id \
                     AND pr.kind = 'human' AND pr.is_active \
                    WHERE p.id = g.owner_product_id AND p.tenant_id = g.tenant_id \
                      AND p.status = 'normal' \
                      AND pm.principal_id = $3 \
                      AND pm.role IN ('owner', 'member')))) \
            AND (o.title ILIKE $2 ESCAPE '\\' OR o.content ILIKE $2 ESCAPE '\\') \
          ORDER BY o.retained_at DESC, o.id DESC \
          LIMIT $4"
    );
    let items: Vec<DiscoveryItem> = sqlx::query_as(&sql)
        .bind(acting.tenant_id)
        .bind(pattern)
        .bind(acting.principal_id)
        .bind(limit)
        .fetch_all(pool)
        .await
        .map_err(|e| {
            eprintln!("DISCOVER_SQL_ERR: {e}");
            e
        })?;
    Ok(items)
}

/// discovery 入口前的 principal 门（AUTH-03）：active human 才能触发发现。
/// 资源无关拒绝 → 403；与 ensure_scope_access 的 principal 门同口径。
fn pm_application_authz_scope(auth_mode: &str) -> crate::authz::CallerScope {
    crate::authz::CallerScope::from_auth_mode(auth_mode)
}
