//! Goal-chat 成员协作（member_team 模式）流程测试（DEV-TASK-168 T2）。
//!
//! stub 模型 / stub 端口驱动 plan→members→synthesis 三段编排：
//! - 计划落库 + 审计 + Manifest（phase/member_key）；
//! - DAG 线性依赖与上游 findings 注入；
//! - D7 失败隔离（resolve 失败 → failed + 下游 skipped → synthesis 降级）；
//! - 成员输出修正重试 / 两次失败 → llm_output_unparseable；
//! - 调用预算 12/预检 11：预算触发 → pending 批量 skipped → synthesis 照常；
//! - D8-2：synthesis 的 discovery_query 被忽略且 Manifest 记录；
//! - deadline 写入前置（§10.1）→ execution_deadline_exceeded；
//! - 重领恢复步：completed 复用不重跑、running→pending 续跑；
//! - need_members=false → 退化单调用路径（D8-1）。
//! single_lead 回归由既有 goal_chat_execution / pm-api 四套件承载。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::execution;
use pm_application::goal_chat::orchestration::{
    run_member_execution, MemberTeamPorts, ModelFailure, ModelMeta, ModelTurn, RunOutcome,
    TeamReplyModel,
};
use pm_application::goal_chat::{
    ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
};
mod common;
use common::goal_chat_v04::{append_user_message, create_goal_chat, AppendMessageRequest};
use sqlx::PgPool;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

/// 项目 + 交互人类 principal（owning-Team 成员）+ Project-scoped Goal-chat。
async fn fixture(pool: &PgPool, code: &str) -> (Uuid, Uuid, ActingPrincipal<'static>) {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'member-test', true)")
        .bind(principal)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) VALUES ($1, $2, $3, 'member')")
        .bind(pm_domain::FIXTURE_TEAM)
        .bind(principal)
        .bind(pm_domain::SYSTEM_TENANT)
        .execute(pool)
        .await
        .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();
    (gc.id, gc.subject_id, acting)
}

