//! DEV-TASK-038-SECURITY-05：MCP 受保护人类决策边界回归。
//!
//! 治理原则（Owner 已确认）：CPK 可以委托普通执行（DOCUMENT_WRITE 等普通文档
//! 工具），但**不得委托受保护的人类决策**——Agent / Runner / Service 不执行
//! 需要人工确认的正式决策；MCP 确认（`pm_confirm_document_proposal`）与否决
//! （`pm_veto_document_revision`）必须经过真实的人类决策通道；客户端传入的
//! `confirmed_by` / `vetoed_by` 不构成身份认证依据（T-088 §4.6）。
//!
//! 通道矩阵与 REST `require_human_decision_context`（pm-api support.rs，F-1）
//! 完全一致：`interactive` / `off`（显式 dev/test 信任域）放行；`api_key` /
//! `client_credential` / `service` / `unknown` 一律拒绝（Default Deny）。通道
//! 真源 = 鉴权层 `auth_mode`；工具层直调测试以 `HumanActor.auth_mode` 模拟
//! pm-api 的唯一生产点（与 `tests/caller_ctx.rs` 同一测试边界）。
//!
//! 关键漏洞回归（F-MCP-1）：CPK（client_credential）解析出的授权主体是**凭据
//! owner**（`device_credential::resolve` → `owner_principal_id`）——Owner 授予
//! Runner 的 CPK 会以 Owner 的真人 principal 通过 `ensure_member`（bootstrap
//! 为创建者种 `project_member(role='owner')`）与域内 `require_human`
//! （kind='human'）。修复前该调用会以 Owner 身份完成红线确认/否决；修复后
//! 通道门在任何写入/审计之前拒绝。
//!
//! 矩阵（auth_mode × 主体，可见性行均已显式种齐，拒绝只能来自通道门）：
//!
//! | auth_mode | 主体 | 期望 |
//! |---|---|---|
//! | client_credential（Owner 授予的 CPK）| Owner 真人（凭据 owner）| 拒绝（B：委托不越过人工决策边界）|
//! | client_credential（Agent 自有凭据）| Agent（含显式 project_member 行）| 拒绝（A：机器通道 Default Deny）|
//! | api_key | 人类成员 | 拒绝（携带真人 JWT 的机器凭据 ≠ 真人操作）|
//! | unknown | 人类成员 | 拒绝（fail-closed，不为旧令牌重开）|
//! | interactive | owning Team 人类成员 | 允许（真实人工通道；决策主体 = 认证调用人）|
//! | off | dev-off 人类（显式 dev/test 信任域）| 允许（与 REST off 口径一致）|

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::caller::{CallerContext, DeviceClaim, HumanActor};
use pm_application::knowledge::KnowledgeRoot;
use pm_application::knowledge_proposal::{submit_proposal, ProposalOutcome, ProposalRequest};
use pm_domain::SYSTEM_TENANT;
use pm_mcp::tools::{
    confirm_document_proposal, propose_document, submit_document, veto_document_revision,
    ConfirmDocumentProposalArgs, ProposeDocumentArgs, SubmitDocumentArgs, ToolError,
    VetoDocumentRevisionArgs,
};
use sqlx::PgPool;
use uuid::Uuid;

/// dev-off principal（auth.rs `DEV_OFF_PRINCIPAL`，pm-mcp 不依赖 pm-api，
/// 字面量与 0065 种子行对应）。
const DEV_OFF_PRINCIPAL: Uuid = Uuid::from_u128(0x00ff);

struct Fx {
    project_id: Uuid,
    /// 项目创建者真人（bootstrap `project_member(role='owner')`）。
    owner: Uuid,
    /// 项目的 ai_pm 执行主体（Agent 侧样例主体）。
    ai_pm: Uuid,
}

