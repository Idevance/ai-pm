//! Bearer authentication for pm-api (Slice B 登录链路 + T-021a 主体身份).
//!
//! Trust model (per `docs/superpowers/specs/2026-10-30-lmms-integration-design.md`
//! Phase 1): tokens are RS256 JWTs issued by the lmms token-service; pm-api
//! verifies signatures locally against the token-service JWKS via
//! `digua_common_jwt::JWKSCache` — no per-request round-trip.
//!
//! Three layers, outermost first (`docs/governance/ai-pm-principal-identity-v1.md` §6):
//!
//! 1. [`require_bearer`] — verify the signature and the mandatory `tid` claim,
//!    then turn the raw claims into a typed [`AuthenticatedIdentity`].
//! 2. [`resolve_principal`] — reject service / cross-tenant tokens, mirror the
//!    upstream `tid` into `core.tenant`, map `(provider, tenant_id, subject)`
//!    to a `core.principal` (provisioning unknown identities as **inactive**
//!    tenant `member`s), and insert [`AuthedPrincipal`].
//! 3. [`require_active`] — fail closed (`IAM_PERM_3002`) unless the principal
//!    is activated; `/health` and `GET /v1/pm/me` stay reachable for
//!    self-inspection.
//!
//! 租户角色（`is_admin`）每请求查 `core.tenant_member.role`，token `roles`
//! 不参与授权（ADR-0001 D5）——降级/删除成员后旧 JWT 立即失去管理权。
//!
//! `AI_PM_AUTH_MODE=off` no longer removes the gates: it injects a fixed
//! `dev-off` human principal (`is_active=true`) so handlers still receive an
//! authenticated principal and audit rows still have an actor.

use std::sync::Arc;

use axum::extract::{Extension, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::Json;
use digua_common_jwt::{verify_token, JWKSCache};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use pm_application::actor::AuditActor;
use pm_application::repo::identity::{
    IdentityRepo, IdentityRepoError, ProvisionIdentity, ResolvedIdentity,
};
use pm_domain::TeamRole;

/// The `off`-mode principal (fixed id so tests and dev seeds are stable).
pub const DEV_OFF_PRINCIPAL: Uuid = Uuid::from_u128(0x00ff);

/// 系统租户：由 `0019_tenant.sql` 幂等种子，`dev-off` 与测试夹具共用（Q6）。
pub const SYSTEM_TENANT: Uuid = Uuid::from_u128(0x10);

/// Environment-driven knobs for identity resolution.
#[derive(Debug, Clone, Default)]
pub struct AuthConfig {
    /// `AI_PM_FIRST_ADMIN_TENANT` — must pair with the subject below.
    pub first_admin_tenant: Option<String>,
    /// `AI_PM_FIRST_ADMIN_SUBJECT`.
    pub first_admin_subject: Option<String>,
}

impl AuthConfig {
    pub fn from_env() -> Self {
        Self {
            first_admin_tenant: std::env::var("AI_PM_FIRST_ADMIN_TENANT")
                .ok()
                .filter(|v| !v.trim().is_empty()),
            first_admin_subject: std::env::var("AI_PM_FIRST_ADMIN_SUBJECT")
                .ok()
                .filter(|v| !v.trim().is_empty()),
        }
    }

    /// 两者都配置才生效：只配一个不算首管理员，避免半配置下误授权。
    fn is_first_admin(&self, tenant_key: &str, subject: &str) -> bool {
        matches!(
            (&self.first_admin_tenant, &self.first_admin_subject),
            (Some(tenant), Some(sub)) if tenant == tenant_key && sub == subject
        )
    }
}

/// State captured by the auth middleware layers.
#[derive(Clone)]
pub struct AuthState {
    pub jwks: Option<Arc<JWKSCache>>,
    pub pool: PgPool,
    pub config: AuthConfig,
}

/// Typed claims: what the token says, before it is mapped to a principal.
#[derive(Debug, Clone)]
pub struct AuthenticatedIdentity {
    pub provider: &'static str,
    pub claims_tenant_key: String,
    pub subject: String,
    pub roles: Vec<String>,
    pub permissions: Vec<String>,
    pub aud: Option<String>,
    pub client_id: Option<String>,
    /// lmms token-service v1.7.0 起签发的用途声明（签发通道权威值：`user_login` /
    /// `api_key` / `auth_code` / `service` / `resource`）；客户端不可自报。存量旧令牌
    /// 无该键，`auth_mode()` 回落旧推断。契约：ai-pm `docs/superpowers/specs` 转录自
    /// lmms `2026-11-04-token-purpose-claim-design.md` §4.7。
    pub purpose: Option<String>,
    pub ct: bool,
    pub username: Option<String>,
    pub nickname: Option<String>,
}

impl AuthenticatedIdentity {
    fn parse(claims: &Value) -> Option<Self> {
        Some(Self {
            provider: "lmms",
            claims_tenant_key: claim_text(claims.get("tid")?)?,
            subject: claim_text(claims.get("sub")?)?,
            roles: claim_list(claims.get("roles")),
            permissions: claim_list(claims.get("permissions")),
            aud: claim_text_opt(claims.get("aud")),
            client_id: claim_text_opt(claims.get("client_id")),
            purpose: claim_text_opt(claims.get("purpose")),
            ct: claims.get("ct").and_then(Value::as_bool).unwrap_or(false),
            username: claim_text_opt(claims.get("username")),
            nickname: claim_text_opt(claims.get("nickname")),
        })
    }

    fn is_service(&self) -> bool {
        self.roles.iter().any(|role| role == "service")
    }

    /// 令牌类别判定。lmms v1.7.0 起 `purpose` 为签发方权威声明，存在即取代
    /// `aud`/`client_id` 推断（词表映射：user_login→interactive，
    /// api_key/auth_code→api_key，service/resource→service）；未知枚举值按
    /// unknown（fail-closed，消费方不得放行）。缺失=存量旧令牌，沿用旧推断：
    /// `aud` 存在 = 浏览器登录；无 `aud` 但有 `client_id` = API Key；
    /// 两者都没有（服务间/异常 token）= unknown。
    fn auth_mode(&self) -> &'static str {
        match self.purpose.as_deref() {
            Some("user_login") => "interactive",
            Some("api_key") | Some("auth_code") => "api_key",
            Some("service") | Some("resource") => "service",
            Some(_) => "unknown",
            None => {
                if self.aud.is_some() {
                    "interactive"
                } else if self.client_id.is_some() {
                    "api_key"
                } else {
                    "unknown"
                }
            }
        }
    }

    pub fn has_permission(&self, code: &str) -> bool {
        self.permissions.iter().any(|granted| granted == code)
    }

    fn display_name(&self) -> &str {
        self.nickname
            .as_deref()
            .or(self.username.as_deref())
            .unwrap_or(&self.subject)
    }
}

