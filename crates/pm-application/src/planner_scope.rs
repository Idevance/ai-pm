//! PDO-03B — Product-scoped Planner 只读读取范围解析器（单层、非传递、可信输入）。
//!
//! 语义（任务书 `PDO-03B-PRODUCT-SCOPED-PLANNER-READ-RESOLVER-TASK.md` §3 / PDO-03 §19）：
//!
//! - **输入只来自可信应用上下文**（已验证的 tenant/project 执行上下文），不由 LLM
//!   检索计划或用户可控列表提供；调用方（Planner Context Assembly）须先完成
//!   anchor Project 的入口授权。
//! - scope = anchor Project 自身 ∪ 与 anchor 共享**至少一条有效 Product Link**
//!   （`core.product_project_link.withdrawn_at IS NULL`，migration 0047 语义）的
//!   直接 sibling Projects。**不从 sibling 的其他 Product 继续扩张**（单层）。
//! - 排除 `status='deleted'` 软删终态 Project（0062）；Closed/暂停/归档不拦
//!   历史普通内容读取（执行门禁 ≠ 历史读取门禁）。
//! - 全程租户硬约束（SQL 级 `tenant_id` 绑定 + join 双端校验）。
//! - **只读**：不返回任何写授权；不做 `core.product_member` 内容 ACL 检查
//!   （Product Membership 仍是治理身份）；不触碰 `require_project_visible`
//!   等通用入口。
//! - 不缓存：每次实时查询；Link 撤回后下一次解析立即生效。
//!
//! 复用边界：不新建 Product / Member / Link 表；`delivery.task_product` 是
//! Task→Product 业务受益关联，与本项目范围无关。

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

// ─────────────────────────────────────────────────────────── 错误

#[derive(Debug, thiserror::Error)]
pub enum PlannerScopeError {
    /// anchor 不存在 / 租户不符 / 已 deleted——一律 NotFound（不泄漏存在性，
    /// 与 `require_project_visible` 同口径）。
    #[error("project not found")]
    NotFound,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

// ─────────────────────────────────────────────────────────── 行与载荷

/// 单条 Link provenance：Evidence 可追溯「由哪个 Product / 哪条 Link 纳入 scope」。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PlannerScopeLinkProvenance {
    pub link_id: Uuid,
    pub product_id: Uuid,
    pub product_key: String,
    pub product_name: String,
    pub linked_at: DateTime<Utc>,
}

/// scope 内的一个 Project（anchor 或 sibling）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerScopeProject {
    pub project_id: Uuid,
    pub code: String,
    pub name: String,
    /// 原生生命周期状态（active/closed/planning/initializing；deleted 永不出现）。
    pub status: String,
    /// 纳入本 scope 的全部有效 Link。无 Product Link 的 anchor 为空集；
    /// 多共同 Product 时多条（provenance 不因去重丢失）。
    pub links: Vec<PlannerScopeLinkProvenance>,
}

/// 已解析的 Planner 只读读取范围。构造点是 [`resolve_planner_project_read_scope`]
/// （数据库事实解析，外部不可手造——与 `ValidatedPlan` 同纪律）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerProjectReadScope {
    pub tenant_id: Uuid,
    pub anchor_project_id: Uuid,
    /// 稳定排序（code, project_id）；anchor 恒在。
    pub projects: Vec<PlannerScopeProject>,
}

impl PlannerProjectReadScope {
    /// 该 Project 是否在 scope 内（sibling 读取授权的唯一判据）。
    pub fn contains(&self, project_id: Uuid) -> bool {
        self.projects.iter().any(|p| p.project_id == project_id)
    }

    /// scope 内全部 Project ID（稳定序）。
    pub fn project_ids(&self) -> Vec<Uuid> {
        self.projects.iter().map(|p| p.project_id).collect()
    }

    /// 某 Project 的 Link provenance（不在 scope 内 → None）。
    pub fn provenance_of(&self, project_id: Uuid) -> Option<&[PlannerScopeLinkProvenance]> {
        self.projects
            .iter()
            .find(|p| p.project_id == project_id)
            .map(|p| p.links.as_slice())
    }
}

// ─────────────────────────────────────────────────────────── 解析

/// anchor 自身（存在性 + 租户 + 非 deleted；读取 scope 不看成员关系——入口授权
/// 由调用方先行完成，此处只核数据库事实）。
const SQL_ANCHOR: &str = "SELECT id, code, name, status \
     FROM core.project \
    WHERE id = $1 AND tenant_id = $2 AND status <> 'deleted'";

/// anchor 的有效 Product Links 直接触达的全部 Projects（含 anchor 自身的 Link 行，
/// 作 anchor provenance）。双层租户约束：`l.tenant_id = $2` + `pr.tenant_id = l.tenant_id`
/// ——伪造跨租户 Link 行（tenant 与 project 不同租户）由 join 双端校验排除。
const SQL_SCOPE_LINKS: &str = "SELECT l.project_id, pr.code, pr.name, pr.status, \
        l.id AS link_id, l.product_id, p.key AS product_key, p.name AS product_name, \
        l.created_at AS linked_at \
   FROM core.product_project_link l \
   JOIN core.product p ON p.id = l.product_id \
   JOIN core.project pr ON pr.id = l.project_id AND pr.tenant_id = l.tenant_id \
  WHERE l.tenant_id = $2 \
    AND l.withdrawn_at IS NULL \
    AND pr.status <> 'deleted' \
    AND l.product_id IN ( \
          SELECT product_id FROM core.product_project_link \
           WHERE project_id = $1 AND tenant_id = $2 AND withdrawn_at IS NULL) \
  ORDER BY l.created_at, l.id";