async fn submit_message(
    pool: &PgPool,
    acting: &ActingPrincipal<'_>,
    gc_id: Uuid,
    subject_id: Uuid,
) -> (Uuid, Uuid) {
    let outcome = append_user_message(
        pool,
        acting,
        gc_id,
        AppendMessageRequest {
            subject_id,
            client_submission_id: Uuid::new_v4(),
            content: "触发协作".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    (outcome.message.id, outcome.execution.id)
}

fn meta(provider: &str) -> ModelMeta {
    ModelMeta {
        provider_name: provider.to_string(),
        model_name: format!("{provider}-model"),
        timeout: Duration::from_secs(30),
    }
}

/// 脚本化 stub：按调用次序出队响应/失败（None = 取响应），并捕获全部 turns。
#[derive(Clone)]
struct ScriptedModel {
    label: &'static str,
    responses: Arc<Mutex<Vec<String>>>,
    failures: Arc<Mutex<Vec<ModelFailure>>>,
    captured: Arc<Mutex<Vec<Vec<String>>>>,
    usage: Arc<Mutex<(Option<i64>, Option<i64>)>>,
}

impl ScriptedModel {
    fn new(label: &'static str) -> Self {
        Self {
            label,
            responses: Arc::new(Mutex::new(Vec::new())),
            failures: Arc::new(Mutex::new(Vec::new())),
            captured: Arc::new(Mutex::new(Vec::new())),
            usage: Arc::new(Mutex::new((None, None))),
        }
    }

    /// 注入每次成功调用的 usage（None = 保持既有的「不返回 usage」语义）。
    fn with_usage(mut self, prompt_tokens: i64, completion_tokens: i64) -> Self {
        *self.usage.lock().unwrap() = (Some(prompt_tokens), Some(completion_tokens));
        self
    }

    fn push(mut self, response: &str) -> Self {
        self.responses.lock().unwrap().push(response.to_string());
        self
    }

    fn push_failure(self, failure: ModelFailure) -> Self {
        self.failures.lock().unwrap().push(failure);
        self
    }

    fn calls(&self) -> usize {
        self.captured.lock().unwrap().len()
    }

    fn last_user_turn(&self) -> String {
        self.captured
            .lock()
            .unwrap()
            .last()
            .and_then(|t| t.get(1).cloned())
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl TeamReplyModel for ScriptedModel {
    async fn complete(
        &self,
        turns: Vec<ModelTurn>,
        _timeout: Duration,
    ) -> Result<pm_application::goal_chat::orchestration::ModelCompletion, ModelFailure> {
        self.captured
            .lock()
            .unwrap()
            .push(turns.iter().map(|t| t.content.clone()).collect());
        if let Some(failure) = self.failures.lock().unwrap().first().cloned() {
            self.failures.lock().unwrap().remove(0);
            return Err(failure);
        }
        let mut responses = self.responses.lock().unwrap();
        if responses.is_empty() {
            panic!("[{}] 脚本耗尽：出现未预期的模型调用", self.label);
        }
        let (usage_prompt_tokens, usage_completion_tokens) = *self.usage.lock().unwrap();
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content: responses.remove(0),
            usage_prompt_tokens,
            usage_completion_tokens,
        })
    }
}

/// 并发观测模型（N-05 矩阵 2）：记录进入/退出事件的全局顺序与同时在飞峰值，
/// 用短暂 sleep 让同一波次内并发调用的重叠可观测（当前线程 runtime 下也会让出）。
#[derive(Clone, Default)]
struct ConcurrencyTracker {
    in_flight: Arc<AtomicUsize>,
    max_in_flight: Arc<AtomicUsize>,
    events: Arc<Mutex<Vec<String>>>,
}

impl ConcurrencyTracker {
    fn enter(&self, label: &str) {
        let current = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_in_flight.fetch_max(current, Ordering::SeqCst);
        self.events.lock().unwrap().push(format!("enter:{label}"));
    }

    fn leave(&self, label: &str) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
        self.events.lock().unwrap().push(format!("leave:{label}"));
    }

    fn max(&self) -> usize {
        self.max_in_flight.load(Ordering::SeqCst)
    }

    fn events_snapshot(&self) -> Vec<String> {
        self.events.lock().unwrap().clone()
    }
}

#[derive(Clone)]
struct ProbeModel {
    label: &'static str,
    output: String,
    delay: Duration,
    tracker: ConcurrencyTracker,
    captured: Arc<Mutex<Vec<Vec<String>>>>,
}

impl ProbeModel {
    fn new(
        label: &'static str,
        conclusion: &str,
        delay: Duration,
        tracker: ConcurrencyTracker,
    ) -> Self {
        Self {
            label,
            output: default_member_output(conclusion),
            delay,
            tracker,
            captured: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn last_user_turn(&self) -> String {
        self.captured
            .lock()
            .unwrap()
            .last()
            .and_then(|t| t.get(1).cloned())
            .unwrap_or_default()
    }
}

#[async_trait::async_trait]
impl TeamReplyModel for ProbeModel {
    async fn complete(
        &self,
        turns: Vec<ModelTurn>,
        _timeout: Duration,
    ) -> Result<pm_application::goal_chat::orchestration::ModelCompletion, ModelFailure> {
        self.captured
            .lock()
            .unwrap()
            .push(turns.iter().map(|t| t.content.clone()).collect());
        self.tracker.enter(self.label);
        tokio::time::sleep(self.delay).await;
        self.tracker.leave(self.label);
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content: self.output.clone(),
            usage_prompt_tokens: None,
            usage_completion_tokens: None,
        })
    }
}

/// 成员端口 stub：按 member_key 出队脚本化成员模型；可注入 resolve 失败。
#[derive(Clone)]
struct StubPorts {
    member_models: Arc<Mutex<HashMap<String, Arc<dyn TeamReplyModel>>>>,
    resolve_failures: Arc<Mutex<HashMap<String, ModelFailure>>>,
    resolved: Arc<Mutex<Vec<String>>>,
}

impl StubPorts {
    fn new() -> Self {
        Self {
            member_models: Arc::new(Mutex::new(HashMap::new())),
            resolve_failures: Arc::new(Mutex::new(HashMap::new())),
            resolved: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn member(mut self, member_key: &str, model: ScriptedModel) -> Self {
        self.member_models
            .lock()
            .unwrap()
            .insert(member_key.to_string(), Arc::new(model));
        self
    }

    fn member_arc(mut self, member_key: &str, model: Arc<dyn TeamReplyModel>) -> Self {
        self.member_models
            .lock()
            .unwrap()
            .insert(member_key.to_string(), model);
        self
    }

    fn resolve_failure(self, member_key: &str, failure: ModelFailure) -> Self {
        self.resolve_failures
            .lock()
            .unwrap()
            .insert(member_key.to_string(), failure);
        self
    }

    fn resolved_keys(&self) -> Vec<String> {
        self.resolved.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl MemberTeamPorts for StubPorts {
    async fn resolve(
        &self,
        role_key: &str,
    ) -> Result<(Arc<dyn TeamReplyModel>, ModelMeta), ModelFailure> {
        self.resolved.lock().unwrap().push(role_key.to_string());
        if let Some(failure) = self.resolve_failures.lock().unwrap().get(role_key) {
            return Err(failure.clone());
        }
        let model: Arc<dyn TeamReplyModel> =
            match self.member_models.lock().unwrap().get(role_key).cloned() {
                Some(m) => m,
                None => Arc::new(
                    ScriptedModel::new("default-member")
                        .push(&default_member_output("默认成员结论")),
                ),
            };
        Ok((model, meta("member")))
    }
}

fn default_member_output(conclusion: &str) -> String {
    serde_json::json!({
        "findings_markdown": conclusion,
        "key_points": [conclusion],
        "open_questions": [],
        "confidence": "high",
        "citations": []
    })
    .to_string()
}

fn plan_json(assignments: &[(&str, Vec<i32>, &str)]) -> String {
    serde_json::json!({
        "need_members": !assignments.is_empty(),
        "reason": "测试计划",
        "assignments": assignments.iter().map(|(key, deps, instruction)| serde_json::json!({
            "member_key": key,
            "instruction": instruction,
            "depends_on": deps,
            "context": if deps.is_empty() { "history" } else { "history+upstream" },
        })).collect::<Vec<_>>()
    })
    .to_string()
}

fn envelope_json(reply: &str, discovery_query: Option<&str>) -> String {
    serde_json::json!({
        "reply": reply,
        "goal_proposals": [],
        "subject_suggestions": [],
        "output_drafts": [],
        "retain_action": serde_json::Value::Null,
        "discovery_query": discovery_query,
        "workspace_digest": serde_json::Value::Null,
    })
    .to_string()
}

async fn claim_one(pool: &PgPool, exec: Uuid) -> execution::ClaimedExecution {
    execution::claim_next(pool, "member-team-test", 8)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.execution_id == exec)
        .expect("execution claimable")
}

/// 参与记录（team_reply.metadata.goal_chat_envelope.participation）。
async fn participation_of(pool: &PgPool, exec: Uuid) -> Vec<serde_json::Value> {
    let value: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT metadata->'goal_chat_envelope'->'participation' \
           FROM goal_chat.message \
          WHERE execution_id = $1 AND message_kind = 'team_reply'",
    )
    .bind(exec)
    .fetch_one(pool)
    .await
    .unwrap();
    value
        .map(|v| v.as_array().cloned().unwrap_or_default())
        .unwrap_or_default()
}

async fn assignment_rows(
    pool: &PgPool,
    exec: Uuid,
) -> Vec<(String, String, i32, Option<String>, Option<String>)> {
    sqlx::query_as(
        "SELECT member_key, status, attempt_count, result_findings, failure_code \
           FROM goal_chat.member_assignment WHERE execution_id = $1 ORDER BY seq_no",
    )
    .bind(exec)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn manifest_phases(pool: &PgPool, exec: Uuid) -> Vec<(i32, Option<String>, String)> {
    sqlx::query_as(
        "SELECT call_no, member_key, manifest->>'phase' \
           FROM goal_chat.context_manifest WHERE execution_id = $1 ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(pool)
    .await
    .unwrap()
}

// ───────────────────────── 用例 ─────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn member_team_happy_path_linear_with_upstream_injection(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-HAPPY").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "澄清意图与范围"),
                (
                    "goal_chat_member_qa",
                    vec![1],
                    "基于产品经理结论给出风险清单",
                ),
            ]))
            .push(&envelope_json("统一团队回复", None)),
    );
    let pm_model = ScriptedModel::new("pm").push(&default_member_output("PM 结论：范围已澄清"));
    let qa_model = ScriptedModel::new("qa").push(&default_member_output("QA 结论：两条风险"));
    let ports = StubPorts::new()
        .member("goal_chat_member_pm", pm_model.clone())
        .member("goal_chat_member_qa", qa_model.clone());

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    // 单条 team_reply + 参与 metadata（服务端注入）。
    let participation = participation_of(&pool, exec).await;
    assert_eq!(participation.len(), 2);
    assert_eq!(participation[0]["member_key"], "goal_chat_member_pm");
    assert_eq!(participation[0]["status"], "completed");
    assert!(
        participation[0]["summary"]
            .as_str()
            .unwrap()
            .contains("PM 结论"),
        "summary 应为 findings 的 240 字符切片"
    );
    assert_eq!(participation[1]["status"], "completed");

    // 分派行：双双完成；QA 的 attempt 由 start+无重试 = 1。
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].0, "goal_chat_member_pm");
    assert_eq!(rows[0].1, "completed");
    assert_eq!(rows[0].2, 1);
    assert_eq!(rows[1].0, "goal_chat_member_qa");
    assert_eq!(rows[1].1, "completed");
    // 上游 findings 注入 QA 的 user turn。
    let qa_user = qa_model.last_user_turn();
    assert!(
        qa_user.contains("【上游成员 产品经理（goal_chat_member_pm）· findings】"),
        "QA 上下文必须注入上游 findings 标题行：{qa_user}"
    );
    assert!(qa_user.contains("PM 结论：范围已澄清"));

    // Manifest：plan(lead) → member(pm) → member(qa) → synthesis(lead)。
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(
        phases,
        vec![
            (1, Some("goal_chat_team_lead".into()), "plan".into()),
            (2, Some("goal_chat_member_pm".into()), "member".into()),
            (3, Some("goal_chat_member_qa".into()), "member".into()),
            (4, Some("goal_chat_team_lead".into()), "synthesis".into()),
        ]
    );

    // 审计：plan_created 落 governance.audit_log（Project scope）。
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log WHERE action = 'goal_chat_member_plan_created'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);

    // 提示词回声：plan 系统提示 + synthesis 追加规则。
    let lead_all = lead.captured.lock().unwrap().clone();
    assert!(lead_all[0][0].contains("【规划协作】"));
    assert!(lead_all.last().unwrap()[0].contains("团队协作补充规则"));
    // synthesis 后无额外调用（lead = plan + synthesis = 2）。
    assert_eq!(lead.calls(), 2);
}