/// The resolved caller: business principal + the identity row behind it.
#[derive(Debug, Clone)]
pub struct AuthedPrincipal {
    pub principal_id: Uuid,
    pub identity_id: Option<Uuid>,
    pub display_name: String,
    pub is_active: bool,
    /// 租户维度（T-021b）：所有租户业务写入的 `tenant_id` 来源。
    pub tenant_id: Uuid,
    /// `core.team_member.role` 的当前值；无成员行时落 `Member`（最小权限）。
    pub team_role: TeamRole,
    /// 是否可进入 Team 管理面 = `team_role.is_owner()`（P4-ORG：admin 角色已取消）。
    pub is_admin: bool,
    pub auth_mode: String,
    pub provider: String,
    pub claims_tenant_key: String,
    pub subject: String,
    pub client: Option<String>,
}

impl AuthedPrincipal {
    pub fn audit_actor(&self) -> AuditActor {
        AuditActor {
            principal_id: self.principal_id,
            identity_id: self.identity_id,
            client: self.client.clone(),
            auth_mode: Some(self.auth_mode.clone()),
            claimed_device_id: None,
        }
    }

    /// T-088：请求级真人身份（`HumanActor`）——**唯一生产点**在鉴权层，供 `/mcp`
    /// 工具层经 rmcp `RequestContext.extensions` 只读取用。
    pub fn human_actor(&self) -> pm_application::caller::HumanActor {
        pm_application::caller::HumanActor {
            principal_id: self.principal_id,
            tenant_id: self.tenant_id,
            identity_id: self.identity_id,
            client: self.client.clone(),
            auth_mode: self.auth_mode.clone(),
        }
    }
}

/// The bearer gate: verify the JWT, require `tid`, and forward typed claims.
pub async fn require_bearer(
    State(auth): State<AuthState>,
    headers: HeaderMap,
    request: Request,
    next: Next,
) -> Response {
    // 公开路径（健康探针 / 接入引导）不鉴权：agent 在拿到 key 之前就要拉取
    // 接入指引，走不到这一步就没有「粘贴 URL → 帮我安装」。
    if is_public_path(request.uri().path()) {
        return next.run(request).await;
    }
    // V-05-1 Client Registry（0049）：`cpk_` 前缀 = Client 凭据通道。
    // 约束 A：仅 /mcp 面开放；解析（四项验证链）失败一律 401，**绝不回退
    // 真人 JWT 认证路径**；每请求直查库（约束 C：撤销即时，无缓存窗口）。
    // C-7 路径检查（DEV-REVIEW-075 F-05 规范性约束）：**段级匹配**
    //（`/mcp` 或 `/mcp/` 前缀），不得退回任意前缀匹配；此检查先于凭据解析，
    // 位置与顺序不动。SSE query 回退的 cpk_ 令牌进入同一分支受同一约束。
    if let Some(token) = request_token(&headers, request.uri()) {
        if token.starts_with(pm_application::device_credential::CREDENTIAL_PREFIX) {
            let path = request.uri().path();
            if !(path == "/mcp" || path.starts_with("/mcp/")) {
                return unauthorized("IAM_AUTH_1007", "client credentials are only valid on /mcp");
            }
            return match pm_application::device_credential::resolve(&auth.pool, token).await {
                Ok(Some(resolved)) => {
                    // 权限门（require_mcp_permission）读 AuthenticatedIdentity——
                    // 两种归属的权限真源都是 granted_permissions 列（Q-C 双轨）。
                    let identity = AuthenticatedIdentity {
                        provider: "client-registry",
                        claims_tenant_key: "-".to_string(),
                        subject: resolved.device_id.to_string(),
                        roles: vec![],
                        permissions: resolved.permissions,
                        aud: None,
                        client_id: Some("cpk".to_string()),
                        purpose: None,
                        ct: false,
                        nickname: None,
                        username: None,
                    };
                    let mut request = request;
                    request.extensions_mut().insert(identity);
                    // 归属分流（DEV-TASK-084 设计 §4.5）：
                    match resolved.owner {
                        // 个人归属（存量行为不变）：注入 AuthedPrincipal +
                        // HumanActor（授权主体 = 凭据 owner）。
                        pm_application::device_credential::CredentialOwner::Principal {
                            principal_id,
                        } => {
                            let team_role = team_role_of(&auth.pool, principal_id).await;
                            let principal = AuthedPrincipal {
                                principal_id,
                                identity_id: None,
                                display_name: format!("client:{}", resolved.device_id),
                                is_active: true,
                                tenant_id: resolved.tenant_id,
                                team_role,
                                is_admin: team_role.is_owner(),
                                auth_mode:
                                    pm_application::device_credential::CLIENT_CREDENTIAL_AUTH_MODE
                                        .to_string(),
                                provider: "client-registry".to_string(),
                                claims_tenant_key: "-".to_string(),
                                subject: resolved.device_id.to_string(),
                                client: Some("cpk".to_string()),
                            };
                            request.extensions_mut().insert(principal.human_actor());
                            request.extensions_mut().insert(principal);
                        }
                        // 团队归属（通道③ team_credential）：注入团队凭据标记
                        //（resolve_principal / require_active 识别放行；pm-mcp
                        // 工具层读取），**不注入** `HumanActor` 与
                        // `AuthedPrincipal`——团队凭据请求全程不存在人类形态
                        // 主体，任何提取 AuthedPrincipal 的 REST 处理器即使
                        // 路径检查被绕过也拿不到主体（C-6/C-7 结构性保证）。
                        pm_application::device_credential::CredentialOwner::Team { team_id } => {
                            request.extensions_mut().insert(
                                pm_application::caller::TeamCredentialActor {
                                    tenant_id: resolved.tenant_id,
                                    team_id,
                                    device_id: resolved.device_id,
                                },
                            );
                        }
                    }
                    request
                        .extensions_mut()
                        .insert(pm_application::caller::ClientChannel {
                            device_id: resolved.device_id,
                        });
                    // 凭据即设备声明（免 X-header；attach_device_claim 识别此扩展）。
                    request
                        .extensions_mut()
                        .insert(pm_application::caller::DeviceClaim::valid(
                            resolved.device_id,
                        ));
                    next.run(request).await
                }
                _ => unauthorized("IAM_AUTH_1008", "invalid client credential"),
            };
        }
    }
    let Some(jwks) = auth.jwks.as_ref() else {
        return unauthorized("IAM_AUTH_1004", "bearer layer is not configured");
    };
    let Some(token) = request_token(&headers, request.uri()) else {
        return unauthorized("IAM_AUTH_1005", "missing bearer token");
    };
    match verify_token(token, jwks, None).await {
        Ok(claims) if claims.get("tid").is_some() => match AuthenticatedIdentity::parse(&claims) {
            Some(identity) => {
                let mut request = request;
                request.extensions_mut().insert(identity);
                next.run(request).await
            }
            // `sub` 缺失：签了名但没有主体，按无效 token 处理（fail closed）。
            None => unauthorized("IAM_AUTH_1004", "token missing subject claim (sub)"),
        },
        Ok(_) => unauthorized("IAM_AUTH_1004", "token missing tenant claim (tid)"),
        Err(e) => {
            // 2026-11-05 排障：Err 此前被吞成通用 "invalid token"，本地验签
            // VALID 却 401 时无从定位；打出具体变体（签名/过期/未知 kid/格式）。
            tracing::warn!(error = %e, "bearer token verification failed");
            unauthorized("IAM_AUTH_1004", "invalid token")
        }
    }
}

