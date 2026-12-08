//! Artifact 生命周期与审批流程集成测试（V0-2 服务层 + artifact-service port）。
//!
//! 覆盖（AC-3 / AC-16 / 13 号 §4）：
//! - 全路径：draft → pending → published → stale；draft → rejected；
//! - 解释图不可请求发布（DV-13）；
//! - 哈希漂移 → 409（乐观并发）；
//! - 同槽位第二条 pending → 409；
//! - 终态重审 → 409；
//! - **接受图形不修改任何业务对象**（AC-16：只写 viz.* 与审计）；
//! - **服务通道契约（port mock 断言）**：
//!   - 审批通过 → 服务 publish **恰好一次**，且发生在 draft 创建之后；
//!   - reject / cancel 不触服务；
//!   - 端口未装配 → 写路径 fail-closed（ServiceNotConfigured）；
//!   - 服务失败 → 本地事务回滚（审批保持 pending、artifact 保持 draft）。
//!
//! （commit → setCurrent 的**线序**断言在服务消费者侧的契约测试：
//! `pm-infrastructure/tests/artifact_publisher.rs`，用 wiremock 假服务按
//! 请求到达顺序验证；本文件只测 port 调用语义。）

use std::sync::Mutex;

use sqlx::PgPool;
use uuid::Uuid;

use pm_application::actor::AuditActor;
use pm_application::visualization::artifact_service::{
    create_draft, decide_approval, get_artifact, mark_stale, request_approval, ArtifactPublisher,
    ArtifactServiceError, CreateDraftInput, ServiceArtifactRef, ServiceDraftRequest,
    ServicePublishRequest, ServiceSpecRequest, VizError,
};

/// actor 的 principal_id 必须真实存在——审计表对 principal 有 FK。
fn actor(principal_id: Uuid) -> AuditActor {
    AuditActor {
        principal_id,
        identity_id: None,
        client: None,
        auth_mode: Some("password".to_string()),
        claimed_device_id: None,
    }
}

/// ── port mock：记录调用序列，可注入发布失败 ──────────────────────────

#[derive(Default)]
struct MockPublisher {
    calls: Mutex<Vec<&'static str>>,
    fail_publish: bool,
}

impl MockPublisher {
    fn calls(&self) -> Vec<&'static str> {
        self.calls.lock().expect("mock calls lock").clone()
    }
}

#[async_trait::async_trait]
impl ArtifactPublisher for MockPublisher {
    async fn create_artifact_with_version(
        &self,
        _request: ServiceDraftRequest,
    ) -> Result<ServiceArtifactRef, ArtifactServiceError> {
        self.calls.lock().expect("mock calls lock").push("create");
        Ok(ServiceArtifactRef {
            service_artifact_id: Uuid::new_v4(),
            service_version_id: Uuid::new_v4(),
        })
    }

    async fn publish_version(
        &self,
        _request: ServicePublishRequest,
    ) -> Result<(), ArtifactServiceError> {
        self.calls.lock().expect("mock calls lock").push("publish");
        if self.fail_publish {
            Err(ArtifactServiceError::Transport("service down".to_string()))
        } else {
            Ok(())
        }
    }

    async fn fetch_spec(
        &self,
        _request: ServiceSpecRequest,
    ) -> Result<Option<serde_json::Value>, ArtifactServiceError> {
        Ok(None)
    }
}

async fn ensure_project(pool: &PgPool) -> (Uuid, Uuid) {
    let tenant = Uuid::new_v4();
    let project = Uuid::new_v4();
    let customer = Uuid::new_v4();
    let principal = Uuid::new_v4();
    sqlx::query("INSERT INTO core.tenant (id, provider, external_key, display_name) VALUES ($1, 'lmms', $2, '测试租户')")
        .bind(tenant)
        .bind(tenant.to_string())
        .execute(pool)
        .await
        .expect("insert tenant");
    // core.principal 无 tenant_id 列（租户映射在 principal_identity）
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name) VALUES ($1, 'human', '测试人')",
    )
    .bind(principal)
    .execute(pool)
    .await
    .expect("insert principal");
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) VALUES ($1, $2, 'owner')",
    )
    .bind(tenant)
    .bind(principal)
    .execute(pool)
    .await
    .expect("insert tenant member");
    sqlx::query("INSERT INTO core.customer (id, tenant_id, name) VALUES ($1, $2, '测试客户')")
        .bind(customer)
        .bind(tenant)
        .execute(pool)
        .await
        .expect("insert customer");
    sqlx::query("INSERT INTO core.project (id, tenant_id, customer_id, code, name, status, team_id) VALUES ($1, $2, $3, 'P1', '测试项目', 'active', '00000000-0000-0000-0000-000000007ea1')")
        .bind(project)
        .bind(tenant)
        .bind(customer)
        .execute(pool)
        .await
        .expect("insert project");
    sqlx::query("INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) VALUES ($1, $2, $3, 'owner')")
        .bind(tenant)
        .bind(project)
        .bind(principal)
        .execute(pool)
        .await
        .expect("insert member");
    (project, principal)
}

