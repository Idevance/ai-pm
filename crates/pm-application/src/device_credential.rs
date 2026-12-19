//! V-05-1 Client Registry · 设备凭据签发/撤销/解析（0049；0075 团队归属扩展）。
//!
//! 设计：`docs/project-ai-team-v2/ai-pm-v05-client-registry-design-v1.md` V1.0
//! （联合裁决 2026-11-07 通过 + 工程约束 A/B/C）；团队级归属：
//! `dev-ai-om`《团队级 Harness 凭据设计 V1》§4.1（Owner 已确认 2026-12-19，
//! OD-01 方案甲）、协议记录 IVP-AI-PM-MCP-001 通道③。
//!
//! **约束 A（安全底线）**：凭据校验不得退化为仅查 Hash 存在——[`resolve`]
//! 同时验证 ① key_hash 命中 ② device.status='active' ③ 归属校验（按
//! `owner_kind` 分流：个人归属 = owner principal 同租户且 active；团队归属 =
//! 所属团队存在且与设备同租户——每次解析连接 `core.team` 核对；未知
//! owner_kind 一律视为无效）④ credential_revoked_at IS NULL；owner 的项目级
//! 成员资格由工具层 `ensure_member` 继续承担（V-6 边界不变）。
//! **cpk 认证失败一律失败（无 fallback）**——调用方（pm-api 鉴权层）不得回退
//! 真人 JWT 路径。
//!
//! **约束 C**：本模块不做任何缓存；每次解析直查库（撤销即时生效），撤销后
//! 不得轮询/续领/执行命令/经既有连接绕过。团队凭据与个人凭据走同一个
//! [`resolve`]：撤销写入 `credential_revoked_at` 后下一个请求即 401。
//!
//! 凭据形式（Q-A = 方案 B）：`cpk_` + 64 hex（32 字节随机，256bit 熵）；
//! 落库仅 sha256 小写 hex；明文只在签发响应返回一次。

use sqlx::{PgPool, Row, Transaction};
use uuid::Uuid;

use crate::actor::AuditActor;

/// 凭据前缀（鉴权层按此前缀路由到 Client 通道；与 JWT 形态天然可区分）。
pub const CREDENTIAL_PREFIX: &str = "cpk_";

/// 个人归属 cpk_ 通道的 `auth_mode`（pm-api 鉴权层注入 `AuthedPrincipal` 用）。
pub const CLIENT_CREDENTIAL_AUTH_MODE: &str = "client_credential";

/// 团队凭据通道的 `auth_mode`（DEV-TASK-084 设计 §4.5/§4.7；IVP-AI-PM-MCP-001
/// 通道③；鉴权层不注入任何人类主体，审计 `actor_auth_mode` 用同一值）。
pub const TEAM_CREDENTIAL_AUTH_MODE: &str = "team_credential";

/// V1 已知权限码全集（granted_permissions 裁剪值域；`PM_MCP_*` 全字典由
/// AI-PM 自管——方案 A 权限解耦后 lmms 不承载任何业务权限码）。
pub const KNOWN_PERMISSIONS: [&str; 4] = [
    "PM_MCP_READ",
    "PM_MCP_DOCUMENT_WRITE",
    "PM_MCP_AGENT_REPORT",
    "PM_MCP_COMMAND",
];

/// 团队归属设备的默认权限码（设计 §4.3 / OD-05——**实现报备**）：READ +
/// AGENT_REPORT + DOCUMENT_WRITE；`PM_MCP_COMMAND` 默认不授（命令通道与恢复面
/// 不在阶段 A「Harness 自取任务、自行提交」形态内，Owner 可经权限接口按设备追加）。
/// **落点注意**：`granted_permissions` 列默认是 READ + AGENT_REPORT + COMMAND
///（不含 DOCUMENT_WRITE），与本集合相反——团队归属的登记路径必须**显式写入**
/// 本集合，不得依赖列默认（漏做时团队设备会静默获得命令通道与恢复面而缺少
/// 文档写权限，DEV-REVIEW-075 F-02）。
pub const TEAM_DEFAULT_PERMISSIONS: [&str; 3] = [
    "PM_MCP_READ",
    "PM_MCP_AGENT_REPORT",
    "PM_MCP_DOCUMENT_WRITE",
];

