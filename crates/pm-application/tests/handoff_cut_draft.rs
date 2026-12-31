//! Candidate Intake 阶段 2：Handoff Receipt → CUT 草案（0..n 条）领域测试。
//!
//! 覆盖点（IVP-AI-PM-CANDIDATE-INTAKE-001 §16.8 / §20.5 + 阶段 2 验收）：
//! - accepted receipt → 生成 1..n 条 CUT 草案：落既有 `cognition.cut`（draft）、
//!   `source_kind = candidate_intake_handoff`、`source_ref` 追溯 receipt_id /
//!   handoff_id / goal_chat_id / owner scope / content_fingerprint；
//! - 0 条结果也是「已生成」：批次落行、`generated()` 为真，重放不再调用生成；
//! - 重复/并发触发幂等：同一 receipt 仅一个批次、不产生重复 CUT、审计只落一次；
//! - 生成失败/校验失败整体回滚：不落批次/CUT/审计，可重试；
//! - 未受理（prepared）handoff → Conflict；绑定不一致 → Conflict；
//! - 授权 fail closed：非成员 404、非 human / inactive / 非交互通道 Forbidden、
//!   跨租户 404、Project 责任行不等于授权、Product 只认 owning-Team；
//! - Project 审计走 `governance.audit_log`，Product 走 `governance.tenant_audit_log`；
//! - 生成结果全部是 draft，绝不自动确认/冻结/分发。

use chrono::Utc;
use pm_application::candidate_intake::{submit_from_goal_chat, TrustedHumanContext};
use pm_application::goal_chat::discussion::{
    append_discussion_message, create_goal_chat_v04, create_subject,
    AppendDiscussionMessageRequest, CreateSubjectRequest,
};
use pm_application::goal_chat::lifecycle::{
    complete_goal_chat, create_handoff, record_handoff_receipt, CreateHandoffRequest,
    HANDOFF_CONTRACT_V1,
};
use pm_application::goal_chat::workspace::{create_output, retain_output, CreateOutputRequest};
use pm_application::goal_chat::{ActingPrincipal, CreateGoalChatRequest, OwnerScope};
use pm_application::handoff_cut_draft::{
    load_authorized_source, load_state, persist_generated_drafts, HandoffCutDraftError,
    HandoffDraftSpec, PersistOutcome, HANDOFF_CUT_SOURCE_KIND, MAX_HANDOFF_CUT_DRAFTS,
};
use pm_domain::cut_lifecycle::CutStatus;
use sqlx::PgPool;
use uuid::Uuid;

const AUDIT_ACTION: &str = "goal_chat_candidate_intake_cut_drafts_generated";
const AUDIT_TARGET_TYPE: &str = "candidate_intake_cut_draft_batch";

// ───────────────────────────────────────────── 夹具种子（沿用 candidate_intake 测试惯例）

async fn fresh_tenant(pool: &PgPool) -> (Uuid, Uuid) {
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap();
    let team: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap();
    (tenant, team)
}

async fn human(pool: &PgPool, name: &str) -> Uuid {
    sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn join_team(pool: &PgPool, tenant: Uuid, team: Uuid, principal: Uuid, role: &str) {
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, $4)",
    )
    .bind(team)
    .bind(principal)
    .bind(tenant)
    .bind(role)
    .execute(pool)
    .await
    .unwrap();
}