/// Identity → `core.principal` mapping. Unknown triples are provisioned as
/// **inactive** (`is_active=false`) unless they match the configured first admin
/// pair; no project membership is granted here (`v1` §5 方案 C).
pub async fn resolve_principal(
    State(auth): State<AuthState>,
    request: Request,
    next: Next,
) -> Response {
    if is_public_path(request.uri().path()) {
        return next.run(request).await;
    }
    // DEV-TASK-084（必改点，设计 §4.5 / DEV-REVIEW-075 F-01）：团队凭据标记
    // 命中即放行——有效性已由 require_bearer 的解析确立（active 设备、未撤销、
    // 所属团队存在）。**绝不进入既有 JWT 身份路径**：不镜像租户、不
    // provision 主体（该路径若被走进，会为 claims_tenant_key="-" 镜像假租户
    // 并 provision 未激活主体，每请求留垃圾行——C7-4 守住这一点）。未命中时
    // 行为不变。
    if request
        .extensions()
        .get::<pm_application::caller::TeamCredentialActor>()
        .is_some()
    {
        return next.run(request).await;
    }
    // V-05-1：cpk_ 凭据通道在 require_bearer 已产出完整 principal——直接放行。
    if request.extensions().get::<AuthedPrincipal>().is_some() {
        return next.run(request).await;
    }
    let identity = request.extensions().get::<AuthenticatedIdentity>().cloned();
    let Some(identity) = identity else {
        // Unreachable when the bearer layer is present; fail closed anyway.
        return unauthorized("IAM_AUTH_1005", "missing bearer token");
    };
    if identity.is_service() {
        return forbidden(
            "IAM_PERM_3003",
            "service tokens are not accepted on business endpoints",
        );
    }
    if identity.ct {
        return forbidden("IAM_PERM_3004", "cross-tenant tokens are not accepted");
    }
    match resolve_or_provision(&auth, &identity).await {
        Ok(principal) => {
            let mut request = request;
            // T-088：HumanActor 与 AuthedPrincipal 同点生产，供 /mcp 工具层只读。
            request.extensions_mut().insert(principal.human_actor());
            request.extensions_mut().insert(principal);
            next.run(request).await
        }
        Err(err) => {
            tracing::error!(error = %err, "identity resolution failed");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({
                    "code": "IAM_AUTH_1006",
                    "message": "identity resolution failed"
                })),
            )
                .into_response()
        }
    }
}

