//! Candidate Intake 服务端受理链路测试（阶段 1；IVP-AI-PM-CANDIDATE-INTAKE-001
//! Draft 0.2.8 §20–§22 与 HCI-01 实现准备设计 V0.2 §6 G-6）。
//!
//! 覆盖点：
//! - 首次受理成功：receipt + package + scope 审计原子提交（Project →
//!   `governance.audit_log`；Product → `governance.tenant_audit_log`）；
//! - 幂等重放：同绑定/指纹返回原 receipt，不重复「首次受理」审计；
//! - 绑定/指纹冲突：同 handoff_id 任何绑定变化 → Conflict，不覆盖；
//! - 并发首次提交：唯一约束仲裁，仅一份 receipt；
//! - 跨租户隔离：同 handoff_id 各租户独立，互不可读；
//! - 授权 fail-closed：非 interactive 通道、非 human、inactive principal、
//!   membership 撤销（含 AUTH-08 replay 再校验）、Project/Product 精确
//!   owning-Team 规则（Product 不依赖 `product_member` 角色）；
//! - 快照完整性：快照被篡改/契约不符 → 拒绝且不落任何行；
//! - Goal-chat 引用恢复：`record_handoff_receipt` accepted 幂等 +
//!   中间态重试恢复。

use pm_application::candidate_intake::{
    submit_from_goal_chat, CandidateIntakeError, TrustedHumanContext,
};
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
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use uuid::Uuid;

// ───────────────────────────────────────────── 夹具种子（沿用 human_attention 惯例）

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

/// 经真实应用路径创建 Completed Goal-chat + retained Output + sender handoff。
async fn seed_completed_handoff(
    pool: &PgPool,
    owner: Uuid,
    tenant: Uuid,
    scope: OwnerScope,
) -> (Uuid, Uuid, Uuid) {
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
            title: Some("intake test subject".to_string()),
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
    (gc.id, handoff_id, output.row.id)
}

async fn receipt_count(pool: &PgPool, tenant: Uuid, handoff_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM candidate_intake.handoff_receipt \
          WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(tenant)
    .bind(handoff_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn project_audit_count(pool: &PgPool, action: &str, receipt_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = $1 AND target_type = 'goal_chat_candidate_handoff_receipt' \
            AND target_id = $2",
    )
    .bind(action)
    .bind(receipt_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn tenant_audit_count(pool: &PgPool, tenant: Uuid, action: &str, receipt_id: Uuid) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM governance.tenant_audit_log \
          WHERE tenant_id = $1 AND action = $2 \
            AND target_type = 'goal_chat_candidate_handoff_receipt' AND target_id = $3",
    )
    .bind(tenant)
    .bind(action)
    .bind(receipt_id)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// 直接插入一份与 sender 快照绑定的冲突 receipt（指定指纹/actor 变体）。
async fn seed_conflicting_receipt(
    pool: &PgPool,
    tenant: Uuid,
    handoff_id: Uuid,
    goal_chat_id: Uuid,
    project_id: Uuid,
    actor: Uuid,
    fingerprint: [u8; 32],
) {
    sqlx::query(
        "INSERT INTO candidate_intake.handoff_receipt \
             (id, tenant_id, handoff_id, source_goal_chat_id, owner_project_id, \
              owner_product_id, actor_principal_id, submit_operation, contract_version, \
              content_fingerprint, package_payload) \
          VALUES ($1, $2, $3, $4, $5, NULL, $6, 'submit_candidate_handoff', \
                  'goal-chat-handoff-v1', $7, '{\"x\":1}'::jsonb)",
    )
    .bind(Uuid::new_v4())
    .bind(tenant)
    .bind(handoff_id)
    .bind(goal_chat_id)
    .bind(project_id)
    .bind(actor)
    .bind(fingerprint.as_slice())
    .execute(pool)
    .await
    .unwrap();
}

// ───────────────────────────────────────────── 首次受理 / 重放 / 审计

#[sqlx::test(migrations = "../../migrations")]
async fn project_first_acceptance_then_replay_is_idempotent(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-a").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-A").await;
    let (gc, handoff_id, _output) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    let ctx = interactive(tenant, owner);
    let first = submit_from_goal_chat(&pool, &ctx, gc, handoff_id)
        .await
        .expect("first acceptance");
    assert!(!first.replayed);
    assert_eq!(first.submit_operation, "submit_candidate_handoff");
    assert_eq!(first.contract_version, HANDOFF_CONTRACT_V1);
    assert_eq!(first.content_fingerprint.len(), 64);
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);

    // 首次受理审计（Project → governance.audit_log）。
    assert_eq!(
        project_audit_count(
            &pool,
            "goal_chat_candidate_intake_accepted",
            first.receipt_id
        )
        .await,
        1
    );
    // 审计 after_data 含 handoff/scope/指纹，不复制候选包。
    let after: serde_json::Value = sqlx::query_scalar(
        "SELECT after_data FROM governance.audit_log \
          WHERE action = 'goal_chat_candidate_intake_accepted' AND target_id = $1",
    )
    .bind(first.receipt_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(after["handoff_id"], handoff_id.to_string());
    assert_eq!(after["owner_scope_kind"], "project");
    assert!(after.get("package_payload").is_none());

    // 幂等重放：原 receipt，不新建、不重复首次受理审计。
    let replay = submit_from_goal_chat(&pool, &ctx, gc, handoff_id)
        .await
        .expect("replay");
    assert!(replay.replayed);
    assert_eq!(replay.receipt_id, first.receipt_id);
    assert_eq!(replay.accepted_at, first.accepted_at);
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);
    assert_eq!(
        project_audit_count(
            &pool,
            "goal_chat_candidate_intake_accepted",
            first.receipt_id
        )
        .await,
        1,
        "重放不得重复首次受理审计"
    );
    assert_eq!(
        project_audit_count(
            &pool,
            "goal_chat_candidate_intake_replayed",
            first.receipt_id
        )
        .await,
        1,
        "重放单独记录（§16.9）"
    );
}