#[derive(Debug, thiserror::Error)]
pub enum DeviceCredentialError {
    #[error("database error: {0}")]
    Db(String),
    #[error("device not found")]
    NotFound,
    /// 已有未撤销凭据（先 revoke 再 issue；轮换两步制）。
    #[error("an active credential already exists (revoke it first)")]
    ActiveCredentialExists,
    #[error("{0}")]
    Validation(String),
}

/// 解析结果的归属锚点（DEV-TASK-084 设计 §4.1：结果结构把 owner_principal_id
/// 换成归属枚举——个人或团队，二者恰好其一）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialOwner {
    /// 个人归属（存量个人 `cpk_`，行为不变）：凭据 owner 的 principal。
    Principal { principal_id: Uuid },
    /// 团队归属（通道③ `team_credential`）：凭据挂在团队名下，**不指向任何
    /// 个人主体**（C-4 不依赖个人在用状态、C-6 结构性拒绝人工决策的依据）。
    Team { team_id: Uuid },
}

/// 解析结果（鉴权层据此构造 AuthedPrincipal / TeamCredentialActor +
/// ClientChannel）。
#[derive(Debug, Clone)]
pub struct ResolvedClientCredential {
    pub device_id: Uuid,
    pub tenant_id: Uuid,
    pub owner: CredentialOwner,
    pub permissions: Vec<String>,
}

/// 签发结果：明文**只在此处出现一次**；落库仅 sha256。
#[derive(Debug)]
pub struct IssuedCredential {
    pub plaintext: String,
    pub device_id: Uuid,
    pub issued_at: chrono::DateTime<chrono::Utc>,
}

/// 生成 `cpk_` + 64 hex（复用 `generate_lease_token` 的 getrandom 32 字节管线；
/// 256bit 熵；不引入新依赖）。
fn generate_plaintext() -> Result<String, DeviceCredentialError> {
    let token = crate::run_context::generate_lease_token()
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    Ok(format!("{CREDENTIAL_PREFIX}{token}"))
}

fn hash_key(plaintext: &str) -> String {
    crate::run_context::hash_lease_token(plaintext)
}

/// 校验 granted_permissions 裁剪值（非空 + 全部在已知码域内）。
pub fn validate_permissions(perms: &[String]) -> Result<(), DeviceCredentialError> {
    if perms.is_empty() {
        return Err(DeviceCredentialError::Validation(
            "granted_permissions must not be empty".into(),
        ));
    }
    for p in perms {
        if !KNOWN_PERMISSIONS.contains(&p.as_str()) {
            return Err(DeviceCredentialError::Validation(format!(
                "unknown permission code `{p}` (expected one of {KNOWN_PERMISSIONS:?})"
            )));
        }
    }
    Ok(())
}

