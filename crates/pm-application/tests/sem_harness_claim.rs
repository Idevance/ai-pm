//! DEV-TASK-163（D29-1/D29-3）断点 H 修复集成测试：
//! SEM 已提交的 Run（`executor_kind='sem'`）经 MCP Model A 通道放行 harness 认领
//! —— queued 到期认领 → progress 续租 → submit 交付的账面闭环（六步 4→6）；
//! 活跃租约/running 不重复认领；租约过期经既有 B3-1 恢复；无人值守 worker 扫描
//! 通道对 SEM Run 排除零弱化；`sync_round` 状态映射与租约账面并存（不覆盖租约字段）。
//!
//! 通道②（设备凭据 / `claim_task_run_as_client`）在本文件覆盖；通道③（团队凭据
//! HTTP 端到端 `pm_claim_task`）见 `apps/pm-api/tests/team_device_credential.rs`
//! C5-7（157 C5-6 同款基建）。

use std::path::Path;
use std::time::Duration;

use pm_application::actor::AuditActor;
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::delivery::{
    submit_delivery_with, DeliveryOptions, SubmitOutcome, SubmitResultRequest, SubmittedRepository,
    SubmittedTest,
};
use pm_application::device_credential;
use pm_application::run_context::{report_progress_as, ProgressReport};
use pm_application::run_dispatch::{
    claim_once, claim_task_run_as_client, workspace_path_for, DispatchMode, RunDispatchConfig,
    RunDispatchError,
};
use pm_application::sem_execution::{
    SemExecutionAcceptance, SemExecutionPort, SemExecutionRead, SemExecutionRequest,
    SemExecutionSnapshot, SemPortError, SemReleaseAcceptance, SemReleaseRequest,
};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

fn cfg() -> RunDispatchConfig {
    RunDispatchConfig::from_env()
}

fn actor(principal_id: Uuid) -> AuditActor {
    AuditActor::principal(principal_id)
}

struct Fx {
    project_id: Uuid,
    task_id: Uuid,
    run_id: Uuid,
    repo_id: Uuid,
    human_id: Uuid,
}

