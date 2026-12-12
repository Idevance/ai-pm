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
//! - 全程租户硬约束（SQL 级，三端独立核对，见 [`SQL_SCOPE_LINKS`]）：即使库中
//!   存在 FK 语义之外的人造/历史不一致行（migration 0038 的 FK 只约束存在性，
//!   不约束 Product/Project/Link 三方同租户），任何跨租户组合都进不了 scope
//!   ——读取路径 fail-closed，不依赖写入路径的规范。
//! - **只读**：不返回任何写授权；不做 `core.product_member` 内容 ACL 检查
//!   （Product Membership 仍是治理身份）；不触碰 `require_project_visible`
//!   等通用入口。
//! - 不缓存：每次实时查询；Link 撤回后下一次解析立即生效。
//!
//! # 封装边界（FIX1-02）
//!
//! [`PlannerProjectReadScope`] 与 [`PlannerScopeProject`] 的关键字段**私有**，
//! 无公开构造函数、无 setter、无 `&mut` 访问途径：唯一构造点是数据库事实解析
//! [`resolve_planner_project_read_scope`]（与契约层 `ValidatedPlan` 同纪律）。
//! 外部调用者只能通过只读 getter 消费。编译期证据（`cargo test --doc` 实际
//! 执行，compile_fail = 期望编译失败）：
//!
//! ```compile_fail
//! use pm_application::planner_scope::PlannerProjectReadScope;
//!
//! // E0451：字段私有——本 crate 之外（集成测试 / 下游 crate）不可构造可信 Scope。
//! let scope = PlannerProjectReadScope {
//!     tenant_id: unimplemented!(),
//!     anchor_project_id: unimplemented!(),
//!     projects: unimplemented!(),
//! };
//! ```
//!
//! ```compile_fail
//! use pm_application::planner_scope::PlannerProjectReadScope;
//!
//! // E0616：无任何公开途径读取/修改 Scope 的内部项目集合（实测错误码，
//! // FIX2-04 统一口径）。
//! fn tamper(scope: &PlannerProjectReadScope) {
//!     let _ = scope.projects;
//! }
//! ```
//!
//! ```compile_fail
//! use pm_application::planner_scope::PlannerScopeProject;
//!
//! // E0451：Scope 内部项目条目同样不可外部构造。
//! let entry = PlannerScopeProject {
//!     project_id: unimplemented!(),
//!     code: unimplemented!(),
//!     name: unimplemented!(),
//!     status: unimplemented!(),
//!     links: unimplemented!(),
//! };
//! ```
//!
//! 外部正常消费（getter 只读）不受影响：
//!
//! ```
//! use pm_application::planner_scope::PlannerProjectReadScope;
//!
//! fn summarize(scope: &PlannerProjectReadScope) -> usize {
//!     let _ = (scope.tenant_id(), scope.anchor_project_id());
//!     scope.projects().len()
//! }
//! ```
//!
//! **边界如实声明**：Rust 隐私是**模块级**而非类型级——`planner_scope` 模块
//! **内部**（resolver 与其 `#[cfg(test)]` 子模块）可以构造；模块外（含
//! pm-application 其他模块、tests/、下游 crate）一律不可。这是可保证的全部
//! 编译期边界；对模块内部的滥用防护由 code review 与上述「唯一构造点」纪律
//! 承担。[`PlannerScopeLinkProvenance`] 是纯值类型（无 setter、只能经
//! `links()` 以共享引用暴露），字段保持公开不影响 scope 不可伪造性。
//!
//! # Resolver 可见性与授权语义（FIX2-01）
//!
//! [`resolve_planner_project_read_scope`] 保持 `pub`（scope 矩阵集成测试与
//! 跨域 Assembly 需要直接调用；`pub(crate)` 会切断 tests/ 的外部视角）。
//! **必须明确**：
//!
//! - **解析 Scope ≠ 获得授权**——resolver 只回答「数据库里哪些 Project 与
//!   anchor 共享有效 Product Link」这一事实问题；Scope **不是**可信授权凭证。
//! - 持有 Scope 不能跳过任何授权检查：真正的检索执行入口
//!   [`crate::retrieval::service::RetrievalServiceLive::query_for_planner_scope`]
//!   会对 `caller.principal_id` **重新核验** anchor Project 成员资格
//!   （[`assert_anchor_project_entry`]，FIX2-01），授权语义与
//!   [`crate::planner_context::assemble_planner_context`] 完全一致（同一谓词、
//!   同一 NotFound 口径）。
//! - 不要求请求者是 sibling Project 成员：sibling 只读访问的依据是经过验证的
//!   Product 关联范围（用户已确认的规则：只需有权访问起始 Project）。
//!
//! # 入口授权单源（FIX1-03 / FIX2-01）
//!
//! [`anchor_entry_visible`] / [`assert_anchor_project_entry`] 是 anchor
//! Project 成员可见性的**唯一实现**：与公开 REST `require_project_visible`
//! （`apps/pm-api/src/support.rs`）和检索校验器（`retrieval/validator.rs` ①）
//! 同一谓词——`core.project_member` 成员 + 同租户 + 项目非 `deleted`。
//! `planner_context` 与 `retrieval` 两个入口都调用它，不各自维护 SQL。
//!
//! # Caller 身份可信性（FIX2-01 如实声明）
//!
//! [`crate::retrieval::service::RetrievalServiceLive::query_for_planner_scope`]
//! 接收的 `RetrievalCaller` 是契约层（kb-pc-contracts）公开类型，字段公开——
//! **当前模块边界无法阻止外部构造伪造 Caller**（`RetrievalPort` 是公开 trait，
//! 收紧构造会破坏契约与公开 REST 路径，超出本修复范围）。缓解与残留风险：
//! - 执行入口对 `principal_id` 核验的是**数据库事实**（该 principal 是否真为
//!   anchor 成员）——伪造非成员身份一律 NotFound；
//! - 身份**来源**可信性仍由 REST 认证层保证（JWT → `AuthedPrincipal` →
//!   Caller），内部调用链不得接受不可信方提供的 principal；
//! - 在现有边界内无法更进一步（如私有 Caller 构造入口），此为已报告的架构
//!   限制，不是已消除的风险。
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
    /// anchor 不存在 / 租户不符 / 已 deleted / 调用者非成员——一律 NotFound
    /// （不泄漏存在性，与 `require_project_visible` 同口径）。
    #[error("project not found")]
    NotFound,
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