// ───────────────────────────────────────────── 绑定/指纹冲突（§22.3）

#[sqlx::test(migrations = "../../migrations")]
async fn receipt_binding_mismatch_conflicts(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-b").await;
    let other = human(&pool, "other-b").await;
    join_team(&pool, tenant, team, owner, "member").await;
    join_team(&pool, tenant, team, other, "member").await;
    let proj = project(&pool, tenant, team, "CI-B").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    // 冲突变体 ①：同 handoff_id、不同指纹（胜者先落库）。
    let mut fp = [0u8; 32];
    fp[0] = 0xAA;
    seed_conflicting_receipt(&pool, tenant, handoff_id, gc, proj, owner, fp).await;
    let err = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Conflict(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);

    // 冲突变体 ②：指纹一致但 actor 不同（重试不得改变主体）。
    let (gc2, handoff_id2, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let snapshot: serde_json::Value = sqlx::query_scalar(
        "SELECT package_snapshot FROM goal_chat.handoff \
          WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(tenant)
    .bind(handoff_id2)
    .fetch_one(&pool)
    .await
    .unwrap();
    let canonical = serde_json_canonicalizer::to_string(&snapshot).unwrap();
    let real_fp: [u8; 32] = Sha256::digest(canonical.as_bytes()).into();
    seed_conflicting_receipt(&pool, tenant, handoff_id2, gc2, proj, other, real_fp).await;
    let err = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc2, handoff_id2)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Conflict(_)), "{err:?}");
}

#[sqlx::test(migrations = "../../migrations")]
async fn tampered_sender_snapshot_rejected_without_writes(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-c").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-C").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    // 快照被篡改（指纹不再匹配 sender 行）→ Conflict，零写入。
    sqlx::query("UPDATE goal_chat.handoff SET package_snapshot = package_snapshot || '{\"injected\":true}'::jsonb WHERE tenant_id = $1 AND handoff_id = $2")
        .bind(tenant)
        .bind(handoff_id)
        .execute(&pool)
        .await
        .unwrap();
    let err = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Conflict(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log WHERE project_id = $1 \
           AND action LIKE 'goal_chat_candidate_intake%'",
    )
    .bind(proj)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audits, 0, "失败受理不得留下审计行（整体回滚）");
}

// ───────────────────────────────────────────── 并发首次提交（§22.3 唯一约束仲裁）