async fn project(pool: &PgPool, tenant: Uuid, team: Uuid, code: &str) -> Uuid {
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name, status) \
         VALUES ($1, $2, 'placeholder') RETURNING id",
    )
    .bind(tenant)
    .bind(format!("cust-{code}"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, $4, $5, 'planning') RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(customer)
    .bind(code)
    .bind(format!("Project {code}"))
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn product(pool: &PgPool, tenant: Uuid, team: Uuid, name: &str) -> Uuid {
    let key = format!(
        "P-{}",
        Uuid::new_v4().simple().to_string()[..8].to_uppercase()
    );
    sqlx::query_scalar(
        "INSERT INTO core.product (tenant_id, team_id, name, key) VALUES ($1, $2, $3, $4) RETURNING id",
    )
    .bind(tenant)
    .bind(team)
    .bind(name)
    .bind(key)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn interactive(tenant: Uuid, principal: Uuid) -> TrustedHumanContext {
    TrustedHumanContext {
        tenant_id: tenant,
        principal_id: principal,
        identity_id: None,
        auth_mode: "interactive".to_string(),
    }
}

fn acting(tenant: Uuid, principal: Uuid) -> ActingPrincipal<'static> {
    ActingPrincipal {
        tenant_id: tenant,
        principal_id: principal,
        auth_mode: "interactive",
    }
}

async fn seed_completed_handoff(
    pool: &PgPool,
    owner: Uuid,
    tenant: Uuid,
    scope: OwnerScope,
) -> (Uuid, Uuid) {
    let a = acting(tenant, owner);
    let gc = create_goal_chat_v04(
        pool,
        &a,
        CreateGoalChatRequest {
            collaboration_mode: None,
            owner_scope: scope,
        },
    )
    .await
    .unwrap();
    let (subject, _) = create_subject(
        pool,
        &a,
        gc.id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("phase2 test subject".to_string()),
            description: None,
            client_request_id: None,
        },
    )
    .await
    .unwrap();
    let outcome = append_discussion_message(
        pool,
        &a,
        gc.id,
        subject.subject_discussion_id,
        AppendDiscussionMessageRequest {
            client_submission_id: Uuid::new_v4(),
            content: "讨论内容".to_string(),
            metadata: serde_json::json!({}),
            attachments: serde_json::json!([]),
        },
    )
    .await
    .unwrap();
    let output = create_output(
        pool,
        &a,
        gc.id,
        CreateOutputRequest {
            source_subject_id: subject.id,
            source_message_ids: vec![outcome.message.id],
            title: "成果".to_string(),
            content: "成果内容".to_string(),
            maturity: Some("draft".to_string()),
        },
    )
    .await
    .unwrap();
    retain_output(pool, &a, gc.id, output.row.id).await.unwrap();
    complete_goal_chat(pool, &a, gc.id).await.unwrap();
    let handoff_id = Uuid::new_v4();
    create_handoff(
        pool,
        &a,
        gc.id,
        CreateHandoffRequest {
            handoff_id,
            selected_output_ids: vec![output.row.id],
            selected_goal_ids: vec![],
            contract_version: HANDOFF_CONTRACT_V1.to_string(),
        },
    )
    .await
    .unwrap();
    (gc.id, handoff_id)
}

