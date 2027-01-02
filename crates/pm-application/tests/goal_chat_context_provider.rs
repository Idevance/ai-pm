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
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use common::goal_chat_v04::{append_user_message, create_goal_chat, AppendMessageRequest};
use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::context_provider::{
    assemble_context_pack, authorize_for_execution, execute_context_reads, list_open_work_items,
    parse_context_reads, render_read_results, AuthorizedScope, CognitionReadPort,
    ContextProviderConfig, ContextRuntime, ProviderError, ProviderErrorKind, ReadOutcome,
    HARD_CODE_MAX_FILE_BYTES, HARD_MAX_READ_REQUESTS, HARD_MAX_SINCE_DAYS, HARD_PACK_MAX_CHARS,
    HARD_READ_RESULT_MAX_CHARS, HARD_READ_ROUND_MAX_CHARS, MAX_REVISION_CHARS,
    MIN_READ_RESULT_MAX_CHARS,
};
use pm_application::goal_chat::domain_object::ResolverRegistry;
use pm_application::goal_chat::execution;
use pm_application::goal_chat::orchestration::{
    parse_envelope, run_execution_with_context, ModelMeta, TeamReplyModel,
};
use pm_application::goal_chat::{CreateGoalChatRequest, GoalChatError, OwnerScope};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────── 桩端口

struct StubPort {
    kb_docs: Mutex<BTreeMap<String, serde_json::Value>>,
    fail_pc: bool,
    pc_calls: AtomicUsize,
    kb_calls: AtomicUsize,
    /// >0 时 pc_get / projc_get 返回该长度的 blob 字段（用于单结果截断测试）。
    big_field_chars: usize,
    /// P2-03（第三轮）夹具：kb_get 响应携带的 provider `revision`（默认无）。
    kb_revision: Option<String>,
}

impl StubPort {
    fn new() -> Self {
        Self {
            kb_docs: Mutex::new(BTreeMap::new()),
            fail_pc: false,
            pc_calls: AtomicUsize::new(0),
            kb_calls: AtomicUsize::new(0),
            big_field_chars: 0,
            kb_revision: None,
        }
    }

    fn with_big_field(mut self, chars: usize) -> Self {
        self.big_field_chars = chars;
        self
    }

    fn with_kb_revision(mut self, revision: impl Into<String>) -> Self {
        self.kb_revision = Some(revision.into());
        self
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
        match self.kb_docs.lock().unwrap().get(document_id).cloned() {
            Some(mut body) => {
                if let Some(revision) = &self.kb_revision {
                    body["revision"] = serde_json::json!(revision);
                }
                Ok(body)
            }
            None => Err(ProviderError {
                kind: ProviderErrorKind::NotFound,
                code: "DOCUMENT_NOT_FOUND".to_string(),
            }),
        }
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
        let mut body = serde_json::json!({ "object_id": object_id, "title": "PC 对象一" });
        if self.big_field_chars > 0 {
            body["blob"] = serde_json::json!("p".repeat(self.big_field_chars));
        }
        Ok(body)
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
        let mut body = serde_json::json!({ "object_id": object_id, "title": "ProjC 对象" });
        if self.big_field_chars > 0 {
            body["blob"] = serde_json::json!("q".repeat(self.big_field_chars));
        }
        Ok(body)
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
    // 先测量强制分区（Scope 头 + 可用性披露 + 截断披露）在极小预算下的实际
    // 所需长度（P2-06 后强制分区超预算会被规范化提升，不再被截断/删除）。
    let mut probe_ctx = stub_runtime(Arc::new(StubPort::new()));
    probe_ctx.config.pack_max_chars = 1;
    let forced_len = assemble_context_pack(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        None,
        &scope,
        &probe_ctx,
    )
    .await
    .unwrap()
    .text
    .chars()
    .count();
    // 预算 = 强制分区长度 + 10：足以放下强制分区，但低于任一可选分区 →
    // 按优先级丢弃可选分区并披露，最终文本不超预算且不触发规范化提升。
    let budget = forced_len + 10;
    let mut ctx = stub_runtime(Arc::new(StubPort::new()));
    ctx.config.pack_max_chars = budget;
    let pack = assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc, None, &scope, &ctx)
        .await
        .unwrap();
    // AC-10：截断后仍不超限，且披露了省略分区。
    assert!(
        pack.text.chars().count() <= budget,
        "预算内截断: chars={} budget={budget}",
        pack.text.chars().count()
    );
    assert_eq!(
        pack.manifest["context_pack"]["budget"]["normalized"],
        serde_json::json!(false),
        "预算足够容纳强制分区时不得提升"
    );
    let truncated = pack.manifest["context_pack"]["truncated"]
        .as_array()
        .unwrap();
    assert!(!truncated.is_empty(), "超限必须记录截断分区: {}", pack.text);
    assert!(pack.text.contains("截断披露"));
}

/// P2-06 回归：配置预算低于强制分区（Scope 头 + 可用性披露）实际所需时，
/// 不得删除或截断 Scope 头；有效预算规范化提升并在 Manifest 记录
/// `budget.{configured,effective,normalized}`。
#[sqlx::test(migrations = "../../migrations")]
async fn low_pack_budget_never_drops_scope_header(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-P2-06").await;
    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        "低预算不应出现的工作项",
    )
    .await;
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();

    // 默认预算：不提升。
    let default_ctx = stub_runtime(Arc::new(StubPort::new()));
    let normal = assemble_context_pack(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        None,
        &scope,
        &default_ctx,
    )
    .await
    .unwrap();
    assert_eq!(
        normal.manifest["context_pack"]["budget"]["configured"],
        serde_json::json!(HARD_PACK_MAX_CHARS)
    );
    assert_eq!(
        normal.manifest["context_pack"]["budget"]["normalized"],
        serde_json::json!(false)
    );

    // 极低预算 200：所有可选分区被丢弃，但 Scope 头与可用性披露完整保留。
    let mut ctx = stub_runtime(Arc::new(StubPort::new()));
    ctx.config.pack_max_chars = 200;
    let pack = assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc, None, &scope, &ctx)
        .await
        .unwrap();

    assert!(
        pack.text.contains("【上下文包】"),
        "Scope 头标题必须保留: {}",
        pack.text
    );
    assert!(pack.text.contains(&format!("- GoalChat: {gc}")));
    assert!(pack.text.contains("OwnerScope: product"));
    assert!(pack
        .text
        .contains("授权依据: product_member_plus_product_project_link"));
    assert!(pack.text.contains("- 授权 Project: 1 项"));
    assert!(pack.text.contains("- 可用性："));
    assert!(pack.text.contains("kb: 可用"));
    assert!(pack.text.contains("pc: 可用"));
    assert!(pack.text.contains("projc: 可用"));
    assert!(pack.text.contains("截断披露"));
    assert!(
        !pack.text.contains("低预算不应出现的工作项"),
        "低优先级可选分区（工作项）应被丢弃"
    );

    let truncated = pack.manifest["context_pack"]["truncated"]
        .as_array()
        .unwrap();
    for name in [
        "cognition_digest",
        "work_items",
        "activated_objects",
        "project_list",
        "product_summary",
    ] {
        assert!(
            truncated.iter().any(|v| v == name),
            "必须披露省略分区 {name}: {truncated:?}"
        );
    }
    assert!(
        !truncated
            .iter()
            .any(|v| v == "scope_header" || v == "availability"),
        "强制分区不得出现在截断披露中: {truncated:?}"
    );

    let budget = &pack.manifest["context_pack"]["budget"];
    assert_eq!(budget["configured"], serde_json::json!(200));
    let effective = budget["effective"].as_u64().unwrap() as usize;
    assert!(
        effective > 200,
        "强制分区超配置预算时有效预算必须规范化提升: {budget}"
    );
    assert_eq!(budget["normalized"], serde_json::json!(true));
    assert!(
        pack.text.chars().count() <= effective,
        "最终文本不得超过规范化后的有效预算: chars={} effective={effective}",
        pack.text.chars().count()
    );
    assert_eq!(
        pack.manifest["context_pack"]["chars"].as_u64().unwrap() as usize,
        pack.text.chars().count()
    );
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
    let config = ContextProviderConfig {
        max_read_requests: 10,
        ..Default::default()
    };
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

// ───────────────────────── 独立审查修复回归（P1-01 / P2-02…P2-06）

