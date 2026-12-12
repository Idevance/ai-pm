//! PDO-03B — Planner Context Assembly（可信 scope 上的只读上下文聚合）。
//!
//! 职责（任务书 §5/§6）：
//! - 先用 [`crate::planner_scope::resolve_planner_project_read_scope`] 在**可信
//!   应用层**解析允许读取的 Project 集合（LLM 不得扩大集合）；
//! - 对该集合做跨 Project 检索聚合（复用现有 RetrievalPort 通道，见
//!   [`crate::retrieval::service::RetrievalServiceLive::query_for_planner_scope`]）
//!   与正式记录（需求/设计/ADR/任务）快照投影；
//! - 每条 Evidence 保留 `source_project_id`、来源域、对象 ID / Revision、原生
//!   状态与 **Product Link provenance**（同物多 Link 去重不丢来源）。
//!
//! 边界与未接入域（如实暴露，不伪造成功）：
//! - **Conversation**：现有读取路径是 principal-owner 私有（`ai.conversation
//!   .principal_id`），同 Product 普通会话共享与通用 secret-exclusion gate 由
//!   **PDO-03C** 实施；本模块不读任何 `ai.conversation*` 表。
//! - **ProjC / Repository facts**：无既有跨 Project 只读读面（ProjC 现有
//!   surface 是治理写链；repo_facts 是 clone 型重读），随 PDO-03D 证据聚合
//!   设计接入；此处显式列为不可用域。
//! - **Secret Gate**：本模块不声称解决通用敏感信息排除（PDO-03C）；各域快照
//!   仅投影元数据（code/title/状态/版本），不含正文与任何凭据列。
//!
//! 入口授权（FIX1-03）：[`assemble_planner_context`] 在装配前于库内核验
//! `principal_id` 是 anchor Project 的可见成员（与公开 REST
//! `require_project_visible` 同一谓词，不新建权限体系）——非成员一律
//! NotFound。数据库事实解析与只读聚合，不新增写路径。
use std::sync::Arc;

use serde::Serialize;
use sqlx::PgPool;
use uuid::Uuid;

use kb_pc_contracts::retrieval::{PlannerModel, RetrievalCaller};

use crate::planner_scope::{
    resolve_planner_project_read_scope, PlannerProjectReadScope, PlannerScopeError,
    PlannerScopeLinkProvenance,
};
use crate::retrieval::service::{RetrievalError, RetrievalServiceLive};

// ─────────────────────────────────────────────────────────── 错误

#[derive(Debug, thiserror::Error)]
pub enum PlannerContextError {
    /// anchor 事实不成立（不存在 / 跨租户 / deleted）。
    #[error("project not found")]
    NotFound,
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error(transparent)]
    Db(#[from] sqlx::Error),
}

impl From<PlannerScopeError> for PlannerContextError {
    fn from(e: PlannerScopeError) -> Self {
        match e {
            PlannerScopeError::NotFound => PlannerContextError::NotFound,
            PlannerScopeError::Db(err) => PlannerContextError::Db(err),
        }
    }
}

/// Retrieval → Context 错误语义保持（FIX3-01）：`query_for_planner_scope` 第 ⓪
/// 步入口授权失败返回的 [`RetrievalError::NotFound`]（anchor 并发删除 / 撤权
/// 竞态）不得在 Assembly 传播途中折叠成 `Forbidden`——Assembly 自身入口与
/// Retrieval 入口同谓词同口径（统一 NotFound，不泄漏存在性），转换必须保持
/// 该语义；Forbidden / Db 原样保留；Invalid 维持既有映射（当前仓库无
/// `RetrievalError::Invalid` 构造点，纯防御分支）。
impl From<RetrievalError> for PlannerContextError {
    fn from(e: RetrievalError) -> Self {
        match e {
            RetrievalError::Forbidden(m) => PlannerContextError::Forbidden(m),
            RetrievalError::Invalid(m) => PlannerContextError::Forbidden(m),
            RetrievalError::NotFound(_) => PlannerContextError::NotFound,
            RetrievalError::Db(err) => PlannerContextError::Db(err),
        }
    }
}