/// 项目 + ready 任务（dev_agent 指派）+ verified 可写仓 + queued Run（可领取性
/// 判定 4~6 前置齐备）。
async fn seed(pool: &PgPool, code: &str) -> Fx {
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
         VALUES ($1, $1, 'sem harness task', 'harness working instruction', 'ready', 1, $2, \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(agent)
    .fetch_one(pool)
    .await
    .unwrap();
    let repo_id: Uuid = sqlx::query_scalar(
        "INSERT INTO integration.project_repository (project_id, name, url, status, head_commit_sha, tenant_id) \
         VALUES ($1, 'web', $2, 'verified', 'headsha', \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(outcome.project_id)
    .bind(format!("git@host:{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository \
         (task_id, project_id, repository_id, write_access, base_ref, base_commit, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', 'headsha', \
                 (SELECT tenant_id FROM core.project WHERE id = $2))",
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
    Fx {
        project_id: outcome.project_id,
        task_id,
        run_id,
        repo_id,
        human_id: outcome.human_id,
    }
}

/// 把 Run 变成「SEM 已受理」形态：幂等键 + `executor_kind='sem'`
/// （sem_dispatch 受理落账的同款账面；dispatch_round 已排除它，本函数只造形）。
async fn mark_sem_accepted(pool: &PgPool, run_id: Uuid) -> Uuid {
    let request_id = Uuid::new_v4();
    sqlx::query(
        "UPDATE delivery.task_run \
            SET sem_request_id = $2, executor_kind = 'sem' \
          WHERE id = $1",
    )
    .bind(run_id)
    .bind(request_id)
    .execute(pool)
    .await
    .unwrap();
    request_id
}

/// 设备行（lease_client_id 复合外键需要同租户设备存在）+ 一次性凭据（通道②完整形态）。
async fn seed_device_with_credential(
    pool: &PgPool,
    tenant_id: Uuid,
    owner: Uuid,
    name: &str,
) -> Uuid {
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'owner') ON CONFLICT (tenant_id, principal_id) DO NOTHING",
    )
    .bind(tenant_id)
    .bind(owner)
    .execute(pool)
    .await
    .unwrap();
    let device_id: Uuid = sqlx::query_scalar(
        "INSERT INTO devenv.device (id, tenant_id, owner_principal_id, name, platform, status) \
         VALUES ($1, $2, $3, $4, 'linux', 'active') RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(tenant_id)
    .bind(owner)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap();
    let issued =
        device_credential::issue_device_credential(pool, tenant_id, device_id, &actor(owner))
            .await
            .unwrap();
    assert!(issued.plaintext.starts_with("cpk_"), "channel 2 shape");
    device_id
}

// ---------------------------------------------------------------------------
// git 工作区夹具（D4 交付校验需要真实工作区；delivery.rs 同款）
// ---------------------------------------------------------------------------

fn git(root: &Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .status()
        .expect("git must be installed for the delivery tests");
    assert!(status.success(), "git {args:?} failed in {root:?}");
}

fn head_sha(root: &Path) -> String {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .expect("git rev-parse");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

// ---------------------------------------------------------------------------
// D29-1：SEM queued Run 经 MCP 通道认领 → 续租 → 提交 全链（通道②）
// ---------------------------------------------------------------------------

/// 断点 H 主用例：SEM 已受理的 queued Run——attempt 5/6 在此恒 conflict，
/// 修复后签发真租约，六步闭环 4→6（claim→progress→submit）在平台账面成立。
#[sqlx::test(migrations = "../../migrations")]
async fn d29_1_sem_queued_run_claim_progress_submit_full_chain(pool: PgPool) {
    let fx = seed(&pool, "D163-MAIN").await;
    let request_id = mark_sem_accepted(&pool, fx.run_id).await;
    let pre: (String, Option<String>) =
        sqlx::query_as("SELECT status, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(pre, ("queued".into(), Some("sem".into())));

    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-d163").await;

    // 通道②（client: 租约）走**远端验证**（is_remote_carrier）：本地 bare origin
    // 充当可解析远端；工作仓先落 base 并 push（基线 = 远端分支 head）。
    let base = std::env::temp_dir().join(format!("ai-pm-d163-main-{}", Uuid::new_v4()));
    let origin = base.join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "--bare", "-b", "main"]);
    let origin_url = origin.display().to_string().replace('\\', "/");
    let workspace_path = workspace_path_for(fx.repo_id, "web");
    let root = base.join(fx.run_id.to_string()).join(&workspace_path);
    std::fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("README.md"), "# base\n").unwrap();
    git(&root, &["add", "."]);
    git(
        &root,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "base"],
    );
    git(&root, &["remote", "add", "origin", &origin_url]);
    git(&root, &["push", "-q", "origin", "main"]);
    let base_sha = head_sha(&root);
    // 仓库 url 指向本地 bare（非 git@/ssh:// → 平台直接 ls-remote，无密钥路径）。
    sqlx::query("UPDATE integration.project_repository SET url = $2 WHERE id = $1")
        .bind(fx.repo_id)
        .bind(&origin_url)
        .execute(&pool)
        .await
        .unwrap();
    // 基线先落真实 sha（claim 时 policy_snapshot 定格 base_commit，之后不可改）。
    sqlx::query("UPDATE delivery.task_repository SET base_commit = $2 WHERE task_id = $1")
        .bind(fx.task_id)
        .bind(&base_sha)
        .execute(&pool)
        .await
        .unwrap();

    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "opencode-harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .expect("D29-1: SEM queued run must be claimable via the MCP Model A channel");

    // 认领账面：同一 Run（SEM execution 标识不变）、真租约、任务 claimed。
    assert_eq!(claimed.run_id, fx.run_id);
    assert_eq!(claimed.lease_generation, 1);
    assert_eq!(claimed.lease_token.len(), 64, "32-byte hex one-time token");
    let row: (String, Option<String>, String, Option<Uuid>, i32) = sqlx::query_as(
        "SELECT status, stage, lease_owner, sem_request_id, lease_generation \
           FROM delivery.task_run WHERE id = $1",
    )
    .bind(fx.run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row.0, "claimed");
    assert_eq!(row.1.as_deref(), Some("dispatch"));
    assert_eq!(row.2, format!("client:{device_id}"));
    assert_eq!(row.3, Some(request_id), "SEM 受理账面不被认领清除");
    assert_eq!(row.4, 1);
    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(fx.task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "claimed");

    // ⑤→⑥：progress 续租 + 首报 started（任务 running，租约续期）。
    let renewed = report_progress_as(
        &pool,
        fx.project_id,
        fx.run_id,
        &claimed.lease_token,
        ProgressReport {
            stage: "started",
            note: Some("harness bootstrapped"),
            blocked: false,
        },
        &cfg(),
        claimed.lease_generation,
        &actor(fx.human_id),
    )
    .await
    .expect("progress 续租必须走既有租约链（D29-3 零新面）");
    assert!(
        renewed.lease_expires_at > claimed.lease_expires_at,
        "续租 strictly forward"
    );
    assert_eq!(renewed.task_status, "running");
    let (run_status, sem_kind): (String, Option<String>) =
        sqlx::query_as("SELECT status, executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(run_status, "running");
    // D29-1 追加扩展（释放链守卫）：SEM Run 首报 started 后 executor_kind
    // **保持 'sem'**——sync_round / release_terminal_round 均以 `executor_kind='sem'`
    // 扫描；翻成 'mcp' 会让 SEM 执行失去事实回填与终态释放补偿（死锁回归）。
    assert_eq!(sem_kind, Some("sem".into()));

    // ⑥：submit 交付（真实 git 工作区；D4 管线对 SEM 认领的 Run 零特判）。
    // 通道② = 远端验证：申报 sha 必须已是远端分支 head（Agent push 的自然形态）。
    std::fs::write(root.join("change.md"), "changed\n").unwrap();
    git(&root, &["add", "."]);
    git(
        &root,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "work"],
    );
    git(&root, &["push", "-q", "origin", "main"]);
    let commit_sha = head_sha(&root);

    let outcome = submit_delivery_with(
        &pool,
        &SubmitResultRequest {
            caller: Some(actor(fx.human_id)),
            project_id: fx.project_id,
            run_id: fx.run_id,
            lease_token: claimed.lease_token.clone(),
            lease_generation: claimed.lease_generation,
            integration_status: Some("passed".to_string()),
            repositories: vec![SubmittedRepository {
                repository_id: fx.repo_id,
                base_commit: base_sha,
                commit_sha,
                changed_files: 1,
                tests: vec![SubmittedTest {
                    name: "d163 chain".to_string(),
                    passed: true,
                    evidence_ref: Some("log://d163".to_string()),
                }],
            }],
            summary: "harness delivery".to_string(),
            knowledge_proposals: vec![],
        },
        &DeliveryOptions {
            workspace_base: base.clone(),
            git_timeout: Duration::from_secs(30),
        },
    )
    .await
    .expect("submit 必须在真租约上闭环（D29-2 否决豁免的正面证据）");
    let outcome_dbg = format!("{outcome:?}");
    assert!(
        matches!(outcome, SubmitOutcome::Accepted { .. }),
        "expected accepted delivery, got {outcome_dbg}"
    );
    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(fx.task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "submitted", "六步闭环在账面成立");

    std::fs::remove_dir_all(base).ok();
}

// ---------------------------------------------------------------------------
// D29-3：非 queued / 活跃租约 / running 不重复认领
// ---------------------------------------------------------------------------

/// claimed（活跃租约）与 running 的 SEM Run 不进候选：Model A 前置失败返回
/// RunAlreadyClaimed（conflict）——不重复认领，不签第二租约。
#[sqlx::test(migrations = "../../migrations")]
async fn d29_3_sem_run_with_active_lease_or_running_is_not_claimable(pool: PgPool) {
    let fx = seed(&pool, "D163-ACT").await;
    mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-act").await;

    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .unwrap();
    assert_eq!(claimed.run_id, fx.run_id);

    // 同一 Run 活跃租约期内再次领取 → conflict（RunAlreadyClaimed）。
    let again = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await;
    assert!(
        matches!(again, Err(RunDispatchError::RunAlreadyClaimed)),
        "active-lease SEM run must answer conflict, got {again:?}"
    );

    // running（sync 已映射 running、租约仍在）同样不进候选。
    sqlx::query("UPDATE delivery.task_run SET status = 'running' WHERE id = $1")
        .bind(fx.run_id)
        .execute(&pool)
        .await
        .unwrap();
    let third = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await;
    assert!(matches!(third, Err(RunDispatchError::RunAlreadyClaimed)));
}

/// 租约过期的 SEM Run 走既有 B3-1 同 Run 恢复（D29-3：恢复/回收零新面）——
/// generation+1、同一 run_id、SEM 受理账面保留。
#[sqlx::test(migrations = "../../migrations")]
async fn d29_3_sem_run_lease_expiry_reclaims_same_run_via_b3_1(pool: PgPool) {
    let fx = seed(&pool, "D163-B31").await;
    let request_id = mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-b31").await;

    let first = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .unwrap();
    assert_eq!(first.lease_generation, 1);

    // 模拟失联：租约过期（执行器尚未报告 started → B3-1 同 Run 恢复）。
    sqlx::query(
        "UPDATE delivery.task_run \
            SET lease_expires_at = now() - interval '5 seconds' WHERE id = $1",
    )
    .bind(fx.run_id)
    .execute(&pool)
    .await
    .unwrap();

    let second = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .expect("expired-lease SEM run must reclaim via the existing B3-1 path");
    assert_eq!(second.run_id, fx.run_id, "B3-1: same run, no new attempt");
    assert_eq!(
        second.lease_generation, 2,
        "generation increments on reclaim"
    );
    let (status, sem_request, audit): (String, Option<Uuid>, i64) = sqlx::query_as(
        "SELECT status, sem_request_id, \
                (SELECT count(*) FROM governance.audit_log \
                  WHERE action = 'reclaim_task_run' AND target_id = $1) \
           FROM delivery.task_run WHERE id = $1",
    )
    .bind(fx.run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, "claimed");
    assert_eq!(sem_request, Some(request_id), "SEM 受理账面跨恢复保留");
    assert!(audit >= 1, "reclaim must leave the existing audit trail");
}

// ---------------------------------------------------------------------------
// 不变量：无人值守 worker 通道零变化
// ---------------------------------------------------------------------------

/// worker 扫描（claim_once，Model B）对 SEM 已受理 Run 保持排除——项目仅剩
/// SEM Run 时一无所获；混有普通 Run 时只领普通 Run，SEM Run 账面不动。
#[sqlx::test(migrations = "../../migrations")]
async fn worker_scan_channel_excludes_sem_runs(pool: PgPool) {
    let fx = seed(&pool, "D163-W1").await;
    mark_sem_accepted(&pool, fx.run_id).await;

    // 仅剩 SEM Run：worker 一无所获（阶段 A 候选即排除 SEM）。
    let outcome = claim_once(&pool, "w1", &cfg(), DispatchMode::On)
        .await
        .unwrap();
    assert!(
        outcome.is_none(),
        "worker channel must not claim SEM-submitted runs"
    );

    // 对照：同项目第二个任务（普通 queued Run）→ worker 只领普通 Run。
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name) VALUES ('dev_agent', 'plain') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let plain_task: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, status, revision, assignee_id, tenant_id) \
         VALUES ($1, $1, 'plain', 'ready', 1, $2, \
                 (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(fx.project_id)
    .bind(agent)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO delivery.task_repository \
         (task_id, project_id, repository_id, write_access, base_ref, base_commit, tenant_id) \
         VALUES ($1, $2, $3, true, 'main', 'headsha', \
                 (SELECT tenant_id FROM core.project WHERE id = $2))",
    )
    .bind(plain_task)
    .bind(fx.project_id)
    .bind(fx.repo_id)
    .execute(&pool)
    .await
    .unwrap();
    let plain_run: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 1, 'queued', (SELECT tenant_id FROM core.project WHERE id = $1)) RETURNING id",
    )
    .bind(fx.project_id)
    .bind(plain_task)
    .fetch_one(&pool)
    .await
    .unwrap();

    let outcome = claim_once(&pool, "w2", &cfg(), DispatchMode::On)
        .await
        .unwrap();
    let claimed_run = outcome.expect("ordinary run must stay worker-claimable");
    assert_eq!(
        claimed_run.run_id, plain_run,
        "worker must claim the ordinary run, never the SEM one"
    );
    let sem_untouched: (String, Option<String>) =
        sqlx::query_as("SELECT status, lease_owner FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(sem_untouched, ("queued".into(), None));
}