/// 走完阶段 1 受理：receipt 落库 + handoff 落 accepted（§20.6 两阶段）。
async fn accept_handoff(
    pool: &PgPool,
    tenant: Uuid,
    owner: Uuid,
    gc: Uuid,
    handoff_id: Uuid,
) -> Uuid {
    let receipt = submit_from_goal_chat(pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    record_handoff_receipt(
        pool,
        &acting(tenant, owner),
        gc,
        handoff_id,
        receipt.receipt_id,
    )
    .await
    .unwrap();
    receipt.receipt_id
}

fn spec(title: &str) -> HandoffDraftSpec {
    HandoffDraftSpec {
        title: title.to_string(),
        summary: format!("{title} 摘要"),
        statement: format!("{title} 陈述正文"),
    }
}

async fn cut_count_for_tenant(pool: &PgPool, tenant: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM cognition.cut WHERE tenant_id = $1")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn batch_count(pool: &PgPool, tenant: Uuid, receipt_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM candidate_intake.cut_draft_batch \
          WHERE tenant_id = $1 AND receipt_id = $2",
    )
    .bind(tenant)
    .bind(receipt_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn link_count(pool: &PgPool, tenant: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM candidate_intake.cut_draft_link WHERE tenant_id = $1")
        .bind(tenant)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn project_action_count(pool: &PgPool, project_id: Uuid, action: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE project_id = $1 AND action = $2 AND target_type = $3",
    )
    .bind(project_id)
    .bind(action)
    .bind(AUDIT_TARGET_TYPE)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn project_audit_count(pool: &PgPool, action: &str, batch_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = $1 AND target_type = $2 AND target_id = $3",
    )
    .bind(action)
    .bind(AUDIT_TARGET_TYPE)
    .bind(batch_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn tenant_audit_count(pool: &PgPool, tenant: Uuid, action: &str, batch_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE tenant_id = $1 AND action = $2 AND target_type = $3 AND target_id = $4",
    )
    .bind(tenant)
    .bind(action)
    .bind(AUDIT_TARGET_TYPE)
    .bind(batch_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

// ───────────────────────────────────────────── Project：生成 / 追溯 / 幂等 / 审计

#[sqlx::test(migrations = "../../migrations")]
async fn project_receipt_generates_draft_cuts_and_replay_is_idempotent(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-a").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-A").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    let ctx = interactive(tenant, owner);
    let source = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .expect("authorized source");
    assert_eq!(source.receipt_id, receipt_id);
    assert_eq!(source.handoff_id, handoff_id);
    assert_eq!(source.goal_chat_id, gc);
    assert_eq!(source.owner_scope_kind(), "project");
    assert_eq!(source.owner_scope_id(), proj);
    assert_eq!(source.content_fingerprint.len(), 64);

    // 尚未生成：state 为空（GET 可显示 not_generated）。
    let before = load_state(&pool, tenant, receipt_id).await.unwrap();
    assert!(!before.generated());
    assert!(before.cuts.is_empty());

    // 首次生成 2 条 draft。
    let drafts = vec![spec("草案一"), spec("草案二")];
    let now = Utc::now();
    let outcome = persist_generated_drafts(&pool, &ctx, &source, &drafts, now)
        .await
        .unwrap();
    let PersistOutcome::Created(state) = outcome else {
        panic!("expected first generation to create the batch");
    };
    assert!(state.generated());
    assert_eq!(state.cuts.len(), 2);
    let batch_id = state.batch_id.unwrap();
    for (idx, cut) in state.cuts.iter().enumerate() {
        assert_eq!(cut.title, drafts[idx].title);
        assert_eq!(cut.status, CutStatus::Draft, "生成结果必须是 draft");
        assert_eq!(cut.source_kind, HANDOFF_CUT_SOURCE_KIND);
        assert_eq!(cut.created_by_kind, "user");
        assert_eq!(
            cut.created_by_id.as_deref(),
            Some(owner.to_string().as_str())
        );
        assert!(cut.confirmed_at.is_none());
        assert!(cut.frozen_at.is_none());
        assert!(cut.frozen_payload.is_none());
        let source_ref = cut.source_ref.as_ref().expect("source_ref 必填");
        assert_eq!(source_ref["receipt_id"], receipt_id.to_string());
        assert_eq!(source_ref["handoff_id"], handoff_id.to_string());
        assert_eq!(source_ref["goal_chat_id"], gc.to_string());
        assert_eq!(source_ref["batch_id"], batch_id.to_string());
        assert_eq!(source_ref["ordinal"], idx);
        assert_eq!(source_ref["owner_scope_kind"], "project");
        assert_eq!(source_ref["owner_scope_id"], proj.to_string());
        assert_eq!(
            source_ref["content_fingerprint"],
            source.content_fingerprint.as_str()
        );
        // payload 保持既有 CUT/AMP-1 形状（source 引用 handoff，evidence 可追溯）。
        assert_eq!(cut.payload["source"]["kind"], HANDOFF_CUT_SOURCE_KIND);
        assert_eq!(
            cut.payload["source"]["ref"]["receipt_id"],
            receipt_id.to_string()
        );
        assert_eq!(cut.payload["evidence"][0]["kind"], "conversation");
        assert_eq!(
            cut.payload["evidence"][0]["ref"]["handoff_id"],
            handoff_id.to_string()
        );
    }

    // 数据库事实：批次 1、link 2、CUT 全部 draft；审计只落 Project 管线一次。
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(link_count(&pool, tenant).await, 2);
    let draft_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM cognition.cut \
          WHERE tenant_id = $1 AND status = 'draft' AND source_kind = $2",
    )
    .bind(tenant)
    .bind(HANDOFF_CUT_SOURCE_KIND)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(draft_rows, 2);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);
    assert_eq!(
        tenant_audit_count(&pool, tenant, AUDIT_ACTION, batch_id).await,
        0
    );

    // 重复触发（同一 receipt）：返回既有批次，不新建 CUT、不重复审计。
    let replay = persist_generated_drafts(&pool, &ctx, &source, &drafts, Utc::now())
        .await
        .unwrap();
    let PersistOutcome::AlreadyGenerated(existing) = replay else {
        panic!("replay must return existing batch");
    };
    assert_eq!(existing.batch_id, Some(batch_id));
    assert_eq!(existing.cuts.len(), 2);
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(link_count(&pool, tenant).await, 2);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 2);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);

    // 服务层像 GET 一样重新读取：按 ordinal 顺序返回同一批 draft。
    let loaded = load_state(&pool, tenant, receipt_id).await.unwrap();
    assert!(loaded.generated());
    assert_eq!(loaded.batch_id, Some(batch_id));
    let titles: Vec<&str> = loaded.cuts.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, vec!["草案一", "草案二"]);

    // 受理事实保持可读且未被 CUT 生成篡改；receipt 仍可重放（不产生第二份）。
    let replay_receipt = submit_from_goal_chat(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();
    assert!(replay_receipt.replayed);
    assert_eq!(replay_receipt.receipt_id, receipt_id);
    let (state, receipt_ref): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, receipt_id FROM goal_chat.handoff \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND handoff_id = $3",
    )
    .bind(tenant)
    .bind(gc)
    .bind(handoff_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, "accepted");
    assert_eq!(receipt_ref, Some(receipt_id));
}