// ─────────────────────────────────────────────────────────── 载荷

/// 聚合证据：现有 `RetrievalEvidence`（自带 `source_domain` / `source_id` /
/// `revision_id` / `authority_status` / `project_id`）+ Product Link provenance。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerContextEvidence {
    pub evidence: kb_pc_contracts::retrieval::RetrievalEvidence,
    /// 来源 Project 纳入 scope 的全部有效 Link（多共同 Product 时多条）。
    pub product_links: Vec<PlannerScopeLinkProvenance>,
}

/// 正式记录快照证据（需求/设计/ADR/任务的**元数据行**：code/title/版本/原生
/// 状态；不含正文——正文权威在 Markdown+Git 与显式附加对象，见 pm-ai
/// `project_records` 同款知识边界）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerFormalRecordEvidence {
    /// `requirement` / `design` / `adr` / `task`。
    pub source_domain: &'static str,
    pub source_project_id: Uuid,
    pub source_id: Uuid,
    pub code: String,
    pub title: String,
    /// 原生 Revision 号（ADR/Task 无版本机制 → None）。
    pub revision_no: Option<i32>,
    /// 原生治理状态（照抄不映射；draft/pending 一律保留原样，Planner 不得当正式事实）。
    pub state: Option<String>,
    pub product_links: Vec<PlannerScopeLinkProvenance>,
}

/// 显式不可用域（诚实降级：缺能力 ≠ 空成功，PDO-03 §16-10）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerUnavailableDomain {
    pub domain: &'static str,
    /// `pdo_03c_pending`（Conversation owner-private 未对齐）/
    /// `no_read_surface_pdo_03d`（ProjC/Repository）。
    pub reason_code: &'static str,
}

/// Conversation 域不可用原因码：读取路径仍是 principal-owner 私有，同 Product
/// 普通会话共享须由 PDO-03C 显式调整（本任务不得绕过 SQL owner 条件）。
pub const CONVERSATION_DOMAIN_REASON: &str = "pdo_03c_pending";

/// 通用 secret-exclusion gate 状态：PDO-03C 未实施前，本聚合不得声称安全完整。
pub const SECRET_GATE_STATUS: &str = "pending_pdo_03c";

/// Planner Context Bundle（只读聚合产物）。
#[derive(Debug, Clone, Serialize)]
pub struct PlannerContextBundle {
    pub scope: PlannerProjectReadScope,
    pub retrieval_plan_source: String,
    /// 是否存在**任何**检索降级（FIX4：Planner 计划降级或 Retrieval 执行降级；
    /// FIX5-02：逐 Project 校验 IO 失败的异常跳过）。
    pub retrieval_degraded: bool,
    /// 全部降级原因码（FIX4：不再只含 Planner 原因；顺序 = Planner 原因 →
    /// 通道不可用码 → scope 遍历受限码 → Project 校验不可用码（FIX5-02）；
    /// 与 evidence 内 degradations 同源同序）。
    pub retrieval_degradation_reasons: Vec<String>,
    pub projects_queried: Vec<Uuid>,
    /// 被跳过的 Project 与原因（语义与 [`crate::retrieval::service::
    /// PlannerScopeQuery::projects_skipped`] 一致：正常跳过不计降级、异常跳过
    /// 必然伴随整体降级码；留痕不替代 `retrieval_degraded`）。
    pub projects_skipped: Vec<(Uuid, String)>,
    /// 跨 Project 检索证据（PC/KB；已融合去重，provenance 逐条保留）。
    pub evidence: Vec<PlannerContextEvidence>,
    /// scope 内各 Project 的正式记录快照（元数据级）。
    pub formal_records: Vec<PlannerFormalRecordEvidence>,
    pub unavailable_domains: Vec<PlannerUnavailableDomain>,
    /// 固定 `pending_pdo_03c`：通用敏感信息排除 gate 未实施。
    pub secret_gate_status: &'static str,
}