#[sqlx::test(migrations = "../../migrations")]
async fn plan_invalid_output_retries_once_then_succeeds(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-PLANFIX").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push("这不是 JSON")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("回复", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("结论")),
    );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(lead.calls(), 3); // plan 修正 1 次 + synthesis
                                 // R-01：每次成功调用各占一行 plan Manifest（修正轮 accepted=false 原文入账）。
    let plan_rows: Vec<(i32, Option<String>, bool, String)> = sqlx::query_as(
        "SELECT call_no, manifest->'extra'->>'violation', (manifest->'extra'->>'accepted')::bool, \
                manifest->'extra'->>'raw_output' \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' = 'plan' ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(plan_rows.len(), 2);
    assert_eq!(plan_rows[0].2, false, "首轮修正行 accepted=false");
    assert!(plan_rows[0].3.contains("这不是 JSON"), "plan 原文必须入账");
    assert_eq!(plan_rows[1].2, true);
    assert_eq!(plan_rows[1].1, None);
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(phases[0].2, "plan");
}

#[sqlx::test(migrations = "../../migrations")]
async fn plan_unparseable_after_two_attempts_fails_execution(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-PLANBAD").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(ScriptedModel::new("lead").push("坏输出一").push("坏输出二"));
    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(StubPorts::new()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Failed);
    let (status, code): (String, String) =
        sqlx::query_as("SELECT status, failure_code FROM goal_chat.execution WHERE id = $1")
            .bind(exec)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(code, "member_plan_unparseable");
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE execution_id = $1 AND message_kind = 'team_reply'",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(replies, 0, "计划失败不得产出回复");
}

#[sqlx::test(migrations = "../../migrations")]
async fn need_members_false_delegates_to_single_lead_path(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-DIRECT").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(r#"{"need_members": false, "reason": "简单事实型问题", "assignments": []}"#)
            .push("直接回复（纯文本，fail-open）"),
    );
    let ports = StubPorts::new();
    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    assert!(ports.resolved_keys().is_empty(), "退化路径不得解析成员模型");
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(phases.len(), 2);
    assert_eq!(phases[0].2, "plan");
    assert_eq!(phases[1].2, "initial"); // 现状单调用路径（D8-1 含 discovery 语义）
    assert_eq!(
        phases[1].1, None,
        "single_lead 的 initial 行 member_key 为 NULL"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_resolve_failure_isolated_and_downstream_skipped(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-ISOLATE").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_architect", vec![], "可行性"),
                ("goal_chat_member_qa", vec![1], "基于架构结论"),
            ]))
            .push(&envelope_json("降级回复：架构视角缺席", None)),
    );
    let ports = StubPorts::new()
        .member(
            "goal_chat_member_qa",
            ScriptedModel::new("qa").push(&default_member_output("QA 结论")),
        )
        .resolve_failure(
            "goal_chat_member_architect",
            ModelFailure::Configuration("no credential".into()),
        );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed, "D7：synthesis 降级继续");

    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].1, "failed");
    assert_eq!(rows[0].4.as_deref(), Some("model_configuration"));
    assert_eq!(rows[1].1, "skipped");
    assert_eq!(rows[1].4.as_deref(), Some("upstream_failed"));

    let participation = participation_of(&pool, exec).await;
    assert_eq!(participation[0]["status"], "failed");
    assert_eq!(participation[1]["status"], "skipped");

    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log WHERE action = 'goal_chat_member_assignment_failed'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_output_parse_retry_then_success(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-FIX").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("回复", None)),
    );
    let pm_model = ScriptedModel::new("pm")
        .push("oops")
        .push(&default_member_output("修正后的结论"));
    let ports = StubPorts::new().member("goal_chat_member_pm", pm_model);

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].1, "completed");
    assert_eq!(rows[0].2, 2, "修正重试消耗第二次尝试");
    // R-01：成员修正重试 = 两次成功调用两行 member Manifest（首轮原文入账）。
    let member_rows: Vec<(bool, String)> = sqlx::query_as(
        "SELECT (manifest->'extra'->>'accepted')::bool, manifest->'extra'->>'raw_output' \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' = 'member' ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(member_rows.len(), 2);
    assert_eq!(member_rows[0].0, false);
    assert!(member_rows[0].1.contains("oops"), "首轮原文必须入账");
    assert_eq!(member_rows[1].0, true);
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_output_unparseable_twice_fails_and_skips_downstream(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-BADOUT").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "分析"),
                ("goal_chat_member_qa", vec![1], "复核"),
            ]))
            .push(&envelope_json("降级回复", None)),
    );
    let pm_model = ScriptedModel::new("pm").push("坏一").push("坏二");
    let ports = StubPorts::new().member("goal_chat_member_pm", pm_model);

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].1, "failed");
    assert_eq!(rows[0].4.as_deref(), Some("llm_output_unparseable"));
    assert_eq!(rows[1].1, "skipped");
    assert_eq!(rows[1].4.as_deref(), Some("upstream_failed"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn call_budget_exhaustion_skips_pending_and_synthesis_still_runs(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-BUDGET").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 预置 10 条成功 Manifest（call_no 1..=10）：plan 调用后账本达 11 ≥
    // 成员段预检阈值（11）→ pending 批量 skipped + synthesis 照常（D7）。
    // R-02 后 plan 段自带同预检：种 11 会在 plan 前短路（plan 段预算触发
    // = 无成员无分派的直接 synthesis），成员段路径由种 10 覆盖。
    for call_no in 1..=10i32 {
        sqlx::query(
            "INSERT INTO goal_chat.context_manifest \
               (tenant_id, goal_chat_id, execution_id, call_no, provider_name, model_name, \
                member_key, status, manifest, fingerprint) \
             VALUES ($1, $2, $3, $4, 'seed', 'seed-model', NULL, 'ok', '{\"phase\":\"history_seed\"}'::jsonb, $5)",
        )
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(gc)
        .bind(exec)
        .bind(call_no)
        .bind(vec![0u8; 32])
        .execute(&pool)
        .await
        .unwrap();
    }
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "分析一"),
                ("goal_chat_member_qa", vec![], "分析二"),
            ]))
            .push(&envelope_json("预算耗尽后的降级回复", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("不该发生")),
    );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed, "D7：synthesis 豁免预检");

    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].1, "skipped");
    assert_eq!(rows[0].4.as_deref(), Some("call_budget_exhausted"));
    assert_eq!(rows[1].1, "skipped");
    assert_eq!(rows[1].4.as_deref(), Some("call_budget_exhausted"));
    assert!(
        ports.resolved_keys().is_empty(),
        "预算触发的成员不得发起解析/调用"
    );
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(phases.last().unwrap().2, "synthesis");
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_wave_budget_gate_records_exactly_one_and_skips_other(pool: PgPool) {
    // N-01（T3/T4 复核）：波次并发下「预检 → 调用 → 落账」非原子——两个同波
    // 成员在 MAX=10 时同时通过预检并发调用，落账门（FOR UPDATE 串行化 +
    // MAX<11 条件插入）必须恰好收口为 1 completed + 1 skipped
    // (call_budget_exhausted)；非合成总账恒 ≤ 11，唯一约束不冲突。
    let (gc, subject, acting) = fixture(&pool, "GC-MT-BUDGET-RACE").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 预置 9 条（call_no 1..=9）：plan 落账后 MAX=10 → 波次预检（10<11）放行，
    // 两同波成员并发进入任务体（任务体预检同样通过）→ 竞态在落账门收口。
    for call_no in 1..=9i32 {
        sqlx::query(
            "INSERT INTO goal_chat.context_manifest \
               (tenant_id, goal_chat_id, execution_id, call_no, provider_name, model_name, \
                member_key, status, manifest, fingerprint) \
             VALUES ($1, $2, $3, $4, 'seed', 'seed-model', NULL, 'ok', '{\"phase\":\"history_seed\"}'::jsonb, $5)",
        )
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(gc)
        .bind(exec)
        .bind(call_no)
        .bind(vec![0u8; 32])
        .execute(&pool)
        .await
        .unwrap();
    }
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "分析一"),
                ("goal_chat_member_qa", vec![], "分析二"),
            ]))
            .push(&envelope_json("并发预算竞态后的降级回复", None)),
    );
    let ports = StubPorts::new()
        .member(
            "goal_chat_member_pm",
            ScriptedModel::new("pm").push(&default_member_output("其一结论")),
        )
        .member(
            "goal_chat_member_qa",
            ScriptedModel::new("qa").push(&default_member_output("其二结论")),
        );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed, "D7：synthesis 照常");

    // 恰好一 completed + 一 skipped(call_budget_exhausted)——哪边落账成功
    // 取决于调度，不作方向性假设。
    let rows = assignment_rows(&pool, exec).await;
    let mut completed = 0usize;
    let mut gated_skipped = 0usize;
    for r in &rows {
        match (r.1.as_str(), r.4.as_deref()) {
            ("completed", _) => completed += 1,
            ("skipped", Some("call_budget_exhausted")) => gated_skipped += 1,
            other => panic!("unexpected assignment state {other:?}"),
        }
    }
    assert_eq!(completed, 1, "恰一个成员落账成功并完成");
    assert_eq!(gated_skipped, 1, "另一成员被预算门就地 skip");

    // 两成员都进入了解析 + 调用（区别于波次级预检触发的零解析路径）。
    let mut keys = ports.resolved_keys();
    keys.sort();
    assert_eq!(keys, vec!["goal_chat_member_pm", "goal_chat_member_qa"]);

    // 非合成总账 = 9 seed + 1 plan + 1 member = 11（上限不被并发突破）；
    // synthesis 豁免追加 1 行 = 总 12，末行为 synthesis。
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(phases.len(), 12);
    let non_synthesis = phases.iter().filter(|p| p.2 != "synthesis").count();
    assert_eq!(non_synthesis, 11, "§7.2 非合成上限 11 不被并发突破");
    assert_eq!(phases.last().unwrap().2, "synthesis");
}

