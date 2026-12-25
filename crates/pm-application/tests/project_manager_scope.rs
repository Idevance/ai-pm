//! DEV-TASK-049：manager 判定的**目标 Project 归属 Team** 关联（服务层）。
//!
//! 受控夹具在同一租户内直接 SQL 种**两个** Team，验证 `is_project_manager`
//! 与事务内 `is_manager`（`apply_member_change`）按 `project.team_id` 目标
//! 关联裁决：Team A 的 Owner 不能管理 Team B 的项目，Team B 的 Owner 可以；
//! Project Member Owner 责任行单独不构成管理授权。
//!
//! **注意**：这只是 helper 目标关联的夹具验证——V1 生产 onboarding 仍强制
//! one-Team-per-Tenant（`team_onboarding::create_team`），本测试不声明
//! 生产环境已支持 multi-Team onboarding。

use pm_application::actor::AuditActor;
use pm_application::project_member::{apply_member_change, is_project_manager, MemberOp};
use sqlx::PgPool;
use uuid::Uuid;

fn actor(pid: Uuid) -> AuditActor {
    AuditActor {
        principal_id: pid,
        identity_id: None,
        client: None,
        auth_mode: Some("interactive".to_string()),
        claimed_device_id: None,
    }
}

/// 同租户两个 Team + 各自 Owner + 归属 Team B 的项目。
struct TwoTeamWorld {
    tenant_id: Uuid,
    #[allow(dead_code)] // Team A 仅作镜像对照，断言落在 Team B 侧
    team_a: Uuid,
    team_b: Uuid,
    owner_a: Uuid,
    owner_b: Uuid,
    project_b: Uuid,
}

async fn seed_two_teams(pool: &PgPool) -> TwoTeamWorld {
    let tenant_id: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, $1) RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(pool)
    .await
    .unwrap();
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
    let owner_a = human(pool, "owner-a").await;
    let owner_b = human(pool, "owner-b").await;
    let team_a: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'team-a') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let team_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.team (tenant_id, name) VALUES ($1, 'team-b') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    for (team, pid) in [(team_a, owner_a), (team_b, owner_b)] {
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES ($1, $2, $3, 'owner')",
        )
        .bind(team)
        .bind(pid)
        .bind(tenant_id)
        .execute(pool)
        .await
        .unwrap();
    }
    let customer: Uuid = sqlx::query_scalar(
        "INSERT INTO core.customer (tenant_id, name) VALUES ($1, 'c') RETURNING id",
    )
    .bind(tenant_id)
    .fetch_one(pool)
    .await
    .unwrap();
    let project_b: Uuid = sqlx::query_scalar(
        "INSERT INTO core.project (tenant_id, team_id, customer_id, code, name, status) \
         VALUES ($1, $2, $3, 'TB-1', 'Team B Project', 'planning') RETURNING id",
    )
    .bind(tenant_id)
    .bind(team_b)
    .bind(customer)
    .fetch_one(pool)
    .await
    .unwrap();
    TwoTeamWorld {
        tenant_id,
        team_a,
        team_b,
        owner_a,
        owner_b,
        project_b,
    }
}

/// Team A Owner ✗ / Team B Owner ✓——目标 Project 关联，Tenant 内任意
/// Team Owner 不再 Tenant-wide 生效。
#[sqlx::test(migrations = "../../migrations")]
async fn manager_resolution_targets_project_owning_team(pool: PgPool) {
    let w = seed_two_teams(&pool).await;
    assert!(
        !is_project_manager(&pool, w.tenant_id, w.project_b, w.owner_a)
            .await
            .unwrap(),
        "other-team owner must not manage team-b project"
    );
    assert!(
        is_project_manager(&pool, w.tenant_id, w.project_b, w.owner_b)
            .await
            .unwrap(),
        "owning-team owner manages the project"
    );
    // 不存在/跨租户项目 → false（不泄露存在性）。
    assert!(
        !is_project_manager(&pool, w.tenant_id, Uuid::new_v4(), w.owner_b)
            .await
            .unwrap()
    );
}

/// Project Member Owner 责任行单独不能管理（apply_member_change 事务内
/// is_manager 同口径）；owning-Team Owner 成员管理正常。
#[sqlx::test(migrations = "../../migrations")]
async fn member_change_requires_owning_team_owner_not_pm_owner_row(pool: PgPool) {
    let w = seed_two_teams(&pool).await;

    // 责任行：owner_b 的 project_member owner 行……不，构造责任行持有者 =
    // Team A Owner（有 Team 成员资格但没有 Team B 的 Owner 身份）+ 项目
    // owner 责任行。
    sqlx::query(
        "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(w.tenant_id)
    .bind(w.project_b)
    .bind(w.owner_a)
    .execute(&pool)
    .await
    .unwrap();

    // 目标成员：Team B 普通成员（满足租户成员资格前置）。
    let target: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'target-member', true) RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'member')",
    )
    .bind(w.team_b)
    .bind(target)
    .bind(w.tenant_id)
    .execute(&pool)
    .await
    .unwrap();

    // 责任行持有者（Team A Owner + 项目 owner 责任行）→ Forbidden。
    let err = apply_member_change(
        &pool,
        &actor(w.owner_a),
        w.tenant_id,
        w.project_b,
        MemberOp::Grant {
            principal_id: target,
        },
    )
    .await
    .unwrap_err();
    assert!(
        matches!(
            err,
            pm_application::project_member::ProjectMemberError::Forbidden(_)
        ),
        "responsibility row + other-team ownership must not grant: {err:?}"
    );
    // 零副作用：成员行未写入。
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.project_member WHERE project_id = $1")
            .bind(w.project_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 1, "only the responsibility row exists");

    // Team B Owner（无责任行）→ 授予成功。
    let outcome = apply_member_change(
        &pool,
        &actor(w.owner_b),
        w.tenant_id,
        w.project_b,
        MemberOp::Grant {
            principal_id: target,
        },
    )
    .await
    .expect("owning-team owner grants membership");
    assert_eq!(outcome.principal_id, target);
}