/// P1-01 回归（真实 PostgreSQL）：Product-scoped Goal-chat 中，Project 被软删
/// 但 `product_project_link` 未撤回时，该 Project 的 Requirement 不得出现在
/// `work_items` 读取结果中；另一个仍有效（未软删）的关联 Project 的
/// Requirement 必须继续正常返回。
#[sqlx::test(migrations = "../../migrations")]
async fn soft_deleted_project_requirement_not_returned_in_product_work_items(pool: PgPool) {
    let (gc, _subject, acting, project_a) = product_fixture(&pool, "CTX-P1-01-A").await;
    let product_id: Uuid = sqlx::query_scalar(
        "SELECT owner_product_id FROM goal_chat.goal_chat WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(gc)
    .fetch_one(&pool)
    .await
    .unwrap();

    // 第二个关联 Project（保持有效）。
    let boot_b = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "CTX-P1-01-B".to_string(),
            project_name: "CTX-P1-01-B-name".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let project_b = boot_b.project_id;
    sqlx::query(
        "INSERT INTO core.product_project_link (product_id, project_id, tenant_id) \
         VALUES ($1, $2, $3)",
    )
    .bind(product_id)
    .bind(project_b)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(&pool)
    .await
    .unwrap();

    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_a,
        "软删项目需求-应不可见",
    )
    .await;
    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_b,
        "有效项目需求-应可见",
    )
    .await;

    // 4. 软删除 Project A，但保持 product_project_link 有效（不撤销 link）。
    sqlx::query("UPDATE core.project SET status = 'deleted' WHERE tenant_id = $1 AND id = $2")
        .bind(pm_domain::SYSTEM_TENANT)
        .bind(project_a)
        .execute(&pool)
        .await
        .unwrap();
    let link_still_active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.product_project_link \
          WHERE product_id = $1 AND project_id = $2 AND withdrawn_at IS NULL",
    )
    .bind(product_id)
    .bind(project_a)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        link_still_active, 1,
        "回归前提：link 仍有效（未撤回），泄漏条件成立"
    );

    // 授权集合不含软删 Project A，仍含有效 Project B。
    let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc)
        .await
        .unwrap();
    let scope = AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
        .await
        .unwrap();
    assert!(
        !scope.allows_project(project_a),
        "软删 Project 不在授权集合"
    );
    assert!(scope.allows_project(project_b), "有效 Project 在授权集合");

    // 5/6. Product-scoped work_items 读取：不得返回软删 Project 的 Requirement；
    // 有效 Project 的 Requirement 继续正常返回。
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({"kind": "work_items", "op": "list"})],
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
        truncated,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "ok", "reason: {:?}", outcomes[0].reason);
    let items = outcomes[0].result.as_ref().unwrap()["items"]
        .as_array()
        .unwrap();
    assert!(
        items
            .iter()
            .any(|i| i["kind"] == "requirement" && i["title"] == "有效项目需求-应可见"),
        "有效关联 Project 的 Requirement 必须继续返回: {items:?}"
    );
    assert!(
        items.iter().all(|i| i["title"] != "软删项目需求-应不可见"),
        "软删 Project 的 Requirement 不得出现在 Product work_items: {items:?}"
    );
}

// ── P2-02：code_read.max_bytes 生效 + 硬上限 ──────────────────────────────

struct TempRepoGuard {
    root: PathBuf,
    cache: PathBuf,
}

impl Drop for TempRepoGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.cache);
    }
}

fn git_in(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// 建本地真实 git 仓库 → 登记 verified 主仓库 → 预热 bare clone 缓存。
async fn seed_verified_repository(
    pool: &PgPool,
    project_id: Uuid,
    files: &[(&str, Vec<u8>)],
) -> (Uuid, TempRepoGuard) {
    let root = std::env::temp_dir().join(format!("ai-pm-ctx-code-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_in(&repo, &["init", "-q", "-b", "main"]);
    for (path, content) in files {
        let target = repo.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(&target, content).unwrap();
    }
    git_in(&repo, &["add", "-A"]);
    git_in(
        &repo,
        &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "seed"],
    );
    let url = format!("file://{}", repo.to_string_lossy().replace('\\', "/"));
    let repository_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO integration.project_repository \
           (id, project_id, name, url, role, status, tenant_id) \
         VALUES ($1, $2, 'ctx-code-test', $3, 'main', 'verified', $4)",
    )
    .bind(repository_id)
    .bind(project_id)
    .bind(&url)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    let cache = pm_application::repo_facts::repo_cache_dir(repository_id);
    if let Some(parent) = cache.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    pm_application::git_access::clone_bare(&url, None, &cache, StdDuration::from_secs(60))
        .await
        .unwrap();
    (repository_id, TempRepoGuard { root, cache })
}

async fn code_read_outcome(
    pool: &PgPool,
    gc: Uuid,
    acting: &pm_application::goal_chat::ActingPrincipal<'_>,
    project_id: Uuid,
    path: &str,
    max_bytes: Option<usize>,
    config: ContextProviderConfig,
) -> ReadOutcome {
    let port = Arc::new(StubPort::new());
    let ctx = ContextRuntime::new(port.clone(), ResolverRegistry::with_port(port), config);
    let mut request = serde_json::json!({
        "kind": "code_read",
        "op": "read_file",
        "project_id": project_id.to_string(),
        "ref": "main",
        "path": path,
    });
    if let Some(max) = max_bytes {
        request["max_bytes"] = serde_json::json!(max);
    }
    let (parsed, truncated) = parse_context_reads(&[request], &ctx.config);
    assert!(!truncated);
    let (outcomes, _) = execute_context_reads(
        pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        acting,
        &ctx,
        &parsed,
        truncated,
    )
    .await
    .unwrap();
    outcomes.into_iter().next().expect("one outcome")
}

/// P2-02 回归：`max_bytes` 非法值明确拒绝；合法值真实生效（决定 too_large
/// 门槛），且请求值不得突破配置上限（配置上限本身被夹到 64KB 协议硬上限）。
#[sqlx::test(migrations = "../../migrations")]
async fn code_read_max_bytes_is_enforced_and_bounded_by_hard_limit(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-P2-02").await;
    let small = vec![b'a'; 100];
    let big = vec![b'b'; HARD_CODE_MAX_FILE_BYTES + 10];
    let exact = vec![b'c'; HARD_CODE_MAX_FILE_BYTES];
    let (_repo_id, _guard) = seed_verified_repository(
        &pool,
        project_id,
        &[
            ("src/small.txt", small.clone()),
            ("src/big.txt", big),
            ("src/exact64k.txt", exact),
        ],
    )
    .await;

    // 非法值：0 → rejected invalid_max_bytes。
    let zero = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        Some(0),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(zero.status, "rejected");
    assert_eq!(zero.reason.as_deref(), Some("invalid_max_bytes"));
    assert!(zero.result.is_none());

    // 非法值：超过 64KB 硬上限（65537）→ rejected invalid_max_bytes。
    let over = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        Some(HARD_CODE_MAX_FILE_BYTES + 1),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(over.status, "rejected");
    assert_eq!(over.reason.as_deref(), Some("invalid_max_bytes"));

    // omitted：默认读上限 = 64KB；小文件完整读取。
    let omitted = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        None,
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(omitted.status, "ok", "reason: {:?}", omitted.reason);
    assert!(!omitted.truncated);
    assert_eq!(
        omitted.result.as_ref().unwrap()["snippet"],
        serde_json::json!("a".repeat(100))
    );

    // 小于配置上限：max_bytes=50 对 100 字节文件 → too_large（门槛真实生效）。
    let below = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        Some(50),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(below.status, "too_large");
    assert_eq!(below.reason.as_deref(), Some("file_exceeds_50_bytes"));
    assert!(below.result.is_none());

    // 等于 64KB：请求值合法（不被 rejected），小文件正常读取。
    let equal_ok = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        Some(HARD_CODE_MAX_FILE_BYTES),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(equal_ok.status, "ok", "reason: {:?}", equal_ok.reason);

    // 等于 64KB 对 65536 字节文件：size == 上限允许读取（截断到结果预算）。
    let equal_file = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/exact64k.txt",
        Some(HARD_CODE_MAX_FILE_BYTES),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(equal_file.status, "ok", "reason: {:?}", equal_file.reason);
    assert!(equal_file.truncated, "超过单结果字符预算必须标记 truncated");
    assert!(
        serde_json::to_string(&equal_file).unwrap().chars().count() <= HARD_READ_RESULT_MAX_CHARS
    );

    // 等于 64KB 对 65546 字节文件 → too_large，reason 反映生效上限 65536。
    let equal_too_large = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/big.txt",
        Some(HARD_CODE_MAX_FILE_BYTES),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(equal_too_large.status, "too_large");
    assert_eq!(
        equal_too_large.reason.as_deref(),
        Some("file_exceeds_65536_bytes")
    );

    // 小于配置上限（max_bytes=1000 对 65546 字节文件）→ too_large，门槛 = 1000。
    let thousand = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/big.txt",
        Some(1000),
        ContextProviderConfig::default(),
    )
    .await;
    assert_eq!(thousand.status, "too_large");
    assert_eq!(thousand.reason.as_deref(), Some("file_exceeds_1000_bytes"));

    // 请求值不得突破配置上限：配置收紧到 50 字节，请求 max_bytes=1000 →
    // 生效上限 = min(1000, 50) = 50。
    let tight_cfg = ContextProviderConfig {
        code_max_file_bytes: 50,
        ..Default::default()
    };
    let capped = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/small.txt",
        Some(1000),
        tight_cfg,
    )
    .await;
    assert_eq!(capped.status, "too_large");
    assert_eq!(capped.reason.as_deref(), Some("file_exceeds_50_bytes"));

    // 配置上限超过 64KB 硬上限时被夹回 65536（不得放宽）。
    let wide_cfg = ContextProviderConfig {
        code_max_file_bytes: 10_000_000,
        ..Default::default()
    };
    let clamped = code_read_outcome(
        &pool,
        gc,
        &acting,
        project_id,
        "src/big.txt",
        None,
        wide_cfg,
    )
    .await;
    assert_eq!(clamped.status, "too_large");
    assert_eq!(
        clamped.reason.as_deref(),
        Some("file_exceeds_65536_bytes"),
        "配置超硬上限时必须按 64KB 生效"
    );
}