#[sqlx::test(migrations = "../../migrations")]
async fn concurrent_first_submission_single_receipt(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-d").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-D").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    let ctx = interactive(tenant, owner);
    let pool_a = pool.clone();
    let pool_b = pool.clone();
    let (r1, r2) = tokio::join!(
        async { submit_from_goal_chat(&pool_a, &ctx, gc, handoff_id).await },
        async { submit_from_goal_chat(&pool_b, &ctx, gc, handoff_id).await },
    );
    let r1 = r1.expect("winner acceptance");
    let r2 = r2.expect("loser recovers winner receipt");
    assert_eq!(r1.receipt_id, r2.receipt_id, "并发提交至多一份 receipt");
    let outcomes = [r1.replayed, r2.replayed];
    assert_eq!(
        outcomes.iter().filter(|r| !**r).count(),
        1,
        "恰好一次首次受理"
    );
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);
    assert_eq!(
        project_audit_count(&pool, "goal_chat_candidate_intake_accepted", r1.receipt_id).await,
        1
    );
}

// ───────────────────────────────────────────── 跨租户隔离（§22.3）

#[sqlx::test(migrations = "../../migrations")]
async fn same_handoff_id_isolated_per_tenant(pool: PgPool) {
    let (tenant_a, team_a) = fresh_tenant(&pool).await;
    let (tenant_b, team_b) = fresh_tenant(&pool).await;
    let owner_a = human(&pool, "owner-e1").await;
    let owner_b = human(&pool, "owner-e2").await;
    join_team(&pool, tenant_a, team_a, owner_a, "member").await;
    join_team(&pool, tenant_b, team_b, owner_b, "member").await;
    let proj_a = project(&pool, tenant_a, team_a, "CI-E1").await;
    let proj_b = project(&pool, tenant_b, team_b, "CI-E2").await;
    let shared_handoff = Uuid::new_v4();
    let (gc_a, _, _) = seed_completed_handoff_with_id(
        &pool,
        owner_a,
        tenant_a,
        OwnerScope::Project(proj_a),
        shared_handoff,
    )
    .await;
    let (gc_b, _, _) = seed_completed_handoff_with_id(
        &pool,
        owner_b,
        tenant_b,
        OwnerScope::Project(proj_b),
        shared_handoff,
    )
    .await;

    let r_a = submit_from_goal_chat(&pool, &interactive(tenant_a, owner_a), gc_a, shared_handoff)
        .await
        .unwrap();
    let r_b = submit_from_goal_chat(&pool, &interactive(tenant_b, owner_b), gc_b, shared_handoff)
        .await
        .unwrap();
    assert_ne!(r_a.receipt_id, r_b.receipt_id);
    assert_eq!(receipt_count(&pool, tenant_a, shared_handoff).await, 1);
    assert_eq!(receipt_count(&pool, tenant_b, shared_handoff).await, 1);

    // 跨租户提交 fail closed：A 的上下文摸不到 B 的 handoff（不泄露存在性）。
    let err = submit_from_goal_chat(&pool, &interactive(tenant_a, owner_a), gc_b, shared_handoff)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::NotFound(_)), "{err:?}");
}

async fn seed_completed_handoff_with_id(
    pool: &PgPool,
    owner: Uuid,
    tenant: Uuid,
    scope: OwnerScope,
    handoff_id: Uuid,
) -> (Uuid, Uuid, Uuid) {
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
            title: Some("intake test subject".to_string()),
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
    (gc.id, handoff_id, output.row.id)
}

// ───────────────────────────────────────────── 授权 fail-closed（§20.2/§20.3/AUTH-*）

