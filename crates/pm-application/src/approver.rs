//! Team-wide 正式知识确认闸（TEAM-COLLAB Greenfield，2026-12-09 重写）。
//!
//! 原「Lead(`project_member.role='owner'`) OR `core.approver_grant` 生效行」双轨
//! 已废止（Greenfield：不为从未发布的旧权限模型保留兼容层）。现口径：
//!
//! - **confirm/reject/withdraw/restore/archive 等正式治理命令** = 可信交互人类
//!   会话（调用方先验 auth_mode）+ **owning Team 有效人类成员**
//!   （`core.team_member` 行 + `principal.kind='human'` + `is_active`，事务内
//!   回库核验）。一名有效人类成员确认即可；作者本人确认允许；无额外审批人、
//!   无授权行、无 quorum。
//! - Team Owner 与 Team Member 在普通知识协作/确认上**平权**；Team Owner 专属
//!   的只有 Team 行政与受保护生命周期操作（见 `authz::is_project_team_owner`）。
//! - `core.approver_grant` 表与授予/撤销 API 已随迁移 0064 删除（旧模型唯一
//!   写入面，无存量价值）。历史审计词表 `approver.granted/revoked` 不再产生。
//!
//! 锁序不变：调用方持有的项目/提案锁先行，本闸只读 `core.project → core.team_member
//! → core.principal`；正式写入的事务内复核语义由各消费域保持。

use sqlx::PgPool;
use uuid::Uuid;

use crate::pm_write::PmWriteError;

/// 确认/治理权限闸（requirement / PC / ProjC / interaction 域唯一入口）：
/// **owning Team 有效人类成员**。真人主体（auth_mode/interactive）由调用方先验，
/// 这里在库内核验 principal 种类、激活态与 Team 成员行（与成员移除路径通过
/// DB 行锁/事务隔离正确串行，移除后无法用旧判定通过后续正式写入）。
pub async fn ensure_governance_authorized(
    pool: &PgPool,
    project_id: Uuid,
    principal_id: Uuid,
) -> Result<(), PmWriteError> {
    let ok: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS ( \
             SELECT 1 FROM core.project p \
             JOIN core.team_member tm \
               ON tm.team_id = p.team_id AND tm.tenant_id = p.tenant_id \
             JOIN core.principal pr ON pr.id = tm.principal_id \
              AND pr.kind = 'human' AND pr.is_active \
              WHERE p.id = $1 AND tm.principal_id = $2)",
    )
    .bind(project_id)
    .bind(principal_id)
    .fetch_one(pool)
    .await
    .map_err(PmWriteError::Db)?;
    if ok.unwrap_or(false) {
        Ok(())
    } else {
        Err(PmWriteError::Forbidden(
            "this action requires an active human member of the project's owning team",
        ))
    }
}
