//! Fixture/Bootstrap 安全收紧（V1/V2，TEAM-COLLAB-GREENFIELD-002 / DEV-TASK-030）。
//!
//! V1：`core.fixture_team_id(uuid)` 是测试/本地种子专用夹具锚——本文件证明
//! （migration 0066）它已非 PUBLIC 可执行、保持 SECURITY INVOKER，普通运行时
//! 主体不能再调用它为任意租户铸造 fixture Team（属主角色仍可执行，夹具不受
//! 影响）。
//!
//! V2：bootstrap 合成路径原先对「Team 不存在」惰性回退
//! `core.fixture_team_id(tenant)`——运行时代码因此成为夹具函数的合法调用方。
//! 回退已移除：所有 bootstrap 路径都要求 owning Team 事先存在于本租户，
//! bootstrap 不再是 Tenant 引导 API。

use pm_application::bootstrap::{bootstrap_project, BootstrapError, BootstrapRequest};
use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = "../../migrations")]
async fn bootstrap_without_existing_team_fails_closed(pool: PgPool) {
    // 全新租户 + 不存在的 Team：合成路径（旧回退点）现在同样 fail-closed，
    // 且不产生 fixture Team / 合成 owner principal（事务整体回滚）。
    let tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('lmms', $1, 'lockdown world') RETURNING id",
    )
    .bind(Uuid::new_v4().to_string())
    .fetch_one(&pool)
    .await
    .unwrap();

    let err = bootstrap_project(
        &pool,
        BootstrapRequest {
            project_code: "LOCKDOWN-1".into(),
            project_name: "lockdown".into(),
            tenant_id: tenant,
            team_id: Uuid::new_v4(), // 该租户内不存在
        },
    )
    .await
    .unwrap_err();
    assert!(matches!(
        err,
        BootstrapError::TeamNotFound(_)
    ));

    let fixture_teams: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.team WHERE tenant_id = $1 AND name = 'fixture-team'",
    )
    .bind(tenant)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        fixture_teams, 0,
        "runtime bootstrap must not mint fixture teams"
    );
    let synthetic_owners: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.principal WHERE display_name LIKE 'owner-%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(synthetic_owners, 0, "failed bootstrap must roll back");
}

#[sqlx::test(migrations = "../../migrations")]
async fn fixture_team_function_is_owner_only_invoker_rights(pool: PgPool) {
    // migration 0066：PUBLIC 无 EXECUTE；函数保持 SECURITY INVOKER
    // （属主角色——即测试连接——仍可执行，夹具不受影响）。
    let not_public: bool = sqlx::query_scalar(
        "SELECT has_function_privilege('public', 'core.fixture_team_id(uuid)', 'EXECUTE')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(
        !not_public,
        "PUBLIC must not be able to execute core.fixture_team_id after 0066"
    );

    let secdef: bool = sqlx::query_scalar(
        "SELECT prosecdef FROM pg_proc \
          WHERE oid = 'core.fixture_team_id(uuid)'::regprocedure",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!secdef, "fixture helper must stay SECURITY INVOKER");

    // 正向对照：属主角色（迁移/夹具通道）仍可用。
    let anchor: Uuid = sqlx::query_scalar("SELECT core.fixture_team_id($1)")
        .bind(SYSTEM_TENANT)
        .fetch_one(&pool)
        .await
        .unwrap();
    let _ = anchor;
}