/// Fail closed on inactive principals. Self-inspection stays available so a
/// caller can learn its own activation state (`v1` §6 鉴权矩阵).
pub async fn require_active(request: Request, next: Next) -> Response {
    let path = request.uri().path().to_string();
    if is_public_path(&path)
        || is_self_service_path(&path)
        || request.method() == axum::http::Method::OPTIONS
    {
        return next.run(request).await;
    }
    // DEV-TASK-084（必改点，设计 §4.5）：团队凭据标记识别放行——有效性已由
    // require_bearer 解析确立（active 设备、未撤销、团队存在；无 principal
    // 激活态可言）。其余行为不变。
    if request
        .extensions()
        .get::<pm_application::caller::TeamCredentialActor>()
        .is_some()
    {
        return next.run(request).await;
    }
    match request.extensions().get::<AuthedPrincipal>() {
        Some(principal) if principal.is_active => next.run(request).await,
        Some(_) => forbidden("IAM_PERM_3002", "principal is not activated"),
        // Unreachable when `resolve_principal` is present; fail closed anyway.
        None => unauthorized("IAM_AUTH_1005", "missing bearer token"),
    }
}

/// 公开路径（免鉴权）：健康探针与执行端接入引导。
///
/// - `/health`：部署就绪探针（runbook §二 的部署校验）。
/// - `/install`、`/install/{tool}`：执行端接入指引——agent 在拿到 API Key
///   **之前**就要拉取它，所以必须免鉴权。
/// - `/v1/pm/setup/status`：首管理员初始化探测（空库强制注册），只暴露
///   布尔状态，无凭据、无业务数据。
///
/// 公开路径不返回任何凭据：指引里只有配置片段与 `<API_KEY>` 占位符。
pub fn is_public_path(path: &str) -> bool {
    path == "/health"
        || path == "/.well-known/jwks.json"
        || path == "/install"
        || path.starts_with("/install/")
        || path == "/v1/pm/setup/status"
}

fn is_self_service_path(path: &str) -> bool {
    // `/v1/pm/me`：未激活主体唯一的自查入口（v1 §6 鉴权矩阵）。
    // Team Onboarding（0044）：建团认领与邀请接受/预览也是未激活 principal 的
    // 合法动作（产品裁决 Q1：首登必须建团或入团）；全部精确匹配，仍在
    // bearer 层之内（拒绝匿名），不扩大公开面。
    path == "/health"
        || path == "/v1/pm/me"
        || path == "/v1/pm/teams"
        || path == "/v1/pm/invitations/preview"
        || path == "/v1/pm/invitations/accept"
        || path == "/v1/pm/invitation-links/preview"
        || path == "/v1/pm/invitation-links/accept"
}

/// off 模式允许的非生产环境名（DEV-TASK-038-SECURITY-04-R1 / R-04-04 严格
/// 允许列表）。仓库与部署面未使用其他非生产环境名（`AI_PM_ENV` 仅
/// `production` 标记一种取值在用），因此不设扩展点：新增环境名必须显式
/// 修改此处并走审查，不得默默扩大。
const OFF_MODE_ALLOWED_ENVS: [&str; 2] = ["dev", "test"];

/// off 模式启动守卫（fail-to-start，R-04-04 严格允许列表）：`AI_PM_AUTH_MODE=off`
/// 只允许在**显式声明的**开发/测试环境运行——`AI_PM_ENV` 必须精确等于 `dev`
/// 或 `test`。未设置、空串、`production`、未知值一律**拒绝启动**：不能依赖
/// 「生产部署应该正确设置环境变量」的约定兜底，也不能让未标记环境静默以
/// dev-off Owner principal 免鉴权跑起来。其余 auth_mode（`jwks` 等，默认
/// fail-closed）与任意 env 组合不受影响。
///
/// 矩阵：
///
/// | AI_PM_AUTH_MODE | AI_PM_ENV | 结果 |
/// |---|---|---|
/// | off | dev / test | 允许 |
/// | off | production | 拒绝 |
/// | off | 未设置/空/未知值 | 拒绝 |
/// | jwks（或其他） | 任意 | 正常启动 |
pub fn ensure_off_mode_allowed(auth_mode: &str, deploy_env: &str) -> Result<(), &'static str> {
    if auth_mode != "off" {
        return Ok(());
    }
    if OFF_MODE_ALLOWED_ENVS.contains(&deploy_env) {
        Ok(())
    } else {
        Err("AI_PM_AUTH_MODE=off requires AI_PM_ENV to be explicitly 'dev' or 'test' (got unset, empty, or unknown value)")
    }
}

/// `AI_PM_AUTH_MODE=off`: inject the fixed `dev-off` principal instead of
/// removing the gates. The row is materialised only for write requests so an
/// empty test database keeps answering zero totals for `GET /v1/pm/principals`.
pub async fn inject_dev_principal(
    State(auth): State<AuthState>,
    request: Request,
    next: Next,
) -> Response {
    let writes = !matches!(
        request.method(),
        &axum::http::Method::GET | &axum::http::Method::HEAD | &axum::http::Method::OPTIONS
    );
    if writes {
        // principal 与 tenant_member 一起物化到系统租户（Q6）；只随写请求落库，
        // 保证空库下 `GET` 仍返回零总数。
        let seed = async {
            crate::support::repos::identity_repo(&auth.pool)
                .ensure_dev_off(DEV_OFF_PRINCIPAL, SYSTEM_TENANT)
                .await
        }
        .await;
        if let Err(err) = seed {
            tracing::error!(error = %err, "failed to materialise the dev-off principal");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({ "code": "IAM_AUTH_1006", "message": "identity resolution failed" })),
            )
                .into_response();
        }
    }
    let mut request = request;
    let principal = AuthedPrincipal {
        principal_id: DEV_OFF_PRINCIPAL,
        identity_id: None,
        display_name: "dev-off".to_string(),
        is_active: true,
        tenant_id: SYSTEM_TENANT,
        team_role: TeamRole::Owner,
        is_admin: true,
        auth_mode: "off".to_string(),
        provider: "dev-off".to_string(),
        claims_tenant_key: "-".to_string(),
        subject: "dev-off".to_string(),
        client: None,
    };
    request.extensions_mut().insert(principal.human_actor());
    request.extensions_mut().insert(principal);
    next.run(request).await
}

