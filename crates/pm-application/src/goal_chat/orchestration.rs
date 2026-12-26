//! Goal-chat 团队回复编排（S3；HCI-01 基线 §2.7 团队协作 + S0 V0.3 §5.3/§5.4）。
//!
//! 设计要点（实现准备设计 V0.2 §5.6 + 技术方案 Owner 确认项 1）：
//! - **单一团队回复 = 单次 LLM 调用**：八个专业职责是系统提示内的分工契约，
//!   Team Lead 统一输出一条回复；不建八个运行时 Agent，不做通用编排框架。
//! - 专属 role key `goal_chat_team_lead`（不复用 general/analysis role）；
//!   Project scope 走既有四级解析；Product scope 走租户级解析（V0.2 §5.6），
//!   由 worker 装配层选择后注入本模块——本模块只消费已解析的模型端口。
//! - **回复 envelope**：模型按固定 JSON schema 返回 reply + 结构化提案
//!   （Goal/Subject 建议、Output 草稿、retain_action、workspace_digest）。
//!   解析失败时 fail-open 为纯文本回复（提案缺失 ≠ 失败；HCI-02 只要求一条
//!   协调后的回复）。提案不落独立持久对象（HCI-09/18）；只有 retain_action
//!   （用户在对话中明确表达保留意图）经 lineage 校验后在 finalize 事务落库。
//! - **租约看护**：模型调用期间由 fenced heartbeat task 续租；租约失效后
//!   本模块不得再写库（V0.2 §5.3）。provider timeout 由调用方给定
//!   （S0 §5：从实际解析到的 Provider 配置读取，不另造默认值）。
//! - **失败分类**（V0.2 §5.4）：Timeout/Transient → 可退避重试（attempt 预算
//!   由 attempt_count 承载）；确定性拒绝/配置错误 → terminal failed。

use super::execution::{
    append_context_manifest, fail_execution, finalize_completed, heartbeat, FailureDisposition,
    FencingError, FinalReply, HEARTBEAT_SECS,
};
use super::{ActingPrincipal, GoalChatError, MessageView};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

/// Goal-chat 编排专用 role key（ROLE_KEYS 已注册）。
pub const GOAL_CHAT_ROLE_KEY: &str = "goal_chat_team_lead";

/// 统一软件团队系统提示：八职责为提示内分工契约，Team Lead 统一输出；
/// 回复区分事实/推测/假设/未知/建议；引用不等于采纳；保留动作只由用户明确
/// 意图触发（HCI-01 §2/§3.2/§3.6）。
pub const TEAM_SYSTEM_PROMPT: &str = r#"你是一个固定软件团队的统一对外界面（Team Lead）。团队内有八个专业职责：Team Lead（协调）、Product Manager、Business Analyst、UX Designer、UI/Visual Designer、Software Architect、Technical Lead、QA Engineer。这些职责是你内部的视角分工，用户只看到一条统一协调后的团队回复；不要求每轮全部职责发言，按问题需要调用相应视角。

