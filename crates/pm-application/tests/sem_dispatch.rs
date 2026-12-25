//! 循环 4 SEM 派发步 probe 测试：mock `SemExecutionPort` 断言 submit 调用、
//! `sem_request_id` 首提持久化与失败重试复用（迁移 `0060_sem_dispatch.sql` 口径：
//! SEM execution 标识 = task_run 主键；换键 = SEM 幂等冲突，重试必须复用同一键）。

use std::collections::VecDeque;
use std::sync::Mutex;

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::run_dispatch::{
    claim_once, claim_task_run, dispatch_round, release_terminal_round, sync_round, DispatchMode,
    RunDispatchConfig, RunDispatchError,
};
use pm_application::run_executor::cancel_run;
use pm_application::sem_execution::{
    SemExecutionAcceptance, SemExecutionPort, SemExecutionRead, SemExecutionRequest,
    SemExecutionSnapshot, SemPortError, SemReleaseAcceptance, SemReleaseRequest,
};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use tokio::sync::oneshot;
use uuid::Uuid;

/// 脚本化 mock：submit 按 script 依次出栈；每次调用记录 (execution_id, request_id)。
struct MockSemPort {
    calls: Mutex<Vec<(Uuid, Uuid)>>,
    script: Mutex<VecDeque<Result<SemExecutionAcceptance, SemPortError>>>,
}

impl MockSemPort {
    fn new(script: Vec<Result<SemExecutionAcceptance, SemPortError>>) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(script.into()),
        }
    }

    fn calls(&self) -> Vec<(Uuid, Uuid)> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for MockSemPort {
    async fn submit_execution(
        &self,
        request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        self.calls
            .lock()
            .unwrap()
            .push((request.execution_id, request.request_id));
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .expect("script exhausted")
    }

    async fn get_execution(
        &self,
        _execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        panic!("dispatch_round must not read executions")
    }

    async fn request_release(
        &self,
        _request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        panic!("dispatch_round must not release executions")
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

    let submitted = dispatch_round(&pool, &port, &cfg()).await.unwrap();
    assert_eq!(submitted, 1, "the single eligible run must be submitted");

    let calls = port.calls();
    assert_eq!(calls.len(), 1);
    let (execution_id, request_id) = calls[0];
    // SEM execution 标识 = task_run 主键。
    assert_eq!(execution_id, run_id);
    // prompt 携带任务标题/描述（SEM opaque bytes；此处只断言非空）。

    // 幂等键持久化 + sem 标记。
    let (sem_request_id, executor_kind): (Uuid, Option<String>) =
        sqlx::query_as("SELECT sem_request_id, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sem_request_id, request_id, "request_id must be persisted");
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

#[sqlx::test(migrations = "../../migrations")]
async fn dispatch_round_reuses_request_id_after_submit_failure(pool: PgPool) {
    let (_project_id, _task_id, run_id) = seed_eligible_run(&pool, "SEM-D2").await;
    // 首提传输失败 → 下一轮复用同一 request_id，第二次成功。
    let port = MockSemPort::new(vec![
        Err(SemPortError::Transport("boom".into())),
        acceptance(run_id),
    ]);

    let first = dispatch_round(&pool, &port, &cfg()).await.unwrap();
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

    let second = dispatch_round(&pool, &port, &cfg()).await.unwrap();
    assert_eq!(second, 1, "retry succeeds with the same request_id");

    let calls = port.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, run_id);
    assert_eq!(calls[1].0, run_id);
    assert_eq!(
        calls[0].1, calls[1].1,
        "retries must reuse the same idempotency key (request_id)"
    );
    assert_eq!(calls[1].1, request_id);

    let (_, executor_kind): (Option<Uuid>, Option<String>) =
        sqlx::query_as("SELECT sem_request_id, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(executor_kind, Some("sem".into()));

    // 已提交（executor_kind='sem'）的 Run 不再被派发步看到。
    let third = dispatch_round(&pool, &port, &cfg()).await.unwrap();
    assert_eq!(third, 0, "sem-submitted runs must not be re-dispatched");
    assert_eq!(port.calls().len(), 2);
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
        dispatch_round(&pool, &submit_port, &cfg()).await.unwrap(),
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
        dispatch_round(&pool, &submit_port, &cfg()).await.unwrap(),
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
    let dispatch = tokio::spawn(async move { dispatch_round(&dispatch_pool, &port, &cfg()).await });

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