// ── P2-03：单结果字符上限（所有 kind 统一）+ 整轮预算含头/分隔符/标记 ──────────

/// P2-03 回归：KB / PC / ProjC 大结果均被单条字符上限（≤3,000）安全截断并
/// 标记 `truncated=true`；未超限结果保持结构化对象原样返回。
#[sqlx::test(migrations = "../../migrations")]
async fn large_cognition_results_are_truncated_to_single_result_char_limit(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-P2-03").await;
    let limit = HARD_READ_RESULT_MAX_CHARS;

    // KB：大 summary → 截断为字符串前缀预览；中等 summary（未超限）不截断。
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-mid", "中文档", &"m".repeat(1_500));
    port.seed_kb("doc-big", "大文档", &"x".repeat(12_000));
    let ctx = stub_runtime(port);

    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-mid"})],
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
    assert_eq!(outcomes[0].status, "ok");
    assert!(!outcomes[0].truncated, "未超单结果预算不得截断");
    assert_eq!(outcomes[0].result.as_ref().unwrap()["title"], "中文档");

    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-big"})],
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
    let kb = &outcomes[0];
    assert_eq!(kb.status, "ok", "reason: {:?}", kb.reason);
    assert!(kb.truncated, "KB 超限结果必须标记 truncated");
    assert!(
        serde_json::to_string(kb).unwrap().chars().count() <= limit,
        "单条结果渲染 JSON 不得超过 {limit} 字符"
    );
    let kb_preview = kb
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    assert!(
        kb_preview.contains("xxxx"),
        "预览保留原结果前缀: {kb_preview:.80}"
    );

    // PC：provider 原文超限同样截断。
    let pc_port = Arc::new(StubPort::new().with_big_field(12_000));
    let pc_ctx = stub_runtime(pc_port);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "pc_object", "op": "read", "ref": "pc/object/obj-1"})],
        &pc_ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &pc_ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let pc = &outcomes[0];
    assert_eq!(pc.status, "ok", "reason: {:?}", pc.reason);
    assert!(pc.truncated, "PC 超限结果必须标记 truncated");
    assert!(serde_json::to_string(pc).unwrap().chars().count() <= limit);
    let pc_preview = pc
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    assert!(pc_preview.contains("pppp"), "预览保留原结果前缀");

    // ProjC：同口径。
    let projc_port = Arc::new(StubPort::new().with_big_field(12_000));
    let projc_ctx = stub_runtime(projc_port);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({
            "kind": "projc_object", "op": "read",
            "project_id": project_id.to_string(),
            "ref": "projc/object/01JABCDEF"
        })],
        &projc_ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &projc_ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let projc = &outcomes[0];
    assert_eq!(projc.status, "ok", "reason: {:?}", projc.reason);
    assert!(projc.truncated, "ProjC 超限结果必须标记 truncated");
    assert!(serde_json::to_string(projc).unwrap().chars().count() <= limit);
    let projc_preview = projc
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    assert!(projc_preview.contains("qqqq"), "预览保留原结果前缀");
}

fn synthetic_kb_outcome(index: usize, summary_len: usize) -> ReadOutcome {
    ReadOutcome {
        index,
        kind: "kb_doc".to_string(),
        op: "read".to_string(),
        status: "ok".to_string(),
        reason: None,
        result: Some(serde_json::json!({
            "ref": format!("kb/document/doc-{index}"),
            "title": format!("文档 {index}"),
            "snippet": "s".repeat(summary_len),
            "note": "权威文档片段（引用不等于采纳）",
        })),
        truncated: false,
        authorization: serde_json::json!({
            "predicate": "product_member_plus_product_project_link"
        }),
        revision: None,
        commit_sha: None,
        observed_at: chrono::Utc::now(),
    }
}

/// P2-03 回归：整轮渲染预算按最终文本计——包括不可信数据头、换行分隔符与
/// 截断标记；任何预算下输出总字符数不得超过生效的 `read_round_max_chars`。
#[test]
fn render_read_results_budget_includes_header_separators_and_truncation_marker() {
    let header = render_read_results(&[], &ContextProviderConfig::default());
    let header_len = header.chars().count();
    assert!(header.contains("不可信数据"));

    let o0 = synthetic_kb_outcome(0, 120);
    let p0 = serde_json::to_string(&o0).unwrap();
    let p0_len = p0.chars().count();
    let o1 = synthetic_kb_outcome(1, 120);
    let p1 = serde_json::to_string(&o1).unwrap();
    let p1_len = p1.chars().count();

    // 边界：预算恰好 = 头 + 1 个换行 + 第一条 payload → 第一条完整注入且
    // 总长恰等于预算（含头与分隔符）。
    let exact_budget = header_len + 1 + p0_len;
    let exact = ContextProviderConfig {
        read_round_max_chars: exact_budget,
        ..Default::default()
    };
    let rendered = render_read_results(std::slice::from_ref(&o0), &exact);
    assert_eq!(rendered.chars().count(), exact_budget);
    assert!(rendered.contains(&p0));

    // 预算 = 头 + 第一条 + 5 字符：既放不下第二条 payload，也放不下截断标记 →
    // 不得越界，也不得输出半截 payload。
    let tight_budget = header_len + 1 + p0_len + 5;
    let tight = ContextProviderConfig {
        read_round_max_chars: tight_budget,
        ..Default::default()
    };
    let rendered = render_read_results(&[o0.clone(), o1.clone()], &tight);
    assert!(rendered.chars().count() <= tight_budget);
    assert!(rendered.contains(&p0));
    assert!(!rendered.contains("doc-1"), "第二条 payload 不得半截注入");
    assert!(!rendered.contains("truncated_round_budget"));

    // 预算足以容纳截断标记（但放不下第二条 payload）→ 追加显式截断标记且
    // 总长（含标记）仍不越界。
    let marker = "{\"index\": 1, \"status\": \"truncated_round_budget\"}";
    let marker_budget = header_len + 1 + p0_len + 1 + marker.chars().count();
    assert!(
        marker_budget < header_len + 1 + p0_len + 1 + p1_len,
        "前提：该预算放不下第二条完整 payload"
    );
    let with_marker = ContextProviderConfig {
        read_round_max_chars: marker_budget,
        ..Default::default()
    };
    let rendered = render_read_results(&[o0.clone(), o1.clone()], &with_marker);
    assert_eq!(
        rendered.chars().count(),
        marker_budget,
        "头 + 分隔符 + 第一条 + 分隔符 + 标记正好等于预算"
    );
    assert!(rendered.contains(&p0));
    assert!(rendered.contains(marker), "预算不足时必须显式追加截断标记");
    assert!(!rendered.contains(&p1), "第二条 payload 不得注入");

    // 极小预算（小于头长度）：头截到预算内保留语义前缀，不输出任何 payload。
    let tiny = ContextProviderConfig {
        read_round_max_chars: 20,
        ..Default::default()
    };
    let rendered = render_read_results(std::slice::from_ref(&o0), &tiny);
    assert_eq!(rendered.chars().count(), 20);
    assert!(rendered.starts_with("【受控只读结果】"));
    assert!(rendered.ends_with('…'));
    assert!(!rendered.contains("doc-0"));
    assert!(!rendered.contains("truncated_round_budget"));
}