// ─────────────────────────────────────────────────────────── 入口授权（单源）

/// anchor Project 成员可见性谓词（FIX1-03/FIX2-01 单源实现）。
///
/// 与公开 REST `project_visible`（`pm-api/support.rs`）同一判定：同租户 +
/// `core.project_member` 有效成员 + 项目非 `deleted`。crate 内唯一出现点
/// （`planner_context` 与 `retrieval` 均经 [`assert_anchor_project_entry`] 使用）。
const SQL_ANCHOR_ENTRY: &str = "SELECT EXISTS ( \
     SELECT 1 FROM core.project_member m \
     JOIN core.project p ON p.id = m.project_id AND p.tenant_id = m.tenant_id \
     WHERE m.project_id = $1 AND m.principal_id = $2 AND m.tenant_id = $3 \
       AND p.status <> 'deleted' \
 )";

/// 查询 caller 是否为 anchor Project 的可见成员（只读事实查询）。
pub(crate) async fn anchor_entry_visible(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    principal_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(SQL_ANCHOR_ENTRY)
        .bind(anchor_project_id)
        .bind(principal_id)
        .bind(tenant_id)
        .fetch_one(pool)
        .await
}

/// 核验 caller 有权进入 anchor Project（授权入口；非成员 / 跨租户 / 不存在 /
/// 已 deleted → [`PlannerScopeError::NotFound`]，不泄漏存在性）。
pub(crate) async fn assert_anchor_project_entry(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    principal_id: Uuid,
) -> Result<(), PlannerScopeError> {
    if !anchor_entry_visible(pool, tenant_id, anchor_project_id, principal_id).await? {
        return Err(PlannerScopeError::NotFound);
    }
    Ok(())
}

// ─────────────────────────────────────────────────────────── 行与载荷

/// 单条 Link provenance：Evidence 可追溯「由哪个 Product / 哪条 Link 纳入 scope」。
/// 纯值类型（只能由 resolver 产出、以共享引用消费）。
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct PlannerScopeLinkProvenance {
    pub link_id: Uuid,
    pub product_id: Uuid,
    pub product_key: String,
    pub product_name: String,
    pub linked_at: DateTime<Utc>,
}

/// scope 内的一个 Project（anchor 或 sibling）。关键字段私有（FIX1-02）；
/// 唯一构造点 = [`resolve_planner_project_read_scope`]。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerScopeProject {
    project_id: Uuid,
    code: String,
    name: String,
    /// 原生生命周期状态（active/closed/planning/initializing；deleted 永不出现）。
    status: String,
    /// 纳入本 scope 的全部有效 Link。无 Product Link 的 anchor 为空集；
    /// 多共同 Product 时多条（provenance 不因去重丢失）。
    links: Vec<PlannerScopeLinkProvenance>,
}

