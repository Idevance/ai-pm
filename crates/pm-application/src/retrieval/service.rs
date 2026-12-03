//! 检索编排（plan → validate → execute → evidence）+ 降级链。
//!
//! **降级链**（裁决 §5.3）：Planner 关闭 / 无模型策略 / Provider 不可用 / 超时 /
//! 坏 JSON / 执行错误 → 统一走**确定性降级计划**（PC+KB 双域直查），但各自带
//! `degradation_reason`；降级**不得**让 Retrieval API 不可用。
//!
//! **单一执行路径**：降级产出的仍是同一个 `RetrievalPlan` 形态，经**同一个校验器**
//! 校验后进**同一个执行器**——不因 Planner 失败出现两套执行分支。

use std::sync::Arc;

use kb_pc_contracts::retrieval::{
    BudgetReport, ChannelHits, EvidenceBundle, PlannerModel, PlannerModelError, RetrievalCaller,
    RetrievalChannel, RetrievalDegradationReason, RetrievalEvidence, RetrievalPlan,
    RetrievalPlanSource, RetrievalPort, TraversalResult, ValidatedPlan, ValidationReport,
};
use sqlx::PgPool;
use uuid::Uuid;

use super::channels;
use super::validator;
use super::RetrievalResponse;
use crate::planner_scope::PlannerProjectReadScope;

/// scope 内关系遍历受限码（PDO-03B：V1 遍历仅在 anchor 上执行，sibling 结构化
/// 遍历随 PDO-03D 设计——以缺口码显式记录，不静默丢弃。FIX5-01：仅当**请求了
/// 遍历且 scope 实际存在 sibling** 时才标记；单 Project scope 的 anchor 遍历
/// 已覆盖全部可访问范围，不存在遍历能力缺口，不产生此码）。
const PLANNER_SCOPE_TRAVERSAL_ANCHOR_ONLY: &str = "planner_scope_traversal_anchor_only";

/// 逐 Project 校验 IO 不可用码（FIX5-02 / R5-P2-02）：校验所需 IO 事实读取
/// 失败（数据库/基础设施故障）导致的**异常跳过**。与授权裁决拒绝（正常跳过，
/// 不计降级）结构化区分后，异常跳过保留其余 Project 的部分结果，但必须反映
/// 为整体检索降级——部分结果不得被误报为完整结果。
const PLANNER_SCOPE_PROJECT_VALIDATION_UNAVAILABLE: &str =
    "planner_scope_project_validation_unavailable";

/// 单次聚合查询结果（scope 内多 Project 证据已融合去重；Evidence.project_id
/// 保留各自来源 Project）。
#[derive(Debug, Clone)]
pub struct PlannerScopeQuery {
    pub scope: PlannerProjectReadScope,
    pub plan_source: String,
    /// 是否存在**任何**降级（FIX4：Planner 计划降级 **或** Retrieval 执行降级——
    /// 通道不可用 / scope 遍历受限；FIX5-02：逐 Project 校验 IO 失败的异常跳过；
    /// 任一即 `true`）。
    pub degraded: bool,
    /// 全部降级原因码（FIX4：不再只含 Planner 原因）。确定性顺序 = Planner 原因
    /// （如有）→ 通道不可用码（收集序）→ 遍历受限码（如有）→ Project 校验
    /// 不可用码（如有，FIX5-02）；同一原因只出现一次；与
    /// [`PlannerScopeQuery::evidence`] 内 `degradations` 同源同序。
    pub degradation_reasons: Vec<String>,
    /// scope 内实际查询的 Project（顺序 = scope 稳定序）。
    pub projects_queried: Vec<Uuid>,
    /// 被跳过的 Project 与原因（FIX5-02 结构化区分两类，留痕**不替代**
    /// `degraded` 标志）：
    /// - **正常跳过**：授权/合规裁决拒绝（如并发 Link 撤回后 scope 成员资格
    ///   防御分支）——遵守既有权限语义，不计入降级、不伪装成成功；
    /// - **异常跳过**：校验 IO 事实读取失败（基础设施故障）——同时触发整体
    ///   降级码 [`PLANNER_SCOPE_PROJECT_VALIDATION_UNAVAILABLE`]。
    pub projects_skipped: Vec<(Uuid, String)>,
    /// 融合去重后的证据包（gaps/degradations/budget 汇总）。
    pub evidence: EvidenceBundle,
}

/// 降级汇总（FIX4-01，**唯一生产汇总点**；FIX5 扩展为四类）：把 Planner 计划
/// 阶段降级与 Retrieval 执行阶段降级（通道不可用 / scope 遍历受限 / Project
/// 校验 IO 不可用）合并为一条确定性原因序列——多类信息并存时不丢失任何一方，
/// 同一原因不重复（保留首次出现位置）。
///
/// 顺序契约：Planner 原因（如有）→ 通道不可用码（收集序）→ 遍历受限码（如有）
/// → Project 校验不可用码（如有）。
fn aggregate_degradations(
    planner_degradation: Option<RetrievalDegradationReason>,
    unavailable_codes: &[String],
    traversal_anchor_only: bool,
    project_validation_unavailable: bool,
) -> Vec<String> {
    let mut reasons: Vec<String> = Vec::new();
    if let Some(reason) = planner_degradation {
        reasons.push(reason.as_str().to_string());
    }
    for code in unavailable_codes {
        if !reasons.contains(code) {
            reasons.push(code.clone());
        }
    }
    if traversal_anchor_only
        && !reasons
            .iter()
            .any(|r| r == PLANNER_SCOPE_TRAVERSAL_ANCHOR_ONLY)
    {
        reasons.push(PLANNER_SCOPE_TRAVERSAL_ANCHOR_ONLY.to_string());
    }
    if project_validation_unavailable
        && !reasons
            .iter()
            .any(|r| r == PLANNER_SCOPE_PROJECT_VALIDATION_UNAVAILABLE)
    {
        reasons.push(PLANNER_SCOPE_PROJECT_VALIDATION_UNAVAILABLE.to_string());
    }
    reasons
}

/// scope 是否存在 anchor 之外的 sibling Project（FIX5-01 生产判定：遍历降级
/// 只在 sibling 存在而遍历仅在 anchor 执行时成立——单 Project scope 的 anchor
/// 遍历已覆盖整个可访问范围，无未覆盖 sibling，不构成能力缺口）。
fn scope_has_sibling(scope: &PlannerProjectReadScope) -> bool {
    scope
        .projects()
        .iter()
        .any(|p| p.project_id() != scope.anchor_project_id())
}