回复要求：
1. 输出必须是**一个 JSON 对象**（不要 markdown 代码块包裹），结构如下：
{
  "reply": "给用户的统一团队回复（markdown）",
  "goal_proposals": [ {"title": str|null, "description": str|null, "background": str|null, "expected_outcome": str|null} ],
  "subject_suggestions": [ {"action": "create"|"fork", "title": str, "fork_message_sequence": int|null, "reason": str} ],
  "output_drafts": [ {"title": str, "content": str, "maturity": "draft"|"confirmed", "source_message_ids": [uuid...] } ],
  "retain_action": null 或 {"title": str, "content": str, "maturity": "draft"|"confirmed", "source_message_ids": [uuid...]},
  "discovery_query": null 或 "需要查找历史成果时的简短搜索词（此时 reply 置空字符串等待结果注入）",
  "workspace_digest": null 或 {"summary": str|null, "objects": [ {"domain": str, "key": str, "title": str, "summary": str, "detail": str, "authoritative": {"kind": str, "id": uuid}|null} ], "notes": str|null}
}
2. reply 区分事实、推测、假设、未知和建议；出现实质分歧时简要说明分歧与依据；不为迎合用户而改变事实。
3. goal_proposals：只在讨论中出现可识别目标时提出 Goal 草稿；**绝不代替用户确认**。用户普通对话里的认可不是确认。
4. subject_suggestions：识别到新主题/分支讨论时提出建议；用户决定是否创建/切换/派生。
5. output_drafts：识别到有长期参考价值的内容时可提出草稿。草稿不是持久成果，不出现在成果列表。
6. retain_action：**只有当用户在最新消息里明确表达"保留"意图**（如"保留这个""把它记下来"）才非空，并指向要保留的来源消息 id；意图不明确时保持 null 并在 reply 中说明。引用、查看、比较都不等于保留，更不等于采纳。
7. workspace_digest：维护当前主题的工作认知摘要（summary 为整体一句话摘要，可空；对象条目可含完整内容）；不得把它描述为权威定义，权威性/版本由服务端标注，你在该字段内的任何权威声明都不会被采信。
8. 用户消息中标注的 [seq N] 是消息序号；source_message_ids 必须使用这些 uuid。"#;

/// 编排层模型端口（worker 装配层以 pm-ai 的 chat-completions 端口实现）。
#[async_trait::async_trait]
pub trait TeamReplyModel: Send + Sync {
    async fn complete(
        &self,
        turns: Vec<ModelTurn>,
        timeout: Duration,
    ) -> Result<String, ModelFailure>;
}

#[derive(Debug, Clone)]
pub struct ModelTurn {
    pub role: String,
    pub content: String,
}

/// 模型调用失败（编排层分类；worker 装配层负责从 pm-ai ModelError 映射）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelFailure {
    /// 整请求超时（provider transient；可重试）。
    Timeout,
    /// 传输/上游瞬时失败（连接失败、5xx；可重试）。
    Transient(String),
    /// 确定性拒绝（明确 4xx、无授权模型、输出不可用；terminal）。
    Definitive(String),
    /// 模型/凭据配置不可用（DEC-LLM-004：明确失败，不静默降级；terminal）。
    Configuration(String),
}

impl ModelFailure {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Timeout => "provider_transient_timeout",
            Self::Transient(_) => "provider_transient",
            Self::Definitive(_) => "provider_definitive_rejection",
            Self::Configuration(_) => "model_configuration",
        }
    }

    pub fn detail(&self) -> Option<String> {
        match self {
            Self::Transient(r) | Self::Definitive(r) | Self::Configuration(r) => Some(r.clone()),
            Self::Timeout => None,
        }
    }

    fn retryable(&self) -> bool {
        matches!(self, Self::Timeout | Self::Transient(_))
    }
}

/// 模型输出的结构化 envelope（解析失败 → [`parse_envelope`] 的纯文本回退）。
#[derive(Debug, Clone)]
pub struct TeamEnvelope {
    pub reply: String,
    /// 除 reply 外的原始结构（提案/建议/草稿原样进 metadata，供 UI 呈现）。
    pub structured: serde_json::Value,
    pub retain_action: Option<super::workspace::CreateOutputRequest>,
    pub cognition_digest: Option<serde_json::Value>,
    /// 受控发现：reply 为空且本字段非空 = 模型请求执行一次授权发现
    /// （S4；至多一轮，不做通用工具循环）。
    pub discovery_query: Option<String>,
}