async fn resolve_or_provision(
    auth: &AuthState,
    identity: &AuthenticatedIdentity,
) -> Result<AuthedPrincipal, IdentityRepoError> {
    // Q1：上游 tid 1:1 镜像为 core.tenant（自动建即生效）。
    let tenant_id = ensure_tenant(auth, identity).await?;

    let repo = crate::support::repos::identity_repo(&auth.pool);
    let existing = repo
        .find_identity(identity.provider, tenant_id, &identity.subject)
        .await?;

    let ResolvedIdentity {
        identity_id,
        principal_id,
        is_active,
        display_name,
    } = match existing {
        Some(row) => row,
        None => {
            // 首次见到未知三元组：建 principal（默认未激活）+ identity + tenant_member。
            // 首次管理员的 env 对命中时：直接激活且 role='owner'（Q2 冷启动唯一入口）。
            let is_first_admin = auth
                .config
                .is_first_admin(&identity.claims_tenant_key, &identity.subject);
            repo.provision_principal(ProvisionIdentity {
                provider: identity.provider,
                tenant_id,
                subject: &identity.subject,
                display_name: identity.display_name(),
                is_active: is_first_admin,
                role: if is_first_admin { "owner" } else { "member" },
            })
            .await?
        }
    };

    // D5：角色唯一事实源是库内的 tenant_member.role，不是 token roles。
    let role = repo.tenant_role(tenant_id, principal_id).await?;
    let team_role = role
        .as_deref()
        .and_then(TeamRole::parse)
        .unwrap_or_else(TeamRole::min_privilege);

    Ok(AuthedPrincipal {
        principal_id,
        identity_id: Some(identity_id),
        display_name,
        is_active,
        tenant_id,
        team_role,
        is_admin: team_role.is_owner(),
        auth_mode: identity.auth_mode().to_string(),
        provider: identity.provider.to_string(),
        claims_tenant_key: identity.claims_tenant_key.clone(),
        subject: identity.subject.clone(),
        client: identity.client_id.clone(),
    })
}

/// 按 `(provider, tid)` 找租户，没有就建（显示名取 `provider:tid`）。
/// 并发输家（`ON CONFLICT` 未插入）再读一次赢家的行。
async fn ensure_tenant(
    auth: &AuthState,
    identity: &AuthenticatedIdentity,
) -> Result<Uuid, IdentityRepoError> {
    let repo = crate::support::repos::identity_repo(&auth.pool);
    if let Some(id) = repo
        .find_tenant(identity.provider, &identity.claims_tenant_key)
        .await?
    {
        return Ok(id);
    }
    let display_name = format!("{}:{}", identity.provider, identity.claims_tenant_key);
    match repo
        .insert_tenant(
            identity.provider,
            &identity.claims_tenant_key,
            &display_name,
        )
        .await?
    {
        Some(id) => Ok(id),
        None => Ok(repo
            .find_tenant(identity.provider, &identity.claims_tenant_key)
            .await?
            .expect("conflict winner's tenant row")),
    }
}

/// SSE 路径：`EventSource` 不能带自定义头，只能把 token 放 query。
const SSE_PATH: &str = "/v1/pm/events/stream";

/// MCP endpoint gate (integration spec Phase 1 §3). 方案 A 权限解耦
/// （lmms 1.9.0 起 LMMS 不再签发任何 `PM_*` 业务权限码）后按 provider 分流：
/// - `client-registry`（`cpk_` 设备凭据）：权限真源 = AI-PM DB
///   `granted_permissions`；工具按显式分类执行最小权限门：READ 类需 READ，
///   文档写类需 READ + DOCUMENT_WRITE，ACP 报告/命令类仅需各自专用权限码；
///   KB 红线确认/否决只接受 LMMS interactive 人类 JWT；未分类工具 fail-closed。
/// - `lmms`（人类已激活 JWT）：JWT 不再携带 `PM_MCP_*`，本门对 lmms 通道
///   不做权限码校验，L2 授权由外层 `resolve_principal` + `require_active` 与
///   工具层 `ensure_member` 承担。
/// Only POSTs are parsed — GET is the SSE transport.
const MCP_READ_PERMISSION: &str = "PM_MCP_READ";
const MCP_BODY_LIMIT: usize = 256 * 1024;

