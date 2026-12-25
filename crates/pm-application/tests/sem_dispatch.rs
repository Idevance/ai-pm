//! 循环 4 SEM 派发步 probe 测试：mock `SemExecutionPort` 断言 submit 调用、
//! `sem_request_id` 首提持久化与失败重试复用（迁移 `0060_sem_dispatch.sql` 口径：
//! SEM execution 标识 = task_run 主键；换键 = SEM 幂等冲突，重试必须复用同一键）。
//! PLATFORM-001 0.3 迁移（DEV-TASK-154 WP-A）：prompt = 固定非业务占位文本
//! （D27-4）、harness_profile = 映射配置值（D27-5）、bootstrap/credential 成对
//! 填充（D27-2/3/10）、凭据签发失败 → 派发跳过（fail-closed）。

use std::collections::VecDeque;
use std::sync::Mutex;

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::run_dispatch::{
    claim_once, claim_task_run, dispatch_round, release_terminal_round, sync_round, DispatchMode,
    RunDispatchConfig, RunDispatchError, SemDispatchPayloadConfig,
};
use pm_application::run_executor::cancel_run;
use pm_application::sem_execution::{
    SemExecutionAcceptance, SemExecutionPort, SemExecutionRead, SemExecutionRequest,
    SemExecutionSnapshot, SemPortError, SemReleaseAcceptance, SemReleaseRequest,
};
use pm_domain::{FIXTURE_TEAM, SYSTEM_TENANT};
use sqlx::PgPool;
use tokio::sync::oneshot;
use uuid::Uuid;

/// 脚本化 mock：submit 按 script 依次出栈；每次调用记录完整请求（迁移断言用）。
/// `reads` 预置 get_execution 脚本（409 reconcile 场景）；未预置而调用 = panic
/// （既有用例据此断言「派发步不得读执行」）。
struct MockSemPort {
    calls: Mutex<Vec<SemExecutionRequest>>,
    script: Mutex<VecDeque<Result<SemExecutionAcceptance, SemPortError>>>,
    reads: Mutex<VecDeque<Result<SemExecutionRead, SemPortError>>>,
    read_calls: Mutex<Vec<Uuid>>,
}

