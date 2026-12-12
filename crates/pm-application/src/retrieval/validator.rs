//! 检索计划校验（WP-1 §五 契约二：Validator 是不可绕过的唯一执行入口）。
//!
//! 本模块只做 **IO 事实收集**——成员可见性、关系类型白名单、历史版本策略——然后
//! 交给契约层纯函数 [`kb_pc_contracts::retrieval::validate_plan`] 完成六项校验与
//! 夹紧。`ValidatedPlan` 的构造点在契约层（字段私有），本模块**无法**绕过。

use sqlx::PgPool;

use kb_pc_contracts::retrieval::{
    RetrievalCaller, RetrievalChannel, RetrievalMode, RetrievalPlan, ValidatedPlan,
    ValidationInputs, ValidationReport,
};

use crate::planner_scope::PlannerProjectReadScope;

/// 收集校验所需的 IO 事实。
pub async fn collect_validation_inputs(
    pool: &PgPool,
    caller: &RetrievalCaller,
    plan: &RetrievalPlan,
) -> Result<ValidationInputs, sqlx::Error> {
    // ① 项目成员可见性（纵深防御：REST 层已做过一次，这里再做一次）。
    let project_visible: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project_member m \
             JOIN core.project p ON p.id = m.project_id AND p.tenant_id = m.tenant_id \
             WHERE m.project_id = $1 AND m.principal_id = $2 AND m.tenant_id = $3 \
         )",
    )
    .bind(caller.project_id)
    .bind(caller.principal_id)
    .bind(caller.tenant_id)
    .fetch_one(pool)
    .await?;

    collect_scope_independent_inputs(pool, plan, project_visible).await
}

/// ②~⑥ 与 ① 无关的事实收集（单 Project 成员路径与 Planner scope 路径共用；
/// `project_visible` 由调用方按各自口径供给）。
async fn collect_scope_independent_inputs(
    pool: &PgPool,
    plan: &RetrievalPlan,
    project_visible: bool,
) -> Result<ValidationInputs, sqlx::Error> {
    // ② 跨域：V1 = **同项目内允许**（PC↔KB↔S02 关联检索）；跨项目永久禁止——
    //    跨项目由「项目上下文 = 调用方 project」这一根本边界保证（检索只查本项目
    //    数据，跨项目需要显式开关，本批不提供）。
    let cross_domain_allowed = true;

    // ③ 历史版本读策略：项目内成员可读**已发布**历史修订；draft 恒禁（通道级硬
    //    过滤 + 组装期权威终检双保险）。
    let allow_historical = project_visible;

    // ④ 关系类型白名单：`pc.relationship_type` 注册表的 active 集。
    let allowed_relationship_types: Vec<String> = if plan
        .retrieval_modes
        .contains(&RetrievalChannel::Relationship)
    {
        sqlx::query_scalar(
            "SELECT type_key FROM pc.relationship_type WHERE status = 'active' ORDER BY type_key",
        )
        .fetch_all(pool)
        .await?
    } else {
        Vec::new()
    };

    // ⑥ 敏感知识钩子：V1 无密级元数据 → 项目内可见（fail-closed 预留位）。
    let sensitive_blocked = false;

    Ok(ValidationInputs {
        project_visible,
        cross_domain_allowed,
        allow_historical,
        allowed_relationship_types,
        sensitive_blocked,
    })
}

/// 校验入口（收集 IO → 纯函数校验）。
pub async fn validate(
    pool: &PgPool,
    plan: RetrievalPlan,
    caller: &RetrievalCaller,
) -> Result<ValidatedPlan, ValidationReport> {
    let inputs = collect_validation_inputs(pool, caller, &plan)
        .await
        .map_err(|e| ValidationReport {
            checks: vec![kb_pc_contracts::retrieval::ValidationCheck {
                id: "io".into(),
                passed: false,
                reason: Some(format!("validation inputs unavailable: {e}")),
            }],
        })?;
    kb_pc_contracts::retrieval::validate_plan(plan, caller, &inputs)
}

