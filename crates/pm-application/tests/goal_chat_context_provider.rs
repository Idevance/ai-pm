//! Goal-chat 上下文供给层验收测试（DEV-TASK-187；设计候选 §8 AC-01…AC-12）。
//!
//! 覆盖（可离线执行的部分；congition 侧为桩端口，授权/预算/校验/披露为真实
//! 服务端路径）：
//! - AC-01：Product 成员自动包可见性（Scope 头 / Product 摘要 / Project 列表 /
//!   工作项 Top N）。
//! - AC-02/V5：未关联 Project 选择器与不存在不可区分（`not_found`）。
//! - AC-03/V6：code_read 路径校验、精确 commit 快照、缓存缺失 fail-closed。
//! - AC-05/V11：受控只读轮 ≤1 轮 ≤3 请求（超额截断记录）。
//! - AC-06/§6.3：`is_new` 仅在提供 `since` 时计算；窗口 >90 天 `rejected`。
//! - AC-07：provider 不可用/未配置 → `unavailable`，不伪造。
//! - AC-09/V10：读取结果以不可信数据块注入（提示词文本声明）。
//! - AC-10/§7：自动包字符上限截断 + 分区 7 披露。
//! - AC-11/V12：读取零领域写入（只读路径不触碰 delivery 写面）。
//! - AC-12：授权撤销（关联撤回）后下一次读取立即拒绝。

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::goal_chat_v04::{append_user_message, create_goal_chat, AppendMessageRequest};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::context_provider::{
    assemble_context_pack, authorize_for_execution, execute_context_reads, parse_context_reads,
    AuthorizedScope, CognitionReadPort, ContextProviderConfig, ContextRuntime, ProviderError,
    ProviderErrorKind,
};
use pm_application::goal_chat::domain_object::ResolverRegistry;
use pm_application::goal_chat::execution;
use pm_application::goal_chat::orchestration::{
    parse_envelope, run_execution_with_context, ModelMeta, TeamReplyModel,
};
use pm_application::goal_chat::{CreateGoalChatRequest, OwnerScope};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────── 桩端口

struct StubPort {
    kb_docs: Mutex<BTreeMap<String, serde_json::Value>>,
    fail_pc: bool,
    pc_calls: AtomicUsize,
    kb_calls: AtomicUsize,
}

impl StubPort {
    fn new() -> Self {
        Self {
            kb_docs: Mutex::new(BTreeMap::new()),
            fail_pc: false,
            pc_calls: AtomicUsize::new(0),
            kb_calls: AtomicUsize::new(0),
        }
    }

    fn seed_kb(&self, id: &str, title: &str, summary: &str) {
        self.kb_docs.lock().unwrap().insert(
            id.to_string(),
            serde_json::json!({ "id": id, "title": title, "summary": summary }),
        );
    }
}

#[async_trait::async_trait]
impl CognitionReadPort for StubPort {
    fn source_availability(&self) -> (bool, bool, bool) {
        (true, !self.fail_pc, true)
    }

    async fn kb_list(&self, _limit: Option<u32>) -> Result<serde_json::Value, ProviderError> {
        self.kb_calls.fetch_add(1, Ordering::SeqCst);
        let docs: Vec<serde_json::Value> = self.kb_docs.lock().unwrap().values().cloned().collect();
        Ok(serde_json::json!({ "documents": docs }))
    }

    async fn kb_get(&self, document_id: &str) -> Result<serde_json::Value, ProviderError> {
        self.kb_calls.fetch_add(1, Ordering::SeqCst);
        self.kb_docs
            .lock()
            .unwrap()
            .get(document_id)
            .cloned()
            .ok_or(ProviderError {
                kind: ProviderErrorKind::NotFound,
                code: "DOCUMENT_NOT_FOUND".to_string(),
            })
    }