// ── P2-04：配置硬上限 + since 精确边界 ─────────────────────────────────────

#[test]
fn provider_config_effective_values_are_clamped_to_protocol_hard_ceilings() {
    let wide = ContextProviderConfig {
        pack_max_chars: 1_000_000,
        read_result_max_chars: 1_000_000,
        read_round_max_chars: 1_000_000,
        max_read_requests: 99,
        max_since_days: 10_000,
        code_max_file_bytes: 10_000_000,
        ..Default::default()
    };
    // 生效值在使用点即被夹到硬上限（即使调用方未调用 clamp）。
    assert_eq!(wide.effective_pack_max_chars(), HARD_PACK_MAX_CHARS);
    assert_eq!(
        wide.effective_read_result_max_chars(),
        HARD_READ_RESULT_MAX_CHARS
    );
    assert_eq!(
        wide.effective_read_round_max_chars(),
        HARD_READ_ROUND_MAX_CHARS
    );
    assert_eq!(wide.effective_max_read_requests(), HARD_MAX_READ_REQUESTS);
    assert_eq!(wide.effective_max_since_days(), HARD_MAX_SINCE_DAYS);
    assert_eq!(
        wide.effective_code_max_file_bytes(),
        HARD_CODE_MAX_FILE_BYTES
    );

    // clamp_to_hard_ceilings 将所有字段规范化到硬上限。
    let mut normalized = wide.clone();
    normalized.clamp_to_hard_ceilings();
    assert_eq!(normalized.pack_max_chars, HARD_PACK_MAX_CHARS);
    assert_eq!(normalized.read_result_max_chars, HARD_READ_RESULT_MAX_CHARS);
    assert_eq!(normalized.read_round_max_chars, HARD_READ_ROUND_MAX_CHARS);
    assert_eq!(normalized.max_read_requests, HARD_MAX_READ_REQUESTS);
    assert_eq!(normalized.max_since_days, HARD_MAX_SINCE_DAYS);
    assert_eq!(normalized.code_max_file_bytes, HARD_CODE_MAX_FILE_BYTES);

    // 收紧（低于硬上限）必须保留。
    let mut tight = ContextProviderConfig {
        pack_max_chars: 1_000,
        read_result_max_chars: 800,
        read_round_max_chars: 1_500,
        max_read_requests: 2,
        max_since_days: 30,
        code_max_file_bytes: 16 * 1024,
        ..Default::default()
    };
    tight.clamp_to_hard_ceilings();
    assert_eq!(
        (
            tight.pack_max_chars,
            tight.read_result_max_chars,
            tight.read_round_max_chars
        ),
        (1_000, 800, 1_500)
    );
    assert_eq!(
        (
            tight.max_read_requests,
            tight.max_since_days,
            tight.code_max_file_bytes
        ),
        (2, 30, 16 * 1024)
    );

    // 0 / 极小值收敛到协议下界（0 请求 / 0 字节等会被非法放大或除零的配置
    // 不得生效）；P2-03（第二轮）：单结果预算的下界是 V8 必需字段信封的
    // 最小有效值，不得再低于该值。
    let mut zero = ContextProviderConfig {
        pack_max_chars: 0,
        read_result_max_chars: 0,
        read_round_max_chars: 0,
        max_read_requests: 0,
        max_since_days: 0,
        code_max_file_bytes: 0,
        ..Default::default()
    };
    zero.clamp_to_hard_ceilings();
    assert_eq!(zero.pack_max_chars, 1);
    assert_eq!(zero.read_result_max_chars, MIN_READ_RESULT_MAX_CHARS);
    assert_eq!(zero.read_round_max_chars, 1);
    assert_eq!(zero.max_read_requests, 1);
    assert_eq!(zero.max_since_days, 0);
    assert_eq!(zero.code_max_file_bytes, 1);
}

#[test]
fn from_env_cannot_raise_protocol_hard_ceilings() {
    const KEYS: [&str; 6] = [
        "AI_PM_GOAL_CHAT_CTX_PACK_MAX_CHARS",
        "AI_PM_GOAL_CHAT_CTX_RESULT_MAX_CHARS",
        "AI_PM_GOAL_CHAT_CTX_ROUND_MAX_CHARS",
        "AI_PM_GOAL_CHAT_CTX_MAX_REQUESTS",
        "AI_PM_GOAL_CHAT_CTX_MAX_SINCE_DAYS",
        "AI_PM_GOAL_CHAT_CTX_CODE_FILE_BYTES",
    ];
    // 阶段 1：环境变量全设为远超硬上限的值 → from_env 必须夹回硬上限。
    for key in KEYS {
        std::env::set_var(
            key,
            if key.ends_with("MAX_REQUESTS") || key.ends_with("MAX_SINCE_DAYS") {
                "999"
            } else {
                "1000000"
            },
        );
    }
    let clamped = ContextProviderConfig::from_env();
    for key in KEYS {
        std::env::remove_var(key);
    }
    assert_eq!(clamped.pack_max_chars, HARD_PACK_MAX_CHARS);
    assert_eq!(clamped.read_result_max_chars, HARD_READ_RESULT_MAX_CHARS);
    assert_eq!(clamped.read_round_max_chars, HARD_READ_ROUND_MAX_CHARS);
    assert_eq!(clamped.max_read_requests, HARD_MAX_READ_REQUESTS);
    assert_eq!(clamped.max_since_days, HARD_MAX_SINCE_DAYS);
    assert_eq!(clamped.code_max_file_bytes, HARD_CODE_MAX_FILE_BYTES);

    // 阶段 2：环境变量收紧（低于硬上限）→ 生效值就是环境配置值。
    let tightened = [
        ("AI_PM_GOAL_CHAT_CTX_PACK_MAX_CHARS", "2000", 2_000usize),
        ("AI_PM_GOAL_CHAT_CTX_RESULT_MAX_CHARS", "1200", 1_200),
        ("AI_PM_GOAL_CHAT_CTX_ROUND_MAX_CHARS", "3000", 3_000),
        ("AI_PM_GOAL_CHAT_CTX_MAX_REQUESTS", "2", 2),
        ("AI_PM_GOAL_CHAT_CTX_MAX_SINCE_DAYS", "30", 30),
        ("AI_PM_GOAL_CHAT_CTX_CODE_FILE_BYTES", "4096", 4_096),
    ];
    for (key, value, _) in tightened {
        std::env::set_var(key, value);
    }
    let tightened_cfg = ContextProviderConfig::from_env();
    for (key, _, _) in tightened {
        std::env::remove_var(key);
    }
    assert_eq!(tightened_cfg.pack_max_chars, 2_000);
    assert_eq!(tightened_cfg.read_result_max_chars, 1_200);
    assert_eq!(tightened_cfg.read_round_max_chars, 3_000);
    assert_eq!(tightened_cfg.max_read_requests, 2);
    assert_eq!(tightened_cfg.max_since_days, 30);
    assert_eq!(tightened_cfg.code_max_file_bytes, 4_096);

    // 阶段 3（P2-03 第二轮）：环境值低于最小有效预算 → 规范化提升到最小值，
    // 不得以低于 V8 必需字段信封的预算生效（不静默接受必然超限的配置）。
    std::env::set_var("AI_PM_GOAL_CHAT_CTX_RESULT_MAX_CHARS", "1");
    let below_min = ContextProviderConfig::from_env();
    std::env::remove_var("AI_PM_GOAL_CHAT_CTX_RESULT_MAX_CHARS");
    assert_eq!(below_min.read_result_max_chars, MIN_READ_RESULT_MAX_CHARS);
}

