//! SEM 派发凭据供给（DEV-TASK-154 WP-A / D27-10）：执行提交时的 harness 设备
//! 凭据签发。
//!
//! 路径定性（v1）：worker 与 pm-api 同应用层（`pm-application`），本模块
//! **直调** [`crate::device_credential::issue_device_credential`] 服务层函数
//! ——即 M2 已证 REST 面（`POST /v1/pm/devices` → `/credential`）之下的同一
//! 业务层。这是**应用内部调用**，不是鉴权绕过：pm-api 的 JWT 门是人工访问
//! 控制面，服务主体（[`crate::run_dispatch::DISPATCH_SERVICE_PRINCIPAL`]，
//! `ai-pm-dispatch`）在本仓既有先例（interaction/review/delivery/lifecycle）
//! 下直调应用层；审计以 `device.credential.issued` 落租户审计（actor =
//! ai-pm-dispatch），明文零落库零日志（TB-013，审计只带 hash 前缀）。
//!
//! 设备形态（v1）：**每执行一个团队归属 harness 设备**（name =
//! `sem-exec-{execution_id}`）——Owner 已确认的团队级 Harness 凭据形态
//! （DEV-TASK-084 OD-01；`owner_kind='team'` 满足 `fk_device_tenant_owner`，
//! 服务主体 principal 不在 `core.tenant_member`，个人/服务归属不可用）。
//! 每执行新设备绕开 `issue_device_credential` 的单活跃凭据约束
//! （`ActiveCredentialExists`），凭据按 D27-10 `(runner, execution)` 绑定
//! 维度保持执行内新鲜；并发派发互不吊销。权限 = 团队默认集
//! （READ + AGENT_REPORT + DOCUMENT_WRITE，**显式写入**，075 纪律）。
//!
//! 成对纪律（WP-B 跨工包口径）：凭据签发失败 → 整个派发跳过
//! （fail-closed，同 `SEM_*` env 缺失先例）+ 原因日志；绝不发无凭据
//! bootstrap 派发，也不发单边 bootstrap。
//!
//! 配置面：env（[`SemDispatchPayloadConfig::from_env`]）。任一必填缺失或
//! 非法 → worker 启动即禁用派发步（fail-closed），业务侧取消/收尾不受影响。

use uuid::Uuid;

use crate::actor::AuditActor;

/// harness_profile 映射缺省值（D27-5：1.0 alpha 全量映射 `opencode`）。
pub const HARNESS_PROFILE_DEFAULT: &str = "opencode";

/// bootstrap 引导指令模板 v1 词表单值（D27-3；模板权威单源落 Runner 仓库）。
/// 本地常量锚定协议 crate
/// `idevance_sem_protocol::BOOTSTRAP_INSTRUCTION_PROFILE_V1`（sem main
/// `7f1e5c0`）；pm-application 不依赖协议 crate，等值由 pm-infrastructure
/// adapter 冒烟测试钉住。
pub const INSTRUCTION_PROFILE_V1: &str = "opencode-cli-bootstrap-v1";

/// harness_profile 词表（D27-5：`codex` / `trae` 保留不启用；词表外值
/// fail-closed 拒绝，杜绝拼错值上 wire）。
const HARNESS_PROFILE_VOCABULARY: [&str; 3] = ["opencode", "codex", "trae"];

/// `credential.key_id` 缺省值（SEM 侧记账/指纹关联标识；env 可覆盖）。
pub const CREDENTIAL_KEY_ID_DEFAULT: &str = "ai-pm-dispatch-v1";

/// WP-A 派发载荷装配配置（PLATFORM-001 0.3 迁移面；worker 启动时解析）。
#[derive(Debug, Clone)]
pub struct SemDispatchPayloadConfig {
    /// harness_profile 映射值（D27-5；缺省 [`HARNESS_PROFILE_DEFAULT`]）。
    pub harness_profile: String,
    /// 凭据供给链配置（D27-10）。
    pub credential: CredentialChainConfig,
}

