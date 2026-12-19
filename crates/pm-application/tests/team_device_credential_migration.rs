//! DEV-TASK-084 增量 2 · 迁移 0075 团队归属约束（设计 §4.10 S-1 / S-2）。
//!
//! - S-1：空库应用迁移（`#[sqlx::test(migrations)]` 本身即空库全链重放）；跨租户
//!   的团队归属被复合外键拒绝；两种归属同时为空/同时非空被互斥 CHECK 拒绝；
//!   存量语义（个人归属行）不受影响。
//! - S-2：篡改 `owner_kind` 为未知值被值域 CHECK 拒绝（解析层对未知取值另有
//!   防御分支「视为无效」——`resolve` 的 match 分支，代码评审证据；DB CHECK 使
//!   该分支在库层数据上不可达，属纵深防御）。
//!
//! 假设 A-2 的验证：`fk_device_tenant_owner` 在 `owner_principal_id` 为空
//! （团队归属）时不强制——团队归属 INSERT 不带 owner principal 即为证据。

use pm_domain::SYSTEM_TENANT;
use sqlx::PgPool;
use uuid::Uuid;

/// 造一个团队 + Owner 成员行（同租户）。
async fn seed_team(pool: &PgPool, name: &str) -> (Uuid, Uuid) {
    let principal: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', $1, true) RETURNING id",
    )
    .bind(format!("{name}-owner"))
    .fetch_one(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'member') ON CONFLICT (tenant_id, principal_id) DO NOTHING",
    )
    .bind(SYSTEM_TENANT)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    let team: Uuid =
        sqlx::query_scalar("INSERT INTO core.team (tenant_id, name) VALUES ($1, $2) RETURNING id")
            .bind(SYSTEM_TENANT)
            .bind(name)
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner')",
    )
    .bind(team)
    .bind(principal)
    .bind(SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    (principal, team)
}

/// S-1a：个人归属 INSERT（存量语义，列默认 owner_kind='principal'）照常工作；
/// 显式 'principal' 同样工作。
#[sqlx::test(migrations = "../../migrations")]
async fn s1_personal_ownership_rows_keep_working(pool: PgPool) {
    let (owner, _team) = seed_team(&pool, "s1-personal").await;
    let id = Uuid::new_v4();
    // 不写 owner_kind（列默认）。
    sqlx::query(
        "INSERT INTO devenv.device (id, tenant_id, owner_principal_id, name, platform, status) \
         VALUES ($1, $2, $3, 'legacy-default', 'linux', 'active')",
    )
    .bind(id)
    .bind(SYSTEM_TENANT)
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    let kind: String = sqlx::query_scalar("SELECT owner_kind FROM devenv.device WHERE id = $1")
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(kind, "principal", "column default lands personal ownership");

    // 显式 'principal' + owner_team_id NULL。
    let id2 = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'principal', $3, NULL, 'legacy-explicit', 'linux', 'active')",
    )
    .bind(id2)
    .bind(SYSTEM_TENANT)
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
}

/// S-1b：团队归属 INSERT（owner_principal_id NULL）通过——同时证明
/// `fk_device_tenant_owner` 在 NULL owner 下不强制（设计假设 A-2）。
#[sqlx::test(migrations = "../../migrations")]
async fn s1_team_ownership_insert_with_null_owner_passes(pool: PgPool) {
    let (_owner, team) = seed_team(&pool, "s1-team").await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'team', NULL, $3, 'team-device', 'linux', 'active')",
    )
    .bind(id)
    .bind(SYSTEM_TENANT)
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();
}

/// S-1c：跨租户的团队归属——复合外键 `(tenant_id, owner_team_id)` 拒绝
///（设备在他租户的团队上）。
#[sqlx::test(migrations = "../../migrations")]
async fn s1_cross_tenant_team_ownership_rejected_by_composite_fk(pool: PgPool) {
    let (_owner, team) = seed_team(&pool, "s1-tenant-a").await;
    let other_tenant: Uuid = sqlx::query_scalar(
        "INSERT INTO core.tenant (provider, external_key, display_name) \
         VALUES ('test', 's1-other', 's1-other') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let err = sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'team', NULL, $3, 'foreign-team-device', 'linux', 'active')",
    )
    .bind(Uuid::new_v4())
    .bind(other_tenant)
    .bind(team) // 他租户的团队
    .execute(&pool)
    .await;
    assert!(err.is_err(), "composite FK must reject cross-tenant team");
    let msg = err.unwrap_err().to_string();
    assert!(
        msg.contains("fk_device_owner_team_tenant"),
        "must name the new composite FK: {msg}"
    );
}

