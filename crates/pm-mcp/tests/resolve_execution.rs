//! `pm_resolve_execution` tests (DEV-TASK-157 / D28-1): the bootstrap
//! reference resolution closing the self-development chain.
//!
//! Branches:
//! 1. visible (explicit project member — the device-credential grant shape)
//!    → the authorized `(project_id, task_id, run_id, attempt)` tuple plus
//!    `project_name` and the task's working instructions;
//! 2. invisible (run exists, caller has no grant on the owning project) →
//!    the SAME not-found body as an unknown id — no existence leak, the
//!    resolved `project_id` is never echoed;
//! 3. unknown id → the same not-found body shape.
//!
//! Plus the `team_credential` channel (③ TeamCredentialActor: own team
//! resolves, another team's project reads as the same not-found) and the
//! end-to-end `/mcp` loop (tools/list 26→27 → resolve → pm_get_task_context).

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::caller::{CallerContext, DeviceClaim, HumanActor, TeamCredentialActor};
use pm_domain::{FIXTURE_TEAM, SYSTEM_TENANT};
use pm_mcp::server::PmMcpServer;
use pm_mcp::tools::{resolve_execution, ResolveExecutionArgs, ToolError};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

/// 真人调用人（`api_key` = ExplicitGrant：仅显式 `project_member` 行——设备
/// 凭据通道的同一可见性口径）。
fn human_caller(principal_id: Uuid) -> CallerContext {
    CallerContext::new(
        HumanActor {
            principal_id,
            tenant_id: SYSTEM_TENANT,
            identity_id: None,
            client: Some("test".into()),
            auth_mode: "api_key".into(),
        },
        DeviceClaim::absent(),
    )
}

/// 通道③：团队凭据调用人（TeamCredentialActor——无任何个人主体）。
fn team_caller(tenant_id: Uuid, team_id: Uuid) -> CallerContext {
    CallerContext::team_credential(
        TeamCredentialActor {
            tenant_id,
            team_id,
            device_id: Uuid::new_v4(),
        },
        DeviceClaim::absent(),
    )
}

fn seed(code: &str) -> BootstrapRequest {
    BootstrapRequest {
        project_code: code.to_string(),
        project_name: format!("project {code}"),
        tenant_id: SYSTEM_TENANT,
        team_id: FIXTURE_TEAM,
    }
}

/// Minimal owned task + one queued run (attempt_no=3 so the attempt field is
/// distinguishable from a default); returns (task_id, run_id).
async fn seed_run(
    pool: &PgPool,
    project_id: Uuid,
    title: &str,
    description: Option<&str>,
) -> (Uuid, Uuid) {
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM core.project WHERE id = $1")
        .bind(project_id)
        .fetch_one(pool)
        .await
        .unwrap();
    let task_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task (project_id, owner_project_id, title, description, tenant_id) \
         VALUES ($1, $1, $2, $3, $4) RETURNING id",
    )
    .bind(project_id)
    .bind(title)
    .bind(description)
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let run_id: Uuid = sqlx::query_scalar(
        "INSERT INTO delivery.task_run (project_id, task_id, attempt_no, status, tenant_id) \
         VALUES ($1, $2, 3, 'queued', $3) RETURNING id",
    )
    .bind(project_id)
    .bind(task_id)
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    (task_id, run_id)
}

/// 分支 1（可见）：调用人是项目成员（显式成员行，设备凭据通道口径）→
/// 返回授权元组 + 项目名 + 任务工作上下文。
#[sqlx::test(migrations = "../../migrations")]
async fn visible_member_resolves_authorized_tuple(pool: PgPool) {
    let boot = bootstrap_project(&pool, seed("RESOLVE-1")).await.unwrap();
    let (task_id, run_id) = seed_run(
        &pool,
        boot.project_id,
        "switch login cache",
        Some("rewrite the token cache to write-through"),
    )
    .await;

    let value = resolve_execution(
        &pool,
        ResolveExecutionArgs {
            execution_id: run_id,
        },
        &human_caller(boot.human_id),
    )
    .await
    .unwrap();
    assert_eq!(value["project_id"], json!(boot.project_id));
    assert_eq!(value["task_id"], json!(task_id));
    assert_eq!(value["run_id"], json!(run_id));
    assert_eq!(value["attempt"], json!(3));
    assert_eq!(value["project_name"], json!("project RESOLVE-1"));
    assert_eq!(value["task"]["title"], json!("switch login cache"));
    assert_eq!(
        value["task"]["description"],
        json!("rewrite the token cache to write-through")
    );
}