#[sqlx::test(migrations = "../../migrations")]
async fn synthesis_discovery_query_is_ignored_and_recorded(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-D8").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("基于已有信息的回复", Some("历史成果"))),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("PM 结论")),
    );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(
        lead.calls(),
        2,
        "discovery 被忽略：不得出现第三轮 lead 调用"
    );
    let phases = manifest_phases(&pool, exec).await;
    assert!(phases.iter().all(|(_, _, p)| p != "discovery_round"));
    let ignored: String = sqlx::query_scalar(
        "SELECT manifest->'extra'->>'discovery_ignored' FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' = 'synthesis'",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(ignored, "true");
}

#[sqlx::test(migrations = "../../migrations")]
async fn expired_deadline_blocks_member_start(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-DEADLINE").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    sqlx::query(
        "UPDATE goal_chat.execution SET deadline_at = now() - interval '1 seconds' WHERE id = $1",
    )
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();
    // T3 复验 1（§10.1）：deadline 已过的执行在 claim 时即被终态化，
    // 不签发租约——claim 返回空。
    let claimed_list = execution::claim_next(&pool, "member-team-test", 8)
        .await
        .unwrap();
    assert!(
        claimed_list.iter().all(|c| c.execution_id != exec),
        "总账过期的执行不得被领取"
    );
    let (status, code): (String, String) =
        sqlx::query_as("SELECT status, failure_code FROM goal_chat.execution WHERE id = $1")
            .bind(exec)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, "failed");
    assert_eq!(code, "execution_deadline_exceeded");
    let rows = assignment_rows(&pool, exec).await;
    assert!(
        rows.is_empty(),
        "claim 时终态化：不落任何成员分派、无模型调用"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn resume_reuses_completed_assignments_and_reruns_running(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-RESUME").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 预置分派行：#1 completed（attempt=1）；#2 running（attempt=1，模拟 worker 中途崩溃）。
    let plan_instruction = "分析";
    sqlx::query(
        "INSERT INTO goal_chat.member_assignment \
           (tenant_id, goal_chat_id, execution_id, member_key, seq_no, instruction, depends_on, \
            context_spec, status, attempt_count, result_findings, finished_at) \
         VALUES ($1, $2, $3, 'goal_chat_member_pm', 1, $4, '{}', 'history', 'completed', 1, '预置结论（不得被覆盖）', now()), \
                ($1, $2, $3, 'goal_chat_member_qa', 2, $4, ARRAY[1]::integer[], 'history+upstream', 'running', 1, NULL, NULL)",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .bind(exec)
    .bind(plan_instruction)
    .execute(&pool)
    .await
    .unwrap();

    let claimed = claim_one(&pool, exec).await;
    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], plan_instruction),
                ("goal_chat_member_qa", vec![1], plan_instruction),
            ]))
            .push(&envelope_json("恢复后的统一回复", None)),
    );
    let qa_model = ScriptedModel::new("qa").push(&default_member_output("QA 续跑结论"));
    let ports = StubPorts::new().member("goal_chat_member_qa", qa_model.clone());

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows[0].1, "completed");
    assert_eq!(
        rows[0].3.as_deref(),
        Some("预置结论（不得被覆盖）"),
        "completed 节点重领后必须复用，绝不重跑"
    );
    assert_eq!(rows[0].2, 1, "completed 节点 attempt 不变");
    assert_eq!(rows[1].1, "completed");
    assert_eq!(rows[1].2, 2, "running→pending 恢复后续跑 attempt+1");
    let qa_user = qa_model.last_user_turn();
    assert!(
        qa_user.contains("预置结论"),
        "续跑 QA 必须看到上游既有 findings"
    );
}