/// 逐 Project 校验失败分类（FIX5-02，**唯一生产分类点**；FIX6-01 信息边界收紧）：
/// 把校验入口的两类结构化失败映射为跳过原因——授权裁决拒绝 = 正常跳过（留痕、
/// 不计降级）；IO 事实读取失败 = 异常跳过（留痕 + 触发整体降级码）。
///
/// **信息边界（FIX6-01 / R6-P2-01）**：`Unavailable` 的原因串是**稳定常量描述**
/// （`validation inputs unavailable`），**不得**携带原始 `sqlx::Error` Display/
/// Debug 内容——该串进入 `projects_skipped` 并随 PlannerContextBundle 序列化
/// 暴露给 Planner 消费方，数据库内部信息（表/列/约束/驱动上下文）不属于
/// Planner Context 信息边界。原始错误仅经 `tracing::warn!`（受控日志，与
/// channels/traversal 同款机制）进入运维日志面，不进任何序列化字段。
#[derive(Debug)]
enum SkippedValidation {
    /// 正常跳过：授权/合规裁决拒绝（权限语义；不伪装成成功，也不转化为降级）。
    Rejected(String),
    /// 异常跳过：校验 IO 事实读取失败（基础设施故障；同时置整体降级）。
    Unavailable(String),
}

/// 异常跳过的稳定安全原因串（FIX6-01：不含任何原始数据库错误内容）。
const VALIDATION_INPUTS_UNAVAILABLE: &str = "validation inputs unavailable";

fn classify_per_project_validation(
    err: validator::PlannerScopeValidationError,
) -> SkippedValidation {
    match err {
        validator::PlannerScopeValidationError::Rejected(report) => {
            SkippedValidation::Rejected(render_report(&report))
        }
        validator::PlannerScopeValidationError::Db(db_err) => {
            tracing::warn!(
                error = %db_err,
                "planner-scope per-project validation unavailable (database error); \
                 project skipped as degraded"
            );
            SkippedValidation::Unavailable(VALIDATION_INPUTS_UNAVAILABLE.to_string())
        }
    }
}

/// 检索编排错误。
#[derive(Debug, thiserror::Error)]
pub enum RetrievalError {
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("database error: {0}")]
    Db(#[from] sqlx::Error),
}

/// 检索服务（进程内实现；Phase 7 换 HTTP 时端口形状不变）。
pub struct RetrievalServiceLive {
    pool: PgPool,
    /// 规划模型（None = 未注入 → Planner 关闭，走确定性降级）。
    planner: Option<Arc<dyn PlannerModel>>,
}

impl RetrievalServiceLive {
    pub fn new(pool: PgPool, planner: Option<Arc<dyn PlannerModel>>) -> Self {
        Self { pool, planner }
    }

    /// 统一检索入口（唯一 REST 端点的实现体）。
    pub async fn query(
        &self,
        query: &str,
        caller: &RetrievalCaller,
    ) -> Result<RetrievalResponse, RetrievalError> {
        // ① 计划（LLM 或确定性降级）。
        let (plan, source, degradation) = self.build_plan(caller.project_id, query).await;

        // ② 校验（不可绕过的唯一执行入口）。
        let validated = validator::validate(&self.pool, plan, caller)
            .await
            .map_err(|report| {
                RetrievalError::Forbidden(format!(
                    "retrieval plan rejected: {}",
                    render_report(&report)
                ))
            })?;

        // ③ 执行（通道级硬过滤已在此完成）。
        let hits = self.execute_channels(&validated).await?;

        // ③b 跨域关系扩展（计划请求了 relationship 通道时内联执行；遍历边不参与
        // RRF，直接进证据集）。
        let traversal = if validator::wants_cross_domain(validated.plan()) {
            self.expand(&validated).await.unwrap_or_default()
        } else {
            TraversalResult::default()
        };

        // ④ WP-4 全管线：融合（RRF+去重）→ 组装（五维/预算裁剪/[E-n] 编号）。
        // gaps 同源：bundle.gaps 直接取 traversal.gaps（同一数据源，不分别计算）。
        let mut degradations: Vec<String> = degradation
            .map(|r| r.as_str().to_string())
            .into_iter()
            .collect();
        degradations.extend(hits.unavailable_codes.iter().cloned());

        let fused = super::fusion::fuse(hits.hits);
        let output = super::assembly::assemble(super::assembly::AssembleInput {
            evidence: fused,
            traversal,
            degradations,
            as_of: chrono::Utc::now(),
        });

        // gaps 同源纪律：bundle.gaps 直接取遍历结果 gaps（同一数据源，不分别计算）。
        let bundle_gaps = output.traversal.gaps.clone();
        let evidence = EvidenceBundle {
            evidence: output.evidence,
            traversal: output.traversal,
            gaps: bundle_gaps,
            degradations: output.degradations,
            budget_report: output.budget,
        };

        Ok(RetrievalResponse {
            plan_source: validator::plan_source_label(source),
            degraded: degradation.is_some(),
            degradation_reason: degradation.map(|r| r.as_str().to_string()),
            validation: validated.report().clone(),
            evidence,
        })
    }

    /// 计划构建（LLM 或降级）。
    async fn build_plan(
        &self,
        project_id: uuid::Uuid,
        query: &str,
    ) -> (
        RetrievalPlan,
        RetrievalPlanSource,
        Option<RetrievalDegradationReason>,
    ) {
        let Some(planner) = self.planner.as_ref() else {
            // Planner 关闭（未注入 / 开关 off）——**不调用 LLM**，端点仍可用。
            return (
                kb_pc_contracts::retrieval::deterministic_fallback_plan(query),
                RetrievalPlanSource::DeterministicFallback,
                Some(RetrievalDegradationReason::PlannerDisabled),
            );
        };

        match planner.plan(project_id, query).await {
            Ok(raw) => match serde_json::from_str::<RetrievalPlan>(&raw) {
                Ok(plan) => (plan, RetrievalPlanSource::LlmPlanner, None),
                Err(_) => (
                    kb_pc_contracts::retrieval::deterministic_fallback_plan(query),
                    RetrievalPlanSource::DeterministicFallback,
                    Some(RetrievalDegradationReason::InvalidPlannerOutput),
                ),
            },
            Err(err) => {
                let reason = match err {
                    PlannerModelError::NoProvider => {
                        RetrievalDegradationReason::ProjectModelPolicyMissing
                    }
                    PlannerModelError::ProviderUnavailable(_) => {
                        RetrievalDegradationReason::ProviderUnavailable
                    }
                    PlannerModelError::Timeout => RetrievalDegradationReason::PlannerTimeout,
                    PlannerModelError::InvalidOutput(_) => {
                        RetrievalDegradationReason::InvalidPlannerOutput
                    }
                    PlannerModelError::Execution(_) => {
                        RetrievalDegradationReason::PlannerExecutionError
                    }
                };
                (
                    kb_pc_contracts::retrieval::deterministic_fallback_plan(query),
                    RetrievalPlanSource::DeterministicFallback,
                    Some(reason),
                )
            }
        }
    }