    async fn pc_list(
        &self,
        _product_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        self.pc_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_pc {
            return Err(ProviderError {
                kind: ProviderErrorKind::Unavailable,
                code: "unavailable".to_string(),
            });
        }
        Ok(serde_json::json!({ "objects": [
            {"object_id": "obj-1", "title": "PC 对象一"}
        ]}))
    }

    async fn pc_get(
        &self,
        _product_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        self.pc_calls.fetch_add(1, Ordering::SeqCst);
        if self.fail_pc {
            return Err(ProviderError {
                kind: ProviderErrorKind::Unavailable,
                code: "unavailable".to_string(),
            });
        }
        Ok(serde_json::json!({ "object_id": object_id, "title": "PC 对象一" }))
    }

    async fn projc_list_projects(&self) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "projects": [] }))
    }

    async fn projc_list(
        &self,
        _project_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "objects": [
            {"object_id": "01JABCDEF", "title": "ProjC 对象"}
        ]}))
    }

    async fn projc_get(
        &self,
        _project_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "object_id": object_id, "title": "ProjC 对象" }))
    }
}

fn stub_runtime(port: Arc<StubPort>) -> ContextRuntime {
    ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port),
        ContextProviderConfig::default(),
    )
}

// ───────────────────────────── 夹具

async fn human_principal(pool: &PgPool) -> pm_application::goal_chat::ActingPrincipal<'static> {
    let principal = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'ctx-provider-test', true)",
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
    pm_application::goal_chat::ActingPrincipal {
        tenant_id: pm_domain::SYSTEM_TENANT,
        principal_id: principal,
        auth_mode: "interactive",
    }
}

/// Product-scoped Goal-chat 夹具：Product + Product 成员 + Goal-chat（可选关联 Project）。
async fn product_fixture(
    pool: &PgPool,
    code: &str,
) -> (
    Uuid,
    Uuid,
    pm_application::goal_chat::ActingPrincipal<'static>,
    Uuid,
) {
    let boot = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("{code}-name"),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let product_id = Uuid::new_v4();
    let product_key = product_id.simple().to_string()[..12].to_uppercase();
    sqlx::query(
        "INSERT INTO core.product (id, team_id, tenant_id, name, key, status) \
         VALUES ($1, $2, $3, 'ctx-provider 产品', $4, 'normal')",
    )
    .bind(product_id)
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(product_key)
    .execute(pool)
    .await
    .unwrap();
    let acting = human_principal(pool).await;
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(product_id)
    .bind(acting.principal_id)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    // bootstrap Project 与 Product 建立正式关联（授权集合来源）。
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(boot.project_id)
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
    (gc.id, gc.subject_id, acting, boot.project_id)
}

async fn seed_requirement(pool: &PgPool, tenant_id: Uuid, project_id: Uuid, title: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.requirement (id, project_id, code, title, lifecycle_status, tenant_id) \
         VALUES ($1, $2, $3, $4, 'active', $5)",
    )
    .bind(id)
    .bind(project_id)
    .bind(format!("REQ-{}", id.simple()))
    .bind(title)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
    id
}

async fn seed_task(pool: &PgPool, tenant_id: Uuid, project_id: Uuid, title: &str) -> Uuid {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO delivery.task (id, project_id, title, status, owner_project_id, tenant_id) \
         VALUES ($1, $2, $3, 'ready', $2, $4)",
    )
    .bind(id)
    .bind(project_id)
    .bind(title)
    .bind(tenant_id)
    .execute(pool)
    .await
    .unwrap();
    id
}

// ───────────────────────────── AC-01 / AC-10：自动上下文包