impl PlannerScopeProject {
    pub fn project_id(&self) -> Uuid {
        self.project_id
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// 原生生命周期状态（照抄，不映射语义）。
    pub fn status(&self) -> &str {
        &self.status
    }

    /// 该 Project 的全部纳入 Link（共享引用；不可变）。
    pub fn links(&self) -> &[PlannerScopeLinkProvenance] {
        &self.links
    }
}

/// 已解析的 Planner 只读读取范围。关键字段私有（FIX1-02）：tenant / anchor /
/// 项目集合均不可被外部伪造或篡改；唯一构造点是
/// [`resolve_planner_project_read_scope`]（数据库事实解析）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerProjectReadScope {
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    /// 稳定排序（code, project_id）；anchor 恒在。
    projects: Vec<PlannerScopeProject>,
}

impl PlannerProjectReadScope {
    /// 解析租户（只读）。
    pub fn tenant_id(&self) -> Uuid {
        self.tenant_id
    }

    /// anchor Project ID（只读）。
    pub fn anchor_project_id(&self) -> Uuid {
        self.anchor_project_id
    }

    /// scope 内全部 Project（稳定序；只读）。
    pub fn projects(&self) -> &[PlannerScopeProject] {
        &self.projects
    }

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
/// 作 anchor provenance）。**三端租户独立核对（FIX1-01）**——migration 0038 的
/// FK 只约束行存在性，不保证 Product / Project / Link 三方同租户，因此全部
/// 在读取路径显式校验、任一不符即整行排除（fail-closed）：
///
/// 1. `l.tenant_id = $2`：Link 行属于调用租户；
/// 2. `pr.tenant_id = l.tenant_id`：Link 指向的 Project 与 Link 同租户；
/// 3. `p.tenant_id = l.tenant_id`：Link 指向的 **Product** 与 Link 同租户
///    （审查发现的原缺口——仅 `p.id = l.product_id` 存在性 join 时，伪造
///    「跨租户 Product + 本租户 Link」可把本租户 Project 经他租户 Product
///    纳入 scope）；
/// 4. 子查询锚定 anchor（`project_id = $1 AND tenant_id = $2`）：anchor 自身
///    的 Link 行同样受上述三道核对（单层展开集合不受伪造 Product 污染）。
const SQL_SCOPE_LINKS: &str = "SELECT l.project_id, pr.code, pr.name, pr.status, \
        l.id AS link_id, l.product_id, p.key AS product_key, p.name AS product_name, \
        l.created_at AS linked_at \
   FROM core.product_project_link l \
   JOIN core.product p ON p.id = l.product_id AND p.tenant_id = l.tenant_id \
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

    // ② 单层 Link 展开（含 anchor 自身 Link 行；三端租户核对见 SQL 注释）。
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
    /// 不得拆成多个 entry（去重不丢 provenance）。模块内构造仅限本测试子模块
    /// （父模块私有字段对子模块可见）——外部不可构造由 doc compile_fail 证明。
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
        assert_eq!(projects[0].links().len(), 2);
    }

    /// 只读 getter 与判据（contains / provenance_of / project_ids / 排序稳定）。
    #[test]
    fn scope_predicates() {
        let pid = Uuid::new_v4();
        let other = Uuid::new_v4();
        let tenant = Uuid::new_v4();
        let scope = PlannerProjectReadScope {
            tenant_id: tenant,
            anchor_project_id: pid,
            projects: vec![PlannerScopeProject {
                project_id: pid,
                code: "A".into(),
                name: "a".into(),
                status: "active".into(),
                links: Vec::new(),
            }],
        };
        assert_eq!(scope.tenant_id(), tenant);
        assert_eq!(scope.anchor_project_id(), pid);
        assert!(scope.contains(pid));
        assert!(!scope.contains(other));
        assert_eq!(scope.project_ids(), vec![pid]);
        assert!(scope.provenance_of(pid).is_some());
        assert!(scope.provenance_of(other).is_none());
        assert_eq!(scope.projects().len(), 1);
        assert_eq!(scope.projects()[0].project_id(), pid);
        assert_eq!(scope.projects()[0].code(), "A");
        assert_eq!(scope.projects()[0].status(), "active");
        assert!(scope.projects()[0].links().is_empty());
    }
}
