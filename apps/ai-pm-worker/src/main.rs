//! `ai-pm-worker`: claims `ai_analysis` jobs and runs them through the
//! end-to-end orchestrator (Task 14). One job at a time, 60ms poll
//! between empty claims.

use std::sync::Arc;

mod metrics;

use pm_ai::model::AnalysisModel;
use pm_ai::orchestrator::{HandleOutcome, Orchestrator};
use pm_application::project_import::{import_id_for_event, run_import_job};
use pm_application::{PgCommandExecutor, PolicyEngine};
use pm_infrastructure::job_queue::{self, ClaimedJob};
use pm_infrastructure::outbox_handlers::register_all_handlers;
use pm_infrastructure::outbox_worker::OutboxWorker;
use sqlx::PgPool;
use tracing_subscriber::EnvFilter;

/// Attempts ceiling / backoff base handed to `job_queue::fail`; the same
/// values the orchestrator uses when it fails a job itself.
const MAX_JOB_ATTEMPTS: i32 = 5;
const JOB_BACKOFF_BASE_SECS: i64 = 5;
/// Lease length for a claimed job, in seconds. One hour, matching the
/// Task 10 claim hardening: a real model analysis runs far longer than a
/// minute, and an expired lease would let another worker double-claim a
/// live analysis.
const LEASE_SECS: i64 = 3600;
/// Idle poll interval.
const POLL_INTERVAL_MS: u64 = 60;
/// 第七条循环（Batch G 会话回复）的轮询间隔。LLM 回复以秒计，1s 足够
/// （与主循环 60ms 的「事件驱动」节奏不同：这里慢轮询是对的）。
const CONVERSATION_REPLY_POLL_MS: u64 = 1000;
/// 第八条循环（DK-B 访谈编排）的轮询间隔，同上：LLM 调用以秒计。
const DISCOVERY_ORCHESTRATOR_POLL_MS: u64 = 1000;
/// 第九条循环（HCI-01 Goal-chat 团队回复执行）的轮询间隔。LLM 调用以秒计，
/// 1.5s 慢轮询与既有计费型循环节奏一致；领取批量恒为 1（R-01/T3 收口：
/// permit 先于 claim——批量领取会使超出信号量额度的租约空转等待）。
const GOAL_CHAT_POLL: std::time::Duration = std::time::Duration::from_millis(1500);
/// T0-5（P0-7）：单循环在途任务上限（执行循环与认知刷新循环各自独立计数）。
/// 此前无上限——批内 spawn 与共享的 5 连接池互相挤压（DEV-TASK-168 设计 §2.3）。
const GOAL_CHAT_MAX_CONCURRENCY: usize = 3;
/// Default on-disk policy — the red-line single source of truth
/// (global constraint: `policies/ai-pm-ai-lead-v2.yaml`). Relative to the
/// working directory the worker is started from (repo root in dev).
const DEFAULT_POLICY_FILE: &str = "policies/ai-pm-ai-lead-v2.yaml";

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let database_url = std::env::var("DATABASE_URL").expect("DATABASE_URL must be set");
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(5)
        .connect(&database_url)
        .await
        .expect("database pool");

    let metrics = Arc::new(metrics::WorkerMetrics::new());
    let metrics_addr =
        std::env::var("AI_PM_WORKER_METRICS_ADDR").unwrap_or_else(|_| "127.0.0.1:9465".to_string());
    {
        let metrics = metrics.clone();
        tokio::spawn(async move {
            if let Err(error) = metrics::serve(&metrics_addr, metrics).await {
                tracing::error!(%error, "worker metrics listener stopped");
            }
        });
    }

    // CUT 分发循环：已确认 CUT 逐服务 reserve → submit（KB / PC / ProjC）。
    // 配置缺失的服务自动跳过；失败保留幂等恢复点并下轮重试。
    let cut_pool = pool.clone();
    let cut_dispatch_config = pm_infrastructure::cut_dispatch::CutDispatchConfig::from_env();
    if cut_dispatch_config.is_empty() {
        tracing::info!(
            "CUT dispatch disabled: no cognition service configured (AI_PM_CUT_*_BASE_URL / AI_PM_*_READ_BASE_URL)"
        );
    } else {
        tracing::info!(
            services = ?cut_dispatch_config.enabled_services(),
            "CUT dispatch loop started"
        );
        tokio::spawn(async move {
            loop {
                match pm_infrastructure::cut_dispatch::dispatch_pending_cuts(
                    &cut_pool,
                    &cut_dispatch_config,
                )
                .await
                {
                    Ok(0) => {}
                    Ok(processed) => {
                        tracing::info!(processed, "CUT dispatch round")
                    }
                    Err(error) => {
                        tracing::warn!(%error, "CUT dispatch round failed")
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            }
        });
    }

    let policy_path =
        std::env::var("AI_PM_POLICY_FILE").unwrap_or_else(|_| DEFAULT_POLICY_FILE.to_string());
    let policy_yaml = std::fs::read_to_string(&policy_path).unwrap_or_else(|e| {
        panic!("policy file `{policy_path}` unreadable: {e}; set AI_PM_POLICY_FILE or start from the repo root")
    });
    let policy = Arc::new(
        PolicyEngine::from_yaml(&policy_yaml)
            .expect("policy yaml must parse (it is the same file the tests pin)"),
    );
    let executor = Arc::new(PgCommandExecutor::new(pool.clone(), policy.clone()));
    // Task 17: the analysis model is chosen per job behind the same
    // `Arc<dyn AnalysisModel>` port. `AI_PM_ANALYSIS_MODEL=auto` (default)
    // resolves the project/tenant LLM provider and — when nothing resolves
    // or resolution fails — falls back to the deterministic fake with a
    // loud structured warning; `fake` pins the fixtures for development.
    let model: Arc<dyn AnalysisModel> = Arc::new(
        pm_ai::analysis_model::RoutedAnalysisModel::from_env(pool.clone()),
    );
    let orchestrator = Orchestrator {
        pool: pool.clone(),
        model,
        policy,
        executor,
    };

    let worker_id = format!("ai-pm-worker-{}", uuid::Uuid::new_v4());
    tracing::info!(service = "ai-pm-worker", %worker_id, "started");

    // 第二条循环：冷启动 `repo_import` job，与 `ai_analysis` 互不阻塞。
    let repo_pool = pool.clone();
    let repo_worker_id = worker_id.clone();
    let repo_metrics = metrics.clone();
    tokio::spawn(async move {
        loop {
            match job_queue::claim(&repo_pool, "repo_import", &repo_worker_id, LEASE_SECS).await {
                Some(job) => {
                    repo_metrics.repo_import_jobs_claimed();
                    handle_repo_job(&repo_pool, &job).await
                }
                None => {
                    tokio::time::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS)).await
                }
            }
        }
    });

    // 第三条循环：outbox 事件分发（spec §20）。**统一 Handler 装配**
    // （T-061 §6.2.1）：本 worker 与 `pm-worker` 共享同一张 outbox 表，注册
    // 集合必须一致——否则零 Handler 实例会把可处理事件误判为死信。
    // 装配集合：TaskReady → 创建 queued Run；DeliverySubmitted → D5 拍①；
    // RunCompleted → 记审计 + 生成执行完成通知（记录型）。
    // 其余未注册事件明确死信、可 replay，绝不假装消费。
    let outbox_pool = pool.clone();
    let outbox_worker_id = worker_id.clone();
    tokio::spawn(async move {
        let worker = register_all_handlers(
            OutboxWorker::new(outbox_pool.clone(), outbox_worker_id),
            &outbox_pool,
        );
        // 目录一致性校验：不一致即 panic（fail fast）。
        worker.assert_catalog_consistent();
        worker.run().await
    });

    // 第四条循环：Run 执行派发（SEM 自研执行通道）+ Platform 子步。本机执行
    // 路径（本机执行器 spawn/监控/终止）已下线：Run 的执行提交改走
    // `pm_application::sem_execution::SemExecutionPort`。派发 fail-closed：
    // `SEM_BASE_URL` / `SEM_PLATFORM_SIGNING_KEY_B64` / `SEM_PEER_KEY_B64` /
    // `SEM_PEER_KEY_ID` 任一缺失 → port 为 None → 派发步直接跳过（业务侧
    // 取消/收尾子步不受影响）。PLATFORM-001 0.3 迁移（DEV-TASK-154 WP-A）后，
    // 载荷装配配置（`SEM_DISPATCH_HARNESS_TEAM_ID` / `SEM_DISPATCH_MCP_*`；
    // 可选 `SEM_DISPATCH_HARNESS_PROFILE` / `SEM_DISPATCH_CREDENTIAL_KEY_ID`）
    // 任一缺失或非法 → 同款 fail-closed：派发步禁用（凭据链缺席时不发
    // legacy 形态，也不发无凭据 bootstrap 派发）。
    let dispatch_pool = pool.clone();
    let dispatch_metrics = metrics.clone();
    tokio::spawn(async move {
        let mut stats_ticks = 0u32;
        let cfg = pm_application::run_dispatch::RunDispatchConfig::from_env();
        let payload_config = match pm_application::run_dispatch::SemDispatchPayloadConfig::from_env(
        ) {
            Ok(config) => Some(config),
            Err(reason) => {
                tracing::warn!(
                    %reason,
                    "SEM dispatch payload config unavailable; run dispatch disabled (fail-closed)"
                );
                None
            }
        };
        let sem_port: Option<Arc<dyn pm_application::sem_execution::SemExecutionPort>> = {
            let base_url = std::env::var("SEM_BASE_URL").ok();
            let signing_key = std::env::var("SEM_PLATFORM_SIGNING_KEY_B64").ok();
            let platform_key_id = std::env::var("SEM_PLATFORM_KEY_ID")
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| "ai-pm-key-v1".to_string());
            let peer_key = std::env::var("SEM_PEER_KEY_B64").ok();
            let peer_key_id = std::env::var("SEM_PEER_KEY_ID").ok();
            match (base_url, signing_key, peer_key, peer_key_id) {
                (Some(base_url), Some(signing_key), Some(peer_key), Some(peer_key_id)) => {
                    // 内网明文 HTTP 显式声明（TransportSecurity::InternalHttpAllowed）：
                    // worker 与 SEM 同内网平面部署；生产跨网段应换 with_https_keys。
                    match pm_infrastructure::sem_sdk_adapter::SemSdkAdapter::with_internal_http_keys(
                        &base_url,
                        &platform_key_id,
                        &signing_key,
                        &peer_key_id,
                        &peer_key,
                    ) {
                        Ok(adapter) => {
                            tracing::info!(%base_url, "SEM dispatch channel configured");
                            Some(Arc::new(adapter))
                        }
                        Err(error) => {
                            tracing::error!(
                                %error,
                                "SEM adapter construction failed; run dispatch disabled"
                            );
                            None
                        }
                    }
                }
                _ => {
                    tracing::warn!(
                        "SEM dispatch not configured (SEM_BASE_URL / SEM_PLATFORM_SIGNING_KEY_B64 / SEM_PEER_KEY_B64 / SEM_PEER_KEY_ID); run dispatch disabled (fail-closed)"
                    );
                    None
                }
            }
        };
        // PA08-04: reclamation staging is metadata-only and always safe to run.
        // The physical-deletion execution was removed with the local executor
        // path; only candidate staging and the ledger remain.
        let reclamation_retention_days =
            std::env::var("AI_PM_WORKSPACE_RECLAMATION_RETENTION_DAYS")
                .ok()
                .and_then(|value| value.parse::<i32>().ok())
                .filter(|days| *days >= 0)
                .unwrap_or(pm_application::workspace_reclamation::DEFAULT_RETENTION_DAYS);
        tracing::info!(
            retention_days = reclamation_retention_days,
            sem_dispatch = sem_port.is_some(),
            payload_config = payload_config.is_some(),
            "run dispatch loop started (SEM channel; staging only)"
        );
        loop {
            if let Some(port) = sem_port.as_ref() {
                if let Some(payload) = payload_config.as_ref() {
                    dispatch_metrics.run_dispatch_claim_attempt();
                    match pm_application::run_dispatch::dispatch_round(
                        &dispatch_pool,
                        port.as_ref(),
                        &cfg,
                        payload,
                    )
                    .await
                    {
                        Ok(0) => {}
                        Ok(submitted) => {
                            tracing::info!(submitted, "SEM dispatch round")
                        }
                        Err(e) => {
                            dispatch_metrics.run_dispatch_error();
                            tracing::warn!(error = %e, "SEM dispatch round failed; backing off");
                        }
                    }
                }
                match pm_application::run_dispatch::sync_round(&dispatch_pool, port.as_ref()).await
                {
                    Ok(0) => {}
                    Ok(progressed) => {
                        tracing::info!(progressed, "SEM execution sync round")
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "SEM sync round failed");
                    }
                }
                match pm_application::run_dispatch::release_terminal_round(
                    &dispatch_pool,
                    port.as_ref(),
                )
                .await
                {
                    Ok(0) => {}
                    Ok(released) => {
                        tracing::info!(released, "SEM terminal release sweep")
                    }
                    Err(e) => {
                        tracing::warn!(error = %e, "SEM terminal release sweep failed");
                    }
                }
            }
            // ACP 通信面（0046 / 设计稿 V1.1 §5.3）：人工等待超时判定（§8.2，
            // Platform 持久化 deadline 后不重算；超时 ≠ 同意，链保持开放）。
            match pm_application::interaction::interaction_timeout_sweep(&dispatch_pool).await {
                Ok(0) => {}
                Ok(n) => tracing::info!(timed_out = n, "interaction timeout sweep"),
                Err(e) => tracing::warn!(error = %e, "interaction timeout sweep failed"),
            }
            // F-5（审计 2026-11-07）：通信面可观测——每 ~30s 一次聚合日志
            //（字段名即未来 Prometheus 指标名；仓内零 metrics 基建，house
            // style = 聚合函数 + 结构化日志）。
            stats_ticks += 1;
            if stats_ticks >= 500 {
                stats_ticks = 0;
                match pm_application::comm_overview::load_comm_overview(&dispatch_pool).await {
                    Ok(o) => {
                        tracing::info!(
                            interaction_shielded_runs = o.interaction_shielded_runs,
                            interaction_unconsumed_total = o.interaction_unconsumed_total,
                            interaction_open_chains = o.interaction_open_chains,
                            worker_command_pending_total = o.worker_command_pending_total,
                            worker_command_pending_age_seconds =
                                o.worker_command_pending_age_seconds,
                            "comm_overview"
                        );
                        if o.worker_command_pending_age_seconds > 600 {
                            tracing::warn!(
                                age = o.worker_command_pending_age_seconds,
                                "worker command pending age exceeded 600s"
                            );
                        }
                    }
                    Err(e) => tracing::warn!(error = %e, "comm_overview failed"),
                }

                match pm_application::workspace_reclamation::stage_candidates(
                    &dispatch_pool,
                    reclamation_retention_days,
                )
                .await
                {
                    Ok(staged) if staged > 0 => {
                        tracing::info!(staged, "workspace reclamation candidates staged");
                    }
                    Ok(_) => {}
                    Err(error) => tracing::warn!(
                        error = %error,
                        "workspace reclamation candidate discovery failed"
                    ),
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS)).await;
        }
    });

    // 第五条循环：D5 review 领取拍（确定性校验管线 → findings/verdict → 推进任务）。
    // 与失败判定作业并列，共享事务模板但不共享错误处理（§6.2）。
    let review_pool = pool.clone();
    tokio::spawn(async move {
        let outbox: Arc<dyn pm_application::outbox::OutboxAppend> =
            Arc::new(pm_application::outbox::PgOutboxAppend);
        pm_application::review::run_review_loop(review_pool, outbox).await
    });

    // 第六条循环：D5 失败判定作业（B4-A~D）。扫描谓词强制 run_kind='delivery'，
    // 对 review run 零写入路径（§6.2 结构性隔离）。
    let judge_pool = pool.clone();
    tokio::spawn(async move {
        loop {
            let report = pm_application::review::judge_failures_once(&judge_pool).await;
            if report.judged > 0 {
                tracing::info!(
                    judged = report.judged,
                    retries = report.retries,
                    task_failures = report.task_failures,
                    "failure judge step"
                );
            }
            tokio::time::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS)).await;
        }
    });

    // 第七条循环：assistant 会话回复（Batch G，D-4 会话存储的生产者侧）。
    // `AI_PM_CONVERSATION_REPLY=off|on`（默认 off，与 AI_PM_RUN_DISPATCH 的
    // 谨慎传统对齐：新的计费型生产者不得在升级后静默启动）。扫描/防重入/
    // 三级 provider 解析/落账细节都在 `pm_ai::conversation_reply`。
    let conversation_pool = pool.clone();
    tokio::spawn(async move {
        let mode = pm_ai::conversation_reply::ConversationReplyMode::from_env();
        tracing::info!(
            ?mode,
            "conversation reply loop (AI_PM_CONVERSATION_REPLY=off|on, default off)"
        );
        if !mode.enabled() {
            return;
        }
        let mut worker = pm_ai::conversation_reply::ConversationReplyWorker::new(conversation_pool);
        loop {
            match worker.reply_round().await {
                Ok(report) if report.has_activity() => {
                    tracing::info!(
                        replied = report.replied,
                        failed = report.failed,
                        skipped_no_provider = report.skipped_no_provider,
                        "conversation reply round"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "conversation reply round failed; backing off")
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(CONVERSATION_REPLY_POLL_MS)).await;
        }
    });

    // 第八条循环：访谈编排（DK-B）。开关 off 时 spawn 立即返回。
    spawn_discovery_orchestrator(pool.clone());

    // 第九条循环：HCI-01 Goal-chat 团队回复执行（S3）。开关
    // `AI_PM_GOAL_CHAT_EXECUTION=off|on`（默认 off——计费型生产者谨慎传统；
    // 实现准备设计 V0.2 §5.5）。claim/fencing/manifest/finalize 全部在
    // `pm_application::goal_chat::{execution, orchestration}`；此处只做装配：
    // OwnerScope → 模型解析（Project 四级 / Product 租户级）+ pm-ai 端口适配。
    let goal_chat_pool = pool.clone();
    tokio::spawn(async move {
        let mode = pm_application::goal_chat::orchestration::GoalChatExecutionMode::from_env();
        tracing::info!(
            enabled = mode.enabled(),
            "goal-chat execution loop (AI_PM_GOAL_CHAT_EXECUTION=off|on, default off)"
        );
        if !mode.enabled() {
            return;
        }
        // T0-5（P0-7）：并发上限——此前无上限，每批 8 个 spawn 与全 worker 共享的
        // 5 连接池互相挤压；执行与刷新两循环各限 3 个在途任务。
        let goal_chat_sem =
            std::sync::Arc::new(tokio::sync::Semaphore::new(GOAL_CHAT_MAX_CONCURRENCY));
        loop {
            // T0T1 评审 R-01 收口：permit 先于 claim——信号量满时阻塞在
            // acquire（不领新租约），杜绝「已领取但排队等 permit」期间租约
            // 空窗（无心跳续租 → 过期重领双耗预算）。逐条领取。
            let mut permit = Some(
                goal_chat_sem
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("goal-chat semaphore closed"),
            );
            match pm_application::goal_chat::execution::claim_next(
                &goal_chat_pool,
                "ai-pm-worker:goal-chat",
                1,
            )
            .await
            {
                Ok(batch) if batch.is_empty() => {
                    drop(permit.take());
                    tokio::time::sleep(GOAL_CHAT_POLL).await;
                }
                Ok(batch) => {
                    for claimed in batch {
                        let exec_pool = goal_chat_pool.clone();
                        let permit = permit.take();
                        tokio::spawn(async move {
                            process_goal_chat_execution(exec_pool, claimed).await;
                            drop(permit);
                        });
                    }
                }
                Err(e) => {
                    drop(permit.take());
                    tracing::warn!(error = %e, "goal-chat claim failed; backing off");
                    tokio::time::sleep(GOAL_CHAT_POLL).await;
                }
            }
        }
    });

    // 第十条循环：HCI-01 Goal-chat 工作认知刷新（DEV-TASK-119）。开关
    // `AI_PM_GOAL_CHAT_COGNITION_REFRESH=off|on`（默认 off；与聊天执行开关相互
    // 独立）。claim/fencing/比较/CAS 写回全部在
    // `pm_application::goal_chat::refresh`；此处只做装配（模型端口同第九条循环）。
    let refresh_pool = pool.clone();
    tokio::spawn(async move {
        let mode = pm_application::goal_chat::refresh::CognitionRefreshMode::from_env();
        tracing::info!(
            enabled = mode.enabled(),
            "goal-chat cognition refresh loop (AI_PM_GOAL_CHAT_COGNITION_REFRESH=off|on, default off)"
        );
        if !mode.enabled() {
            return;
        }
        let refresh_sem =
            std::sync::Arc::new(tokio::sync::Semaphore::new(GOAL_CHAT_MAX_CONCURRENCY));
        loop {
            // R-01 收口（同执行循环）：permit 先于 claim。
            let mut permit = Some(
                refresh_sem
                    .clone()
                    .acquire_owned()
                    .await
                    .expect("goal-chat refresh semaphore closed"),
            );
            match pm_application::goal_chat::refresh::claim_next_cognition_refresh(
                &refresh_pool,
                "ai-pm-worker:goal-chat-cognition-refresh",
                1,
            )
            .await
            {
                Ok(batch) if batch.is_empty() => {
                    drop(permit.take());
                    tokio::time::sleep(GOAL_CHAT_POLL).await;
                }
                Ok(batch) => {
                    for claimed in batch {
                        let refresh_job_pool = refresh_pool.clone();
                        let permit = permit.take();
                        tokio::spawn(async move {
                            process_goal_chat_cognition_refresh(refresh_job_pool, claimed).await;
                            drop(permit);
                        });
                    }
                }
                Err(e) => {
                    drop(permit.take());
                    tracing::warn!(error = %e, "goal-chat cognition refresh claim failed; backing off");
                    tokio::time::sleep(GOAL_CHAT_POLL).await;
                }
            }
        }
    });

    loop {
        match job_queue::claim(&pool, "ai_analysis", &worker_id, LEASE_SECS).await {
            Some(job) => {
                metrics.ai_analysis_jobs_claimed();
                handle_job(&orchestrator, &job).await
            }
            None => tokio::time::sleep(std::time::Duration::from_millis(POLL_INTERVAL_MS)).await,
        }
    }
}