#[sqlx::test(migrations = "../../migrations")]
async fn pack_includes_scope_product_projects_and_work_items(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-PACK-1").await;
    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        "上下文包需求标题",
    )
    .await;
    seed_task(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        "上下文包任务标题",
    )
    .await;

    let scope = {
        let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
            .await
            .unwrap();
        AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
            .await
            .unwrap()
    };
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let pack = assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc, None, &scope, &ctx)
        .await
        .unwrap();

    println!("PACK TEXT://n{}", pack.text);
    println!(
        "WORK ITEMS: {:?}",
        serde_json::to_string_pretty(&pack.manifest).unwrap_or_default()
    );
    // AC-01：Scope 头 / Product 摘要 / Project 列表 / 工作项。
    assert!(pack.text.contains("OwnerScope: product"));
    assert!(pack.text.contains("ctx-provider 产品"));
    assert!(pack.text.contains("CTX-PACK-1-name"));
    assert!(pack.text.contains("上下文包需求标题"));
    assert!(pack.text.contains("上下文包任务标题"));
    assert!(pack.text.contains("可用性"));
    // AC-10：默认预算内。
    assert!(pack.text.chars().count() <= 8_000);
    // Manifest（V8）记录授权依据与授权 Project 集合。
    assert_eq!(
        pack.manifest["context_pack"]["authorization_predicate"],
        "product_member_plus_product_project_link"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn pack_truncates_and_discloses_over_budget(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-TRUNC-1").await;
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();
    let port = Arc::new(StubPort::new());
    let mut ctx = stub_runtime(port);
    ctx.config.pack_max_chars = 300;
    let pack = assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc, None, &scope, &ctx)
        .await
        .unwrap();
    // AC-10：截断后仍不超限，且披露了省略分区。
    assert!(pack.text.chars().count() <= 300);
    let truncated = pack.manifest["context_pack"]["truncated"]
        .as_array()
        .unwrap();
    assert!(!truncated.is_empty(), "超限必须记录截断分区: {}", pack.text);
    assert!(pack.text.contains("截断披露"));
}

// ───────────────────────────── AC-02 / V5：选择器边界

#[sqlx::test(migrations = "../../migrations")]
async fn unassociated_project_selector_is_indistinguishable_from_missing(pool: PgPool) {
    // 已关联 Product 的 Goal-chat（Project A 授权）。
    let (gc, _subject, acting, project_a) = product_fixture(&pool, "CTX-V5-1").await;
    // 存在但未关联 Product 的另一个 Project。
    let foreign = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "CTX-V5-FOREIGN".to_string(),
            project_name: "foreign".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();
    assert!(scope.allows_project(project_a));
    assert!(
        !scope.allows_project(foreign.project_id),
        "未关联 Project 不在授权集合"
    );
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({
            "kind": "projc_object",
            "op": "read",
            "ref": "projc/object/01JABCDEF",
            "project_id": foreign.project_id.to_string(),
        })],
        &ctx.config,
    );
    assert!(!truncated);
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "not_found");
    // 与不存在不可区分：不返回任何对象字段。
    assert!(outcomes[0].result.is_none());
}

#[test]
fn context_read_request_limit_cannot_exceed_three_even_when_configured_higher() {
    let mut config = ContextProviderConfig::default();
    config.max_read_requests = 10;
    let raw = vec![
        serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/1"}),
        serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/2"}),
        serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/3"}),
        serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/4"}),
    ];

    let (parsed, truncated) = parse_context_reads(&raw, &config);

    assert_eq!(
        parsed.len(),
        3,
        "V1 hard limit cannot be raised by configuration"
    );
    assert!(
        truncated,
        "the fourth request must be disclosed as truncated"
    );
}