/// RC-01（T2 复核）：plan 段预算 break 的空计划经 ③b 退化前必须收敛孤儿
/// 分派——重领场景此前尝试遗留的 running/pending 行不得以 completed
/// Execution 遗留（§8.4：Completed 的分派必为终态）。
#[sqlx::test(migrations = "../../migrations")]
async fn budget_break_at_plan_terminalizes_orphan_assignments(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-ORPHAN").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 预置 11 条 Manifest（账本 ≥ plan 段预检阈值）+ 孤儿分派（上一次尝试遗留：
    // #1 running attempt=1；#2 pending attempt=0）。
    for call_no in 1..=11i32 {
        sqlx::query(
            "INSERT INTO goal_chat.context_manifest \
               (tenant_id, goal_chat_id, execution_id, call_no, provider_name, model_name, \
                member_key, status, manifest, fingerprint) \
             VALUES ($1, $2, $3, $4, 'seed', 'seed-model', NULL, 'ok', \
                     '{\"phase\":\"history_seed\"}'::jsonb, $5)",
        )
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(gc)
        .bind(exec)
        .bind(call_no)
        .bind(vec![0u8; 32])
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO goal_chat.member_assignment \
           (tenant_id, goal_chat_id, execution_id, member_key, seq_no, instruction, depends_on, \
            context_spec, status, attempt_count, finished_at) \
         VALUES ($1, $2, $3, 'goal_chat_member_pm', 1, '遗留指令', '{}', 'history', 'running', 1, NULL), \
                ($1, $2, $3, 'goal_chat_member_qa', 2, '遗留指令', '{}', 'history', 'pending', 0, NULL)",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .bind(exec)
    .execute(&pool)
    .await
    .unwrap();

    let claimed = claim_one(&pool, exec).await;
    // 预算 break 发生在 plan 调用之前 → lead 仅被 single_lead 调用一次。
    let lead = Arc::new(ScriptedModel::new("lead").push("降级回复（纯文本 fail-open）"));
    let ports = StubPorts::new();

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(lead.calls(), 1, "预算 break 后不得有 plan 调用");

    // 孤儿分派全部终态化（恢复步 + 批量 skip）。
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows.len(), 2);
    for (member_key, status, _attempts, _findings, code) in &rows {
        assert_eq!(status, "skipped", "分派 {member_key} 必须终态化");
        assert_eq!(code.as_deref(), Some("call_budget_exhausted"));
    }

    // 完成事实：恰一条 team_reply + synthesis Manifest 记录 plan 段预算跳过。
    let replies: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.message WHERE execution_id = $1 AND message_kind = 'team_reply'",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(replies, 1);
    // RC-02 口径：③b 委托路径无 plan/member/synthesis Manifest 行（无调用即无行）；
    // 预算 break 的持久化账本证据 = 孤儿分派行的 call_budget_exhausted
    // （上方已断言）+ plan 行缺席。
    let member_flow_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' IN ('plan', 'member', 'synthesis')",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(member_flow_rows, 0, "预算 break 后不得有任何成员流调用行");
}

// ───────────────────────── T4 ops 服务层契约 ─────────────────────────

use pm_application::goal_chat::ops;

/// T4-1：execution 详情 / 参与列表 / PATCH mode / 取消（fenced + 审计）。
#[sqlx::test(migrations = "../../migrations")]
async fn ops_execution_detail_assignments_patch_cancel(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-OPS").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("统一回复", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("PM 运营结论")),
    );
    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        std::sync::Arc::new(ports.clone()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    // GET detail：collaboration_mode 报当前值；completed 无 failure。
    let detail = ops::get_execution_detail(&pool, &acting, gc, exec)
        .await
        .unwrap();
    assert_eq!(detail.status, "completed");
    assert_eq!(detail.collaboration_mode, "single_lead");
    assert_eq!(detail.failure_code, None);

    // PATCH mode：合法值写入；非法值 400 Validation。
    ops::set_collaboration_mode(&pool, &acting, gc, "member_team")
        .await
        .unwrap();
    let detail2 = ops::get_execution_detail(&pool, &acting, gc, exec)
        .await
        .unwrap();
    assert_eq!(
        detail2.collaboration_mode, "member_team",
        "collaboration_mode 报当前值（in-flight 已按 claim 值走完）"
    );
    let bad = ops::set_collaboration_mode(&pool, &acting, gc, "agent_swarm").await;
    assert!(matches!(
        bad,
        Err(GoalChatError::Validation("invalid_collaboration_mode"))
    ));

    // 参与列表：completed 后 summary 为 240 切片、display 来自目录。
    let views = ops::list_assignments(&pool, &acting, gc, exec)
        .await
        .unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].display_name, "产品经理");
    assert_eq!(views[0].status, "completed");
    assert_eq!(views[0].summary.as_deref(), Some("PM 运营结论"));

    // 取消：终态执行 → 409 goal_chat_execution_not_active。
    // fixture 无 principal_identity 行 → identity_id 用 None（principal()）；
    // 生产路径由 API 层以真实 identity_id 构造 identified()。
    let actor = pm_application::actor::AuditActor::principal(acting.principal_id);
    let cancel = ops::cancel_execution(&pool, &acting, &actor, gc, exec).await;
    assert!(matches!(
        cancel,
        Err(GoalChatError::Conflict("goal_chat_execution_not_active"))
    ));

    // 在途取消：提交新消息 → claim（running）→ cancel → execution cancelled
    // + 分派（此时 plan 未跑，无分派行）→ cancelled + 审计一条。
    let (_m2, exec2) = submit_message(&pool, &acting, gc, subject).await;
    let claimed2 = claim_one(&pool, exec2).await;
    let view = ops::cancel_execution(&pool, &acting, &actor, gc, exec2)
        .await
        .unwrap();
    assert_eq!(view.status, "cancelled");
    let _ = claimed2;
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log WHERE action = 'goal_chat_execution_cancelled'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 1);
    let (ex_status, _): (String, Option<String>) =
        sqlx::query_as("SELECT status, failure_code FROM goal_chat.execution WHERE id = $1")
            .bind(exec2)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(ex_status, "cancelled");
}

/// T4-2：跨租户/越权 → 404 同口径（不泄露存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn ops_access_fail_closed(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-OPS-ACL").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    // 非 OwnerScope 成员（无 team_member 行的另一个 human）。
    let outsider = Uuid::new_v4();
    sqlx::query("INSERT INTO core.principal (id, kind, display_name, is_active) VALUES ($1, 'human', 'outsider', true)")
        .bind(outsider)
        .execute(&pool)
        .await
        .unwrap();
    let outsider_acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: outsider,
        auth_mode: "interactive",
    };
    assert!(ops::get_execution_detail(&pool, &outsider_acting, gc, exec)
        .await
        .is_err());
    assert!(ops::list_assignments(&pool, &outsider_acting, gc, exec)
        .await
        .is_err());
    let actor = pm_application::actor::AuditActor::principal(outsider);
    assert!(
        ops::cancel_execution(&pool, &outsider_acting, &actor, gc, exec)
            .await
            .is_err()
    );
}

// ───────────────────────── WP-B（DEV-TASK-179）：T4-b 测试残差 ─────────────────────────