// ─────────────────────────────────────────────────────────── 正式记录快照 SQL
//
// 单 SELECT / 双过滤（tenant_id + project_id）/ 行数上限 / 无凭据列——与
// pm-ai project_records 同一知识边界（元数据投影，不复制正文）。

const MAX_REQUIREMENT_ROWS: i64 = 20;
const MAX_DESIGN_ROWS: i64 = 10;
const MAX_ADR_ROWS: i64 = 10;
const MAX_TASK_ROWS: i64 = 10;

/// 正式记录快照行：(id, code, title, revision_no, state)。
type FormalRecordRow = (Uuid, String, String, Option<i32>, Option<String>);

const SQL_FORMAL_REQUIREMENTS: &str = "SELECT r.id, r.code, r.title, \
        cur.version AS revision_no, cur.state \
     FROM delivery.requirement r \
     LEFT JOIN delivery.requirement_revision cur ON cur.id = r.current_revision_id \
    WHERE r.tenant_id = $1 AND r.project_id = $2 AND r.lifecycle_status = 'active' \
    ORDER BY r.updated_at DESC, r.code LIMIT $3";

const SQL_FORMAL_DESIGNS: &str = "SELECT d.id, d.code, d.title, \
        cur.version AS revision_no, cur.state \
     FROM design.design d \
     LEFT JOIN design.design_revision cur ON cur.id = d.current_revision_id \
    WHERE d.tenant_id = $1 AND d.project_id = $2 AND d.lifecycle_status = 'active' \
    ORDER BY d.updated_at DESC, d.code LIMIT $3";

const SQL_FORMAL_ADRS: &str = "SELECT a.id, a.code, a.title, \
        NULL::integer AS revision_no, a.status AS state \
     FROM design.adr a \
    WHERE a.tenant_id = $1 AND a.project_id = $2 \
    ORDER BY a.updated_at DESC, a.code LIMIT $3";

const SQL_FORMAL_TASKS: &str = "SELECT t.id, t.code, t.title, \
        NULL::integer AS revision_no, t.status AS state \
     FROM delivery.task t \
    WHERE t.tenant_id = $1 AND t.project_id = $2 \
    ORDER BY t.updated_at DESC, t.id LIMIT $3";

// ─────────────────────────────────────────────────────────── 装配

/// anchor 入口授权（FIX1-03/FIX2-01）：委托
/// [`crate::planner_scope::assert_anchor_project_entry`]——anchor 成员可见性
/// 的**单源实现**（与公开 REST `require_project_visible` 同一谓词）。
/// 未授权（非成员 / 跨租户 / 项目不存在或已 deleted）→
/// [`PlannerContextError::NotFound`]，与 `require_project_visible` 同口径，
/// 不泄漏项目存在性。
async fn assert_anchor_entry(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    principal_id: Uuid,
) -> Result<(), PlannerContextError> {
    crate::planner_scope::assert_anchor_project_entry(
        pool,
        tenant_id,
        anchor_project_id,
        principal_id,
    )
    .await?;
    Ok(())
}