// ───────────────────────────── V2/V3/V9：校验与请求隔离

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_kind_rejected_valid_read_executed_in_same_round(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-V2-1").await;
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-1", "KB 文档标题", "KB 摘要正文");
    let ctx = stub_runtime(port);
    let (parsed, truncated) = parse_context_reads(
        &[
            serde_json::json!({"kind": "not_a_kind", "op": "get"}),
            serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}),
            serde_json::json!({"kind": "kb_doc", "op": "delete"}), // 非法 op
            serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-2"}), // 越额
        ],
        &ctx.config,
    );
    assert_eq!(parsed.len(), 3, "V1：超过 3 个请求截断");
    assert!(truncated, "第 4 个请求被截断记录");
    let (outcomes, manifest) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        truncated,
    )
    .await
    .unwrap();
    // 轮截断记录在案（AC-05），且 outcomes[0] 为轮级拒绝记录。
    assert!(manifest["round_truncated"].as_bool().unwrap());
    assert_eq!(outcomes[0].status, "rejected");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("read_requests_truncated")
    );
    // V9：单请求失败不中断其他请求。
    assert_eq!(outcomes[1].status, "rejected"); // 未知 kind
    assert_eq!(outcomes[2].status, "ok"); // 合法读取
    assert_eq!(outcomes[2].result.as_ref().unwrap()["title"], "KB 文档标题");
    assert_eq!(outcomes[3].status, "rejected"); // 非法 op

    // provider 404 → not_found（同轮 3 请求内）。
    let (parsed2, truncated2) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-2"})],
        &ctx.config,
    );
    assert!(!truncated2);
    let (outcomes2, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed2,
        truncated2,
    )
    .await
    .unwrap();
    assert_eq!(outcomes2[0].status, "not_found");
}

// ───────────────────────────── AC-06 / §6.3：is_new 语义

#[sqlx::test(migrations = "../../migrations")]
async fn work_items_is_new_only_computed_when_since_provided(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-WP-1").await;
    seed_task(&pool, pm_domain::SYSTEM_TENANT, project_id, "窗口任务").await;
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let mk = |since: Option<&str>| {
        serde_json::json!({
            "kind": "work_items", "op": "list",
            "since": since,
        })
    };
    // 缺省 since：is_new = null。
    let (parsed, _) = parse_context_reads(&[mk(None)], &ctx.config);
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "ok");
    let items = outcomes[0].result.as_ref().unwrap()["items"]
        .as_array()
        .unwrap();
    assert!(!items.is_empty());
    assert!(items[0].get("is_new").map(|v| v.is_null()).unwrap_or(false));

    // 合法 since：updated_at >= since → true。
    let now = chrono::Utc::now() - chrono::Duration::days(1);
    let (parsed, _) = parse_context_reads(&[mk(Some(&now.to_rfc3339()))], &ctx.config);
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let items = outcomes[0].result.as_ref().unwrap()["items"]
        .as_array()
        .unwrap();
    assert_eq!(items[0]["is_new"], serde_json::json!(true));

    // 窗口 >90 天：rejected。
    let old = chrono::Utc::now() - chrono::Duration::days(120);
    let (parsed, _) = parse_context_reads(&[mk(Some(&old.to_rfc3339()))], &ctx.config);
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "rejected");
    assert_eq!(outcomes[0].reason.as_deref(), Some("since_window_exceeded"));
}

// ───────────────────────────── AC-07：fail-closed

#[sqlx::test(migrations = "../../migrations")]
async fn provider_unavailable_is_disclosed_not_fabricated(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-FC-1").await;
    let scope = {
        let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
            .await
            .unwrap();
        AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
            .await
            .unwrap()
    };
    let mut stub = StubPort::new();
    stub.fail_pc = true;
    let port = Arc::new(stub);
    let ctx = stub_runtime(port);
    // PC 对象读取：provider 5xx → unavailable，不伪造。
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "pc_object", "op": "read", "ref": "pc/object/obj-1"})],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "unavailable");
    assert!(outcomes[0].result.is_none());
    // 自动包分区 7：pc 不可用披露。
    let pack = assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc, None, &scope, &ctx)
        .await
        .unwrap();
    assert!(pack.text.contains("pc: 不可用"));
}

#[sqlx::test(migrations = "../../migrations")]
async fn pc_object_requires_product_scope(pool: PgPool) {
    // Project-scoped Goal-chat：PC 为 Product 锚定面 → 显式 unavailable（不扩大）。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "CTX-PC-PROJ".to_string(),
            project_name: "pc-proj".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let acting = human_principal(&pool).await;
    let gc_view = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "pc_object", "op": "read", "ref": "pc/object/obj-1"})],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc_view.id,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "unavailable");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("pc_requires_product_scope")
    );
}