impl MockSemPort {
    fn new(script: Vec<Result<SemExecutionAcceptance, SemPortError>>) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(script.into()),
            reads: Mutex::new(VecDeque::new()),
            read_calls: Mutex::new(Vec::new()),
        }
    }

    /// 409 reconcile 场景：预置 get_execution 脚本（按调用次序出栈）。
    fn with_reads(self, reads: Vec<Result<SemExecutionRead, SemPortError>>) -> Self {
        *self.reads.lock().unwrap() = reads.into();
        self
    }

    fn calls(&self) -> Vec<SemExecutionRequest> {
        self.calls.lock().unwrap().clone()
    }

    fn read_calls(&self) -> Vec<Uuid> {
        self.read_calls.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for MockSemPort {
    async fn submit_execution(
        &self,
        request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        self.calls.lock().unwrap().push(request);
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .expect("script exhausted")
    }

    async fn get_execution(
        &self,
        execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        // reconcile 场景（409 后读回）必须以 execution_id 对账。
        self.read_calls.lock().unwrap().push(execution_id);
        self.reads
            .lock()
            .unwrap()
            .pop_front()
            .expect("read script exhausted (unexpected get_execution)")
    }

    async fn request_release(
        &self,
        _request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        panic!("dispatch_round must not release executions")
    }
}

/// reconcile 快照（observed_at 供受理落账 accepted_at 复用）。
fn reconcile_snapshot_read(execution_id: Uuid) -> SemExecutionRead {
    SemExecutionRead::Modified {
        etag: Some("\"v1\"".to_string()),
        snapshot: SemExecutionSnapshot {
            execution_id,
            infrastructure_state: "Bound".to_string(),
            binding_epoch: Some(1),
            runner_id: Some(Uuid::new_v4()),
            observed_at: "2026-01-01T00:00:01Z".to_string(),
            version: 1,
        },
    }
}

fn acceptance(execution_id: Uuid) -> Result<SemExecutionAcceptance, SemPortError> {
    Ok(SemExecutionAcceptance {
        execution_id,
        accepted_at: "2026-01-01T00:00:00Z".to_string(),
    })
}

fn cfg() -> RunDispatchConfig {
    RunDispatchConfig {
        lease_secs: 300,
        backoff_cap_secs: 300,
        max_run_attempts: 3,
        max_infrastructure_attempts: 5,
        timeout_secs: 1800,
        deadline_default_secs: 3600,
        agent_heartbeat_stale_secs: 900,
        progress_stale_secs: 3600,
        exclude_projects: vec![],
    }
}

/// 派发载荷装配配置（0.3 迁移面）：缺省 profile（opencode）+ 夹具团队锚。
fn payload_cfg() -> SemDispatchPayloadConfig {
    SemDispatchPayloadConfig {
        harness_profile: pm_application::run_dispatch::parse_harness_profile(None).unwrap(),
        credential: pm_application::run_dispatch::CredentialChainConfig {
            harness_team_id: FIXTURE_TEAM,
            key_id: "ai-pm-dispatch-test".to_string(),
            mcp_server_name: "idevance".to_string(),
            mcp_url: "http://10.1.1.20:8092/gw/mcp".to_string(),
            mcp_header_name: "Authorization".to_string(),
            mcp_transport: "http".to_string(),
        },
    }
}

/// 凭据链配置指向不存在的团队 → 设备 INSERT FK 拒绝（确定性签发失败）。
fn payload_cfg_broken_team() -> SemDispatchPayloadConfig {
    SemDispatchPayloadConfig {
        harness_profile: payload_cfg().harness_profile,
        credential: pm_application::run_dispatch::CredentialChainConfig {
            harness_team_id: Uuid::new_v4(),
            ..payload_cfg().credential
        },
    }
}

/// 种一个 eligible Run：delivery 任务 ready + delivery Run queued、未认领。
async fn seed_eligible_run(pool: &PgPool, code: &str) -> (Uuid, Uuid, Uuid) {
    let outcome = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: code.to_string(),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('dev_agent', $1) RETURNING id",
    )
    .bind(format!("dev {code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, description, status, revision, assignee_id, tenant_id) \
         VALUES ($1, $1, 'sem probe task', 'do the thing', 'ready', 1, $2, \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(agent)
    .fetch_one(pool)
    .await
    .unwrap();
    // 可领取性判定 4~6：已指派 dev_agent + 至少一个可写且 verified 仓库。
    let repo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO integration.project_repository \
         (project_id, name, url, status, head_commit_sha, tenant_id) \
         VALUES ($1, 'repo', $2, 'verified', 'headsha', \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(format!("git@host:{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository \
         (task_id, project_id, repository_id, write_access, base_ref, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', (SELECT tenant_id FROM core.project WHERE id = $2))",
    )
    .bind(task_id)
    .bind(outcome.project_id)
    .bind(repo_id)
    .execute(pool)
    .await
    .unwrap();
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, timeout_seconds, tenant_id) \
         VALUES ($1, $2, 1, 'queued', NULL, (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(task_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (outcome.project_id, task_id, run_id)
}

#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_submits_eligible_run_and_marks_sem(pool: PgPool) {
    let (_project_id, task_id, run_id) = seed_eligible_run(&pool, "SEM-D1").await;
    let port = MockSemPort::new(vec![acceptance(run_id)]);

    let submitted = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(submitted, 1, "the single eligible run must be submitted");

    let calls = port.calls();
    assert_eq!(calls.len(), 1);
    // SEM execution 标识 = task_run 主键。
    assert_eq!(calls[0].execution_id, run_id);

    // 幂等键持久化 + sem 标记。
    let (sem_request_id, executor_kind): (Uuid, Option<String>) =
        sqlx::query_as("SELECT sem_request_id, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        sem_request_id, calls[0].request_id,
        "request_id must be persisted"
    );
    assert_eq!(executor_kind, Some("sem".into()));

    // 受理落账（审计 + run 事件）。
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, 1);
    let event: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_run_event \
          WHERE run_id = $1 AND event_type = 'run_stage_changed' AND dedupe_tag = 'sem_submitted'",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(event, 1);
    let _ = task_id;
}

/// 0.3 §3.2 / D27-4 迁移定稿：prompt 固定非业务占位文本（title/description
/// 零进派发路径——TB-007）；profile = 映射值；bootstrap/credential 成对齐备
/// （D27-2/3/10）。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_sends_placeholder_prompt_bootstrap_and_credential_pair(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-WIRE").await;
    let port = MockSemPort::new(vec![acceptance(run_id)]);

    assert_eq!(
        dispatch_round(&pool, &port, &cfg(), &payload_cfg())
            .await
            .unwrap(),
        1
    );
    let calls = port.calls();
    assert_eq!(calls.len(), 1);
    let request = &calls[0];

    // D27-4：prompt = 固定占位文本；业务内容（种子 title/description）零出现。
    assert_eq!(
        request.prompt_body,
        "Task context is delivered via the idevance MCP. Use your bootstrap reference to retrieve task context and instructions."
    );
    assert!(!request.prompt_body.contains("sem probe task"));
    assert!(!request.prompt_body.contains("do the thing"));

    // D27-5：缺省映射 = opencode（根除 codex 硬编码）。
    assert_eq!(request.harness_profile, "opencode");

    // D27-2/3 + 0.3 §3.1 字面：bootstrap 三字段齐备。
    let bootstrap = request
        .bootstrap
        .as_ref()
        .expect("bootstrap must be present");
    assert_eq!(bootstrap.bootstrap_reference, run_id.to_string());
    assert_eq!(bootstrap.instruction_profile, "opencode-cli-bootstrap-v1");
    assert!(
        bootstrap.launch_metadata.is_empty(),
        "v1 launch_metadata = {{}}"
    );

    // D27-10：credential 成对在场；四字段来自派发配置；明文形态 = cpk_ + 64 hex。
    let credential = request
        .credential
        .as_ref()
        .expect("credential must be present");
    assert_eq!(credential.kind, "cpk_api_key");
    assert_eq!(credential.key_id, "ai-pm-dispatch-test");
    assert_eq!(credential.mcp_registration.server_name, "idevance");
    assert_eq!(
        credential.mcp_registration.url,
        "http://10.1.1.20:8092/gw/mcp"
    );
    assert_eq!(credential.mcp_registration.header_name, "Authorization");
    assert_eq!(credential.mcp_registration.transport, "http");
    assert!(credential.value.starts_with("cpk_"));
    assert_eq!(credential.value.len(), 68, "cpk_ + 64 hex (M2 precedent)");

    // 凭据已落库（hash 形态；明文零落库）+ 承载设备为每执行团队 harness 设备。
    let (device_id, _name, owner_kind, team_id, perms, key_hash): (
        Uuid,
        String,
        String,
        Uuid,
        Vec<String>,
        Option<String>,
    ) = sqlx::query_as(
        "SELECT id, name, owner_kind, owner_team_id, granted_permissions, credential_key_hash \
           FROM devenv.device WHERE name = $1",
    )
    .bind(format!("sem-exec-{run_id}"))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner_kind, "team");
    assert_eq!(team_id, FIXTURE_TEAM);
    assert_eq!(
        perms,
        vec![
            "PM_MCP_READ".to_string(),
            "PM_MCP_AGENT_REPORT".to_string(),
            "PM_MCP_DOCUMENT_WRITE".to_string()
        ]
    );
    let hash = key_hash.expect("credential hash must be stored");
    assert_eq!(hash.len(), 64, "sha256 hex; plaintext never stored");
    // 明文与落库 hash 同源（sha256 小写 hex；测试即签发瞬间经手方，TB-013 约束
    // 的是日志/断言泄露形态，不禁止签发双方在进程内核对同源性）。
    let expected = {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(credential.value.as_bytes());
        format!("{:x}", hasher.finalize())
    };
    assert_eq!(hash, expected);
    let _ = device_id;

    // Debug 脱敏（TB-013）：请求的 Debug 形态零明文。
    let debug = format!("{:?}", request);
    assert!(!debug.contains(&credential.value));
    assert!(debug.contains("***"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_reuses_request_id_after_submit_failure(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-D2").await;
    // 首提传输失败 → 下一轮复用同一 request_id，第二次成功。
    let port = MockSemPort::new(vec![
        Err(SemPortError::Transport("boom".into())),
        acceptance(run_id),
    ]);

    let first = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(first, 0, "transport failure must not count as submitted");
    let (sem_request_id, executor_kind): (Option<Uuid>, Option<String>) =
        sqlx::query_as("SELECT sem_request_id, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let request_id = sem_request_id.expect("request_id must be persisted even on failure");
    assert_eq!(
        executor_kind, None,
        "failed submission must not mark the run as sem"
    );

    // A persisted idempotency key is a dispatch reservation while SEM acceptance is uncertain.
    assert!(claim_once(&pool, "retry-worker", &cfg(), DispatchMode::On)
        .await
        .unwrap()
        .is_none());
    assert!(matches!(
        claim_task_run(
            &pool,
            _project_id,
            _task_id,
            "retry-mcp",
            Some("test"),
            &cfg()
        )
        .await,
        Err(RunDispatchError::RunAlreadyClaimed)
    ));

    let second = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(second, 1, "retry succeeds with the same request_id");

    let calls = port.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].execution_id, run_id);
    assert_eq!(calls[1].execution_id, run_id);
    assert_eq!(
        calls[0].request_id, calls[1].request_id,
        "retries must reuse the same idempotency key (request_id)"
    );
    assert_eq!(calls[1].request_id, request_id);

    // 凭据轮换（uq_device_tenant_active_name）：同执行重试复用其专属设备，
    // 每轮提交携带当轮新凭据（旧凭据先撤销；进程内对比，零日志落盘）。
    assert_ne!(
        calls[0].credential.as_ref().map(|c| c.value.clone()),
        calls[1].credential.as_ref().map(|c| c.value.clone()),
        "retry must rotate the credential value"
    );
    let devices: i64 = sqlx::query_scalar("SELECT count(*) FROM devenv.device WHERE name = $1")
        .bind(format!("sem-exec-{run_id}"))
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(devices, 1, "retry must reuse the execution-scoped device");

    let (_, executor_kind): (Option<Uuid>, Option<String>) =
        sqlx::query_as("SELECT sem_request_id, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(executor_kind, Some("sem".into()));

    // 已提交（executor_kind='sem'）的 Run 不再被派发步看到。
    let third = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(third, 0, "sem-submitted runs must not be re-dispatched");
    assert_eq!(port.calls().len(), 2);
}

/// D27-10 成对纪律：凭据签发失败 → 整个派发跳过（fail-closed），绝无
/// 无凭据/单边 bootstrap 派发；Run 保持 queued（request_id 已持久化，
/// 下一轮同键重试）。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_skips_when_credential_issuance_fails(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-CRED").await;
    let port = MockSemPort::new(vec![acceptance(run_id)]);

    // 归属团队不存在 → 设备 INSERT FK 拒绝 → 签发失败。
    let submitted = dispatch_round(&pool, &port, &cfg(), &payload_cfg_broken_team())
        .await
        .unwrap();
    assert_eq!(submitted, 0, "issuance failure must skip the dispatch");

    // SEM 零调用（绝不发无凭据 bootstrap 派发）。
    assert!(port.calls().is_empty());

    // Run 未被认领/未标记；幂等键已持久化（与提交失败同款重试语义）。
    let (executor_kind, status, request_id): (Option<String>, String, Option<Uuid>) =
        sqlx::query_as(
            "SELECT executor_kind, status, sem_request_id \
               FROM delivery.task_run WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(executor_kind, None);
    assert_eq!(status, "queued");
    assert!(request_id.is_some(), "request_id stays persisted for retry");

    // 未产生受理审计/事件。
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, 0);

    // 配置修复（真实团队锚）后下一轮成功——fail-closed 是「跳过」而非「毒丸」。
    assert_eq!(
        dispatch_round(&pool, &port, &cfg(), &payload_cfg())
            .await
            .unwrap(),
        1
    );
    assert_eq!(port.calls().len(), 1);
}

/// C-1（歧义结局）：同键 + 轮换凭据 → SEM 409（幂等哈希覆盖含凭据全量载荷）
/// → reconcile 快照在场 = 此前提交已被受理（响应丢失/超时）→ 按 ⑦ 落账
/// （executor_kind='sem' + reconciled 审计标记），**不再轮换空转**；已受理 Run
/// 退出派发候选。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_reconciles_409_to_accepted_execution(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-REC1").await;
    let port = MockSemPort::new(vec![Err(SemPortError::IdempotencyConflict)])
        .with_reads(vec![Ok(reconcile_snapshot_read(run_id))]);

    let submitted = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(
        submitted, 1,
        "409 + reconcile found must record the acceptance"
    );

    // reconcile 恰好一次，且以 execution_id 对账（§3「AI-PM reconciles」）。
    assert_eq!(port.read_calls(), vec![run_id]);
    // 本轮仅一次提交尝试：409 后不再轮换重提。
    assert_eq!(port.calls().len(), 1);

    // 落账：executor_kind='sem'（交 sync_round 驱动）。
    let (executor_kind, sem_request_id): (Option<String>, Option<Uuid>) =
        sqlx::query_as("SELECT executor_kind, sem_request_id FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(executor_kind.as_deref(), Some("sem"));
    assert!(sem_request_id.is_some());

    // 受理审计：reconciled 标记 + 快照时刻复用为 accepted_at。
    let after: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after["reconciled"], serde_json::json!(true));
    assert_eq!(
        after["accepted_at"],
        serde_json::json!("2026-01-01T00:00:01Z")
    );

    // 已受理 Run 不再进入派发候选（下一轮零提交、零轮换）。
    let again = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(again, 0);
    assert_eq!(port.calls().len(), 1);
}

/// C-1（真未受理）：409 后 reconcile GET 404 = SEM 从未受理 → 本轮跳过；
/// 下一轮**轮换凭据**（value 必变）+ 同键重提成功——404 后轮换重提为契约
/// 允许路径（键从未被受理，任意载荷安全）。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_rotates_and_resubmits_after_409_reconcile_404(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-REC2").await;
    let port = MockSemPort::new(vec![
        Err(SemPortError::IdempotencyConflict),
        acceptance(run_id),
    ])
    .with_reads(vec![Err(SemPortError::NotFound)]);

    let first = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(first, 0, "409 + reconcile 404 must skip the round");
    assert_eq!(port.read_calls(), vec![run_id]);

    // 本轮零落账：Run 保持 queued、executor_kind 仍空。
    let (executor_kind, status): (Option<String>, String) =
        sqlx::query_as("SELECT executor_kind, status FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(executor_kind, None);
    assert_eq!(status, "queued");

    // 下一轮：轮换凭据重提（同键、value 必变）→ 成功。
    let second = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(second, 1, "404 reconcile must allow rotated resubmission");
    let calls = port.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].request_id, calls[1].request_id,
        "retries reuse the same idempotency key"
    );
    assert_ne!(
        calls[0].credential.as_ref().map(|c| c.value.clone()),
        calls[1].credential.as_ref().map(|c| c.value.clone()),
        "the 404-only path rotates the credential for resubmission"
    );

    // 正常受理落账（reconciled=false）。
    let after: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after["reconciled"], serde_json::json!(false));
}