/// 分支 2（不可见）：run 存在但调用人对所属项目不可见（另一项目的成员）
/// → 与未知 id **同一错误体**（分型不外泄，解析出的 project_id 不回显）。
#[sqlx::test(migrations = "../../migrations")]
async fn invisible_project_reads_as_identical_not_found(pool: PgPool) {
    let boot_a = bootstrap_project(&pool, seed("RESOLVE-2A")).await.unwrap();
    let boot_b = bootstrap_project(&pool, seed("RESOLVE-2B")).await.unwrap();
    let (_, run_id) = seed_run(
        &pool,
        boot_a.project_id,
        "a-owned work",
        Some("instructions"),
    )
    .await;

    let err = resolve_execution(
        &pool,
        ResolveExecutionArgs {
            execution_id: run_id,
        },
        &human_caller(boot_b.human_id),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::NotFound(_)), "got {err:?}");
    let rendered = err.to_string();
    assert_eq!(
        rendered,
        format!("not found: execution {run_id} not found (or not visible)")
    );
    assert!(
        !rendered.contains(&boot_a.project_id.to_string()),
        "resolved project id must never echo: {rendered}"
    );
}

/// 分支 3（不存在）：未知 execution_id → 同一错误体形状。
#[sqlx::test(migrations = "../../migrations")]
async fn unknown_execution_id_reads_identically(pool: PgPool) {
    let boot = bootstrap_project(&pool, seed("RESOLVE-3")).await.unwrap();
    let ghost = Uuid::new_v4();
    let err = resolve_execution(
        &pool,
        ResolveExecutionArgs {
            execution_id: ghost,
        },
        &human_caller(boot.human_id),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::NotFound(_)), "got {err:?}");
    assert_eq!(
        err.to_string(),
        format!("not found: execution {ghost} not found (or not visible)")
    );
}

/// 通道③（team_credential）：所属团队项目可解析（D28-2）；同租户他团队的
/// 项目 → 同一 NotFound 语义（C-5 口径，不泄露存在性）。
#[sqlx::test(migrations = "../../migrations")]
async fn team_credential_channel_resolves_own_team_and_404_other_team(pool: PgPool) {
    let boot = bootstrap_project(&pool, seed("RESOLVE-4")).await.unwrap();
    let (task_id, run_id) = seed_run(
        &pool,
        boot.project_id,
        "own-team work",
        Some("own-team instructions"),
    )
    .await;

    let value = resolve_execution(
        &pool,
        ResolveExecutionArgs {
            execution_id: run_id,
        },
        &team_caller(SYSTEM_TENANT, FIXTURE_TEAM),
    )
    .await
    .unwrap();
    assert_eq!(value["project_id"], json!(boot.project_id));
    assert_eq!(value["task_id"], json!(task_id));
    assert_eq!(value["run_id"], json!(run_id));
    assert_eq!(value["task"]["description"], json!("own-team instructions"));

    // 同租户另一团队的项目 + 其 Run。
    let other_team: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'resolve-other-team') RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let customer_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, code, name, status) \
         VALUES ($1, 'RESOLVE-4B', 'RESOLVE-4B', 'active') RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .fetch_one(&pool)
    .await
    .unwrap();
    let other_project: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, customer_id, code, name, status, team_id) \
         VALUES ($1, $2, 'RESOLVE-4B', 'RESOLVE-4B', 'planning', $3) RETURNING id",
    )
    .bind(SYSTEM_TENANT)
    .bind(customer_id)
    .bind(other_team)
    .fetch_one(&pool)
    .await
    .unwrap();
    let (_, other_run) = seed_run(&pool, other_project, "other-team work", None).await;

    let err = resolve_execution(
        &pool,
        ResolveExecutionArgs {
            execution_id: other_run,
        },
        &team_caller(SYSTEM_TENANT, FIXTURE_TEAM),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::NotFound(_)), "got {err:?}");
    assert_eq!(
        err.to_string(),
        format!("not found: execution {other_run} not found (or not visible)")
    );
}