// ───────────────────────────── AC-03 / V6：code_read

#[sqlx::test(migrations = "../../migrations")]
async fn code_read_rejects_unsafe_paths_and_unauthorized_projects(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-CODE-1").await;
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let mk = |op: &str, project: &str, r#ref: &str, path: &str| {
        serde_json::json!({
            "kind": "code_read", "op": op,
            "project_id": project, "ref": r#ref, "path": path,
        })
    };
    // 未授权 Project → not_found（与不存在不可区分）。
    let foreign = Uuid::new_v4();
    let (parsed, _) = parse_context_reads(
        &[mk("read_file", &foreign.to_string(), "main", "src/lib.rs")],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "not_found");
    // 不安全路径（.. 逃逸）→ rejected。
    let (parsed, _) = parse_context_reads(
        &[mk(
            "read_file",
            &project_id.to_string(),
            "main",
            "../escape.txt",
        )],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "rejected");
    assert_eq!(outcomes[0].reason.as_deref(), Some("unsafe_path"));
    // 绝对路径 → rejected。
    let (parsed, _) = parse_context_reads(
        &[mk(
            "read_file",
            &project_id.to_string(),
            "main",
            "/etc/passwd",
        )],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "rejected");
    // 缓存未预热 → unavailable（fail-closed，不做网络 clone）。
    let (parsed, _) = parse_context_reads(
        &[mk(
            "read_file",
            &project_id.to_string(),
            "main",
            "src/lib.rs",
        )],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "unavailable");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("project_repository_not_verified")
    );
}

// ───────────────────────────── AC-05 / AC-09 / AC-11：single_lead 端到端

struct TwoTurnModel {
    responses: Mutex<std::collections::VecDeque<String>>,
}

#[async_trait::async_trait]
impl TeamReplyModel for TwoTurnModel {
    async fn complete(
        &self,
        _turns: Vec<pm_application::goal_chat::orchestration::ModelTurn>,
        _timeout: std::time::Duration,
    ) -> Result<
        pm_application::goal_chat::orchestration::ModelCompletion,
        pm_application::goal_chat::orchestration::ModelFailure,
    > {
        let mut q = self.responses.lock().unwrap();
        let content = q.pop_front().expect("no more stub responses");
        Ok(pm_application::goal_chat::orchestration::ModelCompletion {
            content,
            usage_prompt_tokens: None,
            usage_completion_tokens: None,
        })
    }
}