/// 第八条循环：访谈编排（DK-B / D-DK-9）。
///
/// 与第七循环同款形态：本函数只管 spawn + 节奏，扫描谓词/提示词预算/
/// 输出校验/三条件/降级纪律都在 `pm_ai::discovery_orchestrator`。
/// 开关 `AI_PM_DISCOVERY_ORCHESTRATOR=off|on`，**默认 off**——新的计费型
/// 生产者不得在升级后静默启动。
fn spawn_discovery_orchestrator(pool: PgPool) {
    tokio::spawn(async move {
        let mode = pm_ai::discovery_orchestrator::DiscoveryOrchestratorMode::from_env();
        tracing::info!(
            ?mode,
            "discovery orchestrator loop (AI_PM_DISCOVERY_ORCHESTRATOR=off|on, default off)"
        );
        if !mode.enabled() {
            return;
        }
        // DK-C 注入：S1~S5 逐会话只读投影（读侧 fail-open，投影故障 WARN 后
        // S6-only 继续，不阻塞轮次）。
        let mut worker =
            pm_ai::discovery_orchestrator::DiscoveryOrchestratorWorker::new(pool.clone())
                .with_context_builder(std::sync::Arc::new(pm_ai::PgInterviewContextBuilder::new(
                    pool.clone(),
                )));
        // DK-F（G-1）：生产写回接线。DK-D 只落了端口与骨架（`NoWriteBack`
        // 默认、模型仅测试 Fake），其验收记录 §十一「生产注入」把「真 provider
        // 适配 + KnowledgeRoot 配置 + CapabilityProjection 真投影」派给本批。
        //
        // 边界不变：写回钩子只写「草案」（止步 pending_confirmation）与 draft
        // 任务批；AI 无确认权（R3）。知识 Git 根由 `AI_PM_KNOWLEDGE_ROOT` 决定
        // （默认 `<cwd>/../ai-pm-knowledge`）——需求修订的 Markdown 绑定点就在
        // 那里，容器里必须可写。
        let write_back = pm_ai::discovery_writeback::DiscoveryWriteBack {
            pool: pool.clone(),
            model: std::sync::Arc::new(pm_ai::LlmWriteBackModel::new(pool.clone())),
            capability: std::sync::Arc::new(pm_ai::PgCapabilityProjection::new(pool.clone())),
            knowledge: pm_application::knowledge::KnowledgeRoot::from_env(),
            mode: pm_ai::discovery_writeback::WriteBackMode::from_env(),
        };
        tracing::info!(
            knowledge_root = %pm_application::knowledge::KnowledgeRoot::from_env().path().display(),
            "discovery write-back wired (draft-only: AI stops at pending_confirmation)",
        );
        worker = worker.with_write_back(std::sync::Arc::new(write_back));
        loop {
            match worker.orchestrate_round().await {
                Ok(report) if report.has_activity() => {
                    tracing::info!(
                        processed = report.processed,
                        applied = report.applied,
                        findings_added = report.findings_added,
                        questions_added = report.questions_added,
                        answers_consumed = report.answers_consumed,
                        to_review_required = report.to_review_required,
                        to_needs_user_input = report.to_needs_user_input,
                        skipped_no_provider = report.skipped_no_provider,
                        invalid_rounds = report.invalid_rounds,
                        stale_rounds = report.stale_rounds,
                        failed = report.failed,
                        overreach_total = report.overreach_total,
                        "discovery orchestration round"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "discovery orchestration round failed; backing off")
                }
            }
            // DK-F：写回扫描面（真栈联调补的触发面）。编排轮次只在
            // `IN_PROGRESS`/`NEEDS_USER_INPUT` 上跑，而起草的输入是人工已
            // CONFIRMED 的 finding——两者之间隔着「人工裁决」这一步，所以
            // 轮次内的写回调用永远看不到可起草的输入。扫描面独立于编排谓词：
            // 扫 `REVIEW_REQUIRED` + 已有 CONFIRMED finding 的会话。
            match worker.sweep_write_back().await {
                Ok(report) if report.drafts_submitted > 0 || report.task_batches_generated > 0 => {
                    tracing::info!(
                        drafts_submitted = report.drafts_submitted,
                        task_batches_generated = report.task_batches_generated,
                        "discovery write-back sweep"
                    );
                }
                Ok(_) => {}
                Err(e) => {
                    tracing::warn!(error = %e, "discovery write-back sweep failed; backing off")
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(
                DISCOVERY_ORCHESTRATOR_POLL_MS,
            ))
            .await;
        }
    });
}

async fn handle_repo_job(pool: &PgPool, job: &ClaimedJob) {
    let import_id = match import_id_for_event(pool, job.event_id).await {
        Ok(Some(import_id)) => import_id,
        other => {
            tracing::error!(job_id = %job.job_id, ?other, "repo import job has no import id");
            let _ = job_queue::fail(
                pool,
                job.job_id,
                "repo import job has no import id",
                MAX_JOB_ATTEMPTS,
                JOB_BACKOFF_BASE_SECS,
            )
            .await;
            return;
        }
    };
    // Phase 3B：四级 Role 链（role_key='general'）；解析失败 = 显式
    // Configuration Error，job 直接失败（不回退 Fake，DEC-LLM-004 兑现）。
    let (model, model_name) =
        match pm_ai::repo_model::model_from_llm_provider(pool, job.project_id).await {
            Ok(pair) => pair,
            Err(err) => {
                tracing::error!(
                    job_id = %job.job_id,
                    error = %err,
                    "repo import model resolution failed (explicit configuration error)"
                );
                // 导入行必须同步落 failed——否则它永远停在 analyzing，
                // 客户端只能看到「分析中」而无从得知配置坏了（2026-11-14）。
                pm_application::project_import::fail_import(
                    pool,
                    import_id,
                    "model_configuration",
                    &format!("model resolution failed: {err}"),
                )
                .await;
                let _ = job_queue::fail(
                    pool,
                    job.job_id,
                    &format!("model_configuration: {err}"),
                    MAX_JOB_ATTEMPTS,
                    JOB_BACKOFF_BASE_SECS,
                )
                .await;
                return;
            }
        };
    if let Err(e) = sqlx::query("UPDATE integration.repo_import SET model_name = $2 WHERE id = $1")
        .bind(import_id)
        .bind(&model_name)
        .execute(pool)
        .await
    {
        tracing::error!(job_id = %job.job_id, error = %e, "model_name write failed");
    }
    match run_import_job(pool, model.as_ref(), import_id).await {
        Ok(()) => {
            if let Err(e) = job_queue::complete(pool, job.job_id).await {
                tracing::error!(job_id = %job.job_id, error = %e, "job complete failed");
            }
        }
        Err(e) => {
            tracing::warn!(job_id = %job.job_id, error = %e, "repo import job failed, backing off");
            let reason = e.to_string();
            if let Err(e) = job_queue::fail(
                pool,
                job.job_id,
                &reason,
                MAX_JOB_ATTEMPTS,
                JOB_BACKOFF_BASE_SECS,
            )
            .await
            {
                tracing::error!(job_id = %job.job_id, error = %e, "job fail failed");
            }
            // 重试耗尽（job 落 failed）→ 导入行同步落终态；否则它永远停在
            // queued/analyzing，客户端只能看到「分析中」（2026-11-14）。
            let job_status: Option<String> =
                sqlx::query_scalar("SELECT status FROM integration.job WHERE id = $1")
                    .bind(job.job_id)
                    .fetch_optional(pool)
                    .await
                    .ok()
                    .flatten();
            if job_status.as_deref() == Some("failed") {
                pm_application::project_import::fail_import(pool, import_id, "job_failed", &reason)
                    .await;
            }
        }
    }
}

/// One claimed job: `Completed` (including the idempotent already-done
/// redelivery path) completes the job; `RetryScheduled` means the
/// orchestrator already failed the job with backoff — touching it here
/// (a `complete`) would erase the scheduled retry; a `Model`/`Db` error
/// fails it with backoff so the queue retries.
async fn handle_job(orchestrator: &Orchestrator, job: &ClaimedJob) {
    match orchestrator.handle_ai_job(job).await {
        Ok(HandleOutcome::Completed) => {
            if let Err(e) = job_queue::complete(&orchestrator.pool, job.job_id).await {
                tracing::error!(job_id = %job.job_id, error = %e, "job complete failed");
            }
        }
        Ok(HandleOutcome::RetryScheduled) => {
            tracing::info!(
                job_id = %job.job_id,
                "retry already scheduled by the orchestrator; leaving the job queued"
            );
        }
        Err(e) => {
            tracing::warn!(job_id = %job.job_id, error = %e, "job failed, backing off");
            if let Err(e) = job_queue::fail(
                &orchestrator.pool,
                job.job_id,
                &e.to_string(),
                MAX_JOB_ATTEMPTS,
                JOB_BACKOFF_BASE_SECS,
            )
            .await
            {
                tracing::error!(job_id = %job.job_id, error = %e, "job fail failed");
            }
        }
    }
}

/// Goal-chat 执行的模型端口（装配层）：把编排层的 [`TeamReplyModel`] 契约
/// 适配到 pm-ai 的 chat-completions 端口（conversation_model::complete_raw，
/// 全仓唯一 chat-completions HTTP 端点；timeout 由解析到的 Provider 配置给定）。
struct GoalChatModelPort {
    endpoint: String,
    api_key: String,
    model: String,
}

#[async_trait::async_trait]
impl pm_application::goal_chat::orchestration::TeamReplyModel for GoalChatModelPort {
    async fn complete(
        &self,
        turns: Vec<pm_application::goal_chat::orchestration::ModelTurn>,
        timeout: std::time::Duration,
    ) -> Result<
        pm_application::goal_chat::orchestration::ModelCompletion,
        pm_application::goal_chat::orchestration::ModelFailure,
    > {
        use pm_ai::model::ModelError;
        use pm_application::goal_chat::orchestration::{ModelCompletion, ModelFailure};
        let chat_turns: Vec<pm_ai::conversation_model::ConversationTurn> = turns
            .into_iter()
            .map(|t| pm_ai::conversation_model::ConversationTurn::new(&t.role, t.content))
            .collect();
        let timeout_chrono =
            chrono::Duration::from_std(timeout).unwrap_or_else(|_| chrono::Duration::seconds(120));
        match pm_ai::conversation_model::complete_raw(
            &self.endpoint,
            &self.api_key,
            &self.model,
            timeout_chrono,
            &chat_turns,
            pm_ai::conversation_model::TEMPERATURE,
        )
        .await
        {
            Ok(completion) => Ok(ModelCompletion {
                content: completion.content,
                usage_prompt_tokens: completion.usage.as_ref().map(|u| u.prompt_tokens),
                usage_completion_tokens: completion.usage.as_ref().map(|u| u.completion_tokens),
            }),
            Err(ModelError::Timeout) => Err(ModelFailure::Timeout),
            Err(ModelError::Unavailable(reason)) => {
                // 明确 4xx = 确定性拒绝（重试无益）；其余传输失败按瞬时处理。
                if reason.contains("upstream returned HTTP 4") {
                    Err(ModelFailure::Definitive(reason))
                } else {
                    Err(ModelFailure::Transient(reason))
                }
            }
            Err(ModelError::BadOutput(reason)) => Err(ModelFailure::Definitive(reason)),
            Err(ModelError::Configuration(reason)) => Err(ModelFailure::Configuration(reason)),
        }
    }
}

/// 处理一个已领取的 Goal-chat Execution：OwnerScope → 模型解析（Project 走
/// 四级链；Product 走租户级链，不伪造 Project ID）→ 编排执行。解析失败按
/// DEC-LLM-004 终态失败（不静默降级，V0.2 §5.6）。
async fn process_goal_chat_execution(
    pool: PgPool,
    claimed: pm_application::goal_chat::execution::ClaimedExecution,
) {
    use pm_application::goal_chat::orchestration::{ModelMeta, GOAL_CHAT_ROLE_KEY};
    // DEV-TASK-187：上下文供给层运行时（HTTP 读端口 + congition 解析器注册表
    // + 预算配置；provider 缺配置 fail-closed 披露）。
    let ctx_runtime = pm_infrastructure::goal_chat_context_port::http_context_runtime();
    let scope: Option<(Option<uuid::Uuid>, Option<uuid::Uuid>)> = sqlx::query_as(
        "SELECT owner_project_id, owner_product_id \
         FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(claimed.tenant_id)
    .bind(claimed.goal_chat_id)
    .fetch_optional(&pool)
    .await
    .unwrap_or(None);
    let collaboration_mode = claimed.collaboration_mode.clone();
    let resolution = match scope {
        Some((Some(project_id), _)) => {
            pm_application::team_llm_catalog::resolve_model_for_role(
                &pool,
                project_id,
                GOAL_CHAT_ROLE_KEY,
            )
            .await
        }
        Some((None, Some(_))) => {
            pm_application::team_llm_catalog::resolve_model_for_role_tenant_scoped(
                &pool,
                claimed.tenant_id,
                GOAL_CHAT_ROLE_KEY,
            )
            .await
        }
        _ => {
            tracing::warn!(
                execution = %claimed.execution_id,
                "goal-chat execution has no owner scope; abandoning claim"
            );
            return;
        }
    };
    let resolved = match resolution {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, execution = %claimed.execution_id, "goal-chat model resolution failed; failing execution");
            let _ = pm_application::goal_chat::execution::fail_execution(
                &pool,
                claimed.tenant_id,
                claimed.goal_chat_id,
                claimed.execution_id,
                claimed.claim_generation,
                &claimed.lease_token,
                "model_configuration",
                Some(&e.to_string()),
                false,
                1,
            )
            .await;
            return;
        }
    };
    let port = GoalChatModelPort {
        endpoint: resolved.endpoint.clone(),
        api_key: resolved.api_key.clone(),
        model: resolved.model.clone(),
    };
    let meta = ModelMeta {
        provider_name: format!("provider:{}", resolved.provider_id),
        model_name: resolved.model.clone(),
        timeout: std::time::Duration::from_secs(
            u64::try_from(resolved.timeout_secs).unwrap_or(120),
        ),
    };
    if collaboration_mode == "member_team" {
        let ports: std::sync::Arc<dyn pm_application::goal_chat::orchestration::MemberTeamPorts> =
            std::sync::Arc::new(CatalogMemberTeamPorts {
                pool: pool.clone(),
                tenant_id: claimed.tenant_id,
                owner_project_id: scope.as_ref().and_then(|(p, _)| *p),
                owner_product_id: scope.as_ref().and_then(|(_, pr)| *pr),
            });
        match pm_application::goal_chat::orchestration::run_member_execution(
            &pool,
            &claimed,
            &meta,
            &port,
            ports,
            Some(&ctx_runtime),
        )
        .await
        {
            Ok(outcome) => {
                tracing::info!(?outcome, execution = %claimed.execution_id, "goal-chat member_team execution processed");
            }
            Err(e) => {
                tracing::warn!(error = %e, execution = %claimed.execution_id, "goal-chat member_team execution errored");
            }
        }
    } else {
        match pm_application::goal_chat::orchestration::run_execution_with_context(
            &pool,
            &claimed,
            &meta,
            &port,
            Some(&ctx_runtime),
        )
        .await
        {
            Ok(outcome) => {
                tracing::info!(?outcome, execution = %claimed.execution_id, "goal-chat execution processed");
            }
            Err(e) => {
                tracing::warn!(error = %e, execution = %claimed.execution_id, "goal-chat execution errored");
            }
        }
    }
}