/// 凭据供给链配置（全部来自派发配置面；`mcp_registration` 四字段原样上 wire）。
#[derive(Debug, Clone)]
pub struct CredentialChainConfig {
    /// 团队归属 harness 设备的归属团队 id（必须存在于目标租户，FK 强制）。
    pub harness_team_id: Uuid,
    /// `credential.key_id` wire 字段。
    pub key_id: String,
    /// MCP 注册回显：server 名（harness 配置写入面）。
    pub mcp_server_name: String,
    /// MCP 注册回显：harness 实际连接的 MCP 面 URL（D27-10 双 URL 约定：
    /// 与 redeem 基址不得假设同基）。
    pub mcp_url: String,
    /// MCP 注册回显：凭据注入的 header 名。
    pub mcp_header_name: String,
    /// MCP 注册回显：传输形态（`http` | `sse`，closed vocabulary）。
    pub mcp_transport: String,
}

impl SemDispatchPayloadConfig {
    /// env 解析。必填：`SEM_DISPATCH_HARNESS_TEAM_ID`、
    /// `SEM_DISPATCH_MCP_SERVER_NAME`、`SEM_DISPATCH_MCP_URL`、
    /// `SEM_DISPATCH_MCP_HEADER_NAME`、`SEM_DISPATCH_MCP_TRANSPORT`；
    /// 可选：`SEM_DISPATCH_HARNESS_PROFILE`（缺省 opencode）、
    /// `SEM_DISPATCH_CREDENTIAL_KEY_ID`（缺省
    /// [`CREDENTIAL_KEY_ID_DEFAULT`]）。任一缺失/非法 → `Err`（调用方
    /// fail-closed 禁用派发步）。
    pub fn from_env() -> Result<Self, String> {
        let lookup = |key: &str| std::env::var(key).ok();
        Self::parse(&lookup)
    }

    /// 纯解析（测试注入）：按 `lookup` 取 env 值。
    pub fn parse(lookup: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let harness_profile =
            parse_harness_profile(lookup("SEM_DISPATCH_HARNESS_PROFILE").as_deref())?;
        let harness_team_id = parse_required_uuid(
            "SEM_DISPATCH_HARNESS_TEAM_ID",
            lookup("SEM_DISPATCH_HARNESS_TEAM_ID").as_deref(),
        )?;
        let key_id = non_empty(lookup("SEM_DISPATCH_CREDENTIAL_KEY_ID").as_deref())
            .unwrap_or_else(|| CREDENTIAL_KEY_ID_DEFAULT.to_string());
        let mcp_server_name = non_empty(lookup("SEM_DISPATCH_MCP_SERVER_NAME").as_deref())
            .ok_or_else(|| {
                "SEM_DISPATCH_MCP_SERVER_NAME must be set (dispatch fail-closed)".to_string()
            })?;
        let mcp_url = non_empty(lookup("SEM_DISPATCH_MCP_URL").as_deref())
            .ok_or_else(|| "SEM_DISPATCH_MCP_URL must be set (dispatch fail-closed)".to_string())?;
        let mcp_header_name = non_empty(lookup("SEM_DISPATCH_MCP_HEADER_NAME").as_deref())
            .ok_or_else(|| {
                "SEM_DISPATCH_MCP_HEADER_NAME must be set (dispatch fail-closed)".to_string()
            })?;
        let mcp_transport = parse_mcp_transport(lookup("SEM_DISPATCH_MCP_TRANSPORT").as_deref())?;
        Ok(Self {
            harness_profile,
            credential: CredentialChainConfig {
                harness_team_id,
                key_id,
                mcp_server_name,
                mcp_url,
                mcp_header_name,
                mcp_transport,
            },
        })
    }
}

/// T-5 映射行为（D27-5）：缺省/空 = `opencode`；词表内值（含保留的
/// `codex` / `trae`）显式配置生效；词表外值拒绝（fail-closed）。
pub fn parse_harness_profile(value: Option<&str>) -> Result<String, String> {
    match value.map(str::trim) {
        None | Some("") => Ok(HARNESS_PROFILE_DEFAULT.to_string()),
        Some(v) if HARNESS_PROFILE_VOCABULARY.contains(&v) => Ok(v.to_string()),
        Some(other) => Err(format!(
            "SEM_DISPATCH_HARNESS_PROFILE `{other}` is outside the vocabulary {HARNESS_PROFILE_VOCABULARY:?} (dispatch fail-closed)"
        )),
    }
}