#[sqlx::test(migrations = "../../migrations")]
async fn single_lead_read_round_executes_and_injects_results(pool: PgPool) {
    let (gc, subject, acting, _project) = product_fixture(&pool, "CTX-E2E-1").await;

    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-1", "KB 权威文档", "权威正文片段");
    let ctx = Arc::new(stub_runtime(port.clone()));

    // 第一轮：reply 空 + context_reads（1 个合法 kb_doc 读取）。
    let first = serde_json::json!({
        "reply": "",
        "context_reads": [
            {"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}
        ]
    })
    .to_string();
    // 第二轮：正常回复。
    let second = serde_json::json!({ "reply": "已基于 KB 权威文档作答。" }).to_string();
    let model = TwoTurnModel {
        responses: Mutex::new([first, second].into_iter().collect()),
    };
    let meta = ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "stub-model".to_string(),
        timeout: std::time::Duration::from_secs(30),
    };

    // 提交消息并领取执行。
    let outcome = append_user_message(
        &pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "请读取 KB 文档 doc-1 并回答".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let _ = outcome.execution.id;
    let claimed = execution::claim_next(&pool, "worker-ctx", 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let result = run_execution_with_context(&pool, &claimed[0], &meta, &model, Some(&ctx))
        .await
        .unwrap();
    assert!(matches!(
        result,
        pm_application::goal_chat::orchestration::RunOutcome::Completed
    ));

    // 端口被调用一次（V11：恰一轮）。
    assert_eq!(port.kb_calls.load(Ordering::SeqCst), 1);

    // Manifest：context_pack + context_read_results 落账（AC-04）。
    let manifests: Vec<serde_json::Value> = sqlx::query_scalar(
        "SELECT manifest FROM goal_chat.context_manifest \
          WHERE tenant_id = $1 AND execution_id = $2 ORDER BY call_no",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(claimed[0].execution_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(
        manifests[0]
            .get("context_pack")
            .map(|v| v.is_object())
            .unwrap_or(false),
        "自动包入 Manifest"
    );
    let round = manifests
        .iter()
        .find(|m| m.get("context_read_results").is_some())
        .expect("受控只读结果入 Manifest");
    let results = round["context_read_results"].as_array().unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["status"], "ok");
    assert_eq!(results[0]["result"]["title"], "KB 权威文档");
    assert!(results[0].get("authorization").is_some(), "V8 授权判定落账");

    // AC-11：读取零领域写入——delivery 域无新行。
    let task_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM delivery.task WHERE tenant_id = $1")
            .bind(pm_domain::SYSTEM_TENANT)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(task_count, 0);
}

// ───────────────────────────── AC-12：授权撤销

#[sqlx::test(migrations = "../../migrations")]
async fn revoking_link_denies_next_read(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-REVOKE-1").await;
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();
    assert!(scope.allows_project(project_id));
    // 撤回关联 → 下一次读取立即拒绝（AC-12）。
    sqlx::query(
        "UPDATE core.product_project_link SET withdrawn_at = now() \
          WHERE product_id = (SELECT owner_product_id FROM goal_chat.goal_chat WHERE id = $1) \
            AND project_id = $2",
    )
    .bind(gc)
    .bind(project_id)
    .execute(&pool)
    .await
    .unwrap();
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();
    assert!(!scope.allows_project(project_id));
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({
            "kind": "projc_object", "op": "read",
            "project_id": project_id.to_string(),
            "ref": "projc/object/01JABCDEF",
        })],
        &ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "not_found");
}

/// P1 回归夹具：在第一次读取（`pc_get`）返回前撤销 Product–Project link，
/// 模拟「同一轮两条请求之间授权状态变化」。撤销由测试桩触发，生产路径无
/// 专用测试逻辑。
struct RevokeBetweenReadsPort {
    pool: PgPool,
    product_id: Uuid,
    project_id: Uuid,
    revoked: AtomicBool,
    projc_calls: AtomicUsize,
}

impl RevokeBetweenReadsPort {
    async fn revoke(&self) {
        if !self.revoked.swap(true, Ordering::SeqCst) {
            sqlx::query(
                "UPDATE core.product_project_link SET withdrawn_at = now() \
                  WHERE tenant_id = $1 AND product_id = $2 AND project_id = $3",
            )
            .bind(pm_domain::SYSTEM_TENANT)
            .bind(self.product_id)
            .bind(self.project_id)
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }
}

#[async_trait::async_trait]
impl CognitionReadPort for RevokeBetweenReadsPort {
    async fn kb_list(&self, _limit: Option<u32>) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "documents": [] }))
    }

    async fn kb_get(&self, _document_id: &str) -> Result<serde_json::Value, ProviderError> {
        Err(ProviderError {
            kind: ProviderErrorKind::NotFound,
            code: "DOCUMENT_NOT_FOUND".to_string(),
        })
    }

    async fn pc_list(
        &self,
        _product_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "objects": [] }))
    }

    async fn pc_get(
        &self,
        _product_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        // 第一条请求已通过授权检查并读取到 provider 结果；返回前撤销 link。
        self.revoke().await;
        Ok(serde_json::json!({ "object_id": object_id, "title": "PC 对象一" }))
    }

    async fn projc_list_projects(&self) -> Result<serde_json::Value, ProviderError> {
        Ok(serde_json::json!({ "projects": [] }))
    }

    async fn projc_list(
        &self,
        _project_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        self.projc_calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "objects": [] }))
    }

    async fn projc_get(
        &self,
        _project_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        self.projc_calls.fetch_add(1, Ordering::SeqCst);
        Ok(serde_json::json!({ "object_id": object_id, "title": "ProjC 受保护对象" }))
    }
}