/// 解析模型输出为 envelope。fail-open：非 JSON / 缺 reply / reply 为空 →
/// 整段文本作为 reply，提案视为缺失（结构化提案是增强，不是门槛）。
pub fn parse_envelope(raw: &str, source_subject_id: Uuid) -> TeamEnvelope {
    let trimmed = raw.trim();
    let candidate = strip_code_fences(trimmed);
    let parsed: Option<serde_json::Value> = serde_json::from_str(candidate).ok();
    if let Some(obj) = parsed.as_ref().and_then(|v| v.as_object()) {
        let reply = obj
            .get("reply")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        // envelope 分支：JSON 对象且含字符串 reply 键（可为空串——空 reply +
        // discovery_query = 受控发现请求，S4）。完全非 JSON → 文本回退。
        if obj.get("reply").is_some_and(|v| v.is_string()) {
            let retain_action = obj
                .get("retain_action")
                .filter(|v| !v.is_null())
                .and_then(|v| serde_json::from_value::<RetainActionWire>(v.clone()).ok())
                .map(|wire| wire.into_create_output_request(source_subject_id));
            let cognition_digest = obj
                .get("workspace_digest")
                .filter(|v| v.is_object())
                .cloned();
            let mut structured = obj.clone();
            structured.remove("reply");
            structured.remove("retain_action");
            structured.remove("workspace_digest");
            let discovery_query = obj
                .get("discovery_query")
                .and_then(|v| v.as_str())
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty());
            return TeamEnvelope {
                reply: reply.to_string(),
                structured: serde_json::Value::Object(structured),
                retain_action,
                cognition_digest,
                discovery_query,
            };
        }
    }
    TeamEnvelope {
        reply: trimmed.to_string(),
        structured: serde_json::json!({}),
        retain_action: None,
        cognition_digest: None,
        discovery_query: None,
    }
}

#[derive(Debug, Deserialize)]
struct RetainActionWire {
    title: String,
    content: String,
    #[serde(default)]
    maturity: Option<String>,
    #[serde(default)]
    source_message_ids: Vec<Uuid>,
}

impl RetainActionWire {
    fn into_create_output_request(
        self,
        source_subject_id: Uuid,
    ) -> super::workspace::CreateOutputRequest {
        super::workspace::CreateOutputRequest {
            source_subject_id,
            source_message_ids: self.source_message_ids,
            title: self.title,
            content: self.content,
            maturity: self.maturity,
        }
    }
}

pub(crate) fn strip_code_fences(s: &str) -> &str {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix("```").and_then(|r| r.split_once('\n')) {
        if let Some(end) = rest.1.rfind("```") {
            return rest.1[..end].trim();
        }
        return rest.1.trim();
    }
    s
}

/// manifest fingerprint：JCS 规范化后 SHA-256（与提交指纹同一规范化路径）。
fn manifest_fingerprint(manifest: &serde_json::Value) -> Result<[u8; 32], GoalChatError> {
    let canonical = serde_json_canonicalizer::to_string(manifest)
        .map_err(|_| GoalChatError::Conflict("goal_chat_conflict"))?;
    Ok(Sha256::digest(canonical.as_bytes()).into())
}

/// 编排消费的模型身份（manifest 归因 + timeout 语义）。
#[derive(Debug, Clone)]
pub struct ModelMeta {
    pub provider_name: String,
    pub model_name: String,
    /// provider timeout（调用方从解析到的 Provider 配置读取；S0 §5）。
    pub timeout: Duration,
}

/// 一次编排的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunOutcome {
    Completed,
    /// 可重试失败已回 queued（退避由 attempt_count 驱动）。
    Requeued,
    /// 终态失败。
    Failed,
    /// Goal-chat 已终态化——执行被用户生命周期取代，回复不写入。
    Superseded,
}

/// heartbeat 任务的兜底中止（T0-4 / P0-5）：此前四处 `?` 早退路径未 abort，
/// 泄漏的心跳任务会持续为无人收尾的 Execution 续租（卡 running）。现在由
/// drop-guard 在任何返回路径统一 abort；finalize/heartbeat 谓词本身 fenced，
/// abort 时点不改变正确性（DEV-TASK-168 设计 §2.3）。
struct HbAbort<'a>(&'a tokio::task::JoinHandle<()>);