/// P2-04 回归：`since` 窗口按真实时间差比较（不再被 `num_days()` 截断小数
/// 天）：90 天 + 5 小时必须拒绝；89 天 23 小时 55 分必须放行；配置中的
/// `max_since_days` 不得突破 90 天硬上限。
#[sqlx::test(migrations = "../../migrations")]
async fn since_window_uses_exact_duration_and_hard_ceiling(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-04").await;
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port.clone());
    let now = chrono::Utc::now();

    // 89 天 23 小时 55 分（< 90 天）→ 放行。
    let inside = now
        - chrono::Duration::days(89)
        - chrono::Duration::hours(23)
        - chrono::Duration::minutes(55);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({
            "kind": "work_items", "op": "list", "since": inside.to_rfc3339()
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
    assert_eq!(
        outcomes[0].status, "ok",
        "89 天 23 小时 55 分在窗口内，reason: {:?}",
        outcomes[0].reason
    );

    // 90 天 + 5 小时（旧实现 num_days() == 90 会放行）→ 拒绝。
    let outside = now - chrono::Duration::days(90) - chrono::Duration::hours(5);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({
            "kind": "work_items", "op": "list", "since": outside.to_rfc3339()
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
    assert_eq!(outcomes[0].status, "rejected");
    assert_eq!(outcomes[0].reason.as_deref(), Some("since_window_exceeded"));

    // 配置 max_since_days=365 超过硬上限 → 生效仍为 90 天：120 天前必须拒绝。
    let wide = ContextProviderConfig {
        max_since_days: 365,
        ..Default::default()
    };
    let wide_ctx = ContextRuntime::new(port.clone(), ResolverRegistry::with_port(port), wide);
    let far = now - chrono::Duration::days(120);
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({
            "kind": "work_items", "op": "list", "since": far.to_rfc3339()
        })],
        &wide_ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &wide_ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "rejected");
    assert_eq!(outcomes[0].reason.as_deref(), Some("since_window_exceeded"));
}

// ── P2-05：work_items 数据库错误不得伪装成成功空列表 ─────────────────────────

#[sqlx::test(migrations = "../../migrations")]
async fn work_items_query_failure_is_unavailable_and_does_not_block_later_requests(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-05").await;
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-1", "KB 文档", "摘要");
    let ctx = stub_runtime(port);

    // 对照：无工作项时是成功的空列表（status=ok）。
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "work_items", "op": "list"})],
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
    assert_eq!(outcomes[0].status, "ok");
    assert_eq!(
        outcomes[0].result.as_ref().unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // 注入数据库错误：重命名 work_items 查询涉及的表 → 查询失败。
    sqlx::query("ALTER TABLE delivery.requirement RENAME TO requirement_query_failure")
        .execute(&pool)
        .await
        .unwrap();

    // 同轮：work_items 映射为 unavailable/work_items_query_failed（非 ok 空列表），
    // 且后续 kb_doc 请求继续正常执行（V9：单请求失败不阻断其他请求）。
    let (parsed, truncated) = parse_context_reads(
        &[
            serde_json::json!({"kind": "work_items", "op": "list"}),
            serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-1"}),
        ],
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
        truncated,
    )
    .await
    .unwrap();
    assert_eq!(outcomes.len(), 2);
    assert_eq!(outcomes[0].status, "unavailable");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("work_items_query_failed")
    );
    assert!(outcomes[0].result.is_none(), "不得伪造空列表结果");
    assert_eq!(outcomes[1].status, "ok", "reason: {:?}", outcomes[1].reason);
    assert_eq!(outcomes[1].result.as_ref().unwrap()["title"], "KB 文档");
}

// ── P2-03（第二轮独立审查）：提前返回绕过统一限制器 + 最小有效预算 ─────────

/// 夹具：所有方法返回带超长错误码的 `Unauthorized`——模拟 provider 错误体
/// 回显把 Outcome 的 envelope 字段（reason）撑破单结果预算。
struct HugeProviderCodePort {
    code_len: usize,
}

impl HugeProviderCodePort {
    fn err(&self) -> ProviderError {
        ProviderError {
            kind: ProviderErrorKind::Unauthorized,
            code: "z".repeat(self.code_len),
        }
    }
}

#[async_trait::async_trait]
impl CognitionReadPort for HugeProviderCodePort {
    fn source_availability(&self) -> (bool, bool, bool) {
        (true, true, true)
    }

    async fn kb_list(&self, _limit: Option<u32>) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn kb_get(&self, _document_id: &str) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn pc_list(
        &self,
        _product_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn pc_get(
        &self,
        _product_id: &str,
        _object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn projc_list_projects(&self) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn projc_list(
        &self,
        _project_id: &str,
        _limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }

    async fn projc_get(
        &self,
        _project_id: &str,
        _object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        Err(self.err())
    }
}

/// Test A（P2-03 第二轮）：超长非法 kind——解析阶段即按同一 reason 码拒绝为
/// 清晰 rejected 占位；超长原文不进入 Outcome/Manifest；不触发 provider
/// 调用；outcome 满足单结果字符预算。
#[sqlx::test(migrations = "../../migrations")]
async fn oversized_invalid_kind_is_rejected_bounded_and_skips_provider(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03A").await;
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-1", "KB 文档标题", "KB 摘要正文");
    let ctx = stub_runtime(port.clone());

    let oversized_kind = "x".repeat(4_000);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({ "kind": oversized_kind, "op": "get" })],
        &ctx.config,
    );
    assert!(!truncated);
    assert!(
        matches!(parsed[0], Err("invalid_context_read_request")),
        "超长 kind 必须在解析阶段按同一既有 reason 码拒绝"
    );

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
    let o = &outcomes[0];
    assert_eq!(o.status, "rejected", "非法请求保持清晰 rejected 语义");
    assert_eq!(o.reason.as_deref(), Some("invalid_context_read_request"));
    assert_eq!(o.kind, "_invalid", "超长原文不得回显进 Outcome");
    let rendered = serde_json::to_string(o).unwrap();
    let budget = ctx.config.effective_read_result_max_chars();
    assert!(
        rendered.chars().count() <= budget,
        "outcome 必须满足单结果字符预算 {budget}（实际 {}）",
        rendered.chars().count()
    );
    let manifest_str = serde_json::to_string(&manifest).unwrap();
    assert!(
        !manifest_str.contains(&oversized_kind),
        "超长请求字段不得完整进入 Context Read Manifest"
    );
    assert_eq!(
        port.kb_calls.load(Ordering::SeqCst),
        0,
        "非法 kind 不得触发 provider 调用"
    );
    assert_eq!(port.pc_calls.load(Ordering::SeqCst), 0);
}

/// Test B（P2-03 第二轮）：超长非法 op——与 Test A 同口径。
#[sqlx::test(migrations = "../../migrations")]
async fn oversized_invalid_op_is_rejected_bounded_and_skips_provider(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03B").await;
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port.clone());

    let oversized_op = "y".repeat(4_000);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({ "kind": "kb_doc", "op": oversized_op })],
        &ctx.config,
    );
    assert!(!truncated);
    assert!(
        matches!(parsed[0], Err("invalid_context_read_request")),
        "超长 op 必须在解析阶段按同一既有 reason 码拒绝"
    );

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
    let o = &outcomes[0];
    assert_eq!(o.status, "rejected", "非法请求保持清晰 rejected 语义");
    assert_eq!(o.reason.as_deref(), Some("invalid_context_read_request"));
    assert_eq!(o.op, "_invalid", "超长原文不得回显进 Outcome");
    let rendered = serde_json::to_string(o).unwrap();
    let budget = ctx.config.effective_read_result_max_chars();
    assert!(
        rendered.chars().count() <= budget,
        "outcome 必须满足单结果字符预算 {budget}（实际 {}）",
        rendered.chars().count()
    );
    let manifest_str = serde_json::to_string(&manifest).unwrap();
    assert!(
        !manifest_str.contains(&oversized_op),
        "超长请求字段不得完整进入 Context Read Manifest"
    );
    assert_eq!(
        port.kb_calls.load(Ordering::SeqCst),
        0,
        "非法 op 不得触发 provider 调用"
    );
    assert_eq!(port.pc_calls.load(Ordering::SeqCst), 0);
}