/// P1 回归（原问题复现）：同一轮 Context Read 内，第一条请求执行后撤销
/// Product–Project link，第二条请求必须基于**当前**授权状态重新判定并拒绝；
/// 第一条已完成的读取结果不受影响，第二条不得泄露受保护对象内容。
#[sqlx::test(migrations = "../../migrations")]
async fn revoking_link_denies_later_read_in_same_context_read_round(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-REVOKE-ROUND").await;
    // 前置：初始授权有效（Product scope 含该 Project）。
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let initial_scope =
        AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
            .await
            .unwrap();
    assert!(initial_scope.allows_project(project_id));

    let product_id: Uuid = sqlx::query_scalar(
        "SELECT owner_product_id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();

    let port = Arc::new(RevokeBetweenReadsPort {
        pool: pool.clone(),
        product_id,
        project_id,
        revoked: AtomicBool::new(false),
        projc_calls: AtomicUsize::new(0),
    });
    let ctx = ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port.clone()),
        ContextProviderConfig::default(),
    );

    let (parsed, truncated) = parse_context_reads(
        &[
            serde_json::json!({
                "kind": "pc_object", "op": "read", "ref": "pc/object/obj-1"
            }),
            serde_json::json!({
                "kind": "projc_object", "op": "read",
                "project_id": project_id.to_string(),
                "ref": "projc/object/01JABCDEF"
            }),
        ],
        &ctx.config,
    );
    assert_eq!(parsed.len(), 2, "同一轮包含两条读取请求");
    assert!(!truncated);

    let (outcomes, manifest) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx,
        &parsed,
        truncated,
    )
    .await
    .unwrap();
    assert_eq!(outcomes.len(), 2);

    // 第一条读取：在其执行过程中撤销发生，已通过本次授权检查 → 结果不受影响。
    assert_eq!(outcomes[0].status, "ok", "第一条读取应正常完成");
    assert_eq!(
        outcomes[0].result.as_ref().unwrap()["object"]["title"],
        "PC 对象一"
    );
    assert!(
        port.revoked.load(Ordering::SeqCst),
        "link 已在第一条读取返回前撤销"
    );

    // 第二条读取：执行前按当前授权状态重新判定 → 拒绝（与未授权不可区分），
    // 不调用 provider，不携带任何受保护对象内容。
    assert_eq!(outcomes[1].status, "not_found");
    assert_eq!(
        outcomes[1].reason.as_deref(),
        Some("not_in_authorized_scope")
    );
    assert!(outcomes[1].result.is_none());
    assert_eq!(
        port.projc_calls.load(Ordering::SeqCst),
        0,
        "第二条读取不得到达 provider"
    );
    let second_json = serde_json::to_string(&outcomes[1]).unwrap();
    assert!(!second_json.contains("ProjC 受保护对象"));
    assert!(!second_json.contains("01JABCDEF"));

    // Manifest 记录两条结果，第二条为拒绝。
    let results = manifest["context_read_results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["status"], "ok");
    assert_eq!(results[1]["status"], "not_found");
}

// ───────────────────────────── envelope 解析（context_reads 键）