async fn boot(pool: &PgPool, code: &str) -> Fx {
    let outcome = bootstrap_project(
        pool,
        BootstrapRequest {
            project_code: code.to_string(),
            project_name: format!("{code} project"),
            tenant_id: SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    // interactive 通道走 TrustedHuman 口径（owning Team 有效人类成员）——
    // bootstrap 不建 team_member 行，显式种上，保证拒绝只能来自通道门。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(outcome.human_id)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    let ai_pm: Uuid = sqlx::query_scalar(
        "SELECT p.id FROM core.principal p \
           JOIN ai.project_agent_member m ON m.principal_id = p.id \
          WHERE m.project_id = $1 AND p.kind = 'ai_pm' LIMIT 1",
    )
    .bind(outcome.project_id)
    .fetch_one(pool)
    .await
    .unwrap();
    Fx {
        project_id: outcome.project_id,
        owner: outcome.human_id,
        ai_pm,
    }
}

/// 直调工具层的测试调用人（模拟 pm-api 鉴权层唯一生产点的产物）。
fn caller(auth_mode: &str, principal_id: Uuid) -> CallerContext {
    CallerContext::new(
        HumanActor {
            principal_id,
            tenant_id: SYSTEM_TENANT,
            identity_id: None,
            client: Some("sec05-test".into()),
            auth_mode: auth_mode.to_string(),
        },
        DeviceClaim::absent(),
    )
}

/// CPK（client_credential）通道：生产注入 DeviceClaim::valid + ClientChannel；
/// 归因扩展不影响本组断言，按 absent 构造（与 tools.rs test_caller 同边界）。
fn cpk_caller(owner_principal_id: Uuid) -> CallerContext {
    caller("client_credential", owner_principal_id)
}

fn temp_root() -> KnowledgeRoot {
    KnowledgeRoot::new(std::env::temp_dir().join(format!("ai-pm-sec05-{}", Uuid::new_v4())))
}

fn cleanup(root: &KnowledgeRoot) {
    let _ = std::fs::remove_dir_all(root.path());
}

fn markdown(title: &str, body: &str) -> String {
    format!("---\nsource_events:\n  - EVT-1\n---\n\n# {title}\n\n## 正文\n\n{body}\n")
}

/// 种子一个 redline_pending 提案（域服务直种，与 knowledge_v2 夹具同构）。
async fn seed_redline_proposal(
    pool: &PgPool,
    fx: &Fx,
    root: &KnowledgeRoot,
    doc_key: &str,
) -> Uuid {
    let outcome = submit_proposal(
        pool,
        root,
        ProposalRequest {
            project_id: fx.project_id,
            doc_key: doc_key.to_string(),
            doc_type: "requirement".to_string(),
            markdown: markdown(doc_key, "对外承诺，须人工事前确认。"),
            change_summary: Some("首版".to_string()),
            source_event_id: Some(Uuid::new_v4()),
            analysis_run_id: None,
            source_ref: None,
            redline_kind: Some("external_commitment".to_string()),
            base_revision_id: None,
            operation_id: format!("sec05-seed-{}-{}", doc_key, fx.project_id),
            created_by: fx.owner,
        },
    )
    .await
    .unwrap();
    let ProposalOutcome::RedlinePending { proposal_id } = outcome else {
        panic!("expected redline_pending");
    };
    proposal_id
}

/// 交互式真人通道确认（真实人工通道的种子/对照路径）→ 返回 published 修订。
async fn confirm_via_human(
    pool: &PgPool,
    fx: &Fx,
    root: &KnowledgeRoot,
    proposal_id: Uuid,
) -> Uuid {
    let outcome = confirm_document_proposal(
        pool,
        root,
        ConfirmDocumentProposalArgs {
            project_id: fx.project_id,
            proposal_id,
            confirmed_by: fx.owner,
            operation_id: format!("sec05-confirm-{proposal_id}"),
        },
        &caller("interactive", fx.owner),
    )
    .await
    .unwrap();
    let revision_id = outcome["revision_id"]
        .as_str()
        .expect("committed outcome carries revision_id")
        .to_string();
    Uuid::parse_str(&revision_id).unwrap()
}

async fn proposal_status(pool: &PgPool, proposal_id: Uuid) -> String {
    sqlx::query_scalar("SELECT status FROM ai.document_proposal WHERE id = $1")
        .bind(proposal_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn proposal_confirmed_by(pool: &PgPool, proposal_id: Uuid) -> Option<Uuid> {
    sqlx::query_scalar("SELECT redline_confirmed_by FROM ai.document_proposal WHERE id = $1")
        .bind(proposal_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn revision_status(pool: &PgPool, revision_id: Uuid) -> String {
    sqlx::query_scalar("SELECT status FROM ai.document_revision WHERE id = $1")
        .bind(revision_id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn audit_count(pool: &PgPool, project_id: Uuid, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE project_id = $1 AND action = $2",
    )
    .bind(project_id)
    .bind(action)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn audit_actor_count(
    pool: &PgPool,
    project_id: Uuid,
    action: &str,
    actor_id: Uuid,
    target_id: Uuid,
) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE project_id = $1 AND action = $2 AND actor_id = $3 AND target_id = $4",
    )
    .bind(project_id)
    .bind(action)
    .bind(actor_id)
    .bind(target_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// A：机器通道一律拒绝红线确认——即使主体是凭据 owner 真人（Owner 授予的 CPK）、
/// 人类 API Key，或带显式 project_member 行的 Agent。拒绝发生在任何状态迁移/
/// 审计落账之前：提案保持 redline_pending，`redline_confirmed_by` 不落，审计零行。
#[sqlx::test(migrations = "../../migrations")]
async fn machine_channels_cannot_confirm_redline_proposals(pool: PgPool) {
    let fx = boot(&pool, "SEC05-A").await;
    let root = temp_root();
    let proposal_id = seed_redline_proposal(&pool, &fx, &root, "REQ-SEC05-A").await;

    // Agent 自有 CPK：显式 project_member 行让 ensure_member（ExplicitGrant）
    // 放行——拒绝必须来自通道门本身，而非可见性 404。
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         SELECT tenant_id, id, $2, 'member' FROM core.project WHERE id = $1",
    )
    .bind(fx.project_id)
    .bind(fx.ai_pm)
    .execute(&pool)
    .await
    .unwrap();

    // (通道, 主体) 矩阵：client_credential×真人 owner（Owner 授予的 CPK）、
    // client_credential×Agent、api_key×真人、unknown×真人（fail-closed）。
    let attempts = [
        ("client_credential", fx.owner, "owner-granted cpk"),
        ("client_credential", fx.ai_pm, "agent-owned cpk"),
        ("api_key", fx.owner, "human api key"),
        ("unknown", fx.owner, "legacy unknown token"),
    ];
    for (auth_mode, principal, label) in attempts {
        let err = confirm_document_proposal(
            &pool,
            &root,
            ConfirmDocumentProposalArgs {
                project_id: fx.project_id,
                proposal_id,
                confirmed_by: fx.owner,
                operation_id: format!("sec05-a-{label}"),
            },
            &caller(auth_mode, principal),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(err, ToolError::Forbidden(_)),
            "{label}: expected Forbidden, got {err:?}"
        );
        assert!(
            err.to_string().contains("interactive human session"),
            "{label}: rejection must come from the channel gate, got {err}"
        );
    }

    // 无状态迁移、无确认记录、无成功审计。
    assert_eq!(proposal_status(&pool, proposal_id).await, "redline_pending");
    assert_eq!(proposal_confirmed_by(&pool, proposal_id).await, None);
    assert_eq!(
        audit_count(&pool, fx.project_id, "commit_document_revision").await,
        0
    );
    cleanup(&root);
}

/// B：Owner 授予 Runner 的 CPK 不得使 Runner 获得 Owner 的人工决策能力——
/// 同一 Owner principal，机器通道拒绝、真人交互通道允许，证明分界只在通道，
/// 且否决（veto）同样受边界保护。
#[sqlx::test(migrations = "../../migrations")]
async fn owner_granted_cpk_does_not_confer_owner_decision_power(pool: PgPool) {
    let fx = boot(&pool, "SEC05-B").await;
    let root = temp_root();
    let proposal_id = seed_redline_proposal(&pool, &fx, &root, "REQ-SEC05-B").await;

    // Owner 的 CPK（解析主体 = Owner 本人）：确认被拒。
    let err = confirm_document_proposal(
        &pool,
        &root,
        ConfirmDocumentProposalArgs {
            project_id: fx.project_id,
            proposal_id,
            confirmed_by: fx.owner,
            operation_id: "sec05-b-cpk-confirm".to_string(),
        },
        &cpk_caller(fx.owner),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::Forbidden(_)), "got {err:?}");
    assert_eq!(proposal_status(&pool, proposal_id).await, "redline_pending");

    // 对照：同一 Owner 经真实人工通道（interactive）确认成功 → 修订 published。
    let revision_id = confirm_via_human(&pool, &fx, &root, proposal_id).await;
    assert_eq!(revision_status(&pool, revision_id).await, "published");
    assert_eq!(
        proposal_confirmed_by(&pool, proposal_id).await,
        Some(fx.owner)
    );

    // 同一 CPK 对已发布修订的否决同样被拒：修订保持 published，零否决审计。
    let err = veto_document_revision(
        &pool,
        &root,
        VetoDocumentRevisionArgs {
            project_id: fx.project_id,
            revision_id,
            vetoed_by: fx.owner,
            reason: "cpk delegation must not veto".to_string(),
            operation_id: "sec05-b-cpk-veto".to_string(),
        },
        &cpk_caller(fx.owner),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, ToolError::Forbidden(_)), "got {err:?}");
    assert_eq!(revision_status(&pool, revision_id).await, "published");
    assert_eq!(
        audit_count(&pool, fx.project_id, "veto_document_revision").await,
        0
    );
    cleanup(&root);
}

/// C：客户端传入的 `confirmed_by` / `vetoed_by`（Owner ID / 其他人类 ID /
/// Agent ID）不构成身份认证依据——决策主体永远是认证调用人，审计与
/// `redline_confirmed_by` 均落在认证主体上。
#[sqlx::test(migrations = "../../migrations")]
async fn client_supplied_identity_params_cannot_authorize_decisions(pool: PgPool) {
    let fx = boot(&pool, "SEC05-C").await;
    let root = temp_root();
    // 伪造目标：另一位真人（非成员）与 Agent 主体。
    let other_human: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'other human', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let forged = [other_human, fx.ai_pm];

    for (i, claimed) in forged.iter().enumerate() {
        // 确认：claimed 身份写进参数，落账主体仍是认证调用人（fx.owner）。
        let proposal_id =
            seed_redline_proposal(&pool, &fx, &root, &format!("REQ-SEC05-C{i}")).await;
        let outcome = confirm_document_proposal(
            &pool,
            &root,
            ConfirmDocumentProposalArgs {
                project_id: fx.project_id,
                proposal_id,
                confirmed_by: *claimed,
                operation_id: format!("sec05-c-confirm-{i}"),
            },
            &caller("interactive", fx.owner),
        )
        .await
        .unwrap();
        let revision_id: Uuid = outcome["revision_id"].as_str().unwrap().parse().unwrap();
        assert_eq!(
            proposal_confirmed_by(&pool, proposal_id).await,
            Some(fx.owner)
        );
        assert_eq!(
            audit_actor_count(
                &pool,
                fx.project_id,
                "commit_document_revision",
                fx.owner,
                revision_id
            )
            .await,
            1
        );
        assert_eq!(
            audit_actor_count(
                &pool,
                fx.project_id,
                "commit_document_revision",
                *claimed,
                revision_id
            )
            .await,
            0,
            "forged identity must never become the recorded decision subject"
        );

        // 否决：同型断言——claimed vetoed_by 无授权作用。
        let outcome = veto_document_revision(
            &pool,
            &root,
            VetoDocumentRevisionArgs {
                project_id: fx.project_id,
                revision_id,
                vetoed_by: *claimed,
                reason: format!("forged vetoed_by case {i}"),
                operation_id: format!("sec05-c-veto-{i}"),
            },
            &caller("interactive", fx.owner),
        )
        .await
        .unwrap();
        assert_eq!(outcome["rolled_back_revision_id"], json_of(revision_id));
        assert_eq!(revision_status(&pool, revision_id).await, "rolled_back");
        assert_eq!(
            audit_actor_count(
                &pool,
                fx.project_id,
                "veto_document_revision",
                fx.owner,
                revision_id
            )
            .await,
            1
        );
        assert_eq!(
            audit_actor_count(
                &pool,
                fx.project_id,
                "veto_document_revision",
                *claimed,
                revision_id
            )
            .await,
            0
        );
    }
    cleanup(&root);
}

/// D：普通文档写入不回归——有效 CPK 在 DOCUMENT_WRITE 授权范围内仍可执行
/// `pm_submit_document` / `pm_propose_document`（提案允许 Agent 提交；禁止的
/// 只是受保护的确认/否决，不是整个 CPK 文档写入面）。
#[sqlx::test(migrations = "../../migrations")]
async fn normal_document_write_still_works_on_client_credential_channel(pool: PgPool) {
    let fx = boot(&pool, "SEC05-D").await;
    let root = temp_root();
    let cpk = cpk_caller(fx.owner);

    let created = submit_document(
        &pool,
        &root,
        SubmitDocumentArgs {
            project_id: fx.project_id,
            doc_key: "SEC05-D-DOC".to_string(),
            doc_type: "knowledge".to_string(),
            markdown: markdown("普通文档", "CPK 通道的普通写入保持可用。"),
            change_summary: Some("首版".to_string()),
            operation_id: "sec05-d-submit".to_string(),
        },
        &cpk,
    )
    .await
    .unwrap();
    assert!(created["revision_id"].as_str().is_some());

    let outcome = propose_document(
        &pool,
        &root,
        ProposeDocumentArgs {
            project_id: fx.project_id,
            doc_key: "SEC05-D-PROP".to_string(),
            doc_type: "requirement".to_string(),
            markdown: markdown("普通提案", "无红线声明，质量门通过即自动提交。"),
            change_summary: Some("首版".to_string()),
            source_event_id: Some(Uuid::new_v4()),
            analysis_run_id: None,
            source_ref: None,
            redline_kind: None,
            base_revision_id: None,
            operation_id: "sec05-d-propose".to_string(),
        },
        &cpk,
    )
    .await
    .unwrap();
    assert_eq!(outcome["outcome"], "committed");
    cleanup(&root);
}

/// off 通道（显式 dev/test 信任域，`ensure_off_mode_allowed` 启动守卫约束）
/// 与 REST 口径一致地放行：dev-off 人类 principal 可确认红线提案。
#[sqlx::test(migrations = "../../migrations")]
async fn off_mode_dev_channel_still_allows_protected_decisions(pool: PgPool) {
    let fx = boot(&pool, "SEC05-E").await;
    let root = temp_root();
    let proposal_id = seed_redline_proposal(&pool, &fx, &root, "REQ-SEC05-E").await;

    let outcome = confirm_document_proposal(
        &pool,
        &root,
        ConfirmDocumentProposalArgs {
            project_id: fx.project_id,
            proposal_id,
            confirmed_by: DEV_OFF_PRINCIPAL,
            operation_id: "sec05-e-off-confirm".to_string(),
        },
        &caller("off", DEV_OFF_PRINCIPAL),
    )
    .await
    .unwrap();
    assert!(outcome["revision_id"].as_str().is_some());
    let revision_id: Uuid = outcome["revision_id"].as_str().unwrap().parse().unwrap();
    assert_eq!(revision_status(&pool, revision_id).await, "published");
    cleanup(&root);
}

fn json_of(value: Uuid) -> serde_json::Value {
    serde_json::Value::String(value.to_string())
}