/// T3：成员协作端口——按成员 role_key 走与 Team Lead 相同的 OwnerScope
/// 严格解析链（Project override → Team role policy → Team general；
/// DEC-LLM-004 失败即 `ModelFailure::Configuration`，不静默降级）。
struct CatalogMemberTeamPorts {
    pool: PgPool,
    tenant_id: uuid::Uuid,
    owner_project_id: Option<uuid::Uuid>,
    owner_product_id: Option<uuid::Uuid>,
}

#[async_trait::async_trait]
impl pm_application::goal_chat::orchestration::MemberTeamPorts for CatalogMemberTeamPorts {
    async fn resolve(
        &self,
        role_key: &str,
    ) -> Result<
        (
            std::sync::Arc<dyn pm_application::goal_chat::orchestration::TeamReplyModel>,
            pm_application::goal_chat::orchestration::ModelMeta,
        ),
        pm_application::goal_chat::orchestration::ModelFailure,
    > {
        use pm_application::goal_chat::orchestration::ModelFailure;
        let resolution = match (self.owner_project_id, self.owner_product_id) {
            (Some(project_id), _) => {
                pm_application::team_llm_catalog::resolve_model_for_role(
                    &self.pool, project_id, role_key,
                )
                .await
            }
            (None, Some(_)) => {
                pm_application::team_llm_catalog::resolve_model_for_role_tenant_scoped(
                    &self.pool,
                    self.tenant_id,
                    role_key,
                )
                .await
            }
            _ => return Err(ModelFailure::Configuration("owner scope missing".into())),
        };
        match resolution {
            Ok(r) => Ok((
                std::sync::Arc::new(GoalChatModelPort {
                    endpoint: r.endpoint.clone(),
                    api_key: r.api_key.clone(),
                    model: r.model.clone(),
                }),
                pm_application::goal_chat::orchestration::ModelMeta {
                    provider_name: format!("provider:{}", r.provider_id),
                    model_name: r.model.clone(),
                    timeout: std::time::Duration::from_secs(
                        u64::try_from(r.timeout_secs).unwrap_or(120),
                    ),
                },
            )),
            Err(e) => Err(ModelFailure::Configuration(e.to_string())),
        }
    }
}