/// Test C（P2-03 第二轮）：所有失败路径统一限长——unavailable（含 provider
/// 错误码回显超长的 envelope 字段）、rejected（非法请求占位）与授权失败
///（关联撤销 → not_found）均经同一 finalization 出口，outcome 与 Manifest
/// 均不超单结果预算。
#[sqlx::test(migrations = "../../migrations")]
async fn all_failure_paths_share_unified_budget_finalization(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-P2-03C").await;
    let limit = HARD_READ_RESULT_MAX_CHARS;

    // (1) unavailable：provider 错误码回显 4,000 字符 → reason 由统一
    //     finalization 截断压回预算；失败语义保留；truncated 披露。
    let huge = Arc::new(HugeProviderCodePort { code_len: 4_000 });
    let ctx_huge = ContextRuntime::new(
        huge.clone(),
        ResolverRegistry::with_port(huge),
        ContextProviderConfig::default(),
    );
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "search", "query": "doc"})],
        &ctx_huge.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx_huge,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let unavailable = &outcomes[0];
    assert_eq!(
        unavailable.status, "unavailable",
        "失败语义不被预算处理改写"
    );
    assert!(unavailable.truncated, "统一 finalization 的截断必须披露");
    let rendered = serde_json::to_string(unavailable).unwrap();
    assert!(
        rendered.chars().count() <= limit,
        "unavailable outcome 必须满足单结果预算（实际 {}）",
        rendered.chars().count()
    );
    assert!(
        unavailable
            .reason
            .as_deref()
            .unwrap_or_default()
            .starts_with("provider_unauthorized:"),
        "reason 保留前缀诊断可用性"
    );

    // (2) rejected（非法请求占位）与授权失败（关联撤销 → not_found）同轮
    //     执行，均经同一 finalization 出口。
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
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, _) = parse_context_reads(
        &[
            serde_json::json!({ "no_kind": true }),
            serde_json::json!({
                "kind": "projc_object", "op": "read",
                "project_id": project_id.to_string(),
                "ref": "projc/object/01JABCDEF"
            }),
        ],
        &ctx.config,
    );
    let (outcomes, manifest) = execute_context_reads(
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
    assert_eq!(outcomes[1].status, "not_found", "授权失败路径（V5）");
    for o in &outcomes {
        let rendered = serde_json::to_string(o).unwrap();
        assert!(
            rendered.chars().count() <= limit,
            "所有失败 outcome 均须满足单结果预算（实际 {}）",
            rendered.chars().count()
        );
    }
    let manifest_len = serde_json::to_string(&manifest).unwrap().chars().count();
    assert!(
        manifest_len <= 2 * limit + 512,
        "Manifest 序列化同样受统一预算约束（实际 {manifest_len}）"
    );
}

/// Test D（P2-03 第二轮，纯函数部分）：最小有效结果预算——低于最小值的配置
/// 在规范化阶段提升；最坏情形 V8 必需字段信封（result 缺席）在该预算下完整
/// 表达。
#[test]
fn min_result_budget_envelope_preserves_mandatory_v8_fields() {
    // 配置规范化：低于最小值 → 提升到 MIN_READ_RESULT_MAX_CHARS。
    let mut low = ContextProviderConfig {
        read_result_max_chars: 1,
        ..Default::default()
    };
    low.clamp_to_hard_ceilings();
    assert_eq!(low.read_result_max_chars, MIN_READ_RESULT_MAX_CHARS);

    // 直接赋值/旧调用方来源：生效访问器同样把生效值夹到最小有效预算。
    let assigned = ContextProviderConfig {
        read_result_max_chars: 1,
        ..Default::default()
    };
    assert_eq!(
        assigned.effective_read_result_max_chars(),
        MIN_READ_RESULT_MAX_CHARS,
        "生效值不得低于最小有效预算（不出现配置 1 字符却静默超限）"
    );

    // 最坏情形必需字段信封（result 缺席）：全部 V8 必需字段 + 最长合法
    // kind/op + 最长谓词 + 满长 revision/commit_sha + 最大 index + 现实长度
    // 的 reason/observed_at。
    let envelope = ReadOutcome {
        index: usize::MAX,
        kind: "project_context".to_string(),
        op: "read_file".to_string(),
        status: "unavailable".to_string(),
        reason: Some("provider_unauthorized:SOME_PROVIDER_ERROR_CODE_0123456789".to_string()),
        result: None,
        truncated: true,
        authorization: serde_json::json!({
            "predicate": "product_member_plus_product_project_link"
        }),
        revision: Some("r".repeat(64)),
        commit_sha: Some("a".repeat(40)),
        observed_at: chrono::Utc::now(),
    };
    let envelope_chars = serde_json::to_string(&envelope).unwrap().chars().count();
    assert!(
        envelope_chars < MIN_READ_RESULT_MAX_CHARS,
        "V8 必需字段信封最坏情形（{envelope_chars} 字符）必须低于最小有效预算 {MIN_READ_RESULT_MAX_CHARS}"
    );
}

/// Test D（P2-03 第二轮，DB 用例）：最小有效预算下的真实读取轮——必需字段
/// 完整保留、非必需 result 内容截断、输出不超过最终生效预算。
#[sqlx::test(migrations = "../../migrations")]
async fn minimum_budget_round_preserves_mandatory_fields_and_discloses_truncation(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03D").await;
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-min", "最小预算文档", &"c".repeat(9_000));
    let ctx = ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port),
        ContextProviderConfig {
            read_result_max_chars: 1,
            ..Default::default()
        },
    );
    // 生效预算 = 最小有效值（使用点统一夹取，不出现更低预算）。
    assert_eq!(
        ctx.config.effective_read_result_max_chars(),
        MIN_READ_RESULT_MAX_CHARS
    );

    // 超限成功读取：非必需 result 被截断为前缀预览，必需字段完整保留。
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-min"})],
        &ctx.config,
    );
    let (outcomes, manifest) = execute_context_reads(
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
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    assert!(o.truncated, "非必需 result 内容被截断");
    assert_eq!(o.kind, "kb_doc", "必需字段 kind 完整保留");
    assert_eq!(o.op, "read", "必需字段 op 完整保留");
    assert_eq!(
        o.authorization.get("predicate").and_then(|v| v.as_str()),
        Some("product_member_plus_product_project_link"),
        "必需 authorization 完整保留"
    );
    let rendered = serde_json::to_string(o).unwrap();
    let chars = rendered.chars().count();
    assert!(
        chars <= MIN_READ_RESULT_MAX_CHARS,
        "输出不得超过最终生效预算（实际 {chars} > {MIN_READ_RESULT_MAX_CHARS}）"
    );
    assert!(
        rendered.contains("observed_at"),
        "必需字段 observed_at 完整进入序列化输出"
    );
    let preview = o
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    // serde_json 默认按字典序输出对象键（note → ref → snippet → title），
    // 512 字符预览的前缀必然覆盖 ref 字段（title 位于 9,000 字符 snippet
    // 之后，本就不在最小预算的预览窗口内）。
    assert!(
        preview.contains("\"ref\":\"kb/document/doc-min\""),
        "预览保留原结果前缀"
    );
    assert!(preview.ends_with('…'), "截断以明确标记披露");
    let manifest_str = serde_json::to_string(&manifest).unwrap();
    assert!(
        manifest_str.contains("observed_at"),
        "必需字段完整进入 Context Read Manifest"
    );

    // 未超限的失败读取（provider 404）：最小预算下完整表达，不误标截断、
    // 不丢弃 reason。
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-missing"})],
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
    let miss = &outcomes[0];
    assert_eq!(miss.status, "not_found");
    assert!(!miss.truncated, "预算足以容纳必需信封时不得误标截断");
    assert_eq!(miss.reason.as_deref(), Some("provider_not_found"));
    let rendered = serde_json::to_string(miss).unwrap();
    assert!(rendered.chars().count() <= MIN_READ_RESULT_MAX_CHARS);
}