/// 签发（或轮换第一步）：生成明文 + hash 落库。已有未撤销凭据 → 409。
pub async fn issue_device_credential(
    pool: &PgPool,
    tenant_id: Uuid,
    device_id: Uuid,
    actor: &AuditActor,
) -> Result<IssuedCredential, DeviceCredentialError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let row = sqlx::query(
        "SELECT tenant_id, credential_key_hash, credential_revoked_at, owner_team_id \
           FROM devenv.device WHERE id = $1 FOR UPDATE",
    )
    .bind(device_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))?
    .ok_or(DeviceCredentialError::NotFound)?;
    let device_tenant: Uuid = row.get("tenant_id");
    if device_tenant != tenant_id {
        return Err(DeviceCredentialError::NotFound);
    }
    let existing_hash: Option<String> = row.get("credential_key_hash");
    let revoked_at: Option<chrono::DateTime<chrono::Utc>> = row.get("credential_revoked_at");
    if existing_hash.is_some() && revoked_at.is_none() {
        return Err(DeviceCredentialError::ActiveCredentialExists);
    }

    let plaintext = generate_plaintext()?;
    let issued = sqlx::query(
        "UPDATE devenv.device \
            SET credential_key_hash = $2, credential_issued_at = now(), \
                credential_revoked_at = NULL, updated_at = now() \
          WHERE id = $1 \
         RETURNING credential_issued_at",
    )
    .bind(device_id)
    .bind(hash_key(&plaintext))
    .fetch_one(&mut *tx)
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let issued_at: chrono::DateTime<chrono::Utc> = issued.get("credential_issued_at");

    // 设备是租户级实体（无 project 归属）——审计走 governance.tenant_audit_log
    // （team_llm 同款载体；四身份列全写，C180/C174 盘点登记本文件 3 处 INSERT）。
    // OD-06：after_data 带 owner_team_id，使审计行直接写明凭据属于哪个团队
    //（个人归属为 null）。
    let owner_team_id: Option<Uuid> = row.get("owner_team_id");
    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "device.credential.issued",
        device_id,
        serde_json::json!({
            "device_id": device_id,
            "key_hash_prefix": hash_key(&plaintext).get(..12).unwrap_or("").to_string(),
            "owner_team_id": owner_team_id,
        }),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    Ok(IssuedCredential {
        plaintext,
        device_id,
        issued_at,
    })
}

/// 租户级审计（governance.tenant_audit_log；四身份列全写——C174 守卫）。
/// （SQL 单源：`pm_write::insert_tenant_audit`，批 A2 归并。）
async fn insert_tenant_audit(
    tx: &mut Transaction<'static, sqlx::Postgres>,
    tenant_id: Uuid,
    actor: &AuditActor,
    action: &str,
    target_id: Uuid,
    after: serde_json::Value,
) -> Result<(), DeviceCredentialError> {
    crate::pm_write::insert_tenant_audit(
        tx,
        tenant_id,
        actor,
        action,
        "device",
        target_id,
        None,
        Some(after),
    )
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))
}

/// 撤销（幂等）：`credential_revoked_at = now()`；下一请求起全通道 401
///（约束 C：每请求直查库，无缓存窗口——轮询/续领/执行/既有连接全部关闭）。
pub async fn revoke_device_credential(
    pool: &PgPool,
    tenant_id: Uuid,
    device_id: Uuid,
    actor: &AuditActor,
) -> Result<bool, DeviceCredentialError> {
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let result = sqlx::query(
        "UPDATE devenv.device \
            SET credential_revoked_at = now(), updated_at = now() \
          WHERE id = $1 AND tenant_id = $2 \
            AND credential_key_hash IS NOT NULL \
            AND credential_revoked_at IS NULL \
         RETURNING credential_revoked_at, owner_team_id",
    )
    .bind(device_id)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let Some(row) = result else {
        tx.commit()
            .await
            .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
        return Ok(false);
    };
    let revoked_at: chrono::DateTime<chrono::Utc> = row.get("credential_revoked_at");
    // OD-06：after_data 带 owner_team_id（个人归属为 null）。
    let owner_team_id: Option<Uuid> = row.get("owner_team_id");
    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "device.credential.revoked",
        device_id,
        serde_json::json!({
            "device_id": device_id,
            "revoked_at": revoked_at,
            "owner_team_id": owner_team_id,
        }),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    Ok(true)
}

/// 更新 granted_permissions 裁剪值（Q-C；签发后可收紧）。
pub async fn set_granted_permissions(
    pool: &PgPool,
    tenant_id: Uuid,
    device_id: Uuid,
    permissions: &[String],
    actor: &AuditActor,
) -> Result<Vec<String>, DeviceCredentialError> {
    validate_permissions(permissions)?;
    let mut tx = pool
        .begin()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let result = sqlx::query(
        "UPDATE devenv.device \
            SET granted_permissions = $3, updated_at = now() \
          WHERE id = $1 AND tenant_id = $2 \
         RETURNING granted_permissions, owner_team_id",
    )
    .bind(device_id)
    .bind(tenant_id)
    .bind(permissions)
    .fetch_optional(&mut *tx)
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))?
    .ok_or(DeviceCredentialError::NotFound)?;
    let granted: Vec<String> = result.get("granted_permissions");
    // OD-06：after_data 带 owner_team_id（个人归属为 null）。
    let owner_team_id: Option<Uuid> = result.get("owner_team_id");
    insert_tenant_audit(
        &mut tx,
        tenant_id,
        actor,
        "device.permissions.changed",
        device_id,
        serde_json::json!({
            "device_id": device_id,
            "granted_permissions": granted,
            "owner_team_id": owner_team_id,
        }),
    )
    .await?;
    tx.commit()
        .await
        .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    Ok(granted)
}