/// S-1d：两种归属同时为空 / 同时非空 → 互斥 CHECK（device_owner_exclusive）拒绝。
#[sqlx::test(migrations = "../../migrations")]
async fn s1_exclusive_ownership_check_rejects_both_and_neither(pool: PgPool) {
    let (owner, team) = seed_team(&pool, "s1-exclusive").await;

    // 同时为空（owner_kind='principal' 但 principal 为空 → 不满足任一分支）。
    let err = sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'principal', NULL, NULL, 'both-null', 'linux', 'active')",
    )
    .bind(Uuid::new_v4())
    .bind(SYSTEM_TENANT)
    .execute(&pool)
    .await;
    assert!(err.is_err(), "both-null ownership must be rejected");
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("device_owner_exclusive"),
        "must name the exclusive CHECK"
    );

    // 同时非空。
    let err = sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'team', $3, $4, 'both-set', 'linux', 'active')",
    )
    .bind(Uuid::new_v4())
    .bind(SYSTEM_TENANT)
    .bind(owner)
    .bind(team)
    .execute(&pool)
    .await;
    assert!(err.is_err(), "both-set ownership must be rejected");
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("device_owner_exclusive"),
        "must name the exclusive CHECK"
    );

    // 归属与 owner_kind 不匹配（team 但 principal 非空）。
    let err = sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'principal', NULL, $3, 'kind-mismatch', 'linux', 'active')",
    )
    .bind(Uuid::new_v4())
    .bind(SYSTEM_TENANT)
    .bind(team)
    .execute(&pool)
    .await;
    assert!(err.is_err(), "kind/ownership mismatch must be rejected");
}

/// S-2：篡改 `owner_kind` 为未知值 → CHECK 拒绝。未知值同时违反值域 CHECK
///（`device_owner_kind_allowed`）与互斥 CHECK（`device_owner_exclusive`，
/// 不匹配任一归属分支）——PostgreSQL 报告其中一条（顺序不保证），断言两者之一。
/// 解析层对未知取值的「视为无效」防御分支见 `device_credential::resolve`
///（CHECK 使其不可达，属纵深防御；解析负路径由集成测试覆盖 hash 不命中）。
#[sqlx::test(migrations = "../../migrations")]
async fn s2_unknown_owner_kind_rejected_by_domain_check(pool: PgPool) {
    let (owner, _team) = seed_team(&pool, "s2-unknown").await;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO devenv.device (id, tenant_id, owner_principal_id, name, platform, status) \
         VALUES ($1, $2, $3, 's2-device', 'linux', 'active')",
    )
    .bind(id)
    .bind(SYSTEM_TENANT)
    .bind(owner)
    .execute(&pool)
    .await
    .unwrap();
    let err = sqlx::query("UPDATE devenv.device SET owner_kind = 'machine' WHERE id = $1")
        .bind(id)
        .execute(&pool)
        .await;
    assert!(err.is_err(), "unknown owner_kind must be rejected");
    let msg = err.unwrap_err().to_string();
    assert!(
        msg.contains("device_owner_kind_allowed") || msg.contains("device_owner_exclusive"),
        "must be rejected by one of the 0075 CHECKs: {msg}"
    );
}

/// S-1e（C-4-4 库层依据）：仍有团队设备的团队不可删除（复合外键无级联）。
#[sqlx::test(migrations = "../../migrations")]
async fn s1_team_with_devices_cannot_be_deleted(pool: PgPool) {
    let (_owner, team) = seed_team(&pool, "s1-nodelete").await;
    sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, name, platform, status) \
         VALUES ($1, $2, 'team', NULL, $3, 'pinned', 'linux', 'active')",
    )
    .bind(Uuid::new_v4())
    .bind(SYSTEM_TENANT)
    .bind(team)
    .execute(&pool)
    .await
    .unwrap();
    let err = sqlx::query("DELETE FROM core.team WHERE id = $1")
        .bind(team)
        .execute(&pool)
        .await;
    assert!(err.is_err(), "team with devices must not delete");
    assert!(
        err.unwrap_err()
            .to_string()
            .contains("fk_device_owner_team_tenant"),
        "deletion must be blocked by the device FK"
    );
}