/// Test E（P2-03 第二轮）：多字节 Unicode 边界——预算口径为字符数（Unicode
/// scalar），不与字节数混用；截断只落在字符边界（不产生损坏字符）；截断
/// 标记不使最终结果超预算。
#[sqlx::test(migrations = "../../migrations")]
async fn unicode_results_truncate_on_char_boundaries_within_budget(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03E").await;
    // 𠮷（4 字节）+ 漢（3 字节）：字节长度 ≫ 字符数。
    let summary = format!("{}{}", "𠮷".repeat(1_500), "漢".repeat(1_500));

    // 默认预算（3,000 字符）：按字符数计量保留内容；按字节截断只能保留
    // <1,000 个多字节字符，此断言同时区分两种口径。
    let port = Arc::new(StubPort::new());
    port.seed_kb("doc-uni", "Unicode 文档", &summary);
    let ctx = ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port),
        ContextProviderConfig::default(),
    );
    let limit = HARD_READ_RESULT_MAX_CHARS;
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-uni"})],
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
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    assert!(o.truncated);
    let rendered = serde_json::to_string(o).unwrap();
    assert!(
        rendered.chars().count() <= limit,
        "最终序列化（含截断标记）不得超过生效预算（实际 {}）",
        rendered.chars().count()
    );
    let preview = o
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    assert!(
        !preview.contains('\u{FFFD}'),
        "按字符边界截断不得产生损坏字符"
    );
    assert!(preview.ends_with('…'), "截断以明确标记披露");
    let cjk = preview.chars().filter(|c| *c == '𠮷' || *c == '漢').count();
    assert!(
        cjk > 2_000,
        "按字符数计量保留内容（实际 {cjk}；按字节截断仅能保留 <1,000 个多字节字符）"
    );

    // 最小有效预算（512 字符）下同样成立。
    let port_min = Arc::new(StubPort::new());
    port_min.seed_kb("doc-uni-min", "Unicode 文档", &summary);
    let ctx_min = ContextRuntime::new(
        port_min.clone(),
        ResolverRegistry::with_port(port_min),
        ContextProviderConfig {
            read_result_max_chars: 1,
            ..Default::default()
        },
    );
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-uni-min"})],
        &ctx_min.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx_min,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    assert!(o.truncated);
    let rendered = serde_json::to_string(o).unwrap();
    assert!(
        rendered.chars().count() <= MIN_READ_RESULT_MAX_CHARS,
        "最小预算下最终序列化（含截断标记）同样不超预算（实际 {}）",
        rendered.chars().count()
    );
    let preview = o
        .result
        .as_ref()
        .and_then(|v| v.as_str())
        .expect("超限结果应为前缀预览字符串");
    assert!(!preview.contains('\u{FFFD}'));
    assert!(preview.ends_with('…'));
}

/// P2-03（第三轮独立审查）：provider 回传超长 `revision`——在应用边界规范化
///（截断到 `MAX_REVISION_CHARS`），截断经既有 `truncated` 语义披露；最终序列化
/// Outcome 不超过有效预算，Manifest 不再包含超长 revision，正常 revision 不受
/// 影响，V8 必需字段完整保留。
#[sqlx::test(migrations = "../../migrations")]
async fn oversized_provider_revision_is_normalized_and_disclosed(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03R").await;
    let limit = HARD_READ_RESULT_MAX_CHARS;
    let oversized_revision = "r".repeat(4_000);

    // 超长 revision：应用边界截断 + truncated 披露 + 预算满足 + Manifest 无超长原文。
    let port = Arc::new(StubPort::new().with_kb_revision(oversized_revision.clone()));
    port.seed_kb("doc-rev", "revision 测试文档", "正常摘要");
    let ctx = stub_runtime(port.clone());
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-rev"})],
        &ctx.config,
    );
    let (outcomes, manifest) = execute_context_reads(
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
    let o = &outcomes[0];
    assert_eq!(o.status, "ok", "revision 截断不改变成功状态语义");
    assert!(o.truncated, "revision 截断必须经既有 truncated 语义披露");
    assert_eq!(
        o.revision.as_ref().map(|r| r.chars().count()),
        Some(MAX_REVISION_CHARS),
        "revision 被规范化到应用边界上限"
    );
    assert!(
        o.revision.as_deref().unwrap_or_default().starts_with('r'),
        "保留 revision 前缀（溯源可用性）"
    );
    let rendered = serde_json::to_string(o).unwrap();
    assert!(
        rendered.chars().count() <= limit,
        "最终序列化 Outcome 不超过有效预算 {limit}（实际 {}）",
        rendered.chars().count()
    );
    // V8 必需字段完整保留。
    assert_eq!(o.kind, "kb_doc");
    assert_eq!(o.op, "read");
    assert_eq!(
        o.authorization.get("predicate").and_then(|v| v.as_str()),
        Some("product_member_plus_product_project_link")
    );
    let manifest_str = serde_json::to_string(&manifest).unwrap();
    assert!(
        !manifest_str.contains(&oversized_revision),
        "Manifest 不得包含超长 revision 原文"
    );
    assert!(
        manifest_str.contains("observed_at"),
        "必需字段进入 Manifest"
    );

    // 正常 revision 不受影响：完整保留、不误标截断。
    let normal_port = Arc::new(StubPort::new().with_kb_revision("rev-7c9f2a"));
    normal_port.seed_kb("doc-rev-normal", "正常 revision 文档", "正常摘要");
    let normal_ctx = ContextRuntime::new(
        normal_port.clone(),
        ResolverRegistry::with_port(normal_port),
        ContextProviderConfig::default(),
    );
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-rev-normal"})],
        &normal_ctx.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &normal_ctx,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    assert_eq!(
        o.revision.as_deref(),
        Some("rev-7c9f2a"),
        "正常 revision 完整保留"
    );
    assert!(!o.truncated, "未截断时不得误标 truncated");
}