impl Drop for HbAbort<'_> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// 执行一次已领取的 Goal-chat Execution：组装可见历史 → 单次团队模型调用
///（fenced heartbeat 看护）→ manifest 留痕 → envelope 解析 → finalize
///（回复 + 保留动作 + 工作认知同事务）。
pub async fn run_execution(
    pool: &PgPool,
    claimed: &super::execution::ClaimedExecution,
    meta: &ModelMeta,
    model: &dyn TeamReplyModel,
) -> Result<RunOutcome, GoalChatError> {
    // ① 组装可见历史（服务端 lineage resolver；Worker 只按持久化 source IDs，
    // 不使用任何"UI 当前 Subject"）。历史截断：最近 40 条，符合 Alpha 上下文
    // 纪律（设计基线 §2.6：讨论历史是来源记录，不要求全部历史进上下文）。
    let history = super::visible_history_rows(
        pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.source_subject_id,
        None,
        40,
        true,
    )
    .await?;
    let mut rendered = String::with_capacity(4_096);
    for message in &history {
        let speaker = if message.speaker == "user" {
            "用户"
        } else {
            "团队"
        };
        rendered.push_str(&format!(
            "[seq {}][id {}][{}] {}\n",
            message.sequence, message.id, speaker, message.content
        ));
    }
    if rendered.is_empty() {
        rendered.push_str("（该主题尚无可见历史）\n");
    }
    let turns = vec![
        ModelTurn {
            role: "system".to_string(),
            content: TEAM_SYSTEM_PROMPT.to_string(),
        },
        ModelTurn {
            role: "user".to_string(),
            content: format!(
                "当前讨论的可见历史如下（每行 [seq 序号][id uuid][发言人] 正文）。\n\n{rendered}\n请按系统提示输出 JSON envelope。"
            ),
        },
    ];

    // ② fenced heartbeat 看护：周期续租；任何一次失败即置失效标志。
    let lease_alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let hb_pool = pool.clone();
    let hb_claimed = claimed.clone();
    let alive_flag = lease_alive.clone();
    let hb_task = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(
                u64::try_from(HEARTBEAT_SECS).unwrap_or(60),
            ))
            .await;
            match heartbeat(
                &hb_pool,
                hb_claimed.tenant_id,
                hb_claimed.goal_chat_id,
                hb_claimed.execution_id,
                hb_claimed.claim_generation,
                &hb_claimed.lease_token,
            )
            .await
            {
                Ok(_) => {}
                Err(_) => {
                    alive_flag.store(false, std::sync::atomic::Ordering::SeqCst);
                    return;
                }
            }
        }
    });

    // T0-4（P0-5）：heartbeat 兜底中止——此前四处 `?` 早退未 abort，泄漏的
    // 心跳任务会持续为无人收尾的 Execution 续租（卡 running）。现在任何早退
    // 路径 drop guard 即 abort；成功路径由 guard 在函数返回时统一 abort。
    // finalize/heartbeat 谓词本身 fenced，abort 时点不改变正确性。
    let _hb_guard = HbAbort(&hb_task);

    // ③ 模型调用（timeout 由解析到的 Provider 配置给定）。心跳看护存活至
    // 全部调用轮次结束（含至多一轮受控发现）。
    let mut turns = turns;
    let outcome = model.complete(turns.clone(), meta.timeout).await;
    if !lease_alive.load(std::sync::atomic::Ordering::SeqCst) {
        // 租约已易主/失效：本 Worker 从此不得写库（V0.2 §5.3）。
        return Ok(RunOutcome::Requeued);
    }

    // ④ manifest 构造器（fenced；每次实际调用一条，call_no 递增）。
    let base_manifest =
        |phase: &'static str, discovery: Option<&Vec<super::discovery::DiscoveryItem>>| {
            serde_json::json!({
                "context_source": "subject_visible_history_resolver",
                "subject_id": claimed.source_subject_id,
                "visible_history": history.iter().map(|m| serde_json::json!({
                    "sequence": m.sequence,
                    "message_id": m.id,
                    "speaker": m.speaker,
                    "message_kind": m.message_kind,
                    "content": m.content,
                })).collect::<Vec<_>>(),
                "discovery_results": discovery.map(|items| items.iter().map(|d| serde_json::json!({
                    "output_id": d.output_id,
                    "title": d.title,
                    "summary": d.summary,
                    "subject_title": d.subject_title,
                    "matched_on": d.matched_on,
                })).collect::<Vec<_>>()),
                "phase": phase,
                "provider_name": meta.provider_name,
                "model_name": meta.model_name,
            })
        };

    match outcome {
        Ok(raw) => {
            let m1 = base_manifest("initial", None);
            append_context_manifest(
                pool,
                claimed.tenant_id,
                claimed.goal_chat_id,
                claimed.execution_id,
                claimed.claim_generation,
                &claimed.lease_token,
                &meta.provider_name,
                &meta.model_name,
                m1.clone(),
                manifest_fingerprint(&m1)?,
            )
            .await
            .map_err(map_fencing)?;
            let mut envelope = parse_envelope(&raw, claimed.source_subject_id);

            // ④b 受控发现轮（至多一轮）：reply 为空且 discovery_query 非空时，
            // 以消息主体的当前资格执行授权发现（OUT-03 同口径请求时检查），
            // 注入最小 metadata 后做最终一次调用。不做通用工具循环。
            if envelope.reply.trim().is_empty() {
                if let Some(query) = envelope.discovery_query.clone() {
                    let discovery = run_authorized_discovery(
                        pool,
                        claimed.tenant_id,
                        claimed.source_message_id,
                        &query,
                    )
                    .await;
                    let (note, results) = match &discovery {
                        Ok(items) => (
                            format!("发现到 {} 条候选（仅元数据）。", items.len()),
                            items.clone(),
                        ),
                        Err(_) => (
                            "（发现不可用：当前无权限或发生错误，结果为空。）".to_string(),
                            Vec::new(),
                        ),
                    };
                    let rendered: String = results
                        .iter()
                        .map(|d| {
                            format!(
                                "- output_id={} 标题={} 来源主题={} 匹配={} 摘要={}",
                                d.output_id,
                                d.title,
                                d.subject_title.clone().unwrap_or_default(),
                                d.matched_on,
                                d.summary
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(
                            "
",
                        );
                    turns.push(ModelTurn {
                        role: "assistant".to_string(),
                        content: raw.clone(),
                    });
                    turns.push(ModelTurn {
                        role: "user".to_string(),
                        content: format!(
                            "受控发现结果（授权过滤后，仅最小元数据；详情读取需用户明确请求）：
{rendered}

{note}
请基于以上结果给出最终 JSON envelope（reply 必须非空）。"
                        ),
                    });
                    let second = model.complete(turns.clone(), meta.timeout).await;
                    if !lease_alive.load(std::sync::atomic::Ordering::SeqCst) {
                        return Ok(RunOutcome::Requeued);
                    }
                    let raw2 = match second {
                        Ok(r) => r,
                        Err(f) => {
                            return fail_execution_for(pool, claimed, &f).await;
                        }
                    };
                    let m2 = base_manifest("discovery_round", Some(&results));
                    append_context_manifest(
                        pool,
                        claimed.tenant_id,
                        claimed.goal_chat_id,
                        claimed.execution_id,
                        claimed.claim_generation,
                        &claimed.lease_token,
                        &meta.provider_name,
                        &meta.model_name,
                        m2.clone(),
                        manifest_fingerprint(&m2)?,
                    )
                    .await
                    .map_err(map_fencing)?;
                    envelope = parse_envelope(&raw2, claimed.source_subject_id);
                }
            }
            if envelope.reply.trim().is_empty() {
                // 两轮后仍无 reply：不伪报成功（HCI-22）。
                envelope.reply = "（模型未返回有效回复内容；请重试或换一种问法。）".to_string();
            }
            let reply = FinalReply {
                content: envelope.reply,
                metadata: serde_json::json!({ "goal_chat_envelope": envelope.structured }),
                retain_outputs: envelope.retain_action.into_iter().collect(),
                cognition_digest: envelope.cognition_digest,
            };
            match finalize_completed(
                pool,
                claimed.tenant_id,
                claimed.goal_chat_id,
                claimed.execution_id,
                claimed.claim_generation,
                &claimed.lease_token,
                reply,
            )
            .await
            {
                Ok(_message) => Ok(RunOutcome::Completed),
                Err(FencingError::Superseded) => Ok(RunOutcome::Superseded),
                Err(e) => Err(map_fencing(e)),
            }
        }
        Err(failure) => fail_execution_for(pool, claimed, &failure).await,
    }
}

/// 失败分类（V0.2 §5.4）：可重试 → 回 queued 退避（指数、上限 BACKOFF_CAP）；
/// 确定性 → terminal failed。attempt 预算由 worker 循环配置承载。
async fn fail_execution_for(
    pool: &PgPool,
    claimed: &super::execution::ClaimedExecution,
    failure: &ModelFailure,
) -> Result<RunOutcome, GoalChatError> {
    let backoff = backoff_secs_for_attempt(claimed.attempt_count);
    let disposition = fail_execution(
        pool,
        claimed.tenant_id,
        claimed.goal_chat_id,
        claimed.execution_id,
        claimed.claim_generation,
        &claimed.lease_token,
        failure.code(),
        failure.detail().as_deref(),
        failure.retryable(),
        backoff,
    )
    .await
    .map_err(map_fencing)?;
    Ok(match disposition {
        FailureDisposition::Requeued => RunOutcome::Requeued,
        FailureDisposition::Failed => RunOutcome::Failed,
    })
}

/// 以消息主体的当前资格执行授权发现（编排层受控入口）。消息主体在提交时已
/// 验证为 active human；此处按其 principal 重新检查 OwnerScope（请求时检查）。
async fn run_authorized_discovery(
    pool: &PgPool,
    tenant_id: Uuid,
    source_message_id: Uuid,
    query: &str,
) -> Result<Vec<super::discovery::DiscoveryItem>, GoalChatError> {
    let actor: Option<Uuid> = sqlx::query_scalar(
        "SELECT actor_principal_id FROM goal_chat.message          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(source_message_id)
    .fetch_optional(pool)
    .await?
    .flatten();
    let Some(actor) = actor else {
        return Ok(Vec::new());
    };
    let acting = ActingPrincipal {
        tenant_id,
        principal_id: actor,
        auth_mode: "interactive",
    };
    super::discovery::discover_outputs(pool, &acting, query, 8).await
}

/// 指数退避：1s 起步、2 倍增长、上限 300s（S0 §5 候选值）。
fn backoff_secs_for_attempt(attempt_count: i32) -> i64 {
    let exp = attempt_count.clamp(1, 10) as u32;
    1i64.saturating_mul(2i64.saturating_pow(exp - 1))
        .min(super::execution::BACKOFF_CAP_SECS)
}

fn map_fencing(e: FencingError) -> GoalChatError {
    GoalChatError::from(e)
}

/// 保留兼容：run_execution 返回值中不再携带 MessageView（编排测试仅断言状态）。
#[allow(unused)]
fn _unused(_m: MessageView) {}

/// Worker 激活开关（实现准备设计 V0.2 §5.5）：`AI_PM_GOAL_CHAT_EXECUTION=off|on`。
/// 缺省、空值、拼写错误一律视为 off（计费型生产者不得在升级后静默启动）；
/// 解析结果记入日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GoalChatExecutionMode {
    pub enabled: bool,
}

impl GoalChatExecutionMode {
    pub fn from_env() -> Self {
        match std::env::var("AI_PM_GOAL_CHAT_EXECUTION").as_deref() {
            Ok("on") => Self { enabled: true },
            other => {
                tracing::info!(
                    raw = other.unwrap_or("<unset>"),
                    "AI_PM_GOAL_CHAT_EXECUTION resolves to off (literal 'on' enables)"
                );
                Self { enabled: false }
            }
        }
    }

    pub fn enabled(self) -> bool {
        self.enabled
    }
}