#[sqlx::test(migrations = "../../migrations")]
async fn zero_result_generation_is_completed_and_not_retried(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-b").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-B").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    let ctx = interactive(tenant, owner);
    let source = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();
    let outcome = persist_generated_drafts(&pool, &ctx, &source, &[], Utc::now())
        .await
        .unwrap();
    let PersistOutcome::Created(state) = outcome else {
        panic!("empty result is still a successful generation");
    };
    assert!(state.generated(), "0 条结果也视为已生成");
    assert!(state.cuts.is_empty());
    let batch_id = state.batch_id.unwrap();
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(link_count(&pool, tenant).await, 0);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 0);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);

    // 重放返回既有（空）批次，不再产生新批次或 CUT。
    let replay = persist_generated_drafts(&pool, &ctx, &source, &[spec("不应写入")], Utc::now())
        .await
        .unwrap();
    let PersistOutcome::AlreadyGenerated(existing) = replay else {
        panic!("replay must not regenerate");
    };
    assert_eq!(existing.batch_id, Some(batch_id));
    assert!(existing.cuts.is_empty());
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 0);
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);
}

// ───────────────────────────────────────────── Product：owning-Team 授权 + tenant 审计

#[sqlx::test(migrations = "../../migrations")]
async fn product_receipt_generates_draft_cuts_with_tenant_audit(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-c").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let prod = product(&pool, tenant, team, "Phase2 Product C").await;
    // Goal-chat 创建门要求 product_member；Intake/CUT 授权只认 owning-Team。
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(prod)
    .bind(owner)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Product(prod)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    let ctx = interactive(tenant, owner);
    let source = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();
    assert_eq!(source.owner_scope_kind(), "product");
    assert_eq!(source.owner_scope_id(), prod);

    let state =
        match persist_generated_drafts(&pool, &ctx, &source, &[spec("产品草案")], Utc::now())
            .await
            .unwrap()
        {
            PersistOutcome::Created(state) => state,
            _ => panic!("first generation must create"),
        };
    let batch_id = state.batch_id.unwrap();
    assert_eq!(state.cuts.len(), 1);
    let cut = &state.cuts[0];
    assert_eq!(cut.status, CutStatus::Draft);
    assert_eq!(
        cut.source_ref.as_ref().unwrap()["owner_scope_kind"],
        "product"
    );
    assert_eq!(
        cut.source_ref.as_ref().unwrap()["owner_scope_id"],
        prod.to_string()
    );

    // Product 审计落 tenant_audit_log（不走 Project audit helper）。
    assert_eq!(
        tenant_audit_count(&pool, tenant, AUDIT_ACTION, batch_id).await,
        1
    );
    let project_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = $1 AND target_type = $2 AND target_id = $3",
    )
    .bind(AUDIT_ACTION)
    .bind(AUDIT_TARGET_TYPE)
    .bind(batch_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(project_rows, 0, "Product 生成审计不得走 Project 管线");

    // 重放不重复审计、不重复 CUT。
    let replay = persist_generated_drafts(&pool, &ctx, &source, &[spec("产品草案")], Utc::now())
        .await
        .unwrap();
    assert!(matches!(replay, PersistOutcome::AlreadyGenerated(_)));
    assert_eq!(
        tenant_audit_count(&pool, tenant, AUDIT_ACTION, batch_id).await,
        1
    );
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 1);
}

// ───────────────────────────────────────────── 未受理 / 绑定不一致 / 授权拒绝

