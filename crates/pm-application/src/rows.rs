//! `/v1/pm/*` API 行结构（Slice A 契约，字段源：`frontend/src/api/types.ts`，
//! 与 `migrations/0001-0004` 表列一一对应）。读端点与写端点返回共用。

use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct PrincipalRow {
    pub id: Uuid,
    pub kind: String,
    pub display_name: String,
    pub is_active: bool,
    pub created_at: DateTime<Utc>,
}

/// 客户主数据（0017）。`status`：`active` / `archived` / `placeholder`
/// （`placeholder` = 旧 bootstrap 以项目 code 隐式造的未归类客户，待人工合并）。
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct CustomerRow {
    pub id: Uuid,
    pub code: Option<String>,
    pub name: String,
    pub short_name: Option<String>,
    pub industry: Option<String>,
    pub notes: Option<String>,
    pub parent_id: Option<Uuid>,
    pub status: String,
    /// 该客户下的项目数（列表端点按 customer 聚合统计）。
    pub project_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ProjectRow {
    pub id: Uuid,
    /// Owning Team（TEAM-COLLAB：Project 归属唯一 Team；列表/详情随契约带出）。
    pub team_id: Uuid,
    pub customer_id: Uuid,
    /// 冗余客户显示名，读端点 LEFT JOIN 得来；写端点插入后同样带出，避免前端二次请求。
    pub customer_name: String,
    /// 客户状态：`active` / `archived` / `placeholder`（未归类历史客户）。
    pub customer_status: String,
    pub code: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub revision: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// DEV-TASK-149（D25-1/D25-4）：活跃 Product↔Project 关联摘要
    /// `[{product_id, product_name}]`（withdrawn 不含；无关联为 `[]`）。
    /// 只描述本行的关联事实供前端全局列表过滤/分组，不改变行可见集
    /// （IV-ACCESS-001 口径不变）；列表与建项响应共用本行结构，同列齐出。
    pub product_links: serde_json::Value,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct RequirementRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub code: String,
    pub title: String,
    /// 0039（S02D-04）：原 status 列改名；是否有正式版本由 current_revision_id 表达
    pub lifecycle_status: String,
    pub current_revision_id: Option<Uuid>,
    pub row_revision: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct MilestoneRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub name: String,
    pub planned_at: Option<DateTime<Utc>>,
    pub status: String,
    pub revision: i64,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct DecisionRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub status: String,
    pub required_role: String,
    pub decided_by: Option<Uuid>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub proposal_id: Option<Uuid>,
    pub proposal_status: Option<String>,
    pub target_type: Option<String>,
    pub command_type: Option<String>,
    pub rationale: Option<String>,
    pub risk_level: Option<String>,
    pub evidence: Option<serde_json::Value>,
    pub proposed_data: Option<serde_json::Value>,
    pub analysis_run_id: Option<Uuid>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct TaskRow {
    pub id: Uuid,
    /// PA-07 任务身份锚（0050）：项目内业务编号 PM-NNN，UI 展示/引用用，非外键。
    pub code: String,
    pub project_id: Uuid,
    pub milestone_id: Option<Uuid>,
    pub title: String,
    pub description: Option<String>,
    pub status: String,
    pub priority: String,
    pub assignee_id: Option<Uuid>,
    pub revision: i64,
    /// 创建时锚定的 AI Role 版本（D-2 遗留补读面：0058 可空 FK，历史任务为 NULL）。
    pub ai_role_version_id: Option<Uuid>,
    /// 计划截止（0015 task_schedule；PA-07 列表「P0 · Due …」列数据源）。
    pub planned_end_at: Option<DateTime<Utc>>,
    /// 活跃关联产品 [{id,name,status}]（0044 task_product，withdrawn 不含）；无关联为 []。
    pub products: serde_json::Value,
    /// 最新一次 run（attempt_no 降序第一条：{id,attempt_no,status,review_verdict,created_at}）；无 run 为 null。
    pub latest_run: Option<serde_json::Value>,
    /// 依赖边计数：总数 / 已满足数（PA07 三谓词行级求值，PA07-IMP-003）。
    pub deps_total: i64,
    pub deps_met: i64,
    /// 任一关联产品处于 suspended/archived（执行门禁拒绝态）→「Blocked by Product Suspension」。
    pub product_blocked: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// DEV-TASK-140：Product-owned Task 读面（Product 路由专用）。`project_id`
/// 为执行上下文——`None` = unbound（不得进入 Ready/Run 或任何 Project 执行面）。
#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ProductTaskRow {
    pub id: Uuid,
    /// 业务编号 PT-NNN（0076 Product 段，owner 维度唯一）。
    pub code: String,
    pub owner_product_id: Uuid,
    pub project_id: Option<Uuid>,
    pub title: String,
    pub description: Option<String>,
    pub goal: Option<String>,
    pub status: String,
    pub priority: String,
    pub assignee_id: Option<Uuid>,
    pub revision: i64,
    pub current_task_revision_id: Option<Uuid>,
    /// 活跃关联产品 [{id,name,status}]（beneficiary 语义，不含 owner 合成行）。
    pub products: serde_json::Value,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// [`ProductTaskRow`] 的查询列片段（`t` 为 delivery.task 别名）。
pub const PRODUCT_TASK_COLUMNS: &str = "\
t.id, t.code, t.owner_product_id, t.project_id, t.title, t.description, t.goal, \
t.status, t.priority, t.assignee_id, t.revision, t.current_task_revision_id, \
COALESCE((SELECT jsonb_agg(jsonb_build_object('id', p.id, 'name', p.name, 'status', p.status) \
             ORDER BY p.name) \
              FROM delivery.task_product tp \
              JOIN core.product p ON p.id = tp.product_id \
             WHERE tp.task_id = t.id AND tp.withdrawn_at IS NULL), \
          '[]'::jsonb) AS products, \
t.created_at, t.updated_at";

/// PA-07 列表/单任务读面聚合列（0050 读面扩展）：关联产品 / 最新 run / 依赖满足
/// 计数 / 产品门禁态。调用方以 `t.planned_end_at, {TASK_AGGREGATE_COLUMNS},
/// t.created_at, ...` 拼接（`t` 为 delivery.task 别名）。依赖满足谓词与
/// task_dependency::dependencies_satisfied 逐条对齐（PA07-IMP-003，审查75/81）。
pub const TASK_AGGREGATE_COLUMNS: &str = "\
COALESCE((SELECT jsonb_agg(jsonb_build_object('id', p.id, 'name', p.name, 'status', p.status) \
             ORDER BY p.name) \
              FROM delivery.task_product tp \
              JOIN core.product p ON p.id = tp.product_id \
             WHERE tp.task_id = t.id AND tp.withdrawn_at IS NULL), \
          '[]'::jsonb) AS products, \
(SELECT jsonb_build_object('id', r.id, 'attempt_no', r.attempt_no, \
                           'status', r.status, 'review_verdict', r.review_verdict, \
                           'created_at', r.created_at) \
    FROM delivery.task_run r WHERE r.task_id = t.id \
   ORDER BY r.attempt_no DESC LIMIT 1) AS latest_run, \
(SELECT count(*) FROM delivery.task_dependency d \
  WHERE d.task_id = t.id AND d.tenant_id = t.tenant_id) AS deps_total, \
(SELECT count(*) FROM delivery.task_dependency d \
   JOIN delivery.task u ON u.project_id = d.project_id AND u.id = d.depends_on_task_id \
  WHERE d.task_id = t.id AND d.tenant_id = t.tenant_id \
    AND ((d.required_condition = 'completed' AND u.status = 'completed') \
      OR (d.required_condition = 'accepted' \
          AND u.status = 'completed' \
          AND EXISTS (SELECT 1 FROM governance.review_approval ra \
                       WHERE ra.task_id = u.id AND ra.status = 'approved')) \
      OR (d.required_condition = 'deliverable_approved' \
          AND u.status = 'completed' \
          AND EXISTS (SELECT 1 FROM governance.review_approval ra \
                       WHERE ra.task_id = u.id AND ra.status = 'approved') \
          AND EXISTS (SELECT 1 FROM delivery.task_revision tr \
                       WHERE tr.id = u.current_task_revision_id \
                         AND (tr.execution_contract->'deliverables') \
                             @> jsonb_build_array(d.required_deliverable_ref))))) AS deps_met, \
EXISTS (SELECT 1 FROM delivery.task_product tp \
         JOIN core.product p ON p.id = tp.product_id \
         WHERE tp.task_id = t.id AND tp.withdrawn_at IS NULL \
           AND p.status IN ('suspended', 'archived')) AS product_blocked";

/// DEV-TASK-149（D25-1/D25-4）：项目行的 Product 关联摘要列——活跃
/// Product↔Project 关联 `[{product_id, product_name}]`（0047 软删口径，
/// `withdrawn_at IS NULL`；无关联为 `[]`，按产品名稳定排序）。调用方以
/// `... {PROJECT_PRODUCT_LINKS_COLUMN} FROM core.project p ...` 拼接（外层
/// 别名必须是 `p` = core.project）。
///
/// 可见性零变更（IV-ACCESS-001）：该列只描述**已通过**
/// `project_visibility_predicate` 的可见行的关联事实，不参与行筛选、不创设
/// 新可见性；`GET /v1/pm/projects` 集合语义（分页/过滤/排序）不变——D25-1
/// 的「0 或 >1 出列」过滤在前端 ProjectListView 做，后端载荷只为过滤供数。
/// 单条 SQL 内关联子查询聚合，一页一次往返，无 N+1（D25-4：per-project
/// `/products` 逐个查对经产品关联可见的非成员项目会 403，且是 N+1 权限洞）。
pub const PROJECT_PRODUCT_LINKS_COLUMN: &str = "\
COALESCE((SELECT jsonb_agg(jsonb_build_object('product_id', pr.id, 'product_name', pr.name) \
             ORDER BY pr.name, pr.id) \
          FROM core.product_project_link ppl \
          JOIN core.product pr ON pr.id = ppl.product_id \
         WHERE ppl.project_id = p.id AND ppl.tenant_id = p.tenant_id \
           AND ppl.withdrawn_at IS NULL), \
         '[]'::jsonb) AS product_links";

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct ApprovalRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub proposal_id: Uuid,
    pub status: String,
    pub required_role: String,
    pub decided_by: Option<Uuid>,
    pub decision_reason: Option<String>,
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct AuditLogRow {
    pub id: Uuid,
    pub project_id: Uuid,
    pub actor_id: Uuid,
    pub action: String,
    pub target_type: String,
    pub target_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, sqlx::FromRow)]
pub struct RequirementRevisionRow {
    pub id: Uuid,
    pub requirement_id: Uuid,
    pub project_id: Uuid,
    pub version: i32,
    pub content: serde_json::Value,
    pub state: String,
    pub content_hash: String,
    pub created_by: Uuid,
    pub approved_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}