/// 处理一个已领取的工作认知刷新：OwnerScope → 模型解析（与聊天执行同链，
/// role 复用 `goal_chat_team_lead`；DEC-LLM-004 失败即终态 failed，不静默降级）
/// → 刷新执行（比较/CAS 写回/记录终态均在 refresh 模块）。
async fn process_goal_chat_cognition_refresh(
    pool: PgPool,
    claimed: pm_application::goal_chat::refresh::ClaimedCognitionRefresh,
) {
    use pm_application::goal_chat::orchestration::{ModelMeta, GOAL_CHAT_ROLE_KEY};
    use pm_application::goal_chat::refresh::run_cognition_refresh;
    // OwnerScope 解析（独立复核 R1）：查询失败/记录缺失/双空 scope 三类都经
    // `resolve_refresh_owner_scope_or_fail` 进入可追踪终态（owner_scope_query_failed /
    // owner_scope_missing），不再 `unwrap_or(None)` 伪装成"无 scope"静默放弃
    // ——否则 running 单将反复重领、永不收敛。None = 已终态化，立即停止。
    let Some(scope) =
        pm_application::goal_chat::refresh::resolve_refresh_owner_scope_or_fail(&pool, &claimed)
            .await
    else {
        return;
    };
    let resolution = if let Some(project_id) = scope.0 {
        pm_application::team_llm_catalog::resolve_model_for_role(
            &pool,
            project_id,
            GOAL_CHAT_ROLE_KEY,
        )
        .await
    } else {
        pm_application::team_llm_catalog::resolve_model_for_role_tenant_scoped(
            &pool,
            claimed.tenant_id,
            GOAL_CHAT_ROLE_KEY,
        )
        .await
    };
    let resolved = match resolution {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, refresh = %claimed.refresh_id, "goal-chat cognition refresh model resolution failed");
            let _ = pm_application::goal_chat::refresh::fail_claimed_cognition_refresh(
                &pool,
                &claimed,
                "model_configuration",
            )
            .await;
            return;
        }
    };
    let port = GoalChatModelPort {
        endpoint: resolved.endpoint.clone(),
        api_key: resolved.api_key.clone(),
        model: resolved.model.clone(),
    };
    let meta = ModelMeta {
        provider_name: format!("provider:{}", resolved.provider_id),
        model_name: resolved.model.clone(),
        timeout: std::time::Duration::from_secs(
            u64::try_from(resolved.timeout_secs).unwrap_or(120),
        ),
    };
    // DEV-TASK-187：刷新路径的解析器注册表同样接通 congition 读端口
    //（provider 缺配置 → 显式 unavailable，fail-closed）。
    let registry = pm_application::goal_chat::domain_object::ResolverRegistry::with_port(
        pm_infrastructure::goal_chat_context_port::http_cognition_port(),
    );
    match run_cognition_refresh(&pool, &claimed, &meta, &port, &registry).await {
        Ok(outcome) => {
            tracing::info!(?outcome, refresh = %claimed.refresh_id, "goal-chat cognition refresh processed");
        }
        Err(e) => {
            tracing::warn!(error = %e, refresh = %claimed.refresh_id, "goal-chat cognition refresh errored");
        }
    }
}