/// 装配 anchor Project 的 Planner Context Bundle（**授权入口**，FIX1-03）。
///
/// - `principal_id` 须是 anchor Project 的**可见成员**（与公开 REST
///   `require_project_visible` 同一谓词，装配前在库内核验）——仅凭任意 UUID
///   无法获得 anchor 的 Planner Scope；非成员一律 `NotFound`（不泄漏存在性）。
///   授权通过后，scope 内 sibling 读取按 PDO-03B 既有规则执行（同 Product
///   单层有效 Link；不做成员级内容 ACL——本入口授权不改变该既定产品规则）。
/// - 调用链契约：生产接线点（未来 Planner / Conversation 注入）位于已通过
///   REST 入口授权的可信上下文内；公开 REST `/v1/retrieval/query` 的成员
///   权限语义不变；同 Product 关系**不**授予任何公开 REST 访问。
/// - `planner`：检索计划模型；None = 确定性降级（同 RetrievalPort 语义）。
pub async fn assemble_planner_context(
    pool: &PgPool,
    tenant_id: Uuid,
    anchor_project_id: Uuid,
    principal_id: Uuid,
    query: &str,
    planner: Option<Arc<dyn PlannerModel>>,
) -> Result<PlannerContextBundle, PlannerContextError> {
    // ⓪ anchor 入口授权（FIX1-03；先于任何 scope 解析）。
    assert_anchor_entry(pool, tenant_id, anchor_project_id, principal_id).await?;

    // ① 可信 scope（唯一授权来源；关键字段私有，只能由 resolver 产出）。
    let scope = resolve_planner_project_read_scope(pool, tenant_id, anchor_project_id).await?;

    // ② 跨 Project 检索聚合（PC/KB；LLM 计划无 project 维度，无法扩集合）。
    let service = RetrievalServiceLive::new(pool.clone(), planner);
    let anchor_caller = RetrievalCaller {
        principal_id,
        tenant_id,
        project_id: anchor_project_id,
        auth_mode: "unknown".to_string(),
    };
    let retrieval = service
        .query_for_planner_scope(query, &anchor_caller, &scope)
        .await?;

    // ③④ 检索层状态 → Context 层 Bundle 的传播（FIX6-02 唯一生产实现，
    //     见 [`build_context_bundle`]；formal_records 在此之前逐 Project 采集）。
    let mut formal_records: Vec<PlannerFormalRecordEvidence> = Vec::new();
    for project in scope.projects() {
        append_formal_records(
            pool,
            tenant_id,
            project.project_id(),
            &scope,
            &mut formal_records,
        )
        .await?;
    }

    Ok(build_context_bundle(&scope, retrieval, formal_records))
}

/// 检索层状态 → Context 层 Bundle 的传播尾段（FIX6-02 / R6-P2-02，**唯一生产
/// 实现**）：Evidence 逐条附加 Link provenance（去重后的同一条证据携带其来源
/// Project 的全部共同 Product Link）+ [`PlannerScopeQuery`] 降级状态 / 查询 /
/// 跳过清单的逐字段透传 + 不可用域与 secret gate 固定披露。
///
/// `pub(crate)` 仅供 crate 内检索编排确定性测试（service.rs R6-P2-02 seam 测试）
/// 复用同一条传播路径——测试注入受控的 per-Project 校验失败后，经本函数得到
/// **真实传播产物**并做序列化断言；非 crate 外公开 API。`formal_records` 由
/// 调用方按各自入口供给（Assembly 入口在调用前逐 Project 真实采集）。
pub(crate) fn build_context_bundle(
    scope: &PlannerProjectReadScope,
    retrieval: crate::retrieval::service::PlannerScopeQuery,
    formal_records: Vec<PlannerFormalRecordEvidence>,
) -> PlannerContextBundle {
    let evidence: Vec<PlannerContextEvidence> = retrieval
        .evidence
        .evidence
        .into_iter()
        .map(|e| PlannerContextEvidence {
            product_links: scope.provenance_of(e.project_id).unwrap_or(&[]).to_vec(),
            evidence: e,
        })
        .collect();

    PlannerContextBundle {
        scope: scope.clone(),
        retrieval_plan_source: retrieval.plan_source,
        retrieval_degraded: retrieval.degraded,
        retrieval_degradation_reasons: retrieval.degradation_reasons,
        projects_queried: retrieval.projects_queried,
        projects_skipped: retrieval.projects_skipped,
        evidence,
        formal_records,
        unavailable_domains: vec![
            PlannerUnavailableDomain {
                domain: "conversation",
                reason_code: CONVERSATION_DOMAIN_REASON,
            },
            PlannerUnavailableDomain {
                domain: "projc",
                reason_code: "no_read_surface_pdo_03d",
            },
            PlannerUnavailableDomain {
                domain: "repository",
                reason_code: "no_read_surface_pdo_03d",
            },
        ],
        secret_gate_status: SECRET_GATE_STATUS,
    }
}