/// P2-03（第三轮独立审查）：超长多字节 `revision` 按字符（Unicode scalar）
/// 截断——无损坏字符、边界落在完整字符上；最小有效预算下最终序列化同样
/// 不超预算。
#[sqlx::test(migrations = "../../migrations")]
async fn oversized_unicode_revision_truncates_on_char_boundaries(pool: PgPool) {
    let (gc, _subject, acting, _project) = product_fixture(&pool, "CTX-P2-03RU").await;
    // 4,000 个多字节字符（𠮷 4 字节 × 1,000 + 修 3 字节 × 3,000 = 13,000 字节）。
    let oversized = format!("{}{}", "𠮷".repeat(1_000), "修".repeat(3_000));

    let port = Arc::new(StubPort::new().with_kb_revision(oversized.clone()));
    port.seed_kb("doc-rev-uni", "Unicode revision 文档", "正常摘要");
    let ctx = stub_runtime(port.clone());
    let (parsed, _) = parse_context_reads(
        &[serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-rev-uni"})],
        &ctx.config,
    );
    let (outcomes, manifest) = execute_context_reads(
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
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    assert!(o.truncated, "revision 截断必须披露");
    let revision = o.revision.as_deref().unwrap_or_default();
    assert_eq!(revision.chars().count(), MAX_REVISION_CHARS);
    assert!(
        !revision.contains('\u{FFFD}'),
        "按字符边界截断不得产生损坏字符"
    );
    assert!(
        revision.starts_with("𠮷"),
        "截断落在完整字符边界（保留前缀为完整 Unicode scalar）"
    );
    let rendered = serde_json::to_string(o).unwrap();
    assert!(
        rendered.chars().count() <= HARD_READ_RESULT_MAX_CHARS,
        "最终序列化 Outcome 不超过有效预算（实际 {}）",
        rendered.chars().count()
    );
    assert!(
        !serde_json::to_string(&manifest)
            .unwrap()
            .contains(&oversized),
        "Manifest 不得包含超长 revision 原文"
    );

    // 最小有效预算（512 字符）下：规范化后的 revision（≤64 字符）仍在必需
    // 信封内完整表达，最终序列化不超预算。
    let port_min = Arc::new(StubPort::new().with_kb_revision(oversized));
    port_min.seed_kb("doc-rev-uni-min", "Unicode revision 文档", "正常摘要");
    let ctx_min = ContextRuntime::new(
        port_min.clone(),
        ResolverRegistry::with_port(port_min),
        ContextProviderConfig {
            read_result_max_chars: 1,
            ..Default::default()
        },
    );
    let (parsed, _) = parse_context_reads(
        &[
            serde_json::json!({"kind": "kb_doc", "op": "read", "ref": "kb/document/doc-rev-uni-min"}),
        ],
        &ctx_min.config,
    );
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        &acting,
        &ctx_min,
        &parsed,
        false,
    )
    .await
    .unwrap();
    let o = &outcomes[0];
    assert_eq!(o.status, "ok");
    let revision = o.revision.as_deref().unwrap_or_default();
    assert_eq!(revision.chars().count(), MAX_REVISION_CHARS);
    assert!(!revision.contains('\u{FFFD}'));
    let rendered = serde_json::to_string(o).unwrap();
    assert!(
        rendered.chars().count() <= MIN_READ_RESULT_MAX_CHARS,
        "最小预算下最终序列化 Outcome 同样不超预算（实际 {}）",
        rendered.chars().count()
    );
}

// ── P2-05（测试覆盖补齐）：Product/Project 两条查询路径的真实数据库失败注入 ──
//
// 注入机制与既有 `work_items_query_failure_is_unavailable_and_does_not_block_
// later_requests` 相同：`ALTER TABLE … RENAME` 让 `list_open_work_items` 的
// 目标 SQL（delivery.task / delivery.requirement / delivery.work_package 三段
// 查询）在数据库执行时报 relation 不存在——故障发生在目标查询对数据库执行的
// 时刻，而非测试数据准备、连接初始化或 fixture 创建阶段（重命名前同一路径刚
// 以非空结果成功执行，见各测试的对照断言）。重命名影响面仅限目标函数的 SQL：
// 授权重查（goal_chat/core.*）与 provider 桩读不受影响。

/// P2-05（Product Scope）：注入真实数据库执行失败后——
/// 1) `list_open_work_items` 直接调用返回 `Err`（`GoalChatError::Db`），错误
///    信息为数据库层「relation does not exist」，不得吞成 `Ok(vec![])`；
/// 2) 受控只读轮映射为 `unavailable/work_items_query_failed`（非 ok 空列表）；
/// 3) `assemble_context_pack` 向上传播错误（`?` 透传），不产出表面成功的包。
#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_work_items_db_failure_propagates_to_read_and_pack(pool: PgPool) {
    let (gc, _subject, acting, project_id) = product_fixture(&pool, "CTX-P2-05-PROD").await;
    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        "P2-05 Product 需求",
    )
    .await;
    seed_task(
        &pool,
        pm_domain::SYSTEM_TENANT,
        project_id,
        "P2-05 Product 任务",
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

    // 对照：注入前同一调用经 Product 分支查询以非空结果成功——证明随后失败
    // 只能来自注入本身（数据、连接、fixture 均正常）。
    let before = list_open_work_items(&pool, pm_domain::SYSTEM_TENANT, &scope, 10)
        .await
        .expect("注入前 Product scope 查询应成功");
    assert!(
        before.iter().any(|i| i.kind == "requirement"),
        "注入前应能看到已种子化的 Requirement"
    );
    assert!(
        before.iter().any(|i| i.kind == "task"),
        "注入前应能看到已种子化的 Task"
    );

    // 注入：重命名目标函数查询的全部三张表 → 其第一条目标 SQL 即执行失败。
    // （RENAME TO 后为不带 schema 的新表名。）
    for table in [
        "delivery.task",
        "delivery.requirement",
        "delivery.work_package",
    ] {
        let bare = table.rsplit('.').next().unwrap();
        sqlx::query(&format!("ALTER TABLE {table} RENAME TO {bare}_p2_05_gone"))
            .execute(&pool)
            .await
            .unwrap();
    }

    // 1) 直接调用：错误向上传播（Err + Db 变体 + 数据库层报错），非 Ok(vec![])。
    let direct = list_open_work_items(&pool, pm_domain::SYSTEM_TENANT, &scope, 10).await;
    let err = direct.expect_err("注入后 list_open_work_items 必须返回 Err，不得吞成空列表");
    assert!(
        matches!(err, GoalChatError::Db(_)),
        "错误应为 GoalChatError::Db（sqlx 错误透传），实际: {err}"
    );
    let err_text = err.to_string();
    println!("P2-05 Product 注入证据（目标 SQL 数据库报错）: {err_text}");
    assert!(
        err_text.contains("does not exist"),
        "错误信息应来自数据库执行目标 SQL（relation 不存在），实际: {err_text}"
    );

    // 2) 受控只读轮：显式 unavailable/work_items_query_failed，非 ok 空列表。
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({"kind": "work_items", "op": "list"})],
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
        truncated,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "unavailable");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("work_items_query_failed")
    );
    assert!(outcomes[0].result.is_none(), "不得伪造正常成功的空列表结果");

    // 3) 自动包路径：错误经 `?` 透传，assemble_context_pack 不得产出表面成功包。
    let pack_err = match assemble_context_pack(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc,
        None,
        &scope,
        &ctx,
    )
    .await
    {
        Ok(_) => panic!("注入后 assemble_context_pack 必须失败，不得产出表面成功包"),
        Err(e) => e,
    };
    assert!(
        matches!(pack_err, GoalChatError::Db(_)),
        "pack 错误应为 GoalChatError::Db，实际: {pack_err}"
    );
}

/// P2-05（Project Scope）：与 Product Scope 同口径的独立注入测试。
#[sqlx::test(migrations = "../../migrations")]
async fn project_scope_work_items_db_failure_propagates_to_read_and_pack(pool: PgPool) {
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "CTX-P2-05-PROJ".to_string(),
            project_name: "P2-05 Project scope".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let acting = human_principal(&pool).await;
    let gc = create_goal_chat(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();
    seed_requirement(
        &pool,
        pm_domain::SYSTEM_TENANT,
        boot.project_id,
        "P2-05 Project 需求",
    )
    .await;
    seed_task(
        &pool,
        pm_domain::SYSTEM_TENANT,
        boot.project_id,
        "P2-05 Project 任务",
    )
    .await;

    let scope = {
        let record = pm_application::goal_chat::load_goal_chat(&pool, &acting, gc.id)
            .await
            .unwrap();
        AuthorizedScope::resolve(&pool, pm_domain::SYSTEM_TENANT, record.owner_scope())
            .await
            .unwrap()
    };

    // 对照：注入前同一调用经 Project 分支查询（owner_project_id / project_id
    // 直查）以非空结果成功。
    let before = list_open_work_items(&pool, pm_domain::SYSTEM_TENANT, &scope, 10)
        .await
        .expect("注入前 Project scope 查询应成功");
    assert!(
        before.iter().any(|i| i.kind == "requirement"),
        "注入前应能看到已种子化的 Requirement"
    );
    assert!(
        before.iter().any(|i| i.kind == "task"),
        "注入前应能看到已种子化的 Task"
    );

    // 注入：与 Product Scope 相同机制，重命名目标函数查询的全部三张表。
    for table in [
        "delivery.task",
        "delivery.requirement",
        "delivery.work_package",
    ] {
        let bare = table.rsplit('.').next().unwrap();
        sqlx::query(&format!("ALTER TABLE {table} RENAME TO {bare}_p2_05_gone"))
            .execute(&pool)
            .await
            .unwrap();
    }

    // 1) 直接调用：错误向上传播（Err + Db 变体 + 数据库层报错），非 Ok(vec![])。
    let direct = list_open_work_items(&pool, pm_domain::SYSTEM_TENANT, &scope, 10).await;
    let err = direct.expect_err("注入后 list_open_work_items 必须返回 Err，不得吞成空列表");
    assert!(
        matches!(err, GoalChatError::Db(_)),
        "错误应为 GoalChatError::Db（sqlx 错误透传），实际: {err}"
    );
    let err_text = err.to_string();
    println!("P2-05 Project 注入证据（目标 SQL 数据库报错）: {err_text}");
    assert!(
        err_text.contains("does not exist"),
        "错误信息应来自数据库执行目标 SQL（relation 不存在），实际: {err_text}"
    );

    // 2) 受控只读轮：显式 unavailable/work_items_query_failed，非 ok 空列表。
    let port = Arc::new(StubPort::new());
    let ctx = stub_runtime(port);
    let (parsed, truncated) = parse_context_reads(
        &[serde_json::json!({"kind": "work_items", "op": "list"})],
        &ctx.config,
    );
    assert!(!truncated);
    let (outcomes, _) = execute_context_reads(
        &pool,
        pm_domain::SYSTEM_TENANT,
        gc.id,
        &acting,
        &ctx,
        &parsed,
        truncated,
    )
    .await
    .unwrap();
    assert_eq!(outcomes[0].status, "unavailable");
    assert_eq!(
        outcomes[0].reason.as_deref(),
        Some("work_items_query_failed")
    );
    assert!(outcomes[0].result.is_none(), "不得伪造正常成功的空列表结果");

    // 3) 自动包路径：错误经 `?` 透传，assemble_context_pack 不得产出表面成功包。
    let pack_err =
        match assemble_context_pack(&pool, pm_domain::SYSTEM_TENANT, gc.id, None, &scope, &ctx)
            .await
        {
            Ok(_) => panic!("注入后 assemble_context_pack 必须失败，不得产出表面成功包"),
            Err(e) => e,
        };
    assert!(
        matches!(pack_err, GoalChatError::Db(_)),
        "pack 错误应为 GoalChatError::Db，实际: {pack_err}"
    );
}