/// 测试专用第四名成员（Alpha 目录仅 3 员，矩阵 2 菱形需要 4 个不同 member_key）。
async fn seed_extra_member(pool: &PgPool, member_key: &str, display_name: &str) {
    sqlx::query(
        "INSERT INTO goal_chat.team_member \
           (member_key, display_name, display_name_en, role_category, role_contract) \
         VALUES ($1, $2, $3, 'engineering', '{\"identity\":{}}'::jsonb) \
         ON CONFLICT (member_key) DO NOTHING",
    )
    .bind(member_key)
    .bind(display_name)
    .bind(display_name)
    .execute(pool)
    .await
    .unwrap();
}

/// Product-scoped Goal-chat（owner_project_id = NULL）：用于 R-09 的 Product 审计分支。
async fn product_fixture(
    pool: &PgPool,
    code: &str,
) -> (Uuid, Uuid, Uuid, ActingPrincipal<'static>) {
    let principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'product-member-test', true)",
    )
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(principal)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    let acting = ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    };
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, $4, $5, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(code)
    .bind(&product_key)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(product_id)
    .bind(principal)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    let gc = create_goal_chat(
        pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Product(product_id),
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();
    (gc.id, gc.subject_id, product_id, acting)
}

/// R-07（矩阵 9）：stub 注入 usage → plan/member/synthesis 三行 manifest 与
/// completed assignment 行的 usage/latency/provider/model 均落账非空。
#[sqlx::test(migrations = "../../migrations")]
async fn matrix9_usage_and_latency_persisted_for_all_member_team_calls(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-USAGE").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .with_usage(100, 20)
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("usage 落账回复", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm")
            .with_usage(50, 10)
            .push(&default_member_output("PM usage 结论")),
    );
    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    type ManifestUsageRow = (
        i32,
        Option<String>,
        String,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        String,
        String,
    );
    let rows: Vec<ManifestUsageRow> = sqlx::query_as(
        "SELECT call_no, member_key, manifest->>'phase', usage_prompt_tokens, \
                usage_completion_tokens, latency_ms, provider_name, model_name \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 3, "矩阵 9：plan / member / synthesis 各一行");

    let expected = [
        (
            "plan",
            "goal_chat_team_lead",
            100,
            20,
            "team-lead",
            "team-lead-model",
        ),
        (
            "member",
            "goal_chat_member_pm",
            50,
            10,
            "member",
            "member-model",
        ),
        (
            "synthesis",
            "goal_chat_team_lead",
            100,
            20,
            "team-lead",
            "team-lead-model",
        ),
    ];
    for (idx, (phase, member_key, prompt, completion, provider, model)) in
        expected.iter().enumerate()
    {
        let row = &rows[idx];
        assert_eq!(row.0, (idx + 1) as i32);
        assert_eq!(row.1.as_deref(), Some(*member_key), "{phase} member_key");
        assert_eq!(row.2, *phase);
        assert_eq!(row.3, Some(*prompt), "{phase} prompt usage 非空且一致");
        assert_eq!(
            row.4,
            Some(*completion),
            "{phase} completion usage 非空且一致"
        );
        assert!(
            row.5.is_some_and(|ms| ms >= 0),
            "{phase} latency_ms 必须非空且非负: {:?}",
            row.5
        );
        assert_eq!(row.6, *provider);
        assert_eq!(row.7, *model);
    }

    let (prompt, completion, latency, provider, model): (
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT usage_prompt_tokens, usage_completion_tokens, latency_ms, \
                provider_name, model_name \
           FROM goal_chat.member_assignment WHERE execution_id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(prompt, Some(50), "assignment prompt usage 透视");
    assert_eq!(completion, Some(10), "assignment completion usage 透视");
    assert!(
        latency.is_some_and(|ms| ms >= 0),
        "assignment latency_ms 必须非空且非负: {latency:?}"
    );
    assert_eq!(provider.as_deref(), Some("member"));
    assert_eq!(model.as_deref(), Some("member-model"));
}

/// R-09（矩阵 10 Product 侧）：Product-scoped Goal-chat 的取消审计与成员计划
/// 审计走 `append_audit_product*`：project_id 为 NULL、tenant_id 显式落租户。
#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_cancel_and_member_plan_audits_are_tenant_scoped(pool: PgPool) {
    let (gc, subject, product_id, acting) = product_fixture(&pool, "GC-MT-PROD-AUDIT").await;
    let owner_scope: (Option<Uuid>, Option<Uuid>) = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id FROM goal_chat.goal_chat WHERE id = $1",
    )
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner_scope, (None, Some(product_id)));

    // ① Execution 级取消 → goal_chat_execution_cancelled（Product 审计分支）。
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;
    let actor = pm_application::actor::AuditActor::principal(acting.principal_id);
    let cancelled = ops::cancel_execution(&pool, &acting, &actor, gc, exec)
        .await
        .unwrap();
    assert_eq!(cancelled.status, "cancelled");
    let _ = claimed;

    let cancel_audit: (Option<Uuid>, Uuid, Uuid, Option<Uuid>) = sqlx::query_as(
        "SELECT project_id, tenant_id, actor_id, target_id FROM governance.audit_log \
          WHERE action = 'goal_chat_execution_cancelled' AND target_id = $1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(cancel_audit.0, None, "Product 审计 project_id 必须为 NULL");
    assert_eq!(cancel_audit.1, pm_domain::SYSTEM_TENANT);
    assert_eq!(cancel_audit.2, acting.principal_id);
    assert_eq!(cancel_audit.3, Some(exec));

    // ② 第二次执行跑 member_team 计划 → goal_chat_member_plan_created 同走
    //    Product 审计分支（append_audit_product_with_after）。
    let (_m2, exec2) = submit_message(&pool, &acting, gc, subject).await;
    let claimed2 = claim_one(&pool, exec2).await;
    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "产品域分析")]))
            .push(&envelope_json("产品域成员协作回复", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("产品域结论")),
    );
    let outcome = run_member_execution(
        &pool,
        &claimed2,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    let plan_audit: (Option<Uuid>, Uuid, Option<serde_json::Value>) = sqlx::query_as(
        "SELECT project_id, tenant_id, after_data FROM governance.audit_log \
          WHERE action = 'goal_chat_member_plan_created' AND target_id = $1",
    )
    .bind(exec2)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(plan_audit.0, None, "Product 审计 project_id 必须为 NULL");
    assert_eq!(plan_audit.1, pm_domain::SYSTEM_TENANT);
    assert!(plan_audit.2.is_some(), "计划审计 after_data 快照必须落账");
}