    /// 通道执行（已过硬过滤的候选才进入这里）。
    async fn execute_channels(
        &self,
        validated: &ValidatedPlan,
    ) -> Result<ChannelHits, RetrievalError> {
        let plan = validated.plan();
        let queries = &plan.rewritten_queries;
        let limit = plan
            .budget
            .map(|b| b.max_candidates)
            .unwrap_or(kb_pc_contracts::retrieval::MAX_CANDIDATES_LIMIT);

        let mut hits: Vec<RetrievalEvidence> = Vec::new();
        let mut unavailable_codes: Vec<String> = Vec::new();

        // PC 实体通道（真实现）。
        if plan.retrieval_modes.contains(&RetrievalChannel::PcEntity)
            && channels::mode_includes_pc(plan.mode)
        {
            let result = channels::pc_entity_channel(
                &self.pool,
                validated.tenant_id(),
                validated.project_id(),
                queries,
                limit,
            )
            .await?;
            hits.extend(result.hits);
            if let Some(code) = result.unavailable {
                unavailable_codes.push(code);
            }
        }

        // PC FTS（WP-3 接真）。
        if plan.retrieval_modes.contains(&RetrievalChannel::PcFts)
            && channels::mode_includes_pc(plan.mode)
        {
            let result = channels::pc_fts_channel(
                &self.pool,
                validated.tenant_id(),
                validated.project_id(),
                queries,
                limit,
            )
            .await;
            hits.extend(result.hits);
            if let Some(code) = result.unavailable {
                unavailable_codes.push(code);
            }
        }
        // KB Section（WP-3 接真）。
        if plan.retrieval_modes.contains(&RetrievalChannel::KbSection)
            && channels::mode_includes_kb(plan.mode)
        {
            let result = channels::kb_section_channel(
                &self.pool,
                validated.tenant_id(),
                validated.project_id(),
                queries,
                limit,
            )
            .await;
            hits.extend(result.hits);
            if let Some(code) = result.unavailable {
                unavailable_codes.push(code);
            }
        }

        Ok(ChannelHits {
            hits,
            unavailable_codes,
        })
    }

    // ── PDO-03B：Planner 跨 Project 只读检索（可信 scope）────────────────

    /// Planner 跨 Project 只读检索（PDO-03B；FIX2-01 后为**授权执行入口**）。
    ///
    /// **入口授权（FIX2-01，在任何 IO/LLM 之前）**：`caller.principal_id` 须经
    /// [`crate::planner_scope::assert_anchor_project_entry`] 核验为
    /// `scope.anchor_project_id()` 的可见成员（与公开 REST
    /// `require_project_visible` / `assemble_planner_context` **同一谓词、同一
    /// NotFound 口径**：非成员 / 跨租户 / 项目不存在或已 deleted →
    /// `NotFound`，不泄漏存在性）。该检查发生在 `build_plan`（含 LLM Planner
    /// 调用）、通道执行、证据读取等一切 sibling 数据访问之前——绕过
    /// Assembly 直接持有 Scope+Caller 的调用方同样被拦（Scope 不是授权凭证）。
    /// sibling 只读访问的依据是经验证的 Product 关联范围（单层有效 Link），
    /// **不要求**请求者是 sibling Project 成员；本入口不授予任何跨 Project
    /// 写权限。
    ///
    /// - `scope` 必须由 [`crate::planner_scope::resolve_planner_project_read_scope`]
    ///   解析（数据库事实，不可伪造——字段私有）；`caller` 是 anchor 上下文
    ///   （tenant/project 须与 scope 一致，内部误用 → `Forbidden`）。
    /// - **Caller 身份可信性（如实声明）**：`RetrievalCaller` 是契约层公开
    ///   类型，模块边界无法阻止外部构造；本入口对 principal 核验的是数据库
    ///   事实（伪造非成员身份必被拒）；身份**来源**可信性由 REST 认证层
    ///   （JWT → `AuthedPrincipal`）保证——详见 planner_scope 模块文档。
    /// - 计划只构建一次（LLM 或确定性降级）；对 scope 内每个 Project 用同一计划
    ///   走 [`validator::validate_for_planner_scope`]（可信 scope 成员资格替代
    ///   成员可见性，其余校验一致）→ 同一 [`Self::execute_channels`] 执行——
    ///   未经校验的计划仍无法进入执行层。
    /// - 全部通道命中合并后做一次 RRF 融合 + 组装（跨 Project 证据同池排序；
    ///   去重键 = domain|object|revision|locator，同物多 Project 不可能碰撞，
    ///   来源 `project_id` 不丢）。
    /// - relationship 遍历（跨域扩展）V1 仅在 anchor 上执行：sibling 的结构化
    ///   遍历边界随 PDO-03D 证据聚合一并设计；scope 存在 sibling 时以缺口码
    ///   显式记录，不静默丢弃（FIX5-01：单 Project scope 无未覆盖 sibling，
    ///   anchor 遍历已覆盖全部可访问范围，不标记降级）。
    pub async fn query_for_planner_scope(
        &self,
        query: &str,
        caller: &RetrievalCaller,
        scope: &PlannerProjectReadScope,
    ) -> Result<PlannerScopeQuery, RetrievalError> {
        // ⓪ 执行入口自身授权（FIX2-01）：caller 的 principal 必须是 anchor
        //    Project 的可见成员。先于 build_plan（含 LLM）/通道执行/证据读取
        //    等一切数据访问；与 Assembly 同谓词同口径（单源
        //    `planner_scope::assert_anchor_project_entry`）。
        crate::planner_scope::assert_anchor_project_entry(
            &self.pool,
            caller.tenant_id,
            scope.anchor_project_id(),
            caller.principal_id,
        )
        .await
        .map_err(|e| match e {
            crate::planner_scope::PlannerScopeError::NotFound => {
                RetrievalError::NotFound("project not found".into())
            }
            crate::planner_scope::PlannerScopeError::Db(err) => RetrievalError::Db(err),
        })?;

        // ① anchor 一致性：scope 必须就是 caller 的项目上下文（内部误用防御）。
        if caller.tenant_id != scope.tenant_id() || caller.project_id != scope.anchor_project_id() {
            return Err(RetrievalError::Forbidden(
                "planner scope does not match caller context".into(),
            ));
        }

        // ② 计划（一次；LLM 产物仍只含查询语义，无任何 project 维度）。
        //    FIX5-01 的遍历降级判定（wants_traversal × sibling）随编排主体在
        //    [`Self::execute_scope`] 内执行。
        let (plan, source, degradation) = self.build_plan(caller.project_id, query).await;
        let wants_traversal = validator::wants_cross_domain(&plan);

        // ②b 计划级校验先在 anchor 上过一次：恶意/不合规计划在此整体拒绝
        //    （与单 Project `query()` 同语义——校验拒绝不静默降级）。
        //    FIX5-02：两类失败按结构化变体分别处置——
        //    - Rejected（授权裁决）→ `Forbidden`，消息与既有行为逐字一致；
        //    - Db（IO 事实读取失败 = 基础设施故障）→ `Db` 明确终止（REST 500）：
        //      数据库故障不得伪装成授权拒绝（403）；门禁失败时无任何已校验计划，
        //      不存在「部分结果」，明确终止是唯一安全语义。
        let anchor_validated =
            validator::validate_for_planner_scope(&self.pool, plan.clone(), caller, scope)
                .await
                .map_err(|err| match err {
                    validator::PlannerScopeValidationError::Rejected(report) => {
                        RetrievalError::Forbidden(format!(
                            "retrieval plan rejected: {}",
                            render_report(&report)
                        ))
                    }
                    validator::PlannerScopeValidationError::Db(db_err) => {
                        RetrievalError::Db(db_err)
                    }
                })?;
        let _ = anchor_validated;

        // ③~④ 逐 Project 编排 + 降级汇总 + 证据组装（FIX6-02 私有 seam）：
        //    校验入口经 `validate` 参数注入——生产传**真实校验器**（下方闭包，
        //    语义与此前内联调用逐字一致）；模块内确定性测试注入受控失败以覆盖
        //    完整编排路径（R6-P2-02）。编排 / 分类 / 汇总 / 组装逻辑唯一，
        //    无测试专用副本。
        let validate = |sub_caller: &RetrievalCaller| {
            let pool = self.pool.clone();
            let plan = plan.clone();
            let scope = scope.clone();
            let sub_caller = sub_caller.clone();
            async move { validator::validate_for_planner_scope(&pool, plan, &sub_caller, &scope).await }
        };
        self.execute_scope(
            source,
            degradation,
            caller,
            scope,
            wants_traversal,
            validate,
        )
        .await
    }