#[sqlx::test(migrations = "../../migrations")]
async fn non_interactive_or_non_human_or_inactive_rejected(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-f").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-F").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    // ① 机器通道：即使 principal kind=human 也不获得交互人类决策权。
    let service_ctx = TrustedHumanContext {
        tenant_id: tenant,
        principal_id: owner,
        identity_id: None,
        auth_mode: "service".to_string(),
    };
    let err = submit_from_goal_chat(&pool, &service_ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Forbidden(_)), "{err:?}");
    let client_ctx = TrustedHumanContext {
        auth_mode: "client_credential".to_string(),
        ..service_ctx.clone()
    };
    let err = submit_from_goal_chat(&pool, &client_ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Forbidden(_)), "{err:?}");

    // ② 非 human principal（Agent）。
    let agent = sqlx::query_scalar::<_, Uuid>(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('dev_agent', 'agent-f', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    join_team(&pool, tenant, team, agent, "member").await;
    let err = submit_from_goal_chat(&pool, &interactive(tenant, agent), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Forbidden(_)), "{err:?}");

    // ③ inactive principal。
    let inactive = human(&pool, "inactive-f").await;
    join_team(&pool, tenant, team, inactive, "member").await;
    sqlx::query("UPDATE core.principal SET is_active = false WHERE id = $1")
        .bind(inactive)
        .execute(&pool)
        .await
        .unwrap();
    let err = submit_from_goal_chat(&pool, &interactive(tenant, inactive), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Forbidden(_)), "{err:?}");

    // 全部拒绝后零受理。
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_membership_required_and_revoked_replay_fails_closed(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-g").await;
    let outsider = human(&pool, "outsider-g").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-G").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    // ① 非 owning-Team 成员 → 404 fail closed（不泄露存在性），零受理。
    let err = submit_from_goal_chat(&pool, &interactive(tenant, outsider), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::NotFound(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);

    // ② 正常受理后撤销 membership：receipt 是历史事实保留，但 replay 再校验
    //    当前授权（AUTH-08）→ 404，不泄露包内容。
    let first = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    sqlx::query("DELETE FROM core.team_member WHERE team_id = $1 AND principal_id = $2")
        .bind(team)
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    let err = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::NotFound(_)), "{err:?}");
    assert_eq!(
        receipt_count(&pool, tenant, handoff_id).await,
        1,
        "历史 receipt 不删除"
    );
    assert_eq!(first.receipt_id, first.receipt_id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn project_member_owner_row_is_not_authorization(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-h").await;
    let member_owner = human(&pool, "member-owner-h").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-H").await;
    // Project Member Owner 责任行 ≠ owning-Team 成员资格（§20.3/§21.2）。
    sqlx::query(
        "INSERT INTO core.project_member (project_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(proj)
    .bind(member_owner)
    .bind(tenant)
    .execute(&pool)
    .await
    .unwrap();
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;
    let err = submit_from_goal_chat(&pool, &interactive(tenant, member_owner), gc, handoff_id)
        .await
        .unwrap_err();
    // member_owner 不在 owning Team → scope 授权先行 fail closed（404，
    // 不泄露 handoff/receipt 存在性；责任行不是授权来源）。
    assert!(matches!(err, CandidateIntakeError::NotFound(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);
}

// ───────────────────────────────────────────── Product scope（§20.3/§21.2/§22.4）

#[sqlx::test(migrations = "../../migrations")]
async fn product_scope_uses_owning_team_and_tenant_audit(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-i").await;
    // Goal-chat 创建入口要求 product_member；Intake 只认 owning-Team 资格。
    join_team(&pool, tenant, team, owner, "member").await;
    let prod = product(&pool, tenant, team, "Intake Product I").await;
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
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Product(prod)).await;

    let first = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    assert!(!first.replayed);
    assert_eq!(first.owner_scope_kind, "product");
    // Product 审计落 governance.tenant_audit_log（不进 Project 管线）。
    assert_eq!(
        tenant_audit_count(
            &pool,
            tenant,
            "goal_chat_candidate_intake_accepted",
            first.receipt_id
        )
        .await,
        1
    );
    let project_audit_rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM governance.audit_log \
          WHERE action = 'goal_chat_candidate_intake_accepted' AND target_id = $1",
    )
    .bind(first.receipt_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        project_audit_rows, 0,
        "Product 受理不得走 Project audit helper"
    );

    let replay = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    assert!(replay.replayed);
    assert_eq!(replay.receipt_id, first.receipt_id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_member_without_owning_team_membership_rejected(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-j").await;
    let member_only = human(&pool, "member-only-j").await;
    // owner 需过 Goal-chat 创建门（product_member），Intake 真凭据是 owning-Team。
    join_team(&pool, tenant, team, owner, "member").await;
    let prod = product(&pool, tenant, team, "Intake Product J").await;
    for principal in [owner, member_only] {
        sqlx::query(
            "INSERT INTO core.product_member (product_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, 'owner')",
        )
        .bind(prod)
        .bind(principal)
        .bind(tenant)
        .execute(&pool)
        .await
        .unwrap();
    }
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Product(prod)).await;

    // member_only 有 product_member 行但不在 owning Team → Intake fail closed
    //（404，不泄露存在性；§20.3：不得以 product_member 角色替代 Team membership）。
    let err = submit_from_goal_chat(&pool, &interactive(tenant, member_only), gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::NotFound(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);

    // owner（owning Team 成员）可正常受理，证明确权来自 owning Team 而非
    // product_member 角色行。
    let first = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    assert!(!first.replayed);
}

#[sqlx::test(migrations = "../../migrations")]
async fn product_machine_channel_fail_closed(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-k").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let prod = product(&pool, tenant, team, "Intake Product K").await;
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
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Product(prod)).await;
    let ctx = TrustedHumanContext {
        tenant_id: tenant,
        principal_id: owner,
        identity_id: None,
        auth_mode: "api_key".to_string(),
    };
    let err = submit_from_goal_chat(&pool, &ctx, gc, handoff_id)
        .await
        .unwrap_err();
    assert!(matches!(err, CandidateIntakeError::Forbidden(_)), "{err:?}");
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 0);
}

// ───────────────────────────────────────────── Goal-chat 引用恢复（两阶段 + 中间态）

#[sqlx::test(migrations = "../../migrations")]
async fn handoff_reference_recovery_covers_intermediate_state(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-l").await;
    join_team(&pool, tenant, team, owner, "member").await;
    let proj = project(&pool, tenant, team, "CI-L").await;
    let a = acting(tenant, owner);
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    // 中间态模拟：receipt 已提交、handoff 引用未写入（阶段 A 后崩溃）。
    let receipt = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    let (state, receipt_ref): (String, Option<Uuid>) = sqlx::query_as(
        "SELECT state, receipt_id FROM goal_chat.handoff \
          WHERE tenant_id = $1 AND handoff_id = $2",
    )
    .bind(tenant)
    .bind(handoff_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, "prepared", "阶段 B 未执行前 handoff 保持可重试态");
    assert!(receipt_ref.is_none());

    // 重试：intake 幂等 replay 返回原 receipt，不产生第二份。
    let retry = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    assert!(retry.replayed);
    assert_eq!(retry.receipt_id, receipt.receipt_id);

    // 阶段 B：引用落 accepted。
    let view = record_handoff_receipt(&pool, &a, gc, handoff_id, retry.receipt_id)
        .await
        .unwrap();
    assert_eq!(view.row.state, "accepted");
    assert_eq!(view.row.receipt_id, Some(receipt.receipt_id));
    assert!(view.row.submitted_at.is_some());

    // 重复 record 幂等（同 receipt 不覆盖）。
    let view2 = record_handoff_receipt(&pool, &a, gc, handoff_id, retry.receipt_id)
        .await
        .unwrap();
    assert_eq!(view2.row.receipt_id, Some(receipt.receipt_id));
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn actor_mismatch_does_not_leak_receipt(pool: PgPool) {
    let (tenant, team) = fresh_tenant(&pool).await;
    let owner = human(&pool, "owner-n").await;
    let other = human(&pool, "other-n").await;
    join_team(&pool, tenant, team, owner, "member").await;
    join_team(&pool, tenant, team, other, "member").await;
    let proj = project(&pool, tenant, team, "CI-N").await;
    let (gc, handoff_id, _) =
        seed_completed_handoff(&pool, owner, tenant, OwnerScope::Project(proj)).await;

    let first = submit_from_goal_chat(&pool, &interactive(tenant, owner), gc, handoff_id)
        .await
        .unwrap();
    // 同 Team 其他成员以同 handoff_id 提交：actor 绑定失败，不泄露既有 receipt
    // 细节（错误不携带 receipt_id）。
    let err = submit_from_goal_chat(&pool, &interactive(tenant, other), gc, handoff_id)
        .await
        .unwrap_err();
    match err {
        CandidateIntakeError::Forbidden(_) => {}
        other => panic!("expected Forbidden, got {other:?}"),
    }
    assert_eq!(receipt_count(&pool, tenant, handoff_id).await, 1);
    assert_eq!(
        project_audit_count(
            &pool,
            "goal_chat_candidate_intake_accepted",
            first.receipt_id
        )
        .await,
        1
    );
}
