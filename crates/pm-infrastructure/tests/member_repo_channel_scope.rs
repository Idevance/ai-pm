//! DEV-TASK-047：Team 成员写事务的通道拒绝（MemberRepo trait 实现侧证明）。
//!
//! `MemberRepo::apply_change` 的 `CallerScope` 参数必填；`ExplicitGrant`
//! 通道在任何锁/DML/审计之前以 `RuleRejected("TRUSTED_HUMAN_REQUIRED", ..)`
//! 拒绝（零副作用）；`TrustedHuman` 保持既有 Owner 规则行为。

use pm_application::authz::CallerScope;
use pm_application::repo::team_members::{
    ChangeSnapshot, MemberAuditActor, MemberAuditLine, MemberRepo, MemberWrite, MemberWriteOutcome,
};
use sqlx::PgPool;
use uuid::Uuid;

const TRUSTED: CallerScope = CallerScope::TrustedHuman;
const EXPLICIT: CallerScope = CallerScope::ExplicitGrant;

/// 与 pm-api `DEV_OFF_PRINCIPAL` 同一固定 id（pm-infrastructure 测试不依赖
/// pm-api，本地复制常量；fixture 锚 Team = `pm_domain::FIXTURE_TEAM`）。
const DEV_OFF: Uuid = Uuid::from_u128(0x00ff);

fn audit_actor(pid: Uuid, mode: &str) -> MemberAuditActor {
    MemberAuditActor {
        principal_id: pid,
        identity_id: None,
        client: None,
        auth_mode: mode.to_string(),
    }
}

/// 系统租户：dev-off Owner 锚（FIXTURE_TEAM）+ 目标成员 principal。
async fn seed(pool: &PgPool) -> (Uuid, Uuid) {
    let target: Uuid = sqlx::query_scalar(
        "INSERT INTO core.principal (kind, display_name, is_active) \
         VALUES ('human', 'repo-target', true) RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    // dev-off principal（Owner 行由 fixture 锚种子提供；不足则补）。
    sqlx::query(
        "INSERT INTO core.principal (id, kind, display_name, is_active) \
         VALUES ($1, 'human', 'dev-off', true) ON CONFLICT (id) DO NOTHING",
    )
    .bind(DEV_OFF)
    .execute(pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES ($1, $2, $3, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(pm_domain::FIXTURE_TEAM)
    .bind(DEV_OFF)
    .bind(pm_domain::SYSTEM_TENANT)
    .execute(pool)
    .await
    .unwrap();
    (pm_domain::FIXTURE_TEAM, target)
}

#[sqlx::test(migrations = "../../migrations")]
async fn apply_change_rejects_explicit_grant_before_any_write(pool: PgPool) {
    let repo = pm_infrastructure::repo_team_members::PgMemberRepo::new(pool.clone());
    let (team_id, target) = seed(&pool).await;
    let owner = DEV_OFF;

    let plan = |snap: ChangeSnapshot| -> Result<(Vec<MemberWrite>, Vec<MemberAuditLine>), (String, String)> {
        let _ = snap;
        panic!("plan must not run for ExplicitGrant");
        #[allow(unreachable_code)]
        {
            Ok((vec![], vec![]))
        }
    };

    let err = repo
        .apply_change(
            team_id,
            &audit_actor(owner, "api_key"),
            target,
            EXPLICIT,
            &plan,
        )
        .await
        .unwrap_err();
    match err {
        pm_application::repo::team_members::MemberRepoError::RuleRejected(code, _) => {
            assert_eq!(code, "TRUSTED_HUMAN_REQUIRED");
        }
        other => panic!("expected RuleRejected, got {other:?}"),
    }
    // 零副作用：目标尚无成员行（拒绝发生在任何写之前）。
    let rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM core.team_member WHERE principal_id = $1")
            .bind(target)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(rows, 0);
}

#[sqlx::test(migrations = "../../migrations")]
async fn apply_change_trusted_human_owner_path_unchanged(pool: PgPool) {
    let repo = pm_infrastructure::repo_team_members::PgMemberRepo::new(pool.clone());
    let (team_id, target) = seed(&pool).await;
    let owner = DEV_OFF;

    let plan = |snap: ChangeSnapshot| -> Result<
        (Vec<MemberWrite>, Vec<MemberAuditLine>),
        (String, String),
    > {
        assert_eq!(snap.actor_role, Some("owner"), "owner role visible in snapshot");
        Ok((
            vec![MemberWrite::Add {
                principal_id: target,
                role: "member",
                granted_by: owner,
            }],
            vec![MemberAuditLine {
                action: "team_member.added",
                target,
                before_role: None,
                after_role: Some("member"),
                after_extra: None,
            }],
        ))
    };

    let outcome: MemberWriteOutcome = repo
        .apply_change(
            team_id,
            &audit_actor(owner, "interactive"),
            target,
            TRUSTED,
            &plan,
        )
        .await
        .expect("trusted human owner change succeeds");
    let _ = outcome;
    let rows: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM core.team_member WHERE principal_id = $1 AND role = 'member'",
    )
    .bind(target)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(rows, 1, "trusted-human add path unchanged");
}