/// N-05（矩阵 2）：菱形 1→{2,3}→4 —— 中间两支真实重叠并发（峰值=2，≤2），
/// 汇合成员在两支全部完成之后才启动，并同时收到两支 findings 注入。
#[sqlx::test(migrations = "../../migrations")]
async fn matrix2_diamond_runs_middle_branches_in_parallel_and_joins_upstream(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-DIAMOND").await;
    seed_extra_member(&pool, "goal_chat_member_extra", "交付经理").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "根任务"),
                ("goal_chat_member_architect", vec![1], "架构分支"),
                ("goal_chat_member_qa", vec![1], "测试分支"),
                ("goal_chat_member_extra", vec![2, 3], "汇合任务"),
            ]))
            .push(&envelope_json("菱形汇合回复", None)),
    );
    let tracker = ConcurrencyTracker::default();
    let branch_delay = Duration::from_millis(150);
    let join_probe = ProbeModel::new("join", "汇合结论", Duration::ZERO, tracker.clone());
    let join_handle = join_probe.clone();
    let ports = StubPorts::new()
        .member_arc(
            "goal_chat_member_pm",
            Arc::new(ProbeModel::new(
                "pm",
                "根结论",
                Duration::ZERO,
                tracker.clone(),
            )),
        )
        .member_arc(
            "goal_chat_member_architect",
            Arc::new(ProbeModel::new(
                "architect",
                "架构分支结论",
                branch_delay,
                tracker.clone(),
            )),
        )
        .member_arc(
            "goal_chat_member_qa",
            Arc::new(ProbeModel::new(
                "qa",
                "测试分支结论",
                branch_delay,
                tracker.clone(),
            )),
        )
        .member_arc("goal_chat_member_extra", Arc::new(join_probe));

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    assert_eq!(
        tracker.max(),
        2,
        "菱形中间两支必须并发（峰值 2）且受 GOAL_CHAT_MEMBER_CONCURRENCY=2 约束"
    );
    let events = tracker.events_snapshot();
    let pos = |needle: &str| {
        events
            .iter()
            .position(|e| e == needle)
            .unwrap_or_else(|| panic!("缺失事件 {needle}: {events:?}"))
    };
    assert!(pos("leave:architect") < pos("enter:join"));
    assert!(pos("leave:qa") < pos("enter:join"));
    assert!(pos("enter:pm") < pos("enter:architect"));
    assert!(pos("enter:pm") < pos("enter:qa"));
    assert!(pos("leave:pm") < pos("enter:architect"));
    assert!(pos("leave:pm") < pos("enter:qa"));

    let join_turn = join_handle.last_user_turn();
    assert!(
        join_turn.contains("架构分支结论"),
        "汇合成员必须收到架构分支 findings: {join_turn}"
    );
    assert!(
        join_turn.contains("测试分支结论"),
        "汇合成员必须收到测试分支 findings: {join_turn}"
    );

    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.1 == "completed"), "rows: {rows:?}");
    let phases = manifest_phases(&pool, exec).await;
    assert_eq!(
        phases.iter().filter(|p| p.2 == "member").count(),
        4,
        "4 个成员各落一行 member manifest"
    );
    assert_eq!(phases.last().unwrap().2, "synthesis");
}

/// N-05（矩阵 2）：3 个同波就绪成员时信号量硬上限 = 2 —— 并发峰值恰为 2，
/// 绝不超过 2；三根全部完成后汇合成员才启动并收到三根 findings。
#[sqlx::test(migrations = "../../migrations")]
async fn matrix2_three_ready_members_capped_at_two_concurrent_calls(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-CAP2").await;
    seed_extra_member(&pool, "goal_chat_member_extra", "交付经理").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[
                ("goal_chat_member_pm", vec![], "根一"),
                ("goal_chat_member_architect", vec![], "根二"),
                ("goal_chat_member_qa", vec![], "根三"),
                ("goal_chat_member_extra", vec![1, 2, 3], "汇合"),
            ]))
            .push(&envelope_json("并发上限回复", None)),
    );
    let tracker = ConcurrencyTracker::default();
    let root_delay = Duration::from_millis(180);
    let join_probe = ProbeModel::new("join", "汇合结论", Duration::ZERO, tracker.clone());
    let join_handle = join_probe.clone();
    let ports = StubPorts::new()
        .member_arc(
            "goal_chat_member_pm",
            Arc::new(ProbeModel::new(
                "pm",
                "根一结论",
                root_delay,
                tracker.clone(),
            )),
        )
        .member_arc(
            "goal_chat_member_architect",
            Arc::new(ProbeModel::new(
                "architect",
                "根二结论",
                root_delay,
                tracker.clone(),
            )),
        )
        .member_arc(
            "goal_chat_member_qa",
            Arc::new(ProbeModel::new(
                "qa",
                "根三结论",
                root_delay,
                tracker.clone(),
            )),
        )
        .member_arc("goal_chat_member_extra", Arc::new(join_probe));

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    assert_eq!(
        tracker.max(),
        2,
        "3 个就绪成员的同波并发峰值必须恰为信号量上限 2（不得为 3）"
    );
    let events = tracker.events_snapshot();
    let pos = |needle: &str| {
        events
            .iter()
            .position(|e| e == needle)
            .unwrap_or_else(|| panic!("缺失事件 {needle}: {events:?}"))
    };
    for label in ["pm", "architect", "qa"] {
        assert!(
            pos(&format!("leave:{label}")) < pos("enter:join"),
            "{label} 必须在汇合成员启动前完成: {events:?}"
        );
    }
    let join_turn = join_handle.last_user_turn();
    for finding in ["根一结论", "根二结论", "根三结论"] {
        assert!(
            join_turn.contains(finding),
            "汇合成员必须收到 {finding}: {join_turn}"
        );
    }
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows.len(), 4);
    assert!(rows.iter().all(|r| r.1 == "completed"), "rows: {rows:?}");
}

/// N-05（RC-03）：任务体内「调用前预算预检」就地 skip 分支专项用例。
/// 种 9 行 → plan 落第 10 行 → 成员首次调用返回不可解析 JSON 落第 11 行 →
/// 修正重试进入循环顶部时 MAX=11 ≥ 11 → 不再发起第二次调用，分派就地
/// skipped(call_budget_exhausted)，synthesis 照常（D7）。
#[sqlx::test(migrations = "../../migrations")]
async fn member_retry_pre_call_budget_exhausted_skips_in_place(pool: PgPool) {
    let (gc, subject, acting) = fixture(&pool, "GC-MT-RETRY-BUDGET").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    for call_no in 1..=9i32 {
        sqlx::query(
            "INSERT INTO goal_chat.context_manifest \
               (tenant_id, goal_chat_id, execution_id, call_no, provider_name, model_name, \
                member_key, status, manifest, fingerprint) \
             VALUES ($1, $2, $3, $4, 'seed', 'seed-model', NULL, 'ok', '{\"phase\":\"history_seed\"}'::jsonb, $5)",
        )
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(gc)
        .bind(exec)
        .bind(call_no)
        .bind(vec![0u8; 32])
        .execute(&pool)
        .await
        .unwrap();
    }
    let claimed = claim_one(&pool, exec).await;

    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(&envelope_json("重试预算耗尽后的降级回复", None)),
    );
    let member = ScriptedModel::new("pm").push("这不是合法 JSON");
    let member_handle = member.clone();
    let ports = StubPorts::new().member("goal_chat_member_pm", member);

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        None,
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed, "D7：synthesis 豁免预检");

    assert_eq!(
        member_handle.calls(),
        1,
        "预算耗尽后修正重试不得再发起第二次成员模型调用"
    );
    let rows = assignment_rows(&pool, exec).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "skipped");
    assert_eq!(
        rows[0].4.as_deref(),
        Some("call_budget_exhausted"),
        "任务体内就地 skip 必须带诚实原因码"
    );
    let phases = manifest_phases(&pool, exec).await;
    let member_rows = phases.iter().filter(|p| p.2 == "member").count();
    assert_eq!(member_rows, 1, "只落首次调用一行 member manifest");
    let non_synthesis = phases.iter().filter(|p| p.2 != "synthesis").count();
    assert_eq!(
        non_synthesis, 11,
        "非合成总账恒为 11（9 seed + 1 plan + 1 member）"
    );
    assert_eq!(phases.len(), 12, "synthesis 追加第 12 行");
    assert_eq!(phases.last().unwrap().2, "synthesis");
}