    /// 逐 Project 编排主体（FIX6-02 私有 seam，**生产唯一实现**）：对 scope 内
    /// 每个 Project 逐一校验（经 `validate` 注入点）→ 分类处置（正常跳过 /
    /// 异常跳过，[`classify_per_project_validation`]）→ 同一执行路径执行通道 →
    /// anchor 遍历 → FIX4 唯一汇总点 → 融合组装为 [`PlannerScopeQuery`]。
    ///
    /// `validate` 是**校验结果注入点**（私有参数，非生产公共 API、非竞态钩子）：
    /// 生产路径传入真实 `validator::validate_for_planner_scope` 闭包（行为与
    /// FIX5 前内联调用一致）；`#[cfg(test)]` 模块内测试注入受控失败（如单
    /// Project 校验 IO 失败），从而确定性覆盖完整编排路径——门禁（②b）与
    /// 逐 Project 校验读同一 IO 事实，真实数据库故障无法稳定落在循环内
    /// （FIX5 记录 §2/§5），该 seam 是任务书允许的最小测试方案
    /// （「抽取最小范围的内部编排辅助函数 / 私有验证结果注入」）。
    async fn execute_scope<V, Fut>(
        &self,
        source: kb_pc_contracts::retrieval::RetrievalPlanSource,
        planner_degradation: Option<kb_pc_contracts::retrieval::RetrievalDegradationReason>,
        caller: &RetrievalCaller,
        scope: &PlannerProjectReadScope,
        wants_traversal: bool,
        validate: V,
    ) -> Result<PlannerScopeQuery, RetrievalError>
    where
        V: Fn(&RetrievalCaller) -> Fut,
        Fut: std::future::Future<
            Output = Result<ValidatedPlan, validator::PlannerScopeValidationError>,
        >,
    {
        // FIX5-01（R5-P2-01）：遍历降级只在「请求了遍历 且 scope 实际存在
        // sibling」时成立——单 Project scope 的 anchor 遍历已覆盖整个可访问
        // 范围，无未覆盖 sibling，不误报 anchor-only 缺口。
        let traversal_anchor_only = wants_traversal && scope_has_sibling(scope);

        // ③ 逐 Project 校验 + 执行（同一执行路径；FIX5-02：校验失败按类型分类
        //    处置——正常跳过不放大授权，异常跳过不静默）。
        let mut all_hits: Vec<RetrievalEvidence> = Vec::new();
        let mut merged_traversal = TraversalResult::default();
        let mut unavailable_codes: Vec<String> = Vec::new();
        let mut projects_queried: Vec<Uuid> = Vec::new();
        let mut projects_skipped: Vec<(Uuid, String)> = Vec::new();
        let mut project_validation_unavailable = false;

        for entry in scope.projects() {
            let sub_caller = RetrievalCaller {
                principal_id: caller.principal_id,
                tenant_id: caller.tenant_id,
                project_id: entry.project_id(),
                auth_mode: caller.auth_mode.clone(),
            };
            let validated: ValidatedPlan = match validate(&sub_caller).await {
                Ok(v) => v,
                Err(err) => match classify_per_project_validation(err) {
                    SkippedValidation::Rejected(reason) => {
                        projects_skipped.push((entry.project_id(), reason));
                        continue;
                    }
                    SkippedValidation::Unavailable(reason) => {
                        project_validation_unavailable = true;
                        projects_skipped.push((entry.project_id(), reason));
                        continue;
                    }
                },
            };

            let hits = self.execute_channels(&validated).await?;
            all_hits.extend(hits.hits);
            for code in hits.unavailable_codes {
                if !unavailable_codes.contains(&code) {
                    unavailable_codes.push(code);
                }
            }
            projects_queried.push(entry.project_id());

            // relationship 遍历只在 anchor 上执行（sibling 显式缺口，见方法注释）。
            if wants_traversal && entry.project_id() == scope.anchor_project_id() {
                let traversal = self.expand(&validated).await.unwrap_or_default();
                merged_traversal.nodes.extend(traversal.nodes);
                merged_traversal.edges.extend(traversal.edges);
                merged_traversal.gaps.extend(traversal.gaps);
                merged_traversal.truncated |= traversal.truncated;
                if merged_traversal.truncation_reason.is_none() {
                    merged_traversal.truncation_reason = traversal.truncation_reason;
                }
            }
        }

        // ④ 融合 + 组装（跨 Project 同池；budget 由组装器统一裁剪）。
        // FIX4-01：降级原因走唯一汇总点——Planner 降级与 Retrieval 执行降级
        // （通道不可用 / 遍历受限）都进 `degradation_reasons`，Evidence 与
        // PlannerScopeQuery 状态同源（不得只报 Planner 一侧）。
        // FIX5-02：逐 Project 校验 IO 失败的异常跳过作为第四类原因并入，
        // `degraded` 随之置真——部分结果不得被误报为完整结果。
        let degradation_reasons = aggregate_degradations(
            planner_degradation,
            &unavailable_codes,
            traversal_anchor_only,
            project_validation_unavailable,
        );

        let fused = super::fusion::fuse(all_hits);
        let output = super::assembly::assemble(super::assembly::AssembleInput {
            evidence: fused,
            traversal: merged_traversal,
            degradations: degradation_reasons.clone(),
            as_of: chrono::Utc::now(),
        });
        let bundle_gaps = output.traversal.gaps.clone();
        let evidence = EvidenceBundle {
            evidence: output.evidence,
            traversal: output.traversal,
            gaps: bundle_gaps,
            degradations: output.degradations,
            budget_report: output.budget,
        };

        Ok(PlannerScopeQuery {
            scope: scope.clone(),
            plan_source: validator::plan_source_label(source),
            degraded: !degradation_reasons.is_empty(),
            degradation_reasons,
            projects_queried,
            projects_skipped,
            evidence,
        })
    }
}