/// C-1（reconcile 不可达）：409 后 GET 传输失败 → 本轮跳过（无凭据轮换决断）；
/// Run 保持 queued、零受理审计，下一轮重试 reconcile。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_skips_when_409_reconcile_read_fails(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-REC3").await;
    let port = MockSemPort::new(vec![Err(SemPortError::IdempotencyConflict)])
        .with_reads(vec![Err(SemPortError::Transport("reconcile boom".into()))]);

    let submitted = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(submitted, 0, "reconcile read failure must skip the round");
    assert_eq!(port.read_calls(), vec![run_id]);

    let (executor_kind, status): (Option<String>, String) =
        sqlx::query_as("SELECT executor_kind, status FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(executor_kind, None);
    assert_eq!(status, "queued");

    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, 0, "no acceptance must be recorded without reconcile");
}

/// 真未受理（提交直接 404，无 409 前提）：本轮跳过且**不触发读回**；
/// 下一轮轮换同键重提成功。
#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_rotates_after_direct_not_found(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-REC4").await;
    let port = MockSemPort::new(vec![Err(SemPortError::NotFound), acceptance(run_id)]);

    let first = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(first, 0, "direct 404 must skip the round");
    assert!(
        port.read_calls().is_empty(),
        "direct 404 must not trigger a reconcile read"
    );

    let second = dispatch_round(&pool, &port, &cfg(), &payload_cfg())
        .await
        .unwrap();
    assert_eq!(second, 1);
    let calls = port.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].request_id, calls[1].request_id);
    assert_ne!(
        calls[0].credential.as_ref().map(|c| c.value.clone()),
        calls[1].credential.as_ref().map(|c| c.value.clone()),
        "rotated credential on resubmission after true non-acceptance"
    );
}