/// 单 Project 的四域正式记录快照（按 scope provenance 逐条附加）。
async fn append_formal_records(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    scope: &PlannerProjectReadScope,
    out: &mut Vec<PlannerFormalRecordEvidence>,
) -> Result<(), sqlx::Error> {
    let provenance: &[PlannerScopeLinkProvenance] = scope.provenance_of(project_id).unwrap_or(&[]);

    let reqs: Vec<FormalRecordRow> = sqlx::query_as(SQL_FORMAL_REQUIREMENTS)
        .bind(tenant_id)
        .bind(project_id)
        .bind(MAX_REQUIREMENT_ROWS)
        .fetch_all(pool)
        .await?;
    for (id, code, title, revision_no, state) in reqs {
        out.push(PlannerFormalRecordEvidence {
            source_domain: "requirement",
            source_project_id: project_id,
            source_id: id,
            code,
            title,
            revision_no,
            state,
            product_links: provenance.to_vec(),
        });
    }

    let designs: Vec<FormalRecordRow> = sqlx::query_as(SQL_FORMAL_DESIGNS)
        .bind(tenant_id)
        .bind(project_id)
        .bind(MAX_DESIGN_ROWS)
        .fetch_all(pool)
        .await?;
    for (id, code, title, revision_no, state) in designs {
        out.push(PlannerFormalRecordEvidence {
            source_domain: "design",
            source_project_id: project_id,
            source_id: id,
            code,
            title,
            revision_no,
            state,
            product_links: provenance.to_vec(),
        });
    }

    let adrs: Vec<FormalRecordRow> = sqlx::query_as(SQL_FORMAL_ADRS)
        .bind(tenant_id)
        .bind(project_id)
        .bind(MAX_ADR_ROWS)
        .fetch_all(pool)
        .await?;
    for (id, code, title, revision_no, state) in adrs {
        out.push(PlannerFormalRecordEvidence {
            source_domain: "adr",
            source_project_id: project_id,
            source_id: id,
            code,
            title,
            revision_no,
            state,
            product_links: provenance.to_vec(),
        });
    }

    let tasks: Vec<FormalRecordRow> = sqlx::query_as(SQL_FORMAL_TASKS)
        .bind(tenant_id)
        .bind(project_id)
        .bind(MAX_TASK_ROWS)
        .fetch_all(pool)
        .await?;
    for (id, code, title, revision_no, state) in tasks {
        out.push(PlannerFormalRecordEvidence {
            source_domain: "task",
            source_project_id: project_id,
            source_id: id,
            code,
            title,
            revision_no,
            state,
            product_links: provenance.to_vec(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    //! 敏感信息安全（任务书 §7）：本模块全部 SQL 常量不得引用凭据列 / Provider
    //! 表 / 令牌列（与 pm-ai discovery_context 同款静态扫描测试）。

    use super::{SQL_FORMAL_ADRS, SQL_FORMAL_DESIGNS, SQL_FORMAL_REQUIREMENTS, SQL_FORMAL_TASKS};

    /// 禁止出现的凭据/敏感列或表名（大小写不敏感子串）。
    const FORBIDDEN: &[&str] = &[
        "team_llm_provider",
        "api_key",
        "secret",
        "token",
        "password",
        "credential",
        "private_key",
        "jwt",
        "refresh",
        "access_token",
    ];

    #[test]
    fn sql_constants_are_credential_free() {
        for sql in [
            SQL_FORMAL_REQUIREMENTS,
            SQL_FORMAL_DESIGNS,
            SQL_FORMAL_ADRS,
            SQL_FORMAL_TASKS,
        ] {
            let lowered = sql.to_ascii_lowercase();
            for needle in FORBIDDEN {
                assert!(
                    !lowered.contains(needle),
                    "planner formal-record SQL must not reference {needle}: {sql}"
                );
            }
        }
    }

    /// 不可用域口径：Conversation 必须显式列为 PDO-03C 待办（不得静默接入）。
    #[test]
    fn conversation_domain_stays_unavailable_until_pdo_03c() {
        assert_eq!(super::CONVERSATION_DOMAIN_REASON, "pdo_03c_pending");
        assert_eq!(super::SECRET_GATE_STATUS, "pending_pdo_03c");
    }
}