fn sample_spec() -> serde_json::Value {
    serde_json::json!({
        "spec_version": "1.0",
        "slot_key": "req-trace",
        "view": { "kind": "trace-graph" },
        "nodes": [],
        "edges": [],
        "meta": { "budget": "balanced" }
    })
}

fn draft_input<'a>(
    spec: &'a serde_json::Value,
    slot_key: &'a str,
    nature: &'a str,
    spec_hash: &'a str,
    source_hash: &'a str,
    provenance: &'a serde_json::Value,
) -> CreateDraftInput<'a> {
    CreateDraftInput {
        slot_key,
        nature,
        spec,
        spec_hash,
        source_hash,
        provenance,
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn full_lifecycle_draft_to_published_to_stale(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "spec-hash-1",
            "source-hash-1",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("创建 draft");

    assert_eq!(artifact.state, "draft");
    assert_eq!(artifact.version_no, 1);
    // 服务侧正身引用随 draft 落库
    assert!(artifact.service_artifact_id.is_some());
    assert!(artifact.service_version_id.is_some());
    assert_eq!(mock.calls(), vec!["create"]);

    // draft → pending
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");
    // pending → published（approve 同事务；服务 publish 先行）
    decide_approval(&pool, Some(&mock), approval, &a, "approve", None)
        .await
        .expect("批准");

    let published = get_artifact(&pool, artifact.id).await.expect("读取");
    assert_eq!(published.state, "published");
    // 调用序列：draft 创建 → 审批发布（发布恰好一次）
    assert_eq!(mock.calls(), vec!["create", "publish"]);

    // published → stale（纯本地状态，服务无 stale 概念）
    mark_stale(&pool, artifact.id, &a)
        .await
        .expect("标记 stale");
    let stale = get_artifact(&pool, artifact.id).await.expect("读取");
    assert_eq!(stale.state, "stale");
    assert_eq!(mock.calls(), vec!["create", "publish"]);
}

#[sqlx::test(migrations = "../../migrations")]
async fn rejection_requires_reason_and_goes_to_rejected(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "spec-hash-1",
            "source-hash-1",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");

    // 无理由拒绝 → Validation
    let result = decide_approval(&pool, Some(&mock), approval, &a, "reject", None).await;
    assert!(
        matches!(result, Err(VizError::Validation(_))),
        "拒绝必须带理由"
    );

    // 带理由拒绝 → 成功，artifact 置 rejected；服务零调用（reject 不发布）
    decide_approval(
        &pool,
        Some(&mock),
        approval,
        &a,
        "reject",
        Some("不符合追踪语义"),
    )
    .await
    .expect("带理由拒绝");
    let rejected = get_artifact(&pool, artifact.id).await.expect("读取");
    assert_eq!(rejected.state, "rejected");
    assert_eq!(mock.calls(), vec!["create"], "reject 不触服务");
}

#[sqlx::test(migrations = "../../migrations")]
async fn explanatory_artifact_cannot_request_approval(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "explanatory-demo",
            "explanatory",
            "h",
            "s",
            &serde_json::json!({ "source_domain": "ai" }),
        ),
    )
    .await
    .expect("创建解释图草稿");
    let result = request_approval(&pool, artifact.id, &a).await;
    assert!(
        matches!(result, Err(VizError::Validation(_))),
        "解释图不得进入发布流程（DV-13）"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn hash_drift_causes_conflict(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "spec-hash-1",
            "source-hash-1",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");

    // 审批请求后篡改 spec_hash（模拟 artifact 被改）
    sqlx::query("UPDATE viz.artifact SET spec_hash = 'drifted-hash' WHERE id = $1")
        .bind(artifact.id)
        .execute(&pool)
        .await
        .expect("篡改哈希");

    let result = decide_approval(&pool, Some(&mock), approval, &a, "approve", None).await;
    assert!(
        matches!(result, Err(VizError::Conflict(_))),
        "哈希漂移必须 409"
    );
    // 漂移在服务调用**之前**拦截：服务零发布调用
    assert_eq!(mock.calls(), vec!["create"], "哈希漂移不得触服务发布");
}

#[sqlx::test(migrations = "../../migrations")]
async fn second_pending_on_same_slot_conflicts(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let first = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h1",
            "s1",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("第一个 draft");
    let second = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h2",
            "s2",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("第二个 draft（version 2）");

    request_approval(&pool, first.id, &a)
        .await
        .expect("第一条 pending");
    let result = request_approval(&pool, second.id, &a).await;
    assert!(
        matches!(result, Err(VizError::Conflict(_))),
        "同槽位第二条 pending 必须 409"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn decided_approval_cannot_be_redecided(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h",
            "s",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");
    decide_approval(&pool, Some(&mock), approval, &a, "approve", None)
        .await
        .expect("批准");

    let result =
        decide_approval(&pool, Some(&mock), approval, &a, "reject", Some("再来一次")).await;
    assert!(matches!(result, Err(VizError::Conflict(_))), "终态不得重审");
    assert_eq!(mock.calls(), vec!["create", "publish"], "重审不重复发布");
}

#[sqlx::test(migrations = "../../migrations")]
async fn accept_does_not_touch_business_tables(pool: PgPool) {
    // AC-16：接受图形后，业务域表（delivery/design/kb/pc/ai）零变更。
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h",
            "s",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");
    decide_approval(&pool, Some(&mock), approval, &a, "approve", None)
        .await
        .expect("批准");

    // 业务域对象计数（在测试库中应全为 0——本测试只写过 viz.* 与审计）
    for table in [
        "delivery.requirement",
        "delivery.task",
        "design.design",
        "design.adr",
        "kb.document",
        "kb.memory",
        "pc.cognition_object",
        "ai.cognition_item",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&pool)
            .await
            .expect("count");
        assert_eq!(
            count, 0,
            "{table} 不应有任何行——可视化零业务写路径（AC-16）"
        );
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn regenerate_creates_new_version_not_overwrite(pool: PgPool) {
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let first = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h1",
            "s1",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("v1");
    let second = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h2",
            "s2",
            &serde_json::json!({ "source_domain": "delivery" }),
        ),
    )
    .await
    .expect("v2");
    assert_eq!(first.version_no, 1);
    assert_eq!(second.version_no, 2);
    // v1 仍在（不覆盖）
    assert!(get_artifact(&pool, first.id).await.is_ok());
    // 每次 draft 一次服务调用
    assert_eq!(mock.calls(), vec!["create", "create"]);
}

// ── 服务通道契约（port 语义）────────────────────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn unconfigured_port_fails_closed(pool: PgPool) {
    // fail-closed：端口未装配（服务未配置）→ 写路径明确报错，不 mock 不降级
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let result = create_draft(
        &pool,
        None,
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h",
            "s",
            &serde_json::json!({}),
        ),
    )
    .await;
    assert!(
        matches!(result, Err(VizError::ServiceNotConfigured)),
        "端口未装配必须 fail-closed"
    );
    // 本地零写入
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM viz.artifact")
        .fetch_one(&pool)
        .await
        .expect("count");
    assert_eq!(count, 0, "服务未配置时本地不得落行");
}