/// Every registered MCP tool must have an explicit permission class.
/// ReadCapability tools use the historical PM_MCP_READ grant; document writes
/// require READ plus DOCUMENT_WRITE; ACP report/command tools use their dedicated
/// capability without inheriting READ. Confirmation tools require an interactive
/// human JWT. Unknown tools fail closed for Client Credentials.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum McpToolPermission {
    ReadCapability,
    ReadAndRequires(&'static str),
    Requires(&'static str),
    HumanInteractiveOnly,
    Unknown,
}

const MCP_TOOL_PERMISSIONS: [(&str, McpToolPermission); 26] = [
    (
        "pm_submit_technical_design",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_get_submission_status",
        McpToolPermission::ReadCapability,
    ),
    ("pm_get_task_context", McpToolPermission::ReadCapability),
    ("pm_list_tasks", McpToolPermission::ReadCapability),
    (
        "pm_submit_document",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_propose_document",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_confirm_document_proposal",
        McpToolPermission::HumanInteractiveOnly,
    ),
    (
        "pm_veto_document_revision",
        McpToolPermission::HumanInteractiveOnly,
    ),
    ("pm_discovery_get", McpToolPermission::ReadCapability),
    (
        "pm_discovery_get_context",
        McpToolPermission::ReadCapability,
    ),
    (
        "pm_discovery_submit_findings",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    ("pm_submit_evidence", McpToolPermission::ReadCapability),
    (
        "pm_discovery_submit_answers",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_discovery_submit_proposal",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_discovery_complete",
        McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"),
    ),
    (
        "pm_report_interaction",
        McpToolPermission::Requires("PM_MCP_AGENT_REPORT"),
    ),
    (
        "pm_poll_commands",
        McpToolPermission::Requires("PM_MCP_COMMAND"),
    ),
    (
        "pm_ack_command",
        McpToolPermission::Requires("PM_MCP_COMMAND"),
    ),
    (
        "pm_report_checkpoint",
        McpToolPermission::Requires("PM_MCP_AGENT_REPORT"),
    ),
    (
        "pm_discover_runs",
        McpToolPermission::Requires("PM_MCP_COMMAND"),
    ),
    (
        "pm_reacquire_lease",
        McpToolPermission::Requires("PM_MCP_COMMAND"),
    ),
    (
        "pm_report_consumption",
        McpToolPermission::Requires("PM_MCP_AGENT_REPORT"),
    ),
    ("pm_claim_task", McpToolPermission::ReadCapability),
    ("pm_get_run_context", McpToolPermission::ReadCapability),
    ("pm_report_progress", McpToolPermission::ReadCapability),
    ("pm_submit_result", McpToolPermission::ReadCapability),
];

/// Permission gate layered *inside* [`require_bearer`], so claims are already
/// verified and present in the request extensions.
///
/// 方案 A（2026-12-03 裁决）：权限码校验仅作用于 `client-registry`（`cpk_`）
/// 通道；`lmms` 人类通道的 JWT 已无 `PM_*` claim，直接放行到后续 L2 授权
/// （`resolve_principal`/`require_active`/工具层 `ensure_member`）。
pub async fn require_mcp_permission(
    identity: Option<Extension<AuthenticatedIdentity>>,
    request: Request,
    next: Next,
) -> Response {
    let Some(Extension(identity)) = identity else {
        // Unreachable when the bearer layer is present; fail closed anyway.
        return unauthorized("IAM_AUTH_1005", "missing bearer token");
    };
    let is_client_credential = identity.provider == "client-registry";
    if request.method() != axum::http::Method::POST {
        // The GET/SSE transport is read-side only; keep its historical READ gate
        // for Client Credentials. LMMS JWTs continue through the L2 member gate.
        if is_client_credential && !identity.has_permission(MCP_READ_PERMISSION) {
            return forbidden("IAM_PERM_3001", "permission denied: PM_MCP_READ required");
        }
        return next.run(request).await;
    }

    let (parts, body) = request.into_parts();
    let bytes = match axum::body::to_bytes(body, MCP_BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return (
                StatusCode::PAYLOAD_TOO_LARGE,
                Json(json!({
                    "code": "IAM_REQUEST_TOO_LARGE",
                    "message": "mcp request body exceeds the 256 KiB limit"
                })),
            )
                .into_response()
        }
    };
    match required_tool_permission(&bytes) {
        Some(McpToolPermission::HumanInteractiveOnly) => {
            if identity.provider != "lmms" || identity.auth_mode() != "interactive" {
                return forbidden(
                    "IAM_PERM_3001",
                    "permission denied: trusted interactive human credential required",
                );
            }
        }
        Some(McpToolPermission::ReadCapability) if is_client_credential => {
            if !identity.has_permission(MCP_READ_PERMISSION) {
                return forbidden("IAM_PERM_3001", "permission denied: PM_MCP_READ required");
            }
        }
        Some(McpToolPermission::ReadAndRequires(permission)) if is_client_credential => {
            if !identity.has_permission(MCP_READ_PERMISSION) {
                return forbidden("IAM_PERM_3001", "permission denied: PM_MCP_READ required");
            }
            if !identity.has_permission(permission) {
                return forbidden(
                    "IAM_PERM_3001",
                    &format!("permission denied: {permission} required"),
                );
            }
        }
        Some(McpToolPermission::Requires(permission)) if is_client_credential => {
            if !identity.has_permission(permission) {
                return forbidden(
                    "IAM_PERM_3001",
                    &format!("permission denied: {permission} required"),
                );
            }
        }
        Some(McpToolPermission::Unknown) => {
            return forbidden(
                "IAM_PERM_3001",
                "permission denied: MCP tool has no explicit permission classification",
            );
        }
        Some(_) => {}
        None => {
            if is_client_credential && !has_any_mcp_permission(&identity) {
                return forbidden(
                    "IAM_PERM_3001",
                    "permission denied: an MCP capability is required",
                );
            }
        }
    }
    next.run(Request::from_parts(parts, axum::body::Body::from(bytes)))
        .await
}

fn has_any_mcp_permission(identity: &AuthenticatedIdentity) -> bool {
    [
        "PM_MCP_READ",
        "PM_MCP_DOCUMENT_WRITE",
        "PM_MCP_AGENT_REPORT",
        "PM_MCP_COMMAND",
    ]
    .iter()
    .any(|permission| identity.has_permission(permission))
}

/// Resolve a `tools/call` to an explicit permission class. A malformed
/// tools/call or an unregistered/unclassified name is denied, not treated as
/// read-only. Non-tool JSON-RPC frames return None.
fn required_tool_permission(body: &[u8]) -> Option<McpToolPermission> {
    let value: Value = match serde_json::from_slice(body) {
        Ok(value) => value,
        Err(_) => return Some(McpToolPermission::Unknown),
    };
    // Batch requests are not permission-classified as a unit; deny them rather
    // than letting embedded tools/call frames fall through the non-tool path.
    if value.is_array() {
        return Some(McpToolPermission::Unknown);
    }
    let Some(method) = value.get("method").and_then(Value::as_str) else {
        return Some(McpToolPermission::Unknown);
    };
    if method != "tools/call" {
        return None;
    }
    let Some(tool) = value
        .get("params")
        .and_then(|params| params.get("name"))
        .and_then(Value::as_str)
    else {
        return Some(McpToolPermission::Unknown);
    };
    Some(
        MCP_TOOL_PERMISSIONS
            .iter()
            .find(|(name, _)| *name == tool)
            .map(|(_, permission)| *permission)
            .unwrap_or(McpToolPermission::Unknown),
    )
}

/// Header first; the query fallback is scoped to the one SSE endpoint so the
/// token-in-URL surface never widens beyond it.
fn request_token<'a>(headers: &'a HeaderMap, uri: &'a axum::http::Uri) -> Option<&'a str> {
    bearer_token(headers).or_else(|| {
        if uri.path() == SSE_PATH {
            query_access_token(uri)
        } else {
            None
        }
    })
}

/// Extracts `access_token` from the raw query string (JWTs are base64url + dots,
/// no percent-decoding needed).
fn query_access_token(uri: &axum::http::Uri) -> Option<&str> {
    uri.query()?.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key == "access_token" && !value.is_empty()).then_some(value)
    })
}