/// 计划报告渲染（错误消息用；非机器消费）。
fn render_report(report: &ValidationReport) -> String {
    report
        .checks
        .iter()
        .filter(|c| !c.passed)
        .map(|c| format!("{}: {}", c.id, c.reason.as_deref().unwrap_or("denied")))
        .collect::<Vec<_>>()
        .join("; ")
}

#[async_trait::async_trait]
impl RetrievalPort for RetrievalServiceLive {
    async fn plan(
        &self,
        query: &str,
        caller: &RetrievalCaller,
    ) -> Result<RetrievalPlan, kb_pc_contracts::PortError> {
        let (plan, _, _) = self.build_plan(caller.project_id, query).await;
        Ok(plan)
    }

    async fn validate(
        &self,
        plan: RetrievalPlan,
        caller: RetrievalCaller,
    ) -> Result<ValidatedPlan, ValidationReport> {
        validator::validate(&self.pool, plan, &caller).await
    }

    async fn execute(
        &self,
        plan: ValidatedPlan,
    ) -> Result<ChannelHits, kb_pc_contracts::PortError> {
        self.execute_channels(&plan)
            .await
            .map_err(|e| kb_pc_contracts::PortError::Internal(e.to_string()))
    }

    async fn expand(
        &self,
        plan: &ValidatedPlan,
    ) -> Result<TraversalResult, kb_pc_contracts::PortError> {
        // WP-2 接真遍历引擎：种子解析 → 受控遍历（双端隔离 + 环检测 + 预算）。
        let p = plan.plan();
        let budget = p
            .budget
            .unwrap_or(kb_pc_contracts::retrieval::RetrievalBudget {
                max_candidates: kb_pc_contracts::retrieval::MAX_CANDIDATES_LIMIT,
                max_hops: 3,
                timeout_ms: kb_pc_contracts::retrieval::MAX_TIMEOUT_MS,
            });
        let seed_nodes = super::traversal::resolve_seed_nodes(
            &self.pool,
            plan.tenant_id(),
            plan.project_id(),
            &p.entities,
            budget.max_candidates,
        )
        .await;
        let request = super::traversal::TraversalRequest {
            seed_nodes,
            max_hops: budget.max_hops,
            max_candidates: budget.max_candidates,
            timeout_ms: budget.timeout_ms,
        };
        Ok(
            super::traversal::traverse(&self.pool, plan.tenant_id(), plan.project_id(), &request)
                .await,
        )
    }

    async fn evidence(
        &self,
        hits: &ChannelHits,
        traversal: &TraversalResult,
    ) -> Result<EvidenceBundle, kb_pc_contracts::PortError> {
        Ok(EvidenceBundle {
            evidence: hits.hits.clone(),
            traversal: traversal.clone(),
            gaps: Vec::new(),
            degradations: hits.unavailable_codes.clone(),
            budget_report: BudgetReport::default(),
        })
    }
}

#[cfg(test)]
mod degradation_aggregation_tests {
    //! FIX4-01 汇总函数单测：多类降级并存（Planner + 通道不可用 + 遍历受限）
    //! 时不丢失、不重复、顺序确定；FIX5-02 扩展第四类（Project 校验 IO 不可用）
    //! 与失败分类。
    //!
    //! 覆盖说明（如实）：当前 `build_plan` 的确定性降级计划不请求 relationship
    //! 通道，「Planner 降级 + 遍历受限」经编排器不可同时产生；该组合在**生产
    //! 汇总函数**层面验证（编排器可达的组合由 tests/planner_context.rs 集成
    //! 测试走真实路径覆盖）。逐 Project 校验 IO 失败的**循环内**异常跳过在生产
    //! 中源于门禁通过后的瞬时故障（门禁先行且读同一 IO 事实，确定性复现只能
    //! 在门禁处拦截——集成测试覆盖该终止语义），分类与聚合逻辑在本模块以真实
    //! 错误值/真实校验报告驱动验证。

    use super::{
        aggregate_degradations, classify_per_project_validation, SkippedValidation,
        VALIDATION_INPUTS_UNAVAILABLE,
    };
    use crate::retrieval::validator::{self, PlannerScopeValidationError};
    use kb_pc_contracts::retrieval::{
        deterministic_fallback_plan, RetrievalCaller, RetrievalDegradationReason, ValidationInputs,
    };

    fn codes(unavailable: &[&str]) -> Vec<String> {
        unavailable.iter().map(|s| s.to_string()).collect()
    }