#[sqlx::test(migrations = "../../migrations")]
async fn prepared_handoff_and_unknown_handoff_rejected(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-d").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-D").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let ctx = interactive(tenant, owner);

    // 仅 prepared（未 mark-submitted / 无 accepted receipt）→ 明确 Conflict。
    let err = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Conflict("candidate_intake_receipt_not_accepted")
        ),
        "{err:?}"
    );

    // 阶段 1 receipt 已落但 handoff 引用尚未回写（中间态）仍视为未受理。
    let receipt = submit_from_goal_chat(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();
    let err = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Conflict("candidate_intake_receipt_not_accepted")
        ),
        "{err:?}"
    );
    assert_eq!(batch_count(&pool, tenant, receipt.receipt_id).await, 0);

    // 不存在 handoff → NotFound。
    let err = load_authorized_source(&pool, &ctx, gc, Uuid::new_v4())
        .await
        .unwrap_err();
    assert!(
        matches!(err, HandoffCutDraftError::NotFound("handoff_not_found")),
        "{err:?}"
    );
}

#[sqlx::test(migrations = "../../migrations")]
async fn receipt_binding_mismatch_fails_closed(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-e").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-E").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    // 篡改 receipt 行的 handoff_id 绑定，制造 receipt 与来源 handoff 不一致
    // （真实链路中唯一约束保证不会出现，此处直接注入以验证 fail closed）。
    sqlx::query(
        "UPDATE candidate_intake.handoff_receipt SET handoff_id = $2 \
          WHERE tenant_id = $1 AND id = $3",
    )
    .bind(tenant)
    .bind(Uuid::new_v4())
    .bind(receipt_id)
    .execute(&pool)
    .await
    .unwrap();

    let ctx = interactive(tenant, owner);
    let err = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Conflict("candidate_intake_receipt_binding_mismatch")
        ),
        "{err:?}"
    );
    // 绑定不一致不产生任何生成副作用。
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn authorization_fail_closed_for_outsiders_and_non_human_channels(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-f").await;
    let outsider = human(&pool, "outsider-p2-f").await;
    let inactive = human(&pool, "inactive-p2-f").await;
    join_team(&pool, tenant, team, owner, "member").await;
    join_team(&pool, tenant, team, inactive, "member").await;
    sqlx::query("UPDATE core.principal SET is_active = false WHERE id = $1")
        .bind(inactive)
        .execute(&pool)
        .await
        .unwrap();
    let proj = project(&pool, tenant, team, "CI-P2-F").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let _receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    // 非 owning-Team 成员：即使有 project_member 责任行也 404（不泄露存在性）。
    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(proj)
    .bind(outsider)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    let err = load_authorized_source(&pool, &interactive(tenant, outsider), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(err, HandoffCutDraftError::NotFound("owner_scope_not_found")),
        "{err:?}"
    );

    // 成员但 inactive → 非 active human（列表/授权均拒绝）。
    let err = load_authorized_source(&pool, &interactive(tenant, inactive), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, HandoffCutDraftError::Forbidden(_)), "{err:?}");
    // 直接以 inactive principal 作为调用者：human+active 复验失败。
    let err = load_authorized_source(
        &pool,
        &TrustedHumanContext {
            tenant_id: tenant,
            principal_id: inactive,
            identity_id: None,
            auth_mode: "interactive".to_string(),
        },
        gc,
        handoff_id,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Forbidden("candidate_intake_requires_active_human_principal")
        ),
        "{err:?}"
    );

    // 非交互人类通道（如 api_key / explicit grant）→ Forbidden。
    let err = load_authorized_source(
        &pool,
        &TrustedHumanContext {
            tenant_id: tenant,
            principal_id: owner,
            identity_id: None,
            auth_mode: "api_key".to_string(),
        },
        gc,
        handoff_id,
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Forbidden("candidate_intake_requires_interactive_human")
        ),
        "{err:?}"
    );

    // 非 human principal（agent）→ Forbidden。
    let agent: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('service', 'service-p2-f', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = load_authorized_source(&pool, &interactive(tenant, agent), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Forbidden("candidate_intake_requires_active_human_principal")
        ),
        "{err:?}"
    );

    // 跨租户：同 goal_chat/handoff id 在另一租户 → NotFound（不泄露存在性）。
    let (other_tenant, _other_team) = fresh_tenant(&pool).await;
    let err = load_authorized_source(&pool, &interactive(other_tenant, owner), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(err, HandoffCutDraftError::NotFound("handoff_not_found")),
        "{err:?}"
    );
    let err = load_authorized_source(&pool, &interactive(tenant, owner), gc, handoff_id).await;
    assert!(err.is_ok(), "原租户成员仍可读取");
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_without_owning_team_cannot_access_cut_drafts(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-g").await;
    let member_only = human(&pool, "member-only-p2-g").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let prod = product(&pool, tenant, team, "Phase2 Product G").await;
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(prod)
    .bind(owner)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(prod)
    .bind(member_only)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Product(prod)).await;
    let _receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;

    // member_only 有 product_member 行但不在 owning Team → 404 fail closed。
    let err = load_authorized_source(&pool, &interactive(tenant, member_only), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(
        matches!(err, HandoffCutDraftError::NotFound("owner_scope_not_found")),
        "{err:?}"
    );
    // owner 为 owning-Team 成员 → 可读取。
    load_authorized_source(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .expect("owning team member allowed");
}

// ───────────────────────────────────────────── 原子性：校验失败整体回滚、可重试

#[sqlx::test(migrations = "../../migrations")]
async fn invalid_draft_rolls_back_entire_batch_and_can_retry(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-h").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-H").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;
    let ctx = interactive(tenant, owner);
    let source = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();

    // 第一条合法、第二条 title 为空 → 校验失败，整批回滚（含第一条 CUT/批次/审计）。
    let bad = vec![
        spec("合法草案"),
        HandoffDraftSpec {
            title: "   ".to_string(),
            summary: String::new(),
            statement: "陈述".to_string(),
        },
    ];
    let err = persist_generated_drafts(&pool, &ctx, &source, &bad, Utc::now())
        .await
        .err()
        .expect("invalid title must fail");
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Validation("handoff_cut_draft_invalid_title")
        ),
        "{err:?}"
    );
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 0);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 0);
    assert_eq!(link_count(&pool, tenant).await, 0);
    assert_eq!(
        project_action_count(&pool, proj, AUDIT_ACTION).await,
        0,
        "校验失败不得落审计"
    );

    // 超上限（MAX + 1）→ 校验失败，不落任何行。
    let too_many: Vec<HandoffDraftSpec> = (0..=MAX_HANDOFF_CUT_DRAFTS)
        .map(|i| spec(&format!("草案-{i}")))
        .collect();
    let err = persist_generated_drafts(&pool, &ctx, &source, &too_many, Utc::now())
        .await
        .err()
        .expect("too many drafts must fail");
    assert!(
        matches!(
            err,
            HandoffCutDraftError::Validation("handoff_cut_draft_too_many")
        ),
        "{err:?}"
    );
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 0);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 0);

    // 失败后可重试：同一 receipt 重新生成一组合法草案成功。
    let outcome = persist_generated_drafts(&pool, &ctx, &source, &[spec("重试草案")], Utc::now())
        .await
        .unwrap();
    let PersistOutcome::Created(state) = outcome else {
        panic!("retry must create after rollback");
    };
    assert!(state.generated());
    assert_eq!(state.cuts.len(), 1);
    let batch_id = state.batch_id.unwrap();
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 1);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_generation_creates_single_batch_and_no_duplicate_cuts(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-p2-i").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-P2-I").await;
    let (gc, handoff_id) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let receipt_id = accept_handoff(&pool, tenant, owner, gc, handoff_id).await;
    let ctx = interactive(tenant, owner);
    let source = load_authorized_source(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap();

    let drafts = vec![spec("并发草案")];
    let first = persist_generated_drafts(&pool, &ctx, &source, &drafts, Utc::now());
    let second = persist_generated_drafts(&pool, &ctx, &source, &drafts, Utc::now());
    let (a, b) = tokio::join!(first, second);
    let a = a.expect("first generation result");
    let b = b.expect("second generation result");
    let created = matches!(a, PersistOutcome::Created(_)) as i32
        + matches!(b, PersistOutcome::Created(_)) as i32;
    let already = matches!(a, PersistOutcome::AlreadyGenerated(_)) as i32
        + matches!(b, PersistOutcome::AlreadyGenerated(_)) as i32;
    assert_eq!(created, 1, "仅一个请求可创建批次");
    assert_eq!(already, 1, "另一请求必须得到已有批次");
    let (batch_id, cuts) = match (&a, &b) {
        (PersistOutcome::Created(s), _) | (_, PersistOutcome::Created(s)) => {
            (s.batch_id.unwrap(), s.cuts.len())
        }
        _ => unreachable!(),
    };
    assert_eq!(cuts, 1);
    assert_eq!(batch_count(&pool, tenant, receipt_id).await, 1);
    assert_eq!(link_count(&pool, tenant).await, 1);
    assert_eq!(cut_count_for_tenant(&pool, tenant).await, 1);
    assert_eq!(project_audit_count(&pool, AUDIT_ACTION, batch_id).await, 1);
}