/// 解析（约束 A 四项验证链 + 归属校验按 `owner_kind` 分流；无缓存，每请求直查）。
/// 任何一项不满足 → None（调用方一律 401，不得回退真人 JWT 路径）。
///
/// 归属分流（DEV-TASK-084 设计 §4.1）：
/// - `principal`：owner principal 存在且 active（存量个人路径，行为不变）；
/// - `team`：所属团队存在且与设备同租户（LEFT JOIN `core.team` 每次核对；
///   `core.team` 无状态列，行存在即有效，设计 §4.6）；
/// - 未知取值：一律视为无效（防御分支；DB 侧另有 `device_owner_kind_allowed`
///   CHECK 使未知值无法入库）。
pub async fn resolve(
    pool: &PgPool,
    plaintext: &str,
) -> Result<Option<ResolvedClientCredential>, DeviceCredentialError> {
    if !plaintext.starts_with(CREDENTIAL_PREFIX) {
        return Ok(None);
    }
    let hash = hash_key(plaintext);
    let row = sqlx::query(
        "SELECT d.id AS device_id, d.tenant_id, d.owner_kind, \
                d.owner_principal_id, d.owner_team_id, \
                d.granted_permissions, d.status, d.credential_revoked_at, \
                p.is_active AS owner_active, \
                t.id AS team_hit \
           FROM devenv.device d \
           LEFT JOIN core.principal p ON p.id = d.owner_principal_id \
           LEFT JOIN core.team t ON t.tenant_id = d.tenant_id AND t.id = d.owner_team_id \
          WHERE d.credential_key_hash = $1",
    )
    .bind(hash)
    .fetch_optional(pool)
    .await
    .map_err(|e| DeviceCredentialError::Db(e.to_string()))?;
    let Some(row) = row else {
        return Ok(None);
    };
    // 约束 A：② status active ④ 未撤销；③ 归属校验按种类分流（下方）。
    let status: String = row.get("status");
    let revoked_at: Option<chrono::DateTime<chrono::Utc>> = row.get("credential_revoked_at");
    if status != "active" || revoked_at.is_some() {
        return Ok(None);
    }
    let owner_kind: String = row.get("owner_kind");
    let owner = match owner_kind.as_str() {
        // ③个人：owner principal 同租户且 active（归属同表约束 + FK 兜底）。
        "principal" => {
            let owner_active: Option<bool> = row.get("owner_active");
            let principal_id: Option<Uuid> = row.get("owner_principal_id");
            match (principal_id, owner_active) {
                (Some(principal_id), Some(true)) => CredentialOwner::Principal { principal_id },
                _ => return Ok(None),
            }
        }
        // ③团队：所属团队存在（LEFT JOIN 命中即行存在；租户配对在 JOIN 条件内）。
        "team" => {
            let team_id: Option<Uuid> = row.get("owner_team_id");
            let team_hit: Option<Uuid> = row.get("team_hit");
            match (team_id, team_hit) {
                (Some(team_id), Some(_)) => CredentialOwner::Team { team_id },
                _ => return Ok(None),
            }
        }
        // 未知 owner_kind：一律无效（防御分支；CHECK 使其不可入库）。
        _ => return Ok(None),
    };
    Ok(Some(ResolvedClientCredential {
        device_id: row.get("device_id"),
        tenant_id: row.get("tenant_id"),
        owner,
        permissions: row.get("granted_permissions"),
    }))
}