    /// 四类降级并存：全部保留、无重复、顺序 = Planner → 通道 → 遍历受限 →
    /// Project 校验不可用。
    #[test]
    fn keeps_all_reasons_when_planner_and_retrieval_degrade_together() {
        let reasons = aggregate_degradations(
            Some(RetrievalDegradationReason::PlannerTimeout),
            &codes(&["pc_fts_index_unavailable", "kb_section_index_unavailable"]),
            true,
            true,
        );
        assert_eq!(
            reasons,
            vec![
                "planner_timeout".to_string(),
                "pc_fts_index_unavailable".to_string(),
                "kb_section_index_unavailable".to_string(),
                "planner_scope_traversal_anchor_only".to_string(),
                "planner_scope_project_validation_unavailable".to_string(),
            ],
            "planner + channel + traversal + project-validation degradations must all be preserved in order"
        );
    }

    /// 同一原因重复出现（如多 Project 同码）只保留首次；空输入 → 空序列；
    /// 第四类码单独出现与缺席的两种形态。
    #[test]
    fn dedupes_repeated_codes_and_stays_empty_when_healthy() {
        let reasons = aggregate_degradations(
            Some(RetrievalDegradationReason::PlannerDisabled),
            &codes(&["pc_fts_index_unavailable", "pc_fts_index_unavailable"]),
            false,
            false,
        );
        assert_eq!(
            reasons,
            vec![
                "planner_disabled".to_string(),
                "pc_fts_index_unavailable".to_string()
            ],
            "duplicate unavailable codes must collapse to first occurrence"
        );
        assert!(
            aggregate_degradations(None, &[], false, false).is_empty(),
            "healthy run must aggregate to zero reasons (degraded = false)"
        );
        // FIX5-02：仅异常跳过（无其他降级）→ 唯一原因码，degraded 随之为真。
        assert_eq!(
            aggregate_degradations(None, &[], false, true),
            vec!["planner_scope_project_validation_unavailable".to_string()],
            "project-validation unavailability alone must surface its stable code"
        );
    }

    /// FIX5-02 分类（真实错误值驱动）+ FIX6-01 信息边界：IO 失败 → 异常跳过
    /// （原因=稳定安全常量，**不含**原始 sqlx 错误内容——金丝雀标记实证）；
    /// 真实授权拒绝报告（契约纯函数产出，project_visible=false）→ 正常跳过
    /// （渲染报告、无基础设施语义）。
    #[test]
    fn per_project_validation_classification_separates_normal_from_abnormal() {
        // ① Db 变体（真实 sqlx 错误值，携带明显泄漏标记）→ 异常跳过 + 安全原因。
        //    金丝雀：原始错误的 Display 确实包含标记（证明若实现回归为拼接
        //    `{err}`，标记必然进入跳过原因并被序列化断言捕获）。
        const CANARY: &str = "SENSITIVE_DB_TABLE_INTERNAL_DETAIL";
        let raw = sqlx::Error::Io(std::io::Error::other(format!("{CANARY}: relation missing")));
        assert!(
            raw.to_string().contains(CANARY),
            "canary sanity: raw sqlx error display must carry the marker"
        );
        let classified = classify_per_project_validation(PlannerScopeValidationError::Db(raw));
        match classified {
            SkippedValidation::Unavailable(reason) => {
                assert_eq!(
                    reason, VALIDATION_INPUTS_UNAVAILABLE,
                    "db failure must surface exactly the stable safe reason (FIX6-01), got: {reason}"
                );
                assert!(
                    !reason.contains(CANARY),
                    "skip reason must never embed raw database error content"
                );
            }
            other => panic!("db failure must not classify as normal rejection: {other:?}"),
        }

        // ② Rejected 变体（真实生产校验报告：非成员 → project_membership deny）。
        let caller = RetrievalCaller {
            principal_id: uuid::Uuid::new_v4(),
            tenant_id: uuid::Uuid::new_v4(),
            project_id: uuid::Uuid::new_v4(),
            auth_mode: "interactive".into(),
        };
        let report = kb_pc_contracts::retrieval::validate_plan(
            deterministic_fallback_plan("q"),
            &caller,
            &ValidationInputs {
                project_visible: false,
                cross_domain_allowed: true,
                allow_historical: false,
                allowed_relationship_types: Vec::new(),
                sensitive_blocked: false,
            },
        )
        .expect_err("project_visible=false must produce a real rejection report");
        let classified =
            classify_per_project_validation(PlannerScopeValidationError::Rejected(report));
        match classified {
            SkippedValidation::Rejected(reason) => {
                assert!(
                    reason.contains("project_membership"),
                    "authorization rejection must render the real report, got: {reason}"
                );
                assert!(
                    !reason.contains("validation inputs unavailable"),
                    "authorization rejection must not carry infrastructure semantics"
                );
            }
            other => panic!("rejected plan must classify as normal rejection: {other:?}"),
        }
    }

    /// validator 的结构化错误：Db 变体必须是 `sqlx::Error`（非报告）——编译期
    /// 保证 IO 失败与授权裁决不可混淆（FIX5-02 分类前提的存在性证明）。
    #[test]
    fn planner_scope_validation_error_variants_are_structurally_distinct() {
        let db = PlannerScopeValidationError::Db(sqlx::Error::RowNotFound);
        assert!(
            matches!(db, PlannerScopeValidationError::Db(_)),
            "db variant must wrap the raw sqlx error"
        );
        let _ = validator::wants_cross_domain(&deterministic_fallback_plan("q"));
    }
}

/// FIX6-02（R6-P2-02）：完整 per-Project 编排路径的确定性测试——经私有 seam
/// `RetrievalServiceLive::execute_scope` 的校验注入点模拟单 Project 校验 IO
/// 失败，验证**真实生产编排**（同一循环 / 分类 / 汇总 / 组装实现）+ Planner
/// Context 传播（`planner_context::build_context_bundle` 唯一生产实现）+ 序列
/// 化信息边界（FIX6-01）全链。
///
/// 为什么需要 seam：门禁（②b）与逐 Project 校验读同一 IO 事实，真实数据库
/// 故障无法稳定落在循环内（FIX5 记录 §5 覆盖边界）；任务书允许「私有验证结果
/// 注入」最小方案。seam 是生产唯一实现（生产闭包=真实校验器，语义与 FIX5 前
/// 内联调用一致），**不是**测试专用副本——测试注入只替换校验结果来源，其余
/// 逻辑全部共享。
#[cfg(test)]
mod per_project_orchestration_tests {
    use super::{
        classify_per_project_validation, RetrievalServiceLive, SkippedValidation,
        VALIDATION_INPUTS_UNAVAILABLE,
    };
    use crate::bootstrap::{bootstrap_project, BootstrapRequest};
    use crate::planner_context::build_context_bundle;
    use crate::retrieval::validator::{self, PlannerScopeValidationError};
    use kb_pc_contracts::retrieval::{
        PlannerModel, RetrievalCaller, RetrievalDegradationReason, RetrievalPlanSource,
    };
    use pm_domain::SYSTEM_TENANT;
    use sqlx::PgPool;
    use std::sync::Arc;
    use uuid::Uuid;

