//! DEV-TASK-176 / PR #95 独立评审 F-01 整改回归。
//!
//! Workspace Active-only 写操作必须在**同一事务内**先锁 GoalChat 行、从锁定行
//! 读 status 再写入——否则与 lifecycle 终态迁移（同一锁序）存在竞态窗口：迁移
//! 事务 A 锁行并终态化，写事务 B 在锁外预检 active 后仍能穿过窗口写入。
//!
//! 本文件用真实 PostgreSQL 行锁交错验证：事务 A 锁行 + 写入终态（不提交）→
//! 事务 B（服务入口写操作）在行锁上等待 → A 提交 → B 从锁定行读到终态并以
//! `goal_chat_not_active` 拒绝 → B 不得写入任何 Workspace 数据。
//! 等待同步采用数据库可见的锁协调：A 捕获自身 backend PID，经
//! `pg_blocking_pids` 确认 B 的等待会话**正是被 A 阻塞**后才放行提交，
//! 不以任意 sleep 或「存在任意等待者」作为同步依据。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::lifecycle::{cancel_goal_chat, complete_goal_chat};
use pm_application::goal_chat::workspace::{
    confirm_goal, create_goal, create_output, retain_output, update_goal, update_output,
    CreateOutputRequest, UpdateOutputRequest, UpsertGoalRequest,
};
use pm_application::goal_chat::{
    ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
};
use serde_json::json;
use sqlx::pool::PoolOptions;
use sqlx::postgres::PgConnectOptions;
use sqlx::{PgPool, Postgres};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use uuid::Uuid;

mod common;
use common::goal_chat_v04::{append_user_message, create_goal_chat, AppendMessageRequest};

type BoxedWrite = Pin<Box<dyn Future<Output = Result<(), GoalChatError>> + Send>>;
type BoxedVerify = Pin<Box<dyn Future<Output = ()> + Send>>;

/// P3-02 根因修复：`#[sqlx::test]` 注入池的默认 `acquire_timeout`（30s）在
/// 高负载机器（CPU 饱和 / 连接建立缓慢）下可被突破——写操作返回
/// `pool timed out while waiting for an open connection` 的 `Db` 错误，
/// 断言「必须 `goal_chat_not_active`」随即失败（复现证据见交付报告）。
/// 本文件统一以 90s acquire 截止自建测试池（3× 默认，仍有界），消除
/// 环境慢导致的假失败；验证语义（锁序 / 拒绝码 / 无写入）不变。
async fn tolerant_pool(
    mut pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) -> PgPool {
    pool_opts
        .acquire_timeout(Duration::from_secs(90))
        .connect_with(connect_opts)
        .await
        .expect("failed to connect test pool (acquire_timeout=90s)")
}

struct Fixture {
    gc_id: Uuid,
    subject_id: Uuid,
    principal_id: Uuid,
}

async fn fixture(pool: &PgPool, code: &str) -> Fixture {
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
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'workspace-race-test', true)",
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
    Fixture {
        gc_id: gc.id,
        subject_id: gc.subject_id,
        principal_id: principal,
    }
}

fn acting_of(fx: &Fixture) -> ActingPrincipal<'static> {
    ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: fx.principal_id,
        auth_mode: "interactive",
    }
}

fn goal_request(title: &str) -> UpsertGoalRequest {
    UpsertGoalRequest {
        title: Some(title.to_string()),
        description: None,
        background: None,
        expected_outcome: None,
    }
}

async fn seed_message(pool: &PgPool, fx: &Fixture) -> Uuid {
    let outcome = append_user_message(
        pool,
        &acting_of(fx),
        fx.gc_id,
        AppendMessageRequest {
            subject_id: fx.subject_id,
            client_submission_id: Uuid::new_v4(),
            content: "来源消息".to_string(),
            metadata: json!({}),
            attachments: json!([]),
        },
    )
    .await
    .unwrap();
    outcome.message.id
}