/// Extracts the raw JWT from an `Authorization: Bearer <jwt>` header.
fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?;
    value
        .strip_prefix("Bearer ")
        .or_else(|| value.strip_prefix("bearer "))
        .filter(|token| !token.trim().is_empty())
        .map(str::trim)
}

/// cpk 通道：Team Owner 角色（无行 = Member，最小权限）。
async fn team_role_of(pool: &sqlx::PgPool, principal_id: Uuid) -> TeamRole {
    let role = crate::support::repos::identity_repo(pool)
        .any_tenant_role(principal_id)
        .await
        .ok()
        .flatten();
    match role.as_deref() {
        Some("owner") => TeamRole::Owner,

        _ => TeamRole::Member,
    }
}

/// `tid` 在上游是数值，`sub` 是字符串；统一按文本读，数值型转字符串。
fn claim_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::to_string)
        .or_else(|| value.as_i64().map(|n| n.to_string()))
        .or_else(|| value.as_u64().map(|n| n.to_string()))
}

fn claim_text_opt(value: Option<&Value>) -> Option<String> {
    match value {
        Some(value) => claim_text(value),
        None => None,
    }
}

fn claim_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn unauthorized(code: &str, message: &str) -> Response {
    let body = json!({ "code": code, "message": message });
    (StatusCode::UNAUTHORIZED, Json(body)).into_response()
}
fn forbidden(code: &str, message: &str) -> Response {
    let body = json!({ "code": code, "message": message });
    (StatusCode::FORBIDDEN, Json(body)).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(claims: Value) -> AuthenticatedIdentity {
        AuthenticatedIdentity::parse(&claims).expect("test claims must parse")
    }

    fn base_claims() -> Value {
        json!({
            "tid": 1,
            "sub": "usr-1",
            "roles": ["member"],
            "permissions": ["pm.requirement.read"],
        })
    }

    #[test]
    fn mcp_tool_registry_matches_the_permission_matrix_exactly() {
        let mut registered = pm_mcp::registered_tool_names();
        let mut classified: Vec<String> = MCP_TOOL_PERMISSIONS
            .iter()
            .map(|(name, _)| (*name).to_string())
            .collect();
        registered.sort();
        classified.sort();
        assert_eq!(
            registered, classified,
            "every exposed MCP tool must have exactly one permission class"
        );
        assert!(registered.contains(&"pm_confirm_document_proposal".to_string()));
        assert!(registered.contains(&"pm_veto_document_revision".to_string()));
    }

    #[test]
    fn every_registered_tool_has_an_explicit_permission_class() {
        assert_eq!(MCP_TOOL_PERMISSIONS.len(), 26);
        for (index, (name, permission)) in MCP_TOOL_PERMISSIONS.iter().enumerate() {
            assert!(!name.is_empty());
            assert_ne!(*permission, McpToolPermission::Unknown);
            assert!(
                !MCP_TOOL_PERMISSIONS[..index]
                    .iter()
                    .any(|(prior, _)| prior == name),
                "duplicate permission classification for {name}"
            );
        }
    }

    #[test]
    fn read_and_write_tools_have_explicit_classes() {
        let body = |tool: &str| {
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool}})
                .to_string()
                .into_bytes()
        };
        assert_eq!(
            required_tool_permission(&body("pm_get_task_context")),
            Some(McpToolPermission::ReadCapability)
        );
        // pm_submit_evidence is explicitly retained on the execution READ grant
        // by the Runner implementation contract.
        assert_eq!(
            required_tool_permission(&body("pm_submit_evidence")),
            Some(McpToolPermission::ReadCapability)
        );
        // The original four execution tools retain their historical READ
        // capability per ACP §1.6; the new report/command tools use the
        // dedicated narrower codes.
        for tool in [
            "pm_claim_task",
            "pm_get_run_context",
            "pm_report_progress",
            "pm_submit_result",
        ] {
            assert_eq!(
                required_tool_permission(&body(tool)),
                Some(McpToolPermission::ReadCapability),
                "{tool} retains the existing execution-plane READ capability"
            );
        }
        assert_eq!(
            required_tool_permission(&body("pm_report_interaction")),
            Some(McpToolPermission::Requires("PM_MCP_AGENT_REPORT"))
        );
        assert_eq!(
            required_tool_permission(&body("pm_ack_command")),
            Some(McpToolPermission::Requires("PM_MCP_COMMAND"))
        );
        assert_eq!(
            required_tool_permission(&body("pm_submit_document")),
            Some(McpToolPermission::ReadAndRequires("PM_MCP_DOCUMENT_WRITE"))
        );
        assert_eq!(
            required_tool_permission(&body("pm_confirm_document_proposal")),
            Some(McpToolPermission::HumanInteractiveOnly)
        );
        assert_eq!(
            required_tool_permission(&body("pm_veto_document_revision")),
            Some(McpToolPermission::HumanInteractiveOnly)
        );
    }

    #[test]
    fn unknown_and_formal_confirmation_tools_fail_closed() {
        let body = |tool: &str| {
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool}})
                .to_string()
                .into_bytes()
        };
        for tool in ["pm_confirm_document_proposal", "pm_veto_document_revision"] {
            assert_eq!(
                required_tool_permission(&body(tool)),
                Some(McpToolPermission::HumanInteractiveOnly),
                "{tool} must require a trusted interactive human identity"
            );
        }
        assert_eq!(
            required_tool_permission(&body("pm_future_unclassified_write")),
            Some(McpToolPermission::Unknown),
            "unclassified tools must not fall through as read-only"
        );
        let batch = serde_json::json!([{
            "jsonrpc":"2.0",
            "id":1,
            "method":"tools/call",
            "params":{"name":"pm_get_task_context"}
        }])
        .to_string()
        .into_bytes();
        assert_eq!(
            required_tool_permission(&batch),
            Some(McpToolPermission::Unknown),
            "batch calls must not bypass the per-tool permission gate"
        );
        assert_eq!(
            required_tool_permission(b"not-json"),
            Some(McpToolPermission::Unknown),
            "invalid JSON must not fall through to the non-tool path"
        );
        assert_eq!(
            required_tool_permission(br#"{"jsonrpc":"2.0","id":1}"#),
            Some(McpToolPermission::Unknown),
            "a request without a method must fail closed"
        );
        let malformed = br#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{}}"#;
        assert_eq!(
            required_tool_permission(malformed),
            Some(McpToolPermission::Unknown)
        );
    }

    #[test]
    fn purpose_user_login_maps_to_interactive() {
        let mut c = base_claims();
        c["purpose"] = json!("user_login");
        c["aud"] = json!("coder-micro-services");
        assert_eq!(identity(c).auth_mode(), "interactive");
    }

    #[test]
    fn purpose_api_key_and_auth_code_map_to_api_key() {
        for p in ["api_key", "auth_code"] {
            let mut c = base_claims();
            c["purpose"] = json!(p);
            c["client_id"] = json!("key-1");
            assert_eq!(identity(c).auth_mode(), "api_key", "purpose={p}");
        }
    }

    #[test]
    fn purpose_is_authoritative_over_aud_inference() {
        // OAuth/机器令牌不该带 aud；若带，purpose 仍赢——权威声明优先于推断。
        let mut c = base_claims();
        c["purpose"] = json!("api_key");
        c["aud"] = json!("coder-micro-services");
        assert_eq!(identity(c).auth_mode(), "api_key");
    }

    #[test]
    fn purpose_service_and_resource_map_to_service() {
        for p in ["service", "resource"] {
            let mut c = base_claims();
            c["purpose"] = json!(p);
            assert_eq!(identity(c).auth_mode(), "service", "purpose={p}");
        }
    }

    #[test]
    fn unknown_purpose_fails_closed_to_unknown() {
        let mut c = base_claims();
        c["purpose"] = json!("interactive"); // 伪造的枚举外值
        c["aud"] = json!("coder-micro-services");
        assert_eq!(identity(c).auth_mode(), "unknown");
    }

    #[test]
    fn legacy_token_without_purpose_keeps_old_inference() {
        // 存量旧令牌：无 purpose，沿用 aud/client_id 推断（兼容语义，契约 §4.7-3）。
        let mut c = base_claims();
        c["aud"] = json!("coder-micro-services");
        assert_eq!(identity(c).auth_mode(), "interactive");

        let mut c = base_claims();
        c["client_id"] = json!("key-1");
        assert_eq!(identity(c).auth_mode(), "api_key");

        assert_eq!(identity(base_claims()).auth_mode(), "unknown");
    }

    #[test]
    fn purpose_non_string_is_coerced_then_fails_closed() {
        // claim_text 对数字做串化（与 tid 同 helper）：42 → Some("42") →
        // 枚举外值 → unknown（fail-closed），绝不落回 legacy 推断。
        let mut c = base_claims();
        c["purpose"] = json!(42);
        c["aud"] = json!("coder-micro-services");
        let id = identity(c);
        assert_eq!(id.purpose.as_deref(), Some("42"));
        assert_eq!(id.auth_mode(), "unknown");
    }

    #[test]
    fn off_mode_env_matrix_is_strict_allowlist() {
        // DEV-TASK-038-SECURITY-04-R1 / R-04-04 全矩阵（fail-to-start）：
        // off 只在显式 dev/test 放行；production、未设置（空串）、未知值一律
        // 拒绝——不依赖「生产应该正确设置环境变量」的约定兜底。
        assert!(ensure_off_mode_allowed("off", "dev").is_ok());
        assert!(ensure_off_mode_allowed("off", "test").is_ok());

        assert!(ensure_off_mode_allowed("off", "production").is_err());
        assert!(ensure_off_mode_allowed("off", "").is_err()); // 未设置（unwrap_or_default）
        assert!(ensure_off_mode_allowed("off", "staging").is_err()); // 未知值
        assert!(ensure_off_mode_allowed("off", "prod").is_err());
        assert!(ensure_off_mode_allowed("off", " dev").is_err()); // 不 trim：精确匹配
        assert!(ensure_off_mode_allowed("off", "DEV").is_err()); // 大小写敏感
    }

    #[test]
    fn jwks_mode_always_starts() {
        // jwks（默认 fail-closed）+ 任意 env → 放行（R-04-04 不影响非 off 模式）。
        assert!(ensure_off_mode_allowed("jwks", "production").is_ok());
        assert!(ensure_off_mode_allowed("jwks", "").is_ok());
        assert!(ensure_off_mode_allowed("jwks", "unknown-env").is_ok());
    }
}