/// One `tools/call` over the in-process streamable HTTP transport.
async fn tool_call(
    client: &reqwest::Client,
    url: &str,
    id: i64,
    tool: &str,
    arguments: Value,
) -> Value {
    client
        .post(url)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// /mcp 端到端（真实 rmcp streamable HTTP 传输）：`tools/list` 含
/// `pm_resolve_execution`（additive 26→27，D28-2）；解析 → 授权元组 →
/// 接既有 `pm_get_task_context` 取全量上下文——自开发链闭环。
#[sqlx::test(migrations = "../../migrations")]
async fn mcp_resolve_then_task_context_closes_dispatch_loop(pool: PgPool) {
    let boot = bootstrap_project(&pool, seed("RESOLVE-E2E")).await.unwrap();
    let (task_id, run_id) =
        seed_run(&pool, boot.project_id, "e2e work", Some("e2e instructions")).await;

    // 模拟 pm-api 鉴权层注入（生产注入点：resolve_principal /
    // attach_device_claim）；api_key = 设备凭据同一 ExplicitGrant 口径。
    let service = PmMcpServer::streamable_http_service(pool.clone(), None);
    let caller_human = boot.human_id;
    let app = axum::Router::new()
        .nest_service("/mcp", service)
        .layer(axum::middleware::from_fn(
            move |mut req: axum::extract::Request, next: axum::middleware::Next| {
                let human = HumanActor {
                    principal_id: caller_human,
                    tenant_id: SYSTEM_TENANT,
                    identity_id: None,
                    client: Some("e2e".into()),
                    auth_mode: "api_key".into(),
                };
                req.extensions_mut().insert(human);
                req.extensions_mut().insert(DeviceClaim::absent());
                next.run(req)
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    // .no_proxy(): host proxy env residue must never route loopback MCP
    // traffic (same fix as the Task 17 adapter).
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://{addr}/mcp");

    // tools/list：清单 26→27（additive），新工具在列。
    let body: Value = client
        .post(&url)
        .header("Accept", "application/json, text/event-stream")
        .json(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(body.get("error").is_none(), "tools/list failed: {body}");
    let tools = body["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 27, "additive registration 26 -> 27 (D28-2)");
    assert!(
        tools
            .iter()
            .any(|t| t["name"] == json!("pm_resolve_execution")),
        "pm_resolve_execution must be listed"
    );

    // 解析：bootstrap_reference（= execution_id）→ 授权元组 + 工作指令。
    let body = tool_call(
        &client,
        &url,
        2,
        "pm_resolve_execution",
        json!({ "execution_id": run_id }),
    )
    .await;
    assert!(body.get("error").is_none(), "resolve failed: {body}");
    let resolved = &body["result"]["structuredContent"];
    assert_eq!(resolved["project_id"], json!(boot.project_id));
    assert_eq!(resolved["task_id"], json!(task_id));
    assert_eq!(resolved["run_id"], json!(run_id));
    assert_eq!(resolved["attempt"], json!(3));
    assert_eq!(resolved["task"]["title"], json!("e2e work"));

    // 闭环：用解析出的 (project_id, task_id) 调既有 pm_get_task_context。
    let body = tool_call(
        &client,
        &url,
        3,
        "pm_get_task_context",
        json!({
            "project_id": resolved["project_id"],
            "task_ref": resolved["task_id"].as_str().unwrap(),
        }),
    )
    .await;
    assert!(body.get("error").is_none(), "task context failed: {body}");
    assert_eq!(
        body["result"]["structuredContent"]["title"],
        json!("e2e work")
    );
}