/// 解析 anchor Project 的 Planner 只读读取范围（实时查询，不缓存）。
///
/// 单层语义：只沿 anchor 自己的有效 Link 的 Product 各扩一层；子查询锚定
/// anchor 的 `project_id`，sibling 的其他 Product 不进入展开集合。
pub async fn resolve_planner_project_read_scope(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
) -> Result<PlannerProjectReadScope, PlannerScopeError> {
    // ① anchor 事实（不存在 / 跨租户 / deleted → NotFound）。
    let anchor: Option<(Uuid, String, String, String)> = sqlx::query_as(SQL_ANCHOR)
        .bind(anchor_project_id)
        .bind(tenant_id)
        .fetch_optional(pool)
        .await?;
    let Some((anchor_id, code, name, status)) = anchor else {
        return Err(PlannerScopeError::NotFound);
    };

    // ② 单层 Link 展开（含 anchor 自身 Link 行）。
    let rows: Vec<PlannerScopeLinkRow> = sqlx::query_as(SQL_SCOPE_LINKS)
        .bind(anchor_id)
        .bind(tenant_id)
        .fetch_all(pool)
        .await?;

    // ③ 按 Project 归并（多条共同 Product → provenance 合并，不重复建 entry）。
    let mut by_project: BTreeMap<Uuid, PlannerScopeProject> = BTreeMap::new();
    for row in rows {
        let entry = by_project
            .entry(row.project_id)
            .or_insert_with(|| PlannerScopeProject {
                project_id: row.project_id,
                code: row.code.clone(),
                name: row.name.clone(),
                status: row.status.clone(),
                links: Vec::new(),
            });
        entry.links.push(PlannerScopeLinkProvenance {
            link_id: row.link_id,
            product_id: row.product_id,
            product_key: row.product_key,
            product_name: row.product_name,
            linked_at: row.linked_at,
        });
    }

    // ④ anchor 恒在（无 Product Link 的独立 Project → 仅自身，links 为空）。
    by_project
        .entry(anchor_id)
        .or_insert_with(|| PlannerScopeProject {
            project_id: anchor_id,
            code: code.clone(),
            name,
            status,
            links: Vec::new(),
        });

    // ⑤ 稳定排序：(code, project_id)；provenance 保持 Link created_at, id 序。
    let mut projects: Vec<PlannerScopeProject> = by_project.into_values().collect();
    projects.sort_by(|a, b| a.code.cmp(&b.code).then(a.project_id.cmp(&b.project_id)));

    Ok(PlannerProjectReadScope {
        tenant_id,
        anchor_project_id: anchor_id,
        projects,
    })
}

/// scope Link 行（查询中间态）。
#[derive(Debug, sqlx::FromRow)]
struct PlannerScopeLinkRow {
    project_id: Uuid,
    code: String,
    name: String,
    status: String,
    link_id: Uuid,
    product_id: Uuid,
    product_key: String,
    product_name: String,
    linked_at: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// provenance 合并语义的纯逻辑回归：同一 Project 的多条共同 Product Link
    /// 不得拆成多个 entry（去重不丢 provenance）。
    #[test]
    fn scope_merges_links_per_project() {
        let mut by_project: BTreeMap<Uuid, PlannerScopeProject> = BTreeMap::new();
        let pid = Uuid::new_v4();
        for n in 0..2 {
            let entry = by_project
                .entry(pid)
                .or_insert_with(|| PlannerScopeProject {
                    project_id: pid,
                    code: "P-1".into(),
                    name: "p".into(),
                    status: "active".into(),
                    links: Vec::new(),
                });
            entry.links.push(PlannerScopeLinkProvenance {
                link_id: Uuid::new_v4(),
                product_id: Uuid::new_v4(),
                product_key: format!("K{n}"),
                product_name: format!("prod-{n}"),
                linked_at: Utc::now(),
            });
        }
        let projects: Vec<_> = by_project.into_values().collect();
        assert_eq!(projects.len(), 1);
        assert_eq!(projects[0].links.len(), 2);
    }

    /// contains / provenance_of / project_ids 的只读判据。
    #[test]
    fn scope_predicates() {
        let pid = Uuid::new_v4();
        let other = Uuid::new_v4();
        let scope = PlannerProjectReadScope {
            tenant_id: Uuid::new_v4(),
            anchor_project_id: pid,
            projects: vec![PlannerScopeProject {
                project_id: pid,
                code: "A".into(),
                name: "a".into(),
                status: "active".into(),
                links: Vec::new(),
            }],
        };
        assert!(scope.contains(pid));
        assert!(!scope.contains(other));
        assert_eq!(scope.project_ids(), vec![pid]);
        assert!(scope.provenance_of(pid).is_some());
        assert!(scope.provenance_of(other).is_none());
    }
}