struct SyncReleaseMockPort {
    reads: Mutex<VecDeque<Result<SemExecutionRead, SemPortError>>>,
    releases: Mutex<Vec<SemReleaseRequest>>,
}

impl SyncReleaseMockPort {
    fn new(reads: Vec<Result<SemExecutionRead, SemPortError>>) -> Self {
        Self {
            reads: Mutex::new(reads.into()),
            releases: Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for SyncReleaseMockPort {
    async fn submit_execution(
        &self,
        _request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        panic!("not used in sync/release test")
    }

    async fn get_execution(
        &self,
        _execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        self.reads
            .lock()
            .unwrap()
            .pop_front()
            .expect("reads exhausted")
    }

    async fn request_release(
        &self,
        request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        let execution_id = request.execution_id;
        let disposition = if request.expected_binding_epoch.is_some() {
            "bound_release_accepted"
        } else {
            "unbound_release_fenced"
        };
        self.releases.lock().unwrap().push(request);
        Ok(SemReleaseAcceptance {
            execution_id,
            release_id: Uuid::new_v4(),
            release_disposition: disposition.to_string(),
            accepted_at: "2026-01-01T00:00:05Z".to_string(),
        })
    }
}

fn snapshot_read(
    execution_id: Uuid,
    state: &str,
    epoch: Option<u64>,
    version: u64,
) -> SemExecutionRead {
    SemExecutionRead::Modified {
        etag: Some(format!("\"v{version}\"")),
        snapshot: SemExecutionSnapshot {
            execution_id,
            infrastructure_state: state.to_string(),
            binding_epoch: epoch,
            runner_id: epoch.map(|_| Uuid::new_v4()),
            observed_at: "2026-01-01T00:00:01Z".to_string(),
            version,
        },
    }
}

#[sqlx::test(migrations = "../../migrations")]
#[allow(clippy::await_holding_lock)] // 误报：guard 在断言块尾 drop(releases) 后才进 await（clippy 不识别显式 drop）
async fn sync_round_advances_status_and_release_sweep_releases_cancelled_run(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-SYNC").await;
    let submit_port = MockSemPort::new(vec![acceptance(run_id)]);
    assert_eq!(
        dispatch_round(&pool, &submit_port, &cfg(), &payload_cfg())
            .await
            .unwrap(),
        1
    );

    // 1. Bound → claimed；Running → running
    let sync_port = SyncReleaseMockPort::new(vec![
        Ok(snapshot_read(run_id, "Bound", Some(1), 2)),
        Ok(snapshot_read(run_id, "Running", Some(1), 3)),
        // 供 release_terminal_round 读取最新 binding_epoch
        Ok(snapshot_read(run_id, "Running", Some(1), 3)),
    ]);
    assert_eq!(sync_round(&pool, &sync_port).await.unwrap(), 1);
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "claimed");

    assert_eq!(sync_round(&pool, &sync_port).await.unwrap(), 1);
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "running");

    // 2. REST 侧取消（无 SemExecutionPort）→ worker release_terminal_round 补偿下发 bound release
    assert!(cancel_run(&pool, None, run_id, "user_cancel")
        .await
        .unwrap());
    assert_eq!(release_terminal_round(&pool, &sync_port).await.unwrap(), 1);
    let releases = sync_port.releases.lock().unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].execution_id, run_id);
    assert_eq!(releases[0].expected_binding_epoch, Some(1));
    drop(releases);

    // 3. 再次扫描幂等为 0
    assert_eq!(release_terminal_round(&pool, &sync_port).await.unwrap(), 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cancel_run_cancels_queued_sem_run_and_sweep_sends_unbound_release(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-QCAN").await;
    let submit_port = MockSemPort::new(vec![acceptance(run_id)]);
    assert_eq!(
        dispatch_round(&pool, &submit_port, &cfg(), &payload_cfg())
            .await
            .unwrap(),
        1
    );

    // 仍是 queued + executor_kind='sem' 时用户取消应成功
    assert!(cancel_run(&pool, None, run_id, "user_cancel")
        .await
        .unwrap());
    let status: String = sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "cancelled");

    let sweep_port = SyncReleaseMockPort::new(vec![Ok(snapshot_read(run_id, "Queued", None, 1))]);
    assert_eq!(release_terminal_round(&pool, &sweep_port).await.unwrap(), 1);
    let releases = sweep_port.releases.lock().unwrap();
    assert_eq!(releases.len(), 1);
    assert_eq!(releases[0].expected_binding_epoch, None);
}