/// PDO-03B scope 校验入口的两类失败（FIX5-02，**结构化区分**）。
///
/// 此前 IO 事实收集失败被折叠进 `ValidationReport`（合成 `id="io"` 的检查项），
/// 调用方无法安全区分「授权裁决拒绝」与「数据库读取失败」——后者曾被静默当作
/// 正常跳过（R5-P2-02）。现在两类失败以变体区分，调用方按语义分别处置：
/// - [`PlannerScopeValidationError::Rejected`]：授权/合规裁决（权限语义）；
/// - [`PlannerScopeValidationError::Db`]：基础设施故障（**非授权语义**，
///   不得伪装成计划拒绝，也不得静默跳过）。
#[derive(Debug)]
pub enum PlannerScopeValidationError {
    /// 计划校验拒绝（契约纯函数裁决：成员资格/跨域/历史/白名单/敏感/查询安全）。
    Rejected(ValidationReport),
    /// 校验所需 IO 事实读取失败（数据库/基础设施故障）——与权限无关。
    Db(sqlx::Error),
}

/// PDO-03B：Planner 跨 Project **只读**检索的校验入口。
///
/// 与 [`validate`] 的唯一差异：①（成员可见性）的 IO 事实不查 `core.project_member`，
/// 改由**可信 scope**（[`crate::planner_scope::resolve_planner_project_read_scope`]
/// 产物）供给。纵深防御不变：
/// - caller 租户 ≠ scope 租户，或 caller.project_id 不在 scope 内 → ① 拒绝；
///   伪造 Project ID / 跨租户 ID 在这里被确定性排除，与 LLM 计划无关
///   （`RetrievalPlan` 本身无 project 字段——计划结构上无法表达跨项目意图）。
/// - 其余 ②~⑥ 事实收集与单 Project 路径**完全一致**（同一契约纯函数
///   `validate_plan` 裁决）。
///
/// 失败分类见 [`PlannerScopeValidationError`]（FIX5-02）。
///
/// 该入口只服务内部 Planner 读路径；公开 REST（`/v1/retrieval/query`）的
/// `require_project_visible` 行为不变。
pub async fn validate_for_planner_scope(
    pool: &PgPool,
    plan: RetrievalPlan,
    caller: &RetrievalCaller,
    scope: &PlannerProjectReadScope,
) -> Result<ValidatedPlan, PlannerScopeValidationError> {
    // ① 可信 scope 成员资格（租户 + 项目双核对；scope 关键字段私有——
    //    只能由数据库 resolver 产出，见 planner_scope 模块文档 FIX1-02）。
    let in_scope = caller.tenant_id == scope.tenant_id() && scope.contains(caller.project_id);
    let inputs = collect_scope_independent_inputs(pool, &plan, in_scope)
        .await
        .map_err(PlannerScopeValidationError::Db)?;
    kb_pc_contracts::retrieval::validate_plan(plan, caller, &inputs)
        .map_err(PlannerScopeValidationError::Rejected)
}

/// 跨域模式判定（供编排层记录用；不代表放行——放行只由校验器裁决）。
pub fn wants_cross_domain(plan: &RetrievalPlan) -> bool {
    plan.mode == RetrievalMode::CrossDomain
        || plan
            .retrieval_modes
            .contains(&RetrievalChannel::Relationship)
}

/// 计划来源标签（wire 用）。
pub fn plan_source_label(source: kb_pc_contracts::retrieval::RetrievalPlanSource) -> String {
    match source {
        kb_pc_contracts::retrieval::RetrievalPlanSource::LlmPlanner => "llm_planner".to_string(),
        kb_pc_contracts::retrieval::RetrievalPlanSource::DeterministicFallback => {
            "deterministic_fallback".to_string()
        }
    }
}
