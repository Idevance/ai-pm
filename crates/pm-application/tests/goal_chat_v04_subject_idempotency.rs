//! DEV-TASK-176 / PR #95 独立评审 F-02 整改回归。
//!
//! Subject 幂等重放必须绑定请求内容：同 (tenant, goal_chat, client_request_id)
//! 且语义字段（derived_from_subject_id / title / description）完全一致 → 返回
//! 原有 Subject（正常重放）；任何字段不同 → 显式 `idempotency_conflict`，
//! 绝不静默返回他人请求的 Subject。作用域（tenant/goal_chat）由重放查找的
//! WHERE 限定，跨 GoalChat / 跨租户不得命中或绕过授权。

use pm_application::bootstrap::{bootstrap_project, BootstrapRequest};
use pm_application::goal_chat::discussion::{
    create_goal_chat_v04, create_subject, CreateSubjectRequest,
};
use pm_application::goal_chat::{
    ActingPrincipal, CreateGoalChatRequest, GoalChatError, OwnerScope,
};
use sqlx::PgPool;
use uuid::Uuid;

struct Fixture {
    gc_id: Uuid,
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
         VALUES ($1, 'human', 'subject-idempotency-test', true)",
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
    let gc = create_goal_chat_v04(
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

/// 断言错误为既有幂等冲突码（409 idempotency_conflict）。
fn expect_idempotency_conflict(error: GoalChatError) {
    assert!(
        matches!(error, GoalChatError::Conflict("idempotency_conflict")),
        "expected Conflict(idempotency_conflict), got {error:?}"
    );
}

async fn seed_parent_subject(pool: &PgPool, fx: &Fixture) -> Uuid {
    let (subject, _) = create_subject(
        pool,
        &acting_of(fx),
        fx.gc_id,
        pm_application::goal_chat::discussion::CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("parent".to_string()),
            description: None,
            client_request_id: None,
        },
    )
    .await
    .unwrap();
    subject.id
}

#[sqlx::test(migrations = "../../migrations")]
async fn first_request_creates_subject_and_exact_replay_returns_it(pool: PgPool) {
    let fx = fixture(&pool, "idem-first-replay").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    // 1. 首次请求创建 Subject。
    let (subject, replay) = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();
    assert!(!replay);

    // 2. 完全一致的重放返回同一 Subject 且指示 replay。
    let (replayed, replay) = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();
    assert!(replay);
    assert_eq!(replayed.id, subject.id);

    // title 按落库归一化（trim）比对：仅空白差异仍是同一语义请求。
    let (trimmed, replay) = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("  alpha  ".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();
    assert!(replay);
    assert_eq!(trimmed.id, subject.id);

    // 库里只有一行：重放不产生新 Subject。
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND client_request_id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(fx.gc_id)
    .bind(key)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_key_with_different_title_is_rejected(pool: PgPool) {
    let fx = fixture(&pool, "idem-title").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    let error = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("beta".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    expect_idempotency_conflict(error);
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_key_with_different_description_is_rejected(pool: PgPool) {
    let fx = fixture(&pool, "idem-description").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    let error = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("different".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    expect_idempotency_conflict(error);

    // 描述有/无也是不同语义。
    let error = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    expect_idempotency_conflict(error);
}

#[sqlx::test(migrations = "../../migrations")]
async fn same_key_with_different_parent_subject_is_rejected(pool: PgPool) {
    let fx = fixture(&pool, "idem-parent").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    let parent = seed_parent_subject(&pool, &fx).await;

    // 无父 → 有父：不同语义。
    let error = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: Some(parent),
            title: Some("alpha".to_string()),
            description: Some("desc".to_string()),
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    expect_idempotency_conflict(error);
}

#[sqlx::test(migrations = "../../migrations")]
async fn parent_change_between_replays_is_rejected(pool: PgPool) {
    let fx = fixture(&pool, "idem-parent-change").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();
    let parent_a = seed_parent_subject(&pool, &fx).await;
    let parent_b = seed_parent_subject(&pool, &fx).await;

    create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: Some(parent_a),
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    let error = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: Some(parent_b),
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    expect_idempotency_conflict(error);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_goal_chat_reuse_cannot_return_another_scope_subject(pool: PgPool) {
    let fx = fixture(&pool, "idem-cross-gc").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    let (first, _) = create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    // 同租户另一个 GoalChat：同一键不命中他处 Subject，按新请求创建自己的行。
    let boot = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "idem-cross-gc-2".to_string(),
            project_name: "idem-cross-gc-2".to_string(),
            tenant_id: pm_domain::SYSTEM_TENANT,
            team_id: pm_domain::FIXTURE_TEAM,
        },
    )
    .await
    .unwrap();
    let gc2 = create_goal_chat_v04(
        &pool,
        &acting,
        CreateGoalChatRequest {
            owner_scope: OwnerScope::Project(boot.project_id),
            collaboration_mode: None,
        },
    )
    .await
    .unwrap();

    let (second, replay) = create_subject(
        &pool,
        &acting,
        gc2.id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();
    assert!(!replay, "cross-GoalChat reuse must not be a replay");
    assert_ne!(second.id, first.id);
    // 第二个 GoalChat 中的 Subject 属于它自己，不是第一个 GoalChat 的行。
    let owner: Uuid = sqlx::query_scalar(
        "SELECT goal_chat_id FROM goal_chat.subject \
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(second.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(owner, gc2.id);
}

#[sqlx::test(migrations = "../../migrations")]
async fn cross_tenant_reuse_cannot_return_or_bypass_any_scope(pool: PgPool) {
    let fx = fixture(&pool, "idem-cross-tenant").await;
    let acting = acting_of(&fx);
    let key = Uuid::new_v4();

    create_subject(
        &pool,
        &acting,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap();

    // 其他租户（不存在的 GoalChat id 在该租户下不可见）：统一 404，不泄露
    // 失败原因，更不能返回本租户 Subject 或创建越权数据。
    let foreign = ActingPrincipal {
        tenant_id: Uuid::new_v4(),
        principal_id: fx.principal_id,
        auth_mode: "interactive",
    };
    let error = create_subject(
        &pool,
        &foreign,
        fx.gc_id,
        CreateSubjectRequest {
            derived_from_subject_id: None,
            title: Some("alpha".to_string()),
            description: None,
            client_request_id: Some(key),
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(error, GoalChatError::NotFound("goal_chat_not_found")),
        "cross-tenant reuse must be a tenant-scoped 404, got {error:?}"
    );

    // 本租户的幂等行未被污染。
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM goal_chat.subject \
          WHERE tenant_id = $1 AND goal_chat_id = $2 AND client_request_id = $3",
    )
    .bind(pm_domain::SYSTEM_TENANT)
    .bind(fx.gc_id)
    .bind(key)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
}
