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
/// 遍历随 PDO-03D 设计——以缺口码显式记录，不静默丢弃）。
const PLANNER_SCOPE_TRAVERSAL_ANCHOR_ONLY: &str = "planner_scope_traversal_anchor_only";

/// 单次聚合查询结果（scope 内多 Project 证据已融合去重；Evidence.project_id
/// 保留各自来源 Project）。
#[derive(Debug, Clone)]
pub struct PlannerScopeQuery {
    pub scope: PlannerProjectReadScope,
    pub plan_source: String,
    /// 是否存在**任何**降级（FIX4：Planner 计划降级 **或** Retrieval 执行降级——
    /// 通道不可用 / scope 遍历受限；二者任一即 `true`）。
    pub degraded: bool,
    /// 全部降级原因码（FIX4：不再只含 Planner 原因）。确定性顺序 = Planner 原因
    /// （如有）→ 通道不可用码（收集序）→ 遍历受限码（如有）；同一原因只出现
    /// 一次；与 [`PlannerScopeQuery::evidence`] 内 `degradations` 同源同序。
    pub degradation_reasons: Vec<String>,
    /// scope 内实际查询的 Project（顺序 = scope 稳定序）。
    pub projects_queried: Vec<Uuid>,
    /// 因校验失败被跳过的 Project 与原因（如 Link 并发撤回后 scope 竞态）。
    pub projects_skipped: Vec<(Uuid, String)>,
    /// 融合去重后的证据包（gaps/degradations/budget 汇总）。
    pub evidence: EvidenceBundle,
}

/// 降级汇总（FIX4-01，**唯一生产汇总点**）：把 Planner 计划阶段降级与
/// Retrieval 执行阶段降级（通道不可用 / scope 遍历受限）合并为一条确定性原因
/// 序列——两类信息并存时不丢失任何一方，同一原因不重复（保留首次出现位置）。
///
/// 顺序契约：Planner 原因（如有）→ 通道不可用码（收集序）→ 遍历受限码。
fn aggregate_degradations(
    planner_degradation: Option<RetrievalDegradationReason>,
    unavailable_codes: &[String],
    traversal_anchor_only: bool,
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
    reasons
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
    ///   遍历边界随 PDO-03D 证据聚合一并设计；此处以缺口码显式记录，不静默丢弃。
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

        // ②b 计划级校验先在 anchor 上过一次：恶意/不合规计划在此整体拒绝
        //    （与单 Project `query()` 同语义——校验拒绝不静默降级）。
        let anchor_validated =
            validator::validate_for_planner_scope(&self.pool, plan.clone(), caller, scope)
                .await
                .map_err(|report| {
                    RetrievalError::Forbidden(format!(
                        "retrieval plan rejected: {}",
                        render_report(&report)
                    ))
                })?;
        let _ = anchor_validated;

        // ③ 逐 Project 校验 + 执行（同一执行路径；校验失败跳过并记录，不放大授权——
        //    仅可能源于解析后的并发 Link 撤回等竞态）。
        let mut all_hits: Vec<RetrievalEvidence> = Vec::new();
        let mut merged_traversal = TraversalResult::default();
        let mut unavailable_codes: Vec<String> = Vec::new();
        let mut projects_queried: Vec<Uuid> = Vec::new();
        let mut projects_skipped: Vec<(Uuid, String)> = Vec::new();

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
                Err(report) => {
                    projects_skipped.push((entry.project_id(), render_report(&report)));
                    continue;
                }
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
        let degradation_reasons =
            aggregate_degradations(degradation, &unavailable_codes, wants_traversal);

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
    //! 时不丢失、不重复、顺序确定。
    //!
    //! 覆盖说明（如实）：当前 `build_plan` 的确定性降级计划不请求 relationship
    //! 通道，「Planner 降级 + 遍历受限」经编排器不可同时产生；该组合在**生产
    //! 汇总函数**层面验证（编排器可达的组合由 tests/planner_context.rs 集成
    //! 测试走真实路径覆盖）。

    use super::aggregate_degradations;
    use kb_pc_contracts::retrieval::RetrievalDegradationReason;

    fn codes(unavailable: &[&str]) -> Vec<String> {
        unavailable.iter().map(|s| s.to_string()).collect()
    }

    /// 三类降级并存：全部保留、无重复、顺序 = Planner → 通道 → 遍历受限。
    #[test]
    fn keeps_all_reasons_when_planner_and_retrieval_degrade_together() {
        let reasons = aggregate_degradations(
            Some(RetrievalDegradationReason::PlannerTimeout),
            &codes(&["pc_fts_index_unavailable", "kb_section_index_unavailable"]),
            true,
        );
        assert_eq!(
            reasons,
            vec![
                "planner_timeout".to_string(),
                "pc_fts_index_unavailable".to_string(),
                "kb_section_index_unavailable".to_string(),
                "planner_scope_traversal_anchor_only".to_string(),
            ],
            "planner + channel + traversal degradations must all be preserved in order"
        );
    }

    /// 同一原因重复出现（如多 Project 同码）只保留首次；空输入 → 空序列。
    #[test]
    fn dedupes_repeated_codes_and_stays_empty_when_healthy() {
        let reasons = aggregate_degradations(
            Some(RetrievalDegradationReason::PlannerDisabled),
            &codes(&["pc_fts_index_unavailable", "pc_fts_index_unavailable"]),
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
            aggregate_degradations(None, &[], false).is_empty(),
            "healthy run must aggregate to zero reasons (degraded = false)"
        );
    }
}