/// Deterministic gate: dispatch has committed sem_request_id before this mock is entered.
/// The submit remains pending until the test explicitly releases it.
struct BlockingSemPort {
    started: Mutex<Option<oneshot::Sender<(Uuid, Uuid)>>>,
    release: Mutex<Option<oneshot::Receiver<()>>>,
}

impl BlockingSemPort {
    fn new(started: oneshot::Sender<(Uuid, Uuid)>, release: oneshot::Receiver<()>) -> Self {
        Self {
            started: Mutex::new(Some(started)),
            release: Mutex::new(Some(release)),
        }
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for BlockingSemPort {
    async fn submit_execution(
        &self,
        request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        let started = self.started.lock().unwrap().take().expect("started sender");
        let release = self
            .release
            .lock()
            .unwrap()
            .take()
            .expect("release receiver");
        started
            .send((request.execution_id, request.request_id))
            .expect("test must still be waiting for submit entry");
        release.await.expect("test must release blocked SEM submit");
        acceptance(request.execution_id)
    }

    async fn get_execution(
        &self,
        _execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        panic!("blocked submit test must not read executions")
    }

    async fn request_release(
        &self,
        _request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        panic!("blocked submit test must not release executions")
    }
}

async fn assert_claim_blocked_during_sem_submit(pool: PgPool, model_b: bool) {
    let (project_id, task_id, run_id) = seed_eligible_run(
        &pool,
        if model_b {
            "SEM-FENCE-B"
        } else {
            "SEM-FENCE-A"
        },
    )
    .await;
    let (started_tx, started_rx) = oneshot::channel();
    let (release_tx, release_rx) = oneshot::channel();
    let port = BlockingSemPort::new(started_tx, release_rx);

    let dispatch_pool = pool.clone();
    let payload = payload_cfg();
    let dispatch =
        tokio::spawn(async move { dispatch_round(&dispatch_pool, &port, &cfg(), &payload).await });

    // This signal occurs only after sem_request_id is committed and the external
    // submit call has started. The race window is held open without sleeps.
    let (execution_id, request_id) = started_rx.await.expect("SEM submit entry signal");
    assert_eq!(execution_id, run_id);

    let (persisted_request_id, executor_kind, status): (Option<Uuid>, Option<String>, String) =
        sqlx::query_as(
            "SELECT sem_request_id, executor_kind, status \
               FROM delivery.task_run WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(persisted_request_id, Some(request_id));
    assert_eq!(executor_kind, None);
    assert_eq!(status, "queued");

    // Both public claim surfaces must refuse this reserved Run.
    if model_b {
        assert!(claim_once(&pool, "fenced-worker", &cfg(), DispatchMode::On)
            .await
            .unwrap()
            .is_none());
    } else {
        assert!(matches!(
            claim_task_run(
                &pool,
                project_id,
                task_id,
                "fenced-mcp-client",
                Some("test"),
                &cfg(),
            )
            .await,
            Err(RunDispatchError::RunAlreadyClaimed)
        ));
    }

    let (
        reserved_status,
        reserved_executor,
        reserved_request_id,
        lease_owner,
        lease_generation,
        has_lease_expiry,
    ): (
        String,
        Option<String>,
        Option<Uuid>,
        Option<String>,
        i32,
        bool,
    ) = sqlx::query_as(
        "SELECT status, executor_kind, sem_request_id, lease_owner, lease_generation, \
                lease_expires_at IS NOT NULL \
           FROM delivery.task_run WHERE id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(reserved_status, "queued");
    assert_eq!(reserved_executor, None);
    assert_eq!(reserved_request_id, Some(request_id));
    assert_eq!(lease_owner, None);
    assert_eq!(lease_generation, 0);
    assert!(!has_lease_expiry);

    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "ready");

    let claim_audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'claim_task_run' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(claim_audit, 0);
    let claim_event: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_run_event \
          WHERE run_id = $1 AND event_type = 'run_claimed'",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(claim_event, 0);

    // SEM accepts after the held race window. Acceptance must be recorded against
    // this exact request_id; the Run remains queued but is now SEM-owned.
    release_tx.send(()).expect("dispatch must still be blocked");
    let submitted = dispatch.await.unwrap().unwrap();
    assert_eq!(submitted, 1);

    let (final_status, final_executor, final_request_id): (String, Option<String>, Option<Uuid>) =
        sqlx::query_as(
            "SELECT status, executor_kind, sem_request_id \
           FROM delivery.task_run WHERE id = $1",
        )
        .bind(run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(final_status, "queued");
    assert_eq!(final_executor.as_deref(), Some("sem"));
    assert_eq!(final_request_id, Some(request_id));

    let sem_audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'sem_dispatch_submitted' AND target_id = $1",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sem_audit, 1);
    let sem_event: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM delivery.task_run_event \
          WHERE run_id = $1 AND dedupe_tag = 'sem_submitted'",
    )
    .bind(run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(sem_event, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn model_a_cannot_claim_run_while_sem_submit_is_blocked(pool: PgPool) {
    assert_claim_blocked_during_sem_submit(pool, false).await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn model_b_cannot_claim_run_while_sem_submit_is_blocked(pool: PgPool) {
    assert_claim_blocked_during_sem_submit(pool, true).await;
}