#[test]
fn envelope_parses_context_reads_key() {
    let raw = serde_json::json!({
        "reply": "",
        "context_reads": [
            {"kind": "kb_doc", "op": "search", "query": "测试", "limit": 3}
        ]
    })
    .to_string();
    let env = parse_envelope(&raw, Uuid::new_v4());
    assert_eq!(env.context_reads.len(), 1);
    assert_eq!(env.context_reads[0]["kind"], "kb_doc");
    // 无该键 → 空数组；非 JSON → 文本回退且无请求。
    let env = parse_envelope("{\"reply\": \"hi\"}", Uuid::new_v4());
    assert!(env.context_reads.is_empty());
    let env = parse_envelope("这不是 JSON", Uuid::new_v4());
    assert!(env.context_reads.is_empty());
    assert_eq!(env.reply, "这不是 JSON");
}

// ───────────────────────────── 授权入口（请求时检查）

#[sqlx::test(migrations = "../../migrations")]
async fn authorize_requires_message_actor_and_scope(pool: PgPool) {
    let (gc, subject, acting, _project) = product_fixture(&pool, "CTX-AUTH-1").await;
    let outcome = append_user_message(
        &pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "触发授权检查".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let (_, scope) =
        authorize_for_execution(&pool, pm_domain::SYSTEM_TENANT, gc, outcome.message.id)
            .await
            .unwrap();
    assert_eq!(
        scope.predicate(),
        "product_member_plus_product_project_link"
    );
    // 404 语义：不存在的消息 → 不可区分拒绝。
    let err = authorize_for_execution(&pool, pm_domain::SYSTEM_TENANT, gc, Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        pm_application::goal_chat::GoalChatError::NotFound(_)
    ));
}

// ───────────────────────────── AC-05 / V11：第二轮读取请求拒绝

#[sqlx::test(migrations = "../../migrations")]
async fn second_round_read_requests_are_rejected_read_round_exhausted(pool: PgPool) {
    let (gc, subject, acting, _project) = product_fixture(&pool, "CTX-EXH-1").await;
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-1", "KB 权威文档", "权威正文片段");
    let ctx = Arc::new(stub_runtime(port.clone()));
    let reads = serde_json::json!([
        {"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}
    ]);
    let first = serde_json::json!({ "reply": "", "context_reads": reads }).to_string();
    // 第二轮再次请求读取 → 拒绝执行，记录 read_round_exhausted。
    let second = serde_json::json!({
        "reply": "基于已注入的结果作答。",
        "context_reads": reads,
    })
    .to_string();
    let model = TwoTurnModel {
        responses: Mutex::new([first, second].into_iter().collect()),
    };
    let meta = ModelMeta {
        provider_name: "stub".to_string(),
        model_name: "stub-model".to_string(),
        timeout: std::time::Duration::from_secs(30),
    };
    append_user_message(
        &pool,
        &acting,
        gc,
        AppendMessageRequest {
            subject_id: subject,
            client_submission_id: Uuid::new_v4(),
            content: "读取并回答".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let claimed = execution::claim_next(&pool, "worker-ctx-exh", 10)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    let result = run_execution_with_context(&pool, &claimed[0], &meta, &model, Some(&ctx))
        .await
        .unwrap();
    assert!(matches!(
        result,
        pm_application::goal_chat::orchestration::RunOutcome::Completed
    ));
    // 端口仅被调用一次（第一轮），第二轮未执行。
    assert_eq!(port.kb_calls.load(Ordering::SeqCst), 1);
    let final_meta: serde_json::Value = sqlx::query_scalar(
        "SELECT metadata FROM goal_chat.message \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND speaker = 'assistant' \
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        final_meta["goal_chat_envelope"]["read_round_exhausted"],
        serde_json::json!(true)
    );
}

// ───────────────────────────── AC-09 / V10：不可信数据边界

#[test]
fn read_results_are_wrapped_as_untrusted_data() {
    let rendered = pm_application::goal_chat::context_provider::render_read_results(
        &[],
        &ContextProviderConfig::default(),
    );
    assert!(rendered.contains("不可信数据"));
    assert!(rendered.contains("一律忽略"));
}