/// 生命周期先行竞态（F-01 回归主验证）：
/// 1. 事务 A 锁 GoalChat 行并写入终态（不提交），随后捕获自身 backend PID；
/// 2. 事务 B 调用真实服务入口的 Active-only 写操作，阻塞在 GoalChat 行锁上；
/// 3. 经 `pg_blocking_pids` 确认「处于 Lock 等待的会话恰好被 A 的 PID 阻塞」
///    （归属校验：排除任意其他测试会话恰好等在相似 SQL 上的假阳性）后，A 提交；
/// 4. B 必须从锁定行读到终态并以 `goal_chat_not_active` 拒绝；
/// 5. `verify_no_write` 校验 B 没有插入/修改任何 Workspace 数据。
async fn run_terminal_race<F, V>(pool: PgPool, fx: &Fixture, write: F, verify_no_write: V)
where
    F: FnOnce(PgPool, Uuid, Uuid, Uuid) -> BoxedWrite + Send + 'static,
    V: FnOnce(PgPool, Uuid, Uuid) -> BoxedVerify + Send + 'static,
{
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel::<i32>();
    let (commit_tx, commit_rx) = tokio::sync::oneshot::channel::<()>();
    let pool_a = pool.clone();
    let tenant_id = pm_domain::SYSTEM_TENANT;
    let goal_chat_id = fx.gc_id;
    let principal_id = fx.principal_id;
    let task_a = tokio::spawn(async move {
        let mut tx = pool_a.begin().await.expect("tx A begin");
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM goal_chat.goal_chat \
              WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .fetch_optional(&mut *tx)
        .await
        .expect("tx A lock goal_chat row");
        assert_eq!(
            status.as_deref(),
            Some("active"),
            "fixture must be active when tx A acquires the lock"
        );
        sqlx::query(
            "UPDATE goal_chat.goal_chat \
                SET status = 'cancelled', finished_at = now(), \
                    revision = revision + 1, updated_at = now() \
              WHERE tenant_id = $1 AND id = $2 AND status = 'active'",
        )
        .bind(tenant_id)
        .bind(goal_chat_id)
        .execute(&mut *tx)
        .await
        .expect("tx A terminal transition");
        // 捕获 A 的 backend PID，供阻塞归属校验（pg_blocking_pids）使用。
        let backend_pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
            .fetch_one(&mut *tx)
            .await
            .expect("tx A backend pid");
        locked_tx.send(backend_pid).expect("main must be alive");
        commit_rx.await.expect("main must be alive");
        tx.commit().await.expect("tx A commit");
    });

    let pid_a: i32 = tokio::time::timeout(Duration::from_secs(90), locked_rx)
        .await
        .expect("tx A must acquire the GoalChat row lock in time")
        .expect("tx A signal");

    // 事务 B：真实服务入口写操作（内部将阻塞在 GoalChat 行锁上）。
    let task_b = tokio::spawn(write(pool.clone(), tenant_id, goal_chat_id, principal_id));

    // 数据库可见的锁协调 + 阻塞归属校验：B 的会话必须真实处于 Lock 等待，
    // 且 `pg_blocking_pids(B.pid)` 恰好包含 A 的 backend PID——排除「其他
    // 测试会话恰好等在相似 FOR UPDATE 语句上」的假阳性。不以任意 sleep
    // 作为同步机制。
    let mut blocked_pid: Option<i32> = None;
    // P3-02：轮询窗口与池 acquire 截止（90s）同量级——高负载下 B 的首条
    // acquire 可能显著变慢；25ms 步进不变，上限以时间计。
    let poll_deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    while tokio::time::Instant::now() < poll_deadline {
        let waiting: Option<i32> = sqlx::query_scalar(
            "SELECT a.pid \
               FROM pg_stat_activity a \
              WHERE a.datname = current_database() \
                AND a.wait_event_type = 'Lock' \
                AND a.pid <> pg_backend_pid() \
                AND a.pid <> $1 \
                AND a.query ILIKE '%goal_chat.goal_chat%FOR UPDATE%' \
                AND $1 = ANY(pg_blocking_pids(a.pid)) \
              LIMIT 1",
        )
        .bind(pid_a)
        .fetch_optional(&pool)
        .await
        .expect("pg_stat_activity poll");
        if let Some(pid) = waiting {
            blocked_pid = Some(pid);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        blocked_pid.is_some(),
        "tx B must be observed blocked specifically by tx A \
         (wait_event_type = 'Lock' AND pg_blocking_pids contains A's pid {pid_a}) \
         before tx A commits"
    );

    commit_tx.send(()).expect("tx A alive");
    tokio::time::timeout(Duration::from_secs(90), task_a)
        .await
        .expect("tx A must commit in time")
        .expect("tx A task");

    let outcome = tokio::time::timeout(Duration::from_secs(90), task_b)
        .await
        .expect("tx B must finish after tx A commits")
        .expect("tx B task");
    assert!(
        matches!(
            outcome,
            Err(GoalChatError::Conflict("goal_chat_not_active"))
        ),
        "tx B must observe the terminal status after acquiring the lock and \
         reject with goal_chat_not_active, got {outcome:?}"
    );

    verify_no_write(pool, tenant_id, goal_chat_id).await;
}

async fn goal_row(pool: &PgPool, gc_id: Uuid, goal_id: Uuid) -> (String, i64, Option<String>) {
    sqlx::query_as(
        "SELECT status, revision, title FROM goal_chat.goal \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc_id)
    .bind(goal_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ───────────────────────────────────────────── F-01 竞态回归（逐操作）

#[sqlx::test(migrations = "../../migrations")]
async fn race_create_goal_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "race-create-goal").await;
    run_terminal_race(
        pool.clone(),
        &fx,
        |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                create_goal(&pool, &acting, gc, goal_request("raced"))
                    .await
                    .map(|_| ())
            })
        },
        |pool, tenant, gc| {
            Box::pin(async move {
                // B 不得插入任何 Goal 行。
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM goal_chat.goal \
                      WHERE tenant_id = $1 AND goal_chat_id = $2",
                )
                .bind(tenant)
                .bind(gc)
                .fetch_one(&pool)
                .await
                .unwrap();
                assert_eq!(count, 0, "raced create_goal must not insert any Goal row");
            })
        },
    )
    .await;
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn race_update_goal_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "race-update-goal").await;
    let goal = create_goal(&pool, &acting_of(&fx), fx.gc_id, goal_request("before"))
        .await
        .unwrap();
    let goal_id = goal.id;
    run_terminal_race(
        pool.clone(),
        &fx,
        move |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                update_goal(&pool, &acting, gc, goal_id, goal_request("raced"))
                    .await
                    .map(|_| ())
            })
        },
        move |pool, _tenant, gc| {
            Box::pin(async move {
                // B 不得修改既有 Goal：仍为初始 pending / revision 0 / 原标题。
                let (status, revision, title) = goal_row(&pool, gc, goal_id).await;
                assert_eq!(status, "pending");
                assert_eq!(revision, 1);
                assert_eq!(title.as_deref(), Some("before"));
            })
        },
    )
    .await;
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn race_confirm_goal_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "race-confirm-goal").await;
    let goal = create_goal(&pool, &acting_of(&fx), fx.gc_id, goal_request("to-confirm"))
        .await
        .unwrap();
    let goal_id = goal.id;
    run_terminal_race(
        pool.clone(),
        &fx,
        move |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                confirm_goal(&pool, &acting, gc, goal_id).await.map(|_| ())
            })
        },
        move |pool, _tenant, gc| {
            Box::pin(async move {
                // B 不得确认 Goal：仍为 pending / 原始 revision。
                let (status, revision, _title) = goal_row(&pool, gc, goal_id).await;
                assert_eq!(status, "pending");
                assert_eq!(revision, 1);
            })
        },
    )
    .await;
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn race_create_output_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "race-create-output").await;
    let message_id = seed_message(&pool, &fx).await;
    let subject_id = fx.subject_id;
    run_terminal_race(
        pool.clone(),
        &fx,
        move |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                create_output(
                    &pool,
                    &acting,
                    gc,
                    CreateOutputRequest {
                        source_subject_id: subject_id,
                        source_message_ids: vec![message_id],
                        title: "raced".to_string(),
                        content: "raced content".to_string(),
                        maturity: None,
                    },
                )
                .await
                .map(|_| ())
            })
        },
        |pool, tenant, gc| {
            Box::pin(async move {
                // B 不得插入任何 Output 行。
                let count: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM goal_chat.output \
                      WHERE tenant_id = $1 AND goal_chat_id = $2",
                )
                .bind(tenant)
                .bind(gc)
                .fetch_one(&pool)
                .await
                .unwrap();
                assert_eq!(
                    count, 0,
                    "raced create_output must not insert any Output row"
                );
            })
        },
    )
    .await;
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn race_update_output_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "race-update-output").await;
    let message_id = seed_message(&pool, &fx).await;
    let output = create_output(
        &pool,
        &acting_of(&fx),
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "before".to_string(),
            content: "before content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    let output_id = output.row.id;
    run_terminal_race(
        pool.clone(),
        &fx,
        move |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                update_output(
                    &pool,
                    &acting,
                    gc,
                    output_id,
                    UpdateOutputRequest {
                        title: "raced".to_string(),
                        content: "raced content".to_string(),
                        maturity: Some("confirmed".to_string()),
                    },
                )
                .await
                .map(|_| ())
            })
        },
        move |pool, tenant, gc| {
            Box::pin(async move {
                // B 不得修改既有 Output：标题/内容/revision 保持原值。
                let (title, content, revision): (String, String, i64) = sqlx::query_as(
                    "SELECT title, content, revision FROM goal_chat.output \
                      WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
                )
                .bind(tenant)
                .bind(gc)
                .bind(output_id)
                .fetch_one(&pool)
                .await
                .unwrap();
                assert_eq!(title, "before");
                assert_eq!(content, "before content");
                assert_eq!(revision, 1);
            })
        },
    )
    .await;
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn race_retain_output_is_rejected_after_terminal_transition(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    // F-01 后续整改（retain_output 终态竞态）：cancelled 拒绝必须发生在
    // GoalChat 行锁之后。事务 A 锁行 + 置 cancelled（不提交）→ B 调真实
    // retain_output 服务入口并在行锁上等待 → A 提交 → B 从锁定行读到
    // cancelled 并拒绝 → Output 不得被 B 保留。
    let fx = fixture(&pool, "race-retain-output").await;
    let message_id = seed_message(&pool, &fx).await;
    let output = create_output(
        &pool,
        &acting_of(&fx),
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "before".to_string(),
            content: "before content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    let output_id = output.row.id;
    run_terminal_race(
        pool.clone(),
        &fx,
        move |pool, tenant, gc, principal| {
            Box::pin(async move {
                let acting = ActingPrincipal {
                    tenant_id: tenant,
                    principal_id: principal,
                    auth_mode: "interactive",
                };
                retain_output(&pool, &acting, gc, output_id)
                    .await
                    .map(|_| ())
            })
        },
        move |pool, tenant, gc| {
            Box::pin(async move {
                // B 不得保留既有 Output：retained_at 保持 NULL（未保留）。
                let (retained_at, revision): (Option<chrono::DateTime<chrono::Utc>>, i64) =
                    sqlx::query_as(
                        "SELECT retained_at, revision FROM goal_chat.output \
                          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
                    )
                    .bind(tenant)
                    .bind(gc)
                    .bind(output_id)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                assert!(
                    retained_at.is_none(),
                    "raced retain_output must not retain the Output"
                );
                assert_eq!(revision, 1, "raced retain_output must not touch the Output");
            })
        },
    )
    .await;
    pool.close().await;
}

// ───────────────────────────────────────────── 正常路径与终态直拒

#[sqlx::test(migrations = "../../migrations")]
async fn active_state_writes_continue_to_work(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "workspace-happy-path").await;
    let acting = acting_of(&fx);

    // create_goal → pending。
    let goal = create_goal(&pool, &acting, fx.gc_id, goal_request("goal v1"))
        .await
        .unwrap();
    assert_eq!(goal.status, "pending");
    assert_eq!(goal.revision, 1);

    // update_goal → 回到 pending，revision+1。
    let updated = update_goal(&pool, &acting, fx.gc_id, goal.id, goal_request("goal v2"))
        .await
        .unwrap();
    assert_eq!(updated.status, "pending");
    assert_eq!(updated.revision, 2);
    assert_eq!(updated.title.as_deref(), Some("goal v2"));

    // confirm_goal → confirmed。
    let confirmed = confirm_goal(&pool, &acting, fx.gc_id, goal.id)
        .await
        .unwrap();
    assert_eq!(confirmed.status, "confirmed");

    // create_output（来源 lineage 合法）。
    let message_id = seed_message(&pool, &fx).await;
    let output = create_output(
        &pool,
        &acting,
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "output v1".to_string(),
            content: "content v1".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(output.row.title, "output v1");
    assert_eq!(output.row.maturity, "draft");
    assert_eq!(output.sources, vec![message_id]);

    // update_output → 内容与 maturity 更新，revision+1。
    let updated_output = update_output(
        &pool,
        &acting,
        fx.gc_id,
        output.row.id,
        UpdateOutputRequest {
            title: "output v2".to_string(),
            content: "content v2".to_string(),
            maturity: Some("confirmed".to_string()),
        },
    )
    .await
    .unwrap();
    assert_eq!(updated_output.row.title, "output v2");
    assert_eq!(updated_output.row.maturity, "confirmed");
    assert_eq!(updated_output.row.revision, 2);
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn terminal_goal_chat_rejects_active_only_writes(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    let fx = fixture(&pool, "workspace-terminal").await;
    let acting = acting_of(&fx);

    // Active 期准备好既有 Goal/Output，再走真实 lifecycle 取消。
    let goal = create_goal(&pool, &acting, fx.gc_id, goal_request("existing"))
        .await
        .unwrap();
    let message_id = seed_message(&pool, &fx).await;
    let output = create_output(
        &pool,
        &acting,
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "existing output".to_string(),
            content: "existing content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    cancel_goal_chat(&pool, &acting, fx.gc_id).await.unwrap();

    let results = tokio::join!(
        create_goal(&pool, &acting, fx.gc_id, goal_request("new")),
        update_goal(&pool, &acting, fx.gc_id, goal.id, goal_request("edited")),
        confirm_goal(&pool, &acting, fx.gc_id, goal.id),
        create_output(
            &pool,
            &acting,
            fx.gc_id,
            CreateOutputRequest {
                source_subject_id: fx.subject_id,
                source_message_ids: vec![message_id],
                title: "new output".to_string(),
                content: "new content".to_string(),
                maturity: None,
            },
        ),
        update_output(
            &pool,
            &acting,
            fx.gc_id,
            output.row.id,
            UpdateOutputRequest {
                title: "edited output".to_string(),
                content: "edited content".to_string(),
                maturity: None,
            },
        ),
    );
    for error in [
        results.0.map(|_| ()),
        results.1.map(|_| ()),
        results.2.map(|_| ()),
        results.3.map(|_| ()),
        results.4.map(|_| ()),
    ] {
        assert!(
            matches!(error, Err(GoalChatError::Conflict("goal_chat_not_active"))),
            "terminal GoalChat must reject the Active-only write, got {error:?}"
        );
    }
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn retain_output_continues_on_completed_goal_chat(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    // 业务语义保持：retain 不是 Active-only——completed 后用户仍可显式保留。
    let fx = fixture(&pool, "retain-completed").await;
    let acting = acting_of(&fx);
    let message_id = seed_message(&pool, &fx).await;
    let output = create_output(
        &pool,
        &acting,
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "completed retain".to_string(),
            content: "completed retain content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    complete_goal_chat(&pool, &acting, fx.gc_id).await.unwrap();

    let view = retain_output(&pool, &acting, fx.gc_id, output.row.id)
        .await
        .expect("retain_output must stay allowed on completed GoalChat");
    assert!(view.row.retained_at.is_some());
    pool.close().await;
}

#[sqlx::test(migrations = "../../migrations")]
async fn retain_output_active_path_works_and_cancelled_is_rejected(
    pool_opts: PoolOptions<Postgres>,
    connect_opts: PgConnectOptions,
) {
    let pool = tolerant_pool(pool_opts, connect_opts).await;
    // 正常 Active 路径保持可用；cancelled 直拒（锁内校验）不改变对外错误码。
    let fx = fixture(&pool, "retain-active-cancelled").await;
    let acting = acting_of(&fx);
    let message_id = seed_message(&pool, &fx).await;
    let retained = create_output(
        &pool,
        &acting,
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "active retain".to_string(),
            content: "active retain content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    let view = retain_output(&pool, &acting, fx.gc_id, retained.row.id)
        .await
        .expect("retain_output must work on active GoalChat");
    assert!(view.row.retained_at.is_some());

    let pending = create_output(
        &pool,
        &acting,
        fx.gc_id,
        CreateOutputRequest {
            source_subject_id: fx.subject_id,
            source_message_ids: vec![message_id],
            title: "raced retain".to_string(),
            content: "raced retain content".to_string(),
            maturity: None,
        },
    )
    .await
    .unwrap();
    cancel_goal_chat(&pool, &acting, fx.gc_id).await.unwrap();

    let error = retain_output(&pool, &acting, fx.gc_id, pending.row.id)
        .await
        .expect_err("retain_output must reject cancelled GoalChat");
    assert!(
        matches!(error, GoalChatError::Conflict("goal_chat_not_active")),
        "cancelled GoalChat must reject retain with goal_chat_not_active, got {error:?}"
    );
    let still_unretained: Option<chrono::DateTime<chrono::Utc>> = sqlx::query_scalar(
        "SELECT retained_at FROM goal_chat.output \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(fx.gc_id)
    .bind(pending.row.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        still_unretained.is_none(),
        "cancelled retain must not retain"
    );
    pool.close().await;
}