// ---------------------------------------------------------------------------
// sync_round 并存断言（D29-3：SEM 事实回填，租约账面优先）
// ---------------------------------------------------------------------------

struct SyncScriptPort {
    reads: std::sync::Mutex<std::collections::VecDeque<SemExecutionSnapshot>>,
}

impl SyncScriptPort {
    fn new(states: &[&str]) -> Self {
        Self {
            reads: std::sync::Mutex::new(
                states
                    .iter()
                    .map(|state| SemExecutionSnapshot {
                        execution_id: Uuid::nil(),
                        infrastructure_state: (*state).to_string(),
                        binding_epoch: Some(1),
                        runner_id: Some(Uuid::new_v4()),
                        observed_at: "2026-01-01T00:00:00Z".to_string(),
                        version: 1,
                    })
                    .collect(),
            ),
        }
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for SyncScriptPort {
    async fn submit_execution(
        &self,
        _request: SemExecutionRequest,
    ) -> Result<SemExecutionAcceptance, SemPortError> {
        panic!("sync coexistence test must not submit")
    }

    async fn get_execution(
        &self,
        execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        let mut reads = self.reads.lock().unwrap();
        let mut snapshot = reads.pop_front().expect("read script exhausted");
        snapshot.execution_id = execution_id;
        Ok(SemExecutionRead::Modified {
            etag: Some("\"v1\"".to_string()),
            snapshot,
        })
    }

    async fn request_release(
        &self,
        _request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        panic!("sync coexistence test must not release")
    }
}

/// 租约账面快照（owner, token_hash, generation, expires_at, claimed_at）。
type LeaseFacts = (
    Option<String>,
    Option<String>,
    i32,
    Option<chrono::DateTime<chrono::Utc>>,
    Option<chrono::DateTime<chrono::Utc>>,
);

/// 直附租约后的 Run 账面（status, stage, started_at, owner, hash, generation）。
type AttachedRunFacts = (
    String,
    Option<String>,
    Option<chrono::DateTime<chrono::Utc>>,
    Option<String>,
    Option<String>,
    i32,
);

async fn lease_facts(pool: &PgPool, run_id: Uuid) -> LeaseFacts {
    sqlx::query_as(
        "SELECT lease_owner, lease_token_hash, lease_generation, lease_expires_at, claimed_at \
           FROM delivery.task_run WHERE id = $1",
    )
    .bind(run_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// harness 认领后的 SEM Run 与 sync_round 并存：
/// - Bound（MarkClaimed）：current_status 已是 claimed → 幂等跳过（progressed=0）；
/// - Running（MarkRunning）：状态映射照常回填（running + stage started），
///   **租约字段零覆盖**（owner / token hash / generation / expires_at / claimed_at）。
#[sqlx::test(migrations = "../../migrations")]
async fn sync_round_coexists_with_harness_lease_without_clobbering(pool: PgPool) {
    use pm_application::run_dispatch::sync_round;

    let fx = seed(&pool, "D163-SYNC").await;
    mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-sync").await;

    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .unwrap();

    let before = lease_facts(&pool, fx.run_id).await;

    // 第一轮：SEM 报 Bound → MarkClaimed 对已 claimed 的 Run 幂等跳过。
    let progressed = sync_round(&pool, &SyncScriptPort::new(&["Bound"]))
        .await
        .unwrap();
    assert_eq!(progressed, 0, "harness-claimed run must not be re-marked");
    let after_bound = lease_facts(&pool, fx.run_id).await;
    assert_eq!(
        after_bound, before,
        "MarkClaimed must not touch lease fields"
    );
    let status_bound: String =
        sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status_bound, "claimed");

    // 第二轮：SEM 报 Running → 状态回填 running/started，租约字段零覆盖。
    let progressed = sync_round(&pool, &SyncScriptPort::new(&["Running"]))
        .await
        .unwrap();
    assert_eq!(progressed, 1, "SEM running fact must be mapped back");
    let after_running = lease_facts(&pool, fx.run_id).await;
    assert_eq!(after_running.0, before.0, "lease_owner 不被 sync 覆盖");
    assert_eq!(after_running.1, before.1, "lease_token_hash 不被 sync 覆盖");
    assert_eq!(after_running.2, before.2, "lease_generation 不被 sync 覆盖");
    assert_eq!(after_running.3, before.3, "lease_expires_at 不被 sync 覆盖");
    assert_eq!(after_running.4, before.4, "claimed_at 保持认领时刻");
    let mapped: (
        String,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
    ) = sqlx::query_as("SELECT status, stage, started_at FROM delivery.task_run WHERE id = $1")
        .bind(fx.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(mapped.0, "running");
    assert_eq!(mapped.1.as_deref(), Some("started"));
    assert!(mapped.2.is_some(), "started_at 由映射回填");

    // 租约仍有效：harness 凭原 token/generation 继续续租（并存不破坏执行权）。
    let renewed = report_progress_as(
        &pool,
        fx.project_id,
        fx.run_id,
        &claimed.lease_token,
        ProgressReport {
            stage: "started",
            note: None,
            blocked: false,
        },
        &cfg(),
        claimed.lease_generation,
        &actor(fx.human_id),
    )
    .await
    .expect("harness lease must survive sync_round mapping");
    assert_eq!(renewed.status, "running");
}

// ---------------------------------------------------------------------------
// D29-1 追加扩展：sync 映射「假认领」形态（无租约 claimed/running）可被真认领
// ---------------------------------------------------------------------------

/// sync MarkClaimed 后的无租约 claimed 形态：162 上线后 SEM 真实推进 bound 时
/// sync 会先于 harness 把 queued Run 映射成 claimed（attempt 7 的实际拦路形态）
/// ——harness 认领必须成功（B3-1 同 Run 归一化 + 真租约落账），审计原因如实
/// 区分（sem_sync_mapped_not_leased ≠ lease_expired）；后续 started 正常推进且
/// executor_kind 保持 'sem'。
#[sqlx::test(migrations = "../../migrations")]
async fn sem_sync_mapped_claimed_run_is_claimable(pool: PgPool) {
    use pm_application::run_dispatch::sync_round;

    let fx = seed(&pool, "D163-MC").await;
    mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-mc").await;

    // sync 先映射：Bound → claimed（无租约——claimed_at 有值、租约三字段全 NULL）。
    let progressed = sync_round(&pool, &SyncScriptPort::new(&["Bound"]))
        .await
        .unwrap();
    assert_eq!(progressed, 1);
    let mapped: (String, Option<String>, i32) = sqlx::query_as(
        "SELECT status, lease_owner, lease_generation FROM delivery.task_run WHERE id = $1",
    )
    .bind(fx.run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(mapped.0, "claimed");
    assert_eq!(mapped.1, None);
    assert_eq!(mapped.2, 0, "sync 映射不产生租约世代");

    // harness 真认领：同 Run、真租约、归一化审计如实。
    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .expect("sync-mapped claimed (no lease) run must be claimable");
    assert_eq!(claimed.run_id, fx.run_id);
    assert_eq!(claimed.lease_generation, 1);
    let (status, stage, owner, gen): (String, Option<String>, Option<String>, i32) =
        sqlx::query_as(
            "SELECT status, stage, lease_owner, lease_generation \
               FROM delivery.task_run WHERE id = $1",
        )
        .bind(fx.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "claimed");
    assert_eq!(stage.as_deref(), Some("dispatch"));
    assert_eq!(owner.as_deref(), Some(claimed.lease_owner.as_str()));
    assert_eq!(gen, 1);
    let reason: Option<String> = sqlx::query_scalar(
        "SELECT after_data->>'reason' FROM governance.audit_log \
          WHERE action = 'reclaim_task_run' AND target_id = $1 \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(fx.run_id)
    .fetch_optional(&pool)
    .await
    .unwrap()
    .flatten();
    assert_eq!(
        reason.as_deref(),
        Some("sem_sync_mapped_not_leased"),
        "归一化审计原因必须区分 sync 假认领与真实租约过期"
    );

    // 认领后六步继续：started 推进任务，executor_kind 保持 'sem'（释放链守卫）。
    report_progress_as(
        &pool,
        fx.project_id,
        fx.run_id,
        &claimed.lease_token,
        ProgressReport {
            stage: "started",
            note: None,
            blocked: false,
        },
        &cfg(),
        claimed.lease_generation,
        &actor(fx.human_id),
    )
    .await
    .unwrap();
    let (task_status, kind): (String, Option<String>) = sqlx::query_as(
        "SELECT (SELECT status FROM delivery.task WHERE id = $1), \
                (SELECT executor_kind FROM delivery.task_run WHERE id = $2)",
    )
    .bind(fx.task_id)
    .bind(fx.run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(task_status, "running");
    assert_eq!(kind, Some("sem".into()));
}

/// sync MarkRunning 后的无租约 running 形态：认领**保持 running 事实不变**
/// （status/stage/started_at 不动），仅直附租约；任务按允许边双跳
/// ready→claimed→running（Submitted 仅自 Running 合法）；持租约后不可重领。
#[sqlx::test(migrations = "../../migrations")]
async fn sem_sync_mapped_running_run_claim_keeps_running_fact(pool: PgPool) {
    use pm_application::run_dispatch::sync_round;

    let fx = seed(&pool, "D163-MR").await;
    mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-mr").await;

    // sync 推进 queued → claimed → running（无租约）。
    let progressed = sync_round(&pool, &SyncScriptPort::new(&["Running"]))
        .await
        .unwrap();
    assert_eq!(progressed, 1);
    let before: (
        String,
        Option<String>,
        Option<chrono::DateTime<chrono::Utc>>,
    ) = sqlx::query_as("SELECT status, stage, started_at FROM delivery.task_run WHERE id = $1")
        .bind(fx.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before.0, "running");
    assert_eq!(before.1.as_deref(), Some("started"));
    assert!(before.2.is_some());

    // harness 直附租约认领：running 事实逐字保留，租约落账。
    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .expect("sync-mapped running (no lease) run must be claimable");
    assert_eq!(claimed.run_id, fx.run_id);
    assert_eq!(claimed.lease_generation, 1);
    let after: AttachedRunFacts = sqlx::query_as(
        "SELECT status, stage, started_at, lease_owner, lease_token_hash, lease_generation \
           FROM delivery.task_run WHERE id = $1",
    )
    .bind(fx.run_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after.0, "running", "running 事实不被认领改写");
    assert_eq!(after.1, before.1, "stage 保持 SEM 事实");
    assert_eq!(after.2, before.2, "started_at 保持 SEM 事实");
    assert_eq!(after.3.as_deref(), Some(claimed.lease_owner.as_str()));
    assert!(after.4.is_some(), "lease_token_hash 落库");
    assert_eq!(after.5, 1);
    // 任务双跳到位：claimed→running 已在认领事务内完成（submit 前置边合法）。
    let task_status: String = sqlx::query_scalar("SELECT status FROM delivery.task WHERE id = $1")
        .bind(fx.task_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(task_status, "running");

    // 持租约后不可重领（三字段不再全 NULL）。
    let again = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await;
    assert!(matches!(again, Err(RunDispatchError::RunAlreadyClaimed)));

    // harness 首报 started：租约续租照常（任务已 running，first_started 自然跳过）。
    let renewed = report_progress_as(
        &pool,
        fx.project_id,
        fx.run_id,
        &claimed.lease_token,
        ProgressReport {
            stage: "started",
            note: None,
            blocked: false,
        },
        &cfg(),
        claimed.lease_generation,
        &actor(fx.human_id),
    )
    .await
    .expect("lease renewal must work on the attached-lease running run");
    assert_eq!(renewed.status, "running");
    assert_eq!(renewed.task_status, "running");
}

// ---------------------------------------------------------------------------
// D29-1 追加扩展：SEM 释放链守卫（executor_kind 不翻转 → 终态释放补偿命中）
// ---------------------------------------------------------------------------

struct SweepCapturePort {
    reads: std::sync::Mutex<std::collections::VecDeque<SemExecutionSnapshot>>,
    releases: std::sync::Mutex<Vec<SemReleaseRequest>>,
}

impl SweepCapturePort {
    fn new(read_states: &[&str]) -> Self {
        Self {
            reads: std::sync::Mutex::new(
                read_states
                    .iter()
                    .map(|state| SemExecutionSnapshot {
                        execution_id: Uuid::nil(),
                        infrastructure_state: (*state).to_string(),
                        binding_epoch: Some(1),
                        runner_id: Some(Uuid::new_v4()),
                        observed_at: "2026-01-01T00:00:00Z".to_string(),
                        version: 1,
                    })
                    .collect(),
            ),
            releases: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl SemExecutionPort for SweepCapturePort {
    async fn submit_execution(
        &self,
        _request: SemExecutionRequest,
    ) -> Result<pm_application::sem_execution::SemExecutionAcceptance, SemPortError> {
        panic!("release sweep test must not submit")
    }

    async fn get_execution(
        &self,
        execution_id: Uuid,
        _condition: Option<String>,
    ) -> Result<SemExecutionRead, SemPortError> {
        let mut reads = self.reads.lock().unwrap();
        let mut snapshot = reads.pop_front().expect("read script exhausted");
        snapshot.execution_id = execution_id;
        Ok(SemExecutionRead::Modified {
            etag: Some("\"v1\"".to_string()),
            snapshot,
        })
    }

    async fn request_release(
        &self,
        request: SemReleaseRequest,
    ) -> Result<SemReleaseAcceptance, SemPortError> {
        let execution_id = request.execution_id;
        self.releases.lock().unwrap().push(request);
        Ok(SemReleaseAcceptance {
            execution_id,
            release_id: Uuid::new_v4(),
            release_disposition: "bound_release_accepted".to_string(),
            accepted_at: "2026-01-01T00:00:05Z".to_string(),
        })
    }
}

/// MCP started 之后 SEM Run 保持 executor_kind='sem'（扩展 2 守卫）→ SEM 基础
/// 设施报告失败（sync MarkFailed 落终态）时，release_terminal_round **扫描命中**
/// 并完成释放补偿（execution_id = task_run 主键；sem_released_at 落账）。
#[sqlx::test(migrations = "../../migrations")]
async fn sem_release_sweep_covers_mcp_started_sem_run(pool: PgPool) {
    use pm_application::run_dispatch::{release_terminal_round, sync_round};

    let fx = seed(&pool, "D163-REL").await;
    mark_sem_accepted(&pool, fx.run_id).await;
    let device_id =
        seed_device_with_credential(&pool, SYSTEM_TENANT, fx.human_id, "harness-rel").await;

    let claimed = claim_task_run_as_client(
        &pool,
        fx.project_id,
        fx.task_id,
        device_id,
        "harness",
        None,
        &cfg(),
        &actor(fx.human_id),
    )
    .await
    .unwrap();
    report_progress_as(
        &pool,
        fx.project_id,
        fx.run_id,
        &claimed.lease_token,
        ProgressReport {
            stage: "started",
            note: None,
            blocked: false,
        },
        &cfg(),
        claimed.lease_generation,
        &actor(fx.human_id),
    )
    .await
    .unwrap();
    let kind: Option<String> =
        sqlx::query_scalar("SELECT executor_kind FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(kind, Some("sem".into()), "started 后不翻转（守卫 2）");

    // SEM 基础设施报告交付失败 → sync 落终态（running→failed 合法边）。
    let progressed = sync_round(&pool, &SyncScriptPort::new(&["DeliveryFailed"]))
        .await
        .unwrap();
    assert_eq!(progressed, 1);
    let failed: String = sqlx::query_scalar("SELECT status FROM delivery.task_run WHERE id = $1")
        .bind(fx.run_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(failed, "failed");

    // 终态释放补偿：扫描命中（executor_kind='sem' + 终态 + sem_released_at NULL）。
    let port = SweepCapturePort::new(&["Running"]);
    let released = release_terminal_round(&pool, &port).await.unwrap();
    assert_eq!(
        released, 1,
        "release sweep must hit the MCP-started SEM run"
    );
    // 锁内取数即放（guard 不跨 await）。
    let (release_count, release_execution_id, release_epoch) = {
        let releases = port.releases.lock().unwrap();
        (
            releases.len(),
            releases.first().map(|r| r.execution_id),
            releases.first().and_then(|r| r.expected_binding_epoch),
        )
    };
    assert_eq!(release_count, 1);
    assert_eq!(
        release_execution_id,
        Some(fx.run_id),
        "SEM execution 标识 = task_run 主键"
    );
    assert_eq!(release_epoch, Some(1));
    let stamped: Option<chrono::DateTime<chrono::Utc>> =
        sqlx::query_scalar("SELECT sem_released_at FROM delivery.task_run WHERE id = $1")
            .bind(fx.run_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(stamped.is_some(), "sem_released_at 幂等落账");
}