/// `mcp_registration.transport` 词表（closed vocabulary；越值 SEM 400）。
pub fn parse_mcp_transport(value: Option<&str>) -> Result<String, String> {
    match value.map(str::trim) {
        Some("http") => Ok("http".to_string()),
        Some("sse") => Ok("sse".to_string()),
        other => Err(format!(
            "SEM_DISPATCH_MCP_TRANSPORT must be `http` or `sse`, got {:?} (dispatch fail-closed)",
            other.unwrap_or("")
        )),
    }
}

fn parse_required_uuid(key: &str, value: Option<&str>) -> Result<Uuid, String> {
    let raw = value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("{key} must be set (dispatch fail-closed)"))?;
    Uuid::parse_str(raw).map_err(|e| format!("{key} is not a UUID: {e}"))
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// 签发结果：明文仅签发瞬间经手（TB-013——[`Debug`] 脱敏）。
pub struct IssuedExecutionCredential {
    /// 承载凭据的 harness 设备（审计/运维追踪锚）。
    pub device_id: Uuid,
    /// `cpk_` 明文（一次性；只进 wire credential.value）。
    pub plaintext: String,
}

impl std::fmt::Debug for IssuedExecutionCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedExecutionCredential")
            .field("device_id", &self.device_id)
            .field("plaintext", &"***") // TB-013
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CredentialSupplyError {
    /// harness 设备登记失败（含归属团队不在目标租户的 FK 拒绝）。
    #[error("harness device registration failed: {0}")]
    Register(String),
    /// 凭据签发失败（服务层 `DeviceCredentialError` 形态化；不含明文）。
    #[error("harness credential issuance failed: {0}")]
    Issue(String),
}

/// 为单次执行签发 harness 设备凭据：定位/登记每执行团队归属设备（name =
/// `sem-exec-{execution_id}`）→ 直调服务层签发（审计 actor = ai-pm-dispatch）。
/// 明文只在返回值出现一次（TB-013）。
///
/// 设备复用与凭据轮换：`uq_device_tenant_active_name`（tenant+name 唯一，仅
/// active 行）使同执行重试**复用**其专属设备并按轮换两步制先撤销旧凭据再签发
/// （0075 先例）——每轮提交携带当轮新凭据，旧凭据即时失效。
///
/// 任一步失败 → `Err`（调用方 fail-closed 跳过整个派发，绝不发无凭据
/// bootstrap 派发）。`request_id` 已持久化，下一轮复用同键重试同语义。
pub async fn issue_execution_credential(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    execution_id: Uuid,
    cfg: &CredentialChainConfig,
    harness_profile: &str,
) -> Result<IssuedExecutionCredential, CredentialSupplyError> {
    let device_name = format!("sem-exec-{execution_id}");
    let device_id = match find_active_harness_device(pool, tenant_id, &device_name).await? {
        Some(device_id) => {
            // 复用既有执行设备：旧凭据先撤销（轮换两步制；无活跃凭据时幂等 no-op）。
            crate::device_credential::revoke_device_credential(
                pool,
                tenant_id,
                device_id,
                &AuditActor::dispatch(),
            )
            .await
            .map_err(|e| CredentialSupplyError::Issue(e.to_string()))?;
            device_id
        }
        None => {
            register_harness_device(pool, tenant_id, &device_name, cfg, harness_profile).await?
        }
    };
    match crate::device_credential::issue_device_credential(
        pool,
        tenant_id,
        device_id,
        &AuditActor::dispatch(),
    )
    .await
    {
        Ok(issued) => Ok(IssuedExecutionCredential {
            device_id,
            plaintext: issued.plaintext,
        }),
        Err(error) => Err(CredentialSupplyError::Issue(error.to_string())),
    }
}

/// 定位执行专属 harness 设备（active 行；`uq_device_tenant_active_name`
/// 保证至多一条）。
async fn find_active_harness_device(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    device_name: &str,
) -> Result<Option<Uuid>, CredentialSupplyError> {
    let row: Option<(Uuid,)> = sqlx::query_as(
        "SELECT id FROM devenv.device \
          WHERE tenant_id = $1 AND name = $2 AND status = 'active' LIMIT 1",
    )
    .bind(tenant_id)
    .bind(device_name)
    .fetch_optional(pool)
    .await
    .map_err(|e| CredentialSupplyError::Register(e.to_string()))?;
    Ok(row.map(|(id,)| id))
}