    /// 泄漏金丝雀：若实现回归为拼接原始 sqlx 错误，该标记必然进入
    /// `projects_skipped` 并被序列化断言捕获。
    const CANARY: &str = "SENSITIVE_DB_TABLE_INTERNAL_DETAIL";

    /// 共用种子：A(anchor)+B(sibling) 共享 Product P；A 有一个 PC 认知对象
    /// （display_name 含查询串 → ILIKE 正对照非空）。
    async fn seed_two_project_scope(pool: &PgPool, tag: &str) -> (Uuid, Uuid, Uuid) {
        let a_out = bootstrap_project(
            pool,
            BootstrapRequest {
                project_code: format!("{tag}-A"),
                project_name: format!("{tag}-A"),
                tenant_id: SYSTEM_TENANT,
            },
        )
        .await
        .unwrap();
        let (a, human) = (a_out.project_id, a_out.human_id);
        let b_out = bootstrap_project(
            pool,
            BootstrapRequest {
                project_code: format!("{tag}-B"),
                project_name: format!("{tag}-B"),
                tenant_id: SYSTEM_TENANT,
            },
        )
        .await
        .unwrap();
        let b = b_out.project_id;

        let product_id: Uuid = sqlx::query_scalar(
            "WITH t AS ( \
                 INSERT INTO core.team (tenant_id, name) \
                 SELECT $2, $1 || '-team' RETURNING id, tenant_id \
             ) INSERT INTO core.product (team_id, tenant_id, key, name) \
               SELECT id, tenant_id, 'P-' || upper(substring(gen_random_uuid()::text from 1 for 8)), $1 \
               FROM t RETURNING id",
        )
        .bind(format!("F6-{tag}"))
        .bind(SYSTEM_TENANT)
        .fetch_one(pool)
        .await
        .unwrap();
        for project_id in [a, b] {
            sqlx::query(
                "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
                 VALUES ($1, $2, (SELECT tenant_id FROM core.project WHERE id = $2))",
            )
            .bind(product_id)
            .bind(project_id)
            .execute(pool)
            .await
            .unwrap();
        }

        // A 的 PC 认知对象（与 tests/planner_context.rs 种子同款形状）。
        let document_id: Uuid = sqlx::query_scalar(
            "INSERT INTO pc.document (tenant_id, project_id, doc_key, canonical_path) \
             VALUES ($1, $2, $3, $4) RETURNING id",
        )
        .bind(SYSTEM_TENANT)
        .bind(a)
        .bind(format!("pc-f6-{tag}"))
        .bind(format!("pc/f6-{tag}.md"))
        .fetch_one(pool)
        .await
        .unwrap();
        let document_revision_id: Uuid = sqlx::query_scalar(
            "INSERT INTO pc.document_revision \
             (tenant_id, project_id, document_id, revision_no, content_hash, content, created_by) \
             VALUES ($1, $2, $3, 1, $4, $5, $6) RETURNING id",
        )
        .bind(SYSTEM_TENANT)
        .bind(a)
        .bind(document_id)
        .bind(format!("hash-f6-{tag}"))
        .bind("FIX6 anchor evidence body")
        .bind(human)
        .fetch_one(pool)
        .await
        .unwrap();
        let object_id: Uuid = sqlx::query_scalar(
            "INSERT INTO pc.cognition_object \
             (tenant_id, project_id, object_type, object_key, display_name, lifecycle_status, created_by) \
             VALUES ($1, $2, 'domain_object', $3, $4, 'active', $5) RETURNING id",
        )
        .bind(SYSTEM_TENANT)
        .bind(a)
        .bind(format!("f6-{tag}"))
        .bind(format!("F6 {tag} anchor evidence"))
        .bind(human)
        .fetch_one(pool)
        .await
        .unwrap();
        let revision_id: Uuid = sqlx::query_scalar(
            "INSERT INTO pc.cognition_revision \
             (tenant_id, project_id, object_id, revision_no, created_by, document_id, \
              document_revision_id, content_hash) \
             VALUES ($1, $2, $3, 1, $4, $5, $6, $7) RETURNING id",
        )
        .bind(SYSTEM_TENANT)
        .bind(a)
        .bind(object_id)
        .bind(human)
        .bind(document_id)
        .bind(document_revision_id)
        .bind(format!("hash-f6-{tag}"))
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query("UPDATE pc.cognition_object SET current_revision_id = $2 WHERE id = $1")
            .bind(object_id)
            .bind(revision_id)
            .execute(pool)
            .await
            .unwrap();

        (a, b, human)
    }

    /// 完整编排（A 成功 / B 校验 IO 失败）：A 证据保留、B 安全留痕、整体
    /// degraded + 稳定原因码、Evidence/Bundle/序列化三层一致且不含原始
    /// 数据库错误详情。
    #[sqlx::test(migrations = "../../migrations")]
    async fn per_project_io_failure_keeps_partial_results_degraded_and_safe(pool: PgPool) {
        let (a, b, human) = seed_two_project_scope(&pool, "Orch").await;
        let scope =
            crate::planner_scope::resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
                .await
                .unwrap();
        assert_eq!(
            scope.project_ids().len(),
            2,
            "precondition: anchor + sibling in scope"
        );

        let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);
        let caller = RetrievalCaller {
            principal_id: human,
            tenant_id: SYSTEM_TENANT,
            project_id: a,
            auth_mode: "interactive".into(),
        };

        // 真实生产计划构建（None → 确定性降级计划；planner_disabled 为合法原因）。
        let (plan, _source, degradation) = service
            .build_plan(caller.project_id, "f6 orch anchor evidence")
            .await;
        let wants_traversal = validator::wants_cross_domain(&plan);
        assert!(
            !wants_traversal,
            "precondition: deterministic plan requests no relationship traversal"
        );
        assert_eq!(
            degradation,
            Some(RetrievalDegradationReason::PlannerDisabled),
            "precondition: planner-off is the only planner-side degradation"
        );