#[sqlx::test(migrations = "../../migrations")]
async fn approve_without_port_fails_closed(pool: PgPool) {
    // 已存在带服务引用的 draft（经 mock 创建），但发布时端口未装配 → 503 类错误
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher::default();
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h",
            "s",
            &serde_json::json!({}),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");

    let result = decide_approval(&pool, None, approval, &a, "approve", None).await;
    assert!(
        matches!(result, Err(VizError::ServiceNotConfigured)),
        "发布通道未装配必须 fail-closed"
    );
    // 审批保持 pending、artifact 保持 draft（整体回滚）
    let status: String = sqlx::query_scalar("SELECT status FROM viz.approval WHERE id = $1")
        .bind(approval)
        .fetch_one(&pool)
        .await
        .expect("审批状态");
    assert_eq!(status, "pending");
    let state: String = sqlx::query_scalar("SELECT state FROM viz.artifact WHERE id = $1")
        .bind(artifact.id)
        .fetch_one(&pool)
        .await
        .expect("artifact 状态");
    assert_eq!(state, "draft");
}

#[sqlx::test(migrations = "../../migrations")]
async fn service_failure_rolls_back_local_state(pool: PgPool) {
    // 服务 publish 失败 → 本地事务回滚：审批保持 pending，artifact 保持 draft
    let (project, principal) = ensure_project(&pool).await;
    let a = actor(principal);
    let mock = MockPublisher {
        fail_publish: true,
        ..MockPublisher::default()
    };
    let artifact = create_draft(
        &pool,
        Some(&mock),
        project,
        &a,
        draft_input(
            &sample_spec(),
            "req-trace",
            "business",
            "h",
            "s",
            &serde_json::json!({}),
        ),
    )
    .await
    .expect("创建 draft");
    let approval = request_approval(&pool, artifact.id, &a)
        .await
        .expect("请求审批");

    let result = decide_approval(&pool, Some(&mock), approval, &a, "approve", None).await;
    assert!(
        matches!(result, Err(VizError::Service(_))),
        "服务失败必须上抛 Service 错误"
    );
    let status: String = sqlx::query_scalar("SELECT status FROM viz.approval WHERE id = $1")
        .bind(approval)
        .fetch_one(&pool)
        .await
        .expect("审批状态");
    assert_eq!(status, "pending", "服务失败后审批保持 pending（可重试）");
    let state: String = sqlx::query_scalar("SELECT state FROM viz.artifact WHERE id = $1")
        .bind(artifact.id)
        .fetch_one(&pool)
        .await
        .expect("artifact 状态");
    assert_eq!(state, "draft", "服务失败后 artifact 保持 draft");
}