/// 登记每执行团队归属 harness 设备（与 devenv REST 登记同表同形态；
/// REST 面登记不写审计，本路径一致——凭据签发自身落租户审计）。
async fn register_harness_device(
    pool: &sqlx::PgPool,
    tenant_id: Uuid,
    device_name: &str,
    cfg: &CredentialChainConfig,
    harness_profile: &str,
) -> Result<Uuid, CredentialSupplyError> {
    let device_id = Uuid::new_v4();
    // 团队归属纪律（075 / OD-05）：granted_permissions **显式写入**团队默认集
    // （READ + AGENT_REPORT + DOCUMENT_WRITE，不含 COMMAND），不依赖列默认。
    let permissions: Vec<String> = crate::device_credential::TEAM_DEFAULT_PERMISSIONS
        .iter()
        .map(|p| p.to_string())
        .collect();
    let inserted = sqlx::query(
        "INSERT INTO devenv.device \
         (id, tenant_id, owner_kind, owner_principal_id, owner_team_id, \
          name, platform, os_version, executor_kind, executor_version, \
          status, readiness, is_runner, granted_permissions) \
         VALUES ($1, $2, 'team', NULL, $3, $4, $5, NULL, $6, NULL, \
                 'active', NULL, false, $7)",
    )
    .bind(device_id)
    .bind(tenant_id)
    .bind(cfg.harness_team_id)
    .bind(device_name)
    .bind("opencode")
    .bind(harness_profile)
    .bind(&permissions)
    .execute(pool)
    .await
    .map_err(|e| CredentialSupplyError::Register(e.to_string()))?;
    if inserted.rows_affected() != 1 {
        return Err(CredentialSupplyError::Register(
            "device insert not persisted".to_string(),
        ));
    }
    Ok(device_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup_of<'a>(values: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |key: &str| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn harness_profile_mapping_default_and_vocabulary() {
        // T-5（D27-5）：缺省 = opencode。
        assert_eq!(parse_harness_profile(None).unwrap(), "opencode");
        assert_eq!(parse_harness_profile(Some("")).unwrap(), "opencode");
        assert_eq!(parse_harness_profile(Some("  ")).unwrap(), "opencode");
        assert_eq!(parse_harness_profile(Some("opencode")).unwrap(), "opencode");
        // 词表保留（可配置，1.0 alpha 不启用）。
        assert_eq!(parse_harness_profile(Some("codex")).unwrap(), "codex");
        assert_eq!(parse_harness_profile(Some("trae")).unwrap(), "trae");
        assert_eq!(
            parse_harness_profile(Some(" opencode ")).unwrap(),
            "opencode"
        );
        // 词表外 fail-closed。
        assert!(parse_harness_profile(Some("gptx")).is_err());
        assert!(parse_harness_profile(Some("OPENCODE")).is_err()); // 大小写敏感
    }

    #[test]
    fn mcp_transport_vocabulary_is_closed() {
        assert_eq!(parse_mcp_transport(Some("http")).unwrap(), "http");
        assert_eq!(parse_mcp_transport(Some("sse")).unwrap(), "sse");
        assert!(parse_mcp_transport(Some("ws")).is_err());
        assert!(parse_mcp_transport(Some("")).is_err());
        assert!(parse_mcp_transport(None).is_err());
    }

    #[test]
    fn payload_config_full_env_roundtrip() {
        let lookup = lookup_of(&[
            ("SEM_DISPATCH_HARNESS_PROFILE", "codex"),
            (
                "SEM_DISPATCH_HARNESS_TEAM_ID",
                "00000000-0000-0000-0000-0000000000aa",
            ),
            ("SEM_DISPATCH_CREDENTIAL_KEY_ID", "key-2026"),
            ("SEM_DISPATCH_MCP_SERVER_NAME", "idevance"),
            ("SEM_DISPATCH_MCP_URL", "http://10.1.1.20:8092/gw/mcp"),
            ("SEM_DISPATCH_MCP_HEADER_NAME", "Authorization"),
            ("SEM_DISPATCH_MCP_TRANSPORT", "http"),
        ]);
        let cfg = SemDispatchPayloadConfig::parse(&lookup).unwrap();
        assert_eq!(cfg.harness_profile, "codex");
        assert_eq!(
            cfg.credential.harness_team_id,
            Uuid::parse_str("00000000-0000-0000-0000-0000000000aa").unwrap()
        );
        assert_eq!(cfg.credential.key_id, "key-2026");
        assert_eq!(cfg.credential.mcp_server_name, "idevance");
        assert_eq!(cfg.credential.mcp_url, "http://10.1.1.20:8092/gw/mcp");
        assert_eq!(cfg.credential.mcp_header_name, "Authorization");
        assert_eq!(cfg.credential.mcp_transport, "http");
    }

    #[test]
    fn payload_config_defaults_key_id_and_profile() {
        let lookup = lookup_of(&[
            (
                "SEM_DISPATCH_HARNESS_TEAM_ID",
                "00000000-0000-0000-0000-0000000000aa",
            ),
            ("SEM_DISPATCH_MCP_SERVER_NAME", "idevance"),
            ("SEM_DISPATCH_MCP_URL", "http://10.1.1.20:8092/gw/mcp"),
            ("SEM_DISPATCH_MCP_HEADER_NAME", "Authorization"),
            ("SEM_DISPATCH_MCP_TRANSPORT", "sse"),
        ]);
        let cfg = SemDispatchPayloadConfig::parse(&lookup).unwrap();
        assert_eq!(cfg.harness_profile, "opencode");
        assert_eq!(cfg.credential.key_id, CREDENTIAL_KEY_ID_DEFAULT);
    }

    #[test]
    fn payload_config_missing_required_is_fail_closed() {
        // 缺 team id / 缺任一 MCP 字段 → Err（派发禁用）。
        let partial = lookup_of(&[
            (
                "SEM_DISPATCH_HARNESS_TEAM_ID",
                "00000000-0000-0000-0000-0000000000aa",
            ),
            ("SEM_DISPATCH_MCP_SERVER_NAME", "idevance"),
            ("SEM_DISPATCH_MCP_HEADER_NAME", "Authorization"),
            ("SEM_DISPATCH_MCP_TRANSPORT", "http"),
        ]);
        assert!(SemDispatchPayloadConfig::parse(&partial)
            .unwrap_err()
            .contains("SEM_DISPATCH_MCP_URL"));

        let no_team = lookup_of(&[
            ("SEM_DISPATCH_MCP_SERVER_NAME", "idevance"),
            ("SEM_DISPATCH_MCP_URL", "http://10.1.1.20:8092/gw/mcp"),
            ("SEM_DISPATCH_MCP_HEADER_NAME", "Authorization"),
            ("SEM_DISPATCH_MCP_TRANSPORT", "http"),
        ]);
        assert!(SemDispatchPayloadConfig::parse(&no_team)
            .unwrap_err()
            .contains("SEM_DISPATCH_HARNESS_TEAM_ID"));

        let bad_uuid = lookup_of(&[
            ("SEM_DISPATCH_HARNESS_TEAM_ID", "not-a-uuid"),
            ("SEM_DISPATCH_MCP_SERVER_NAME", "idevance"),
            ("SEM_DISPATCH_MCP_URL", "http://10.1.1.20:8092/gw/mcp"),
            ("SEM_DISPATCH_MCP_HEADER_NAME", "Authorization"),
            ("SEM_DISPATCH_MCP_TRANSPORT", "http"),
        ]);
        assert!(SemDispatchPayloadConfig::parse(&bad_uuid).is_err());
    }

    #[test]
    fn credential_debug_redacts_plaintext() {
        // TB-013：Debug 形态零明文。
        let issued = IssuedExecutionCredential {
            device_id: Uuid::new_v4(),
            plaintext: "cpk_secret_value_never_leak".to_string(),
        };
        let rendered = format!("{issued:?}");
        assert!(!rendered.contains("cpk_secret_value_never_leak"));
        assert!(rendered.contains("***"));

        let credential = crate::sem_execution::SemExecutionCredential {
            kind: crate::sem_execution::CREDENTIAL_KIND_CPK_API_KEY.to_string(),
            value: "cpk_secret_value_never_leak".to_string(),
            key_id: "ai-pm-dispatch-v1".to_string(),
            mcp_registration: crate::sem_execution::SemExecutionMcpRegistration {
                server_name: "idevance".to_string(),
                url: "http://10.1.1.20:8092/gw/mcp".to_string(),
                header_name: "Authorization".to_string(),
                transport: "http".to_string(),
            },
        };
        let rendered = format!("{credential:?}");
        assert!(!rendered.contains("cpk_secret_value_never_leak"));
        assert!(rendered.contains("***"));
    }
}
