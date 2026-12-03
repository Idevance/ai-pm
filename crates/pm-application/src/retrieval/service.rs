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

/// 逐 Project 校验失败分类（FIX5-02，**唯一生产分类点**）：把校验入口的两类
/// 结构化失败映射为跳过原因——授权裁决拒绝 = 正常跳过（留痕、不计降级）；
/// IO 事实读取失败 = 异常跳过（留痕 + 触发整体降级码）。
#[derive(Debug)]
enum SkippedValidation {
    /// 正常跳过：授权/合规裁决拒绝（权限语义；不伪装成成功，也不转化为降级）。
    Rejected(String),
    /// 异常跳过：校验 IO 事实读取失败（基础设施故障；同时置整体降级）。
    Unavailable(String),
}

fn classify_per_project_validation(
    err: validator::PlannerScopeValidationError,
) -> SkippedValidation {
    match err {
        validator::PlannerScopeValidationError::Rejected(report) => {
            SkippedValidation::Rejected(render_report(&report))
        }
        validator::PlannerScopeValidationError::Db(err) => {
            SkippedValidation::Unavailable(format!("validation inputs unavailable: {err}"))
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
        let (plan, source, degradation) = self.build_plan(caller.project_id, query).await;
        let wants_traversal = validator::wants_cross_domain(&plan);
        // FIX5-01（R5-P2-01）：遍历降级只在「请求了遍历 且 scope 实际存在
        // sibling」时成立——单 Project scope 的 anchor 遍历已覆盖整个可访问
        // 范围，无未覆盖 sibling，不误报 anchor-only 缺口。
        let traversal_anchor_only = wants_traversal && scope_has_sibling(scope);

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

        // ③ 逐 Project 校验 + 执行（同一执行路径；FIX5-02：校验失败按类型分类
        //    处置，见 [`classify_per_project_validation`]——正常跳过不放大授权，
        //    异常跳过不静默）。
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
            let validated: ValidatedPlan = match validator::validate_for_planner_scope(
                &self.pool,
                plan.clone(),
                &sub_caller,
                scope,
            )
            .await
            {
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
            degradation,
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

    use super::{aggregate_degradations, classify_per_project_validation, SkippedValidation};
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

    /// FIX5-02 分类（真实错误值驱动）：IO 失败 → 异常跳过（原因标注基础设施
    /// 故障）；真实授权拒绝报告（契约纯函数产出，project_visible=false）→
    /// 正常跳过（渲染报告、无基础设施语义）。
    #[test]
    fn per_project_validation_classification_separates_normal_from_abnormal() {
        // ① Db 变体（真实 sqlx 错误值）→ 异常跳过。
        let classified = classify_per_project_validation(PlannerScopeValidationError::Db(
            sqlx::Error::RowNotFound,
        ));
        match classified {
            SkippedValidation::Unavailable(reason) => {
                assert!(
                    reason.starts_with("validation inputs unavailable"),
                    "db failure must be classified as infrastructure unavailability, got: {reason}"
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