        // 校验结果注入：仅 B 在 per-Project 校验阶段发生 Db 失败（携带金丝雀
        // 标记的原始 sqlx 错误）；A 走**真实校验器**。闭包构造与生产调用点
        // 同形（非 move、逐参克隆）。
        let validate = |sub_caller: &RetrievalCaller| {
            let pool = pool.clone();
            let plan = plan.clone();
            let scope = scope.clone();
            let sub_caller = sub_caller.clone();
            let fail_here = sub_caller.project_id == b;
            async move {
                if fail_here {
                    Err(PlannerScopeValidationError::Db(sqlx::Error::Io(
                        std::io::Error::other(format!("{CANARY}: pc.relationship_type missing")),
                    )))
                } else {
                    validator::validate_for_planner_scope(&pool, plan, &sub_caller, &scope).await
                }
            }
        };

        let retrieval = service
            .execute_scope(
                RetrievalPlanSource::DeterministicFallback,
                degradation,
                &caller,
                &scope,
                wants_traversal,
                validate,
            )
            .await
            .unwrap();

        // ① 编排结果：A 查询成功（证据非空、全部来自 A），B 被安全留痕跳过。
        assert_eq!(
            retrieval.projects_queried,
            vec![a],
            "only the healthy project is queried"
        );
        assert_eq!(
            retrieval.projects_skipped,
            vec![(b, VALIDATION_INPUTS_UNAVAILABLE.to_string())],
            "failed project recorded with the stable safe reason, never raw db content"
        );
        assert!(
            !retrieval.evidence.evidence.is_empty(),
            "positive control: anchor evidence retained (channels actually ran)"
        );
        assert!(
            retrieval
                .evidence
                .evidence
                .iter()
                .all(|e| e.project_id == a),
            "no evidence may originate from the failed project"
        );

        // ② 降级状态：degraded=true，原因 = Planner（真实 build_plan 产物）→
        //    Project 校验不可用码（既有稳定码，FIX4/FIX5 顺序契约不变）。
        assert!(
            retrieval.degraded,
            "per-project IO failure must degrade the result"
        );
        assert_eq!(
            retrieval.degradation_reasons,
            vec![
                "planner_disabled".to_string(),
                "planner_scope_project_validation_unavailable".to_string(),
            ],
            "planner reason first, then the stable validation-unavailable code"
        );
        assert_eq!(
            retrieval.evidence.degradations, retrieval.degradation_reasons,
            "Evidence degradations must equal PlannerScopeQuery state (same source)"
        );

        // ③ PlannerContextBundle 传播（真实生产传播实现 build_context_bundle）。
        let bundle = build_context_bundle(&scope, retrieval.clone(), Vec::new());
        assert!(bundle.retrieval_degraded);
        assert_eq!(
            bundle.retrieval_degradation_reasons, retrieval.degradation_reasons,
            "bundle must forward the exact degradation reasons"
        );
        assert_eq!(bundle.projects_queried, retrieval.projects_queried);
        assert_eq!(bundle.projects_skipped, retrieval.projects_skipped);
        assert!(
            bundle
                .evidence
                .iter()
                .all(|e| e.evidence.project_id == a && e.product_links.len() == 1),
            "bundle evidence keeps provenance mapping on the propagated path"
        );

        // ④ FIX6-01 信息边界（序列化实证，非内部 helper 断言）：Bundle 序列化
        //    结果不含金丝雀标记（原始数据库错误内容），含稳定安全原因串与稳定
        //    降级码。
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(
            !json.contains(CANARY),
            "serialized PlannerContextBundle must never leak raw database error details"
        );
        assert!(
            json.contains(VALIDATION_INPUTS_UNAVAILABLE),
            "serialized bundle carries the stable safe skip reason"
        );
        assert!(
            json.contains("planner_scope_project_validation_unavailable"),
            "serialized bundle carries the stable degradation code"
        );
    }

    /// 编排行为回归（同一路径、零注入）：全部健康时不产生校验降级——证明
    /// seam 注入是唯一失败来源，上一个测试非空转；同时回归生产闭包构造。
    #[sqlx::test(migrations = "../../migrations")]
    async fn healthy_orchestration_via_same_seam_reports_no_validation_degradation(pool: PgPool) {
        let (a, _b, human) = seed_two_project_scope(&pool, "OrchOK").await;
        let scope =
            crate::planner_scope::resolve_planner_project_read_scope(&pool, SYSTEM_TENANT, a)
                .await
                .unwrap();
        let service = RetrievalServiceLive::new(pool.clone(), None::<Arc<dyn PlannerModel>>);
        let caller = RetrievalCaller {
            principal_id: human,
            tenant_id: SYSTEM_TENANT,
            project_id: a,
            auth_mode: "interactive".into(),
        };
        let (plan, _source, degradation) = service
            .build_plan(caller.project_id, "f6 orchok anchor evidence")
            .await;

        // 真实校验闭包（与生产调用点同一构造形状）。
        let validate = |sub_caller: &RetrievalCaller| {
            let pool = pool.clone();
            let plan = plan.clone();
            let scope = scope.clone();
            let sub_caller = sub_caller.clone();
            async move { validator::validate_for_planner_scope(&pool, plan, &sub_caller, &scope).await }
        };
        let retrieval = service
            .execute_scope(
                RetrievalPlanSource::DeterministicFallback,
                degradation,
                &caller,
                &scope,
                validator::wants_cross_domain(&plan),
                validate,
            )
            .await
            .unwrap();

        assert_eq!(retrieval.projects_skipped, Vec::new());
        assert_eq!(
            retrieval.degradation_reasons,
            vec!["planner_disabled".to_string()],
            "healthy validation adds no degradation beyond the real planner-off reason"
        );
        assert!(
            !retrieval.evidence.evidence.is_empty(),
            "positive control: anchor evidence retrieved"
        );
        assert_eq!(
            retrieval.evidence.degradations, retrieval.degradation_reasons,
            "Evidence consistency on the healthy path too"
        );
    }

    /// FIX6-01 分类金丝雀（与聚合单测互补）：异常跳过原因恰为稳定安全常量。
    #[test]
    fn unavailable_skip_reason_is_the_stable_constant() {
        let classified = classify_per_project_validation(PlannerScopeValidationError::Db(
            sqlx::Error::RowNotFound,
        ));
        match classified {
            SkippedValidation::Unavailable(reason) => {
                assert_eq!(reason, VALIDATION_INPUTS_UNAVAILABLE);
            }
            other => panic!("db failure must classify as unavailable: {other:?}"),
        }
    }
}