// ───────────────────────── AC-08（DEV-TASK-187）：成员段 / synthesis 段拒读

struct CountingReadPort {
    calls: AtomicUsize,
}

#[async_trait::async_trait]
impl pm_application::goal_chat::context_provider::CognitionReadPort for CountingReadPort {
    async fn kb_list(
        &self,
        _: Option<u32>,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "documents": [] }))
    }
    async fn kb_get(
        &self,
        _: &str,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({}))
    }
    async fn pc_list(
        &self,
        _: &str,
        _: Option<u32>,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "objects": [] }))
    }
    async fn pc_get(
        &self,
        _: &str,
        _: &str,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({}))
    }
    async fn projc_list_projects(
        &self,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "projects": [] }))
    }
    async fn projc_list(
        &self,
        _: &str,
        _: Option<u32>,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "objects": [] }))
    }
    async fn projc_get(
        &self,
        _: &str,
        _: &str,
    ) -> Result<serde_json::Value, pm_application::goal_chat::context_provider::ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({}))
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn member_and_synthesis_read_requests_are_ignored_even_when_provider_enabled(pool: PgPool) {
    use pm_application::goal_chat::context_provider::{ContextProviderConfig, ContextRuntime};
    use pm_application::goal_chat::domain_object::ResolverRegistry;

    let (gc, subject, acting) = fixture(&pool, "GC-MT-AC08").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let reads = serde_json::json!([
        {"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}
    ]);
    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_json(&[("goal_chat_member_pm", vec![], "分析")]))
            .push(
                &serde_json::json!({
                    "reply": "基于成员结论作答。",
                    "context_reads": reads,
                })
                .to_string(),
            ),
    );
    let member = ScriptedModel::new("pm").push(
        &serde_json::json!({
            "findings_markdown": "PM 结论",
            "key_points": ["PM 结论"],
            "open_questions": [],
            "confidence": "high",
            "citations": [],
            "context_reads": reads,
        })
        .to_string(),
    );
    let ports = StubPorts::new().member("goal_chat_member_pm", member);

    let port = Arc::new(CountingReadPort {
        calls: AtomicUsize::new(0),
    });
    let ctx = ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port.clone()),
        ContextProviderConfig::default(),
    );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        Some(&ctx),
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);
    assert_eq!(lead.calls(), 2, "synthesis 不得因 context_reads 追加调用");
    assert_eq!(
        port.calls.load(Ordering::SeqCst),
        0,
        "成员段/synthesis 段不得执行任何读取"
    );

    let ignored: Vec<(String, Option<bool>)> = sqlx::query_as(
        "SELECT manifest->>'phase', (manifest->'extra'->>'context_reads_ignored')::boolean \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' IN ('member', 'synthesis') \
          ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ignored.len(), 2);
    assert_eq!(ignored[0], ("member".to_string(), Some(true)));
    assert_eq!(ignored[1], ("synthesis".to_string(), Some(true)));
}

/// P2-01 回归（DEV-TASK-176 × 187 独立审查）：member-team plan 携带
/// `context_reads` 时首轮执行且仅执行一轮；follow-up plan 再次提出
/// `context_reads` 不得执行第二轮读取、不得追加模型调用，并在该次 plan
/// manifest 显式记录 `read_round_exhausted=true`（首轮读取结果不丢失）。
#[sqlx::test(migrations = "../../migrations")]
async fn member_team_second_plan_round_read_requests_are_rejected_and_marked(pool: PgPool) {
    use pm_application::goal_chat::context_provider::{ContextProviderConfig, ContextRuntime};
    use pm_application::goal_chat::domain_object::ResolverRegistry;

    let (gc, subject, _product_id, acting) = product_fixture(&pool, "GC-MT-P2-01").await;
    let (_msg, exec) = submit_message(&pool, &acting, gc, subject).await;
    let claimed = claim_one(&pool, exec).await;

    let reads = serde_json::json!([
        {"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}
    ]);
    // 两次 plan 都携带 context_reads；第三次为 synthesis 回复。
    let plan_with_reads = serde_json::json!({
        "need_members": true,
        "reason": "带只读请求的计划",
        "assignments": [{
            "member_key": "goal_chat_member_pm",
            "instruction": "分析",
            "depends_on": [],
            "context": "history",
        }],
        "context_reads": reads,
    })
    .to_string();
    let lead = Arc::new(
        ScriptedModel::new("lead")
            .push(&plan_with_reads)
            .push(&plan_with_reads)
            .push(&envelope_json("基于首轮读取结果作答。", None)),
    );
    let ports = StubPorts::new().member(
        "goal_chat_member_pm",
        ScriptedModel::new("pm").push(&default_member_output("PM 结论")),
    );

    let port = Arc::new(CountingReadPort {
        calls: AtomicUsize::new(0),
    });
    let ctx = ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port.clone()),
        ContextProviderConfig::default(),
    );

    let outcome = run_member_execution(
        &pool,
        &claimed,
        &meta("team-lead"),
        lead.as_ref(),
        Arc::new(ports),
        Some(&ctx),
    )
    .await
    .unwrap();
    assert_eq!(outcome, RunOutcome::Completed);

    // 只执行首轮一次读取；第二轮被拒绝，不追加方案外模型调用（lead = plan×2 + synthesis）。
    assert_eq!(
        port.calls.load(Ordering::SeqCst),
        1,
        "第二轮 context_reads 不得执行读取"
    );
    assert_eq!(lead.calls(), 3, "lead 调用 = 2 次 plan + 1 次 synthesis");

    let plans: Vec<(i32, Option<bool>, Option<bool>, String)> = sqlx::query_as(
        "SELECT call_no, \
                (manifest->'extra'->>'read_round_exhausted')::boolean, \
                (manifest->'extra'->'context_read_results' IS NOT NULL \
                 AND manifest->'extra'->'context_read_results' <> 'null'::jsonb), \
                manifest->'extra'->>'accepted' \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' = 'plan' \
          ORDER BY call_no",
    )
    .bind(exec)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(plans.len(), 2, "两次 plan 调用各落一行 manifest: {plans:?}");
    assert_eq!(plans[0].1, Some(false), "首轮 plan 未耗尽 read round");
    assert_eq!(
        plans[1].1,
        Some(true),
        "第二轮 plan 必须记录 read_round_exhausted=true"
    );
    assert_eq!(
        plans[1].2,
        Some(true),
        "首轮读取结果必须保留在后续 plan manifest"
    );
    assert_eq!(plans[1].3, "true", "第二轮 plan 仍被接受为分派依据");

    let results: serde_json::Value = sqlx::query_scalar(
        "SELECT manifest->'extra'->'context_read_results' \
           FROM goal_chat.context_manifest \
          WHERE execution_id = $1 AND manifest->>'phase' = 'plan' \
          ORDER BY call_no DESC LIMIT 1",
    )
    .bind(exec)
    .fetch_one(&pool)
    .await
    .unwrap();
    let arr = results["context_read_results"].as_array().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["status"], "ok", "首轮 kb_doc 读取成功: {results}");
}
