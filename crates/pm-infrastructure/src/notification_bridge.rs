//! AI-PM → LMMS `notification-service` 内部通知桥接（DEV-TASK-188 WP-3，
//! 协议 `IVP-AI-PM-NOTIFICATION-001` Draft 0.1.0）。
//!
//! 职责：在 AI-PM 业务事实（`integration.notification`）已提交后，以服务身份
//! （service-jwt `aud=notification-service`，`tid` = 上游租户数字镜像）调用
//! `POST /notification/internal/notifications`，把事件投递为租户用户的站内通知
//! （等价于一条 `published` 公告 + 收件人 + 投递记录 + outbox 事件）。
//!
//! 「哪个事件通知谁」归 AI-PM：收件人 = 项目 owning Team 中活跃人类成员且
//! 具备 `core.principal_identity(provider='lmms', tenant_id=项目租户)` 的
//! `subject`（即 IAM user id，与 notification-service 收件人 `user_id` 同源），
//! 去重后按 subject 升序，最多 [`MAX_RECIPIENTS`] 人。
//!
//! 降级与失败语义（协议 §4 / §7 / §8）：
//! - 无 bootstrap token（`SERVICE_BOOTSTRAP_FILE`），或 `NOTIFICATION_SERVICE_URL`
//!   显式置空/`off` ⇒ [`NotificationBridge::from_env`] 返回 `None`：handler 不
//!   投递、只记 warn；业务事件照常确认，不阻塞 outbox。
//! - 租户未映射到 LMMS 数字 tid（dev-off / `system` 租户）或解析不到收件人 ⇒
//!   [`NotifyOutcome::Skipped`]：warn 留痕，不调用、不向全租户广播、不失败。
//! - 铸 token 失败 / 传输错误 / 4xx / 5xx ⇒ `Err`，由 outbox 既有退避重试兜底
//!   （至少一次 + `dedupe_key` 幂等）；重试耗尽进入死信并保留 `last_error`。
//!   桥接本身不做循环重试，也不吞掉失败。

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use digua_common_jwt::{ServiceJwtCache, ServiceJwtConfig};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use uuid::Uuid;

/// 协议 §4：AI-PM 环境变量 `NOTIFICATION_SERVICE_URL` 的默认值。
pub const DEFAULT_NOTIFICATION_SERVICE_URL: &str = "http://notification-service:8083";
/// `AI_PM_TOKEN_SERVICE_URL` 的默认值（与 pm-api / pm-worker 既有出站一致）。
pub const DEFAULT_TOKEN_SERVICE_URL: &str = "http://token-service:8082";
/// service-jwt 的 `aud`（token-service 按此铸短时令牌）。
pub const NOTIFICATION_SERVICE_AUDIENCE: &str = "notification-service";
/// 调用方服务名（与 `SERVICE_BOOTSTRAP_OWNER` 默认值 `pm-api` 同身份）。
pub const CALLER_SERVICE_NAME: &str = "pm-api";
/// 系统通知归因（OD-3）：`system:` 前缀与人工公告（IAM subject）区分；管理端 /
/// 前端按此前缀把公告识别为「系统通知」并只读展示（与 welcome 公告的
/// `created_by='system'` 同族）。
pub const SYSTEM_CREATED_BY: &str = "system:pm";

/// 协议 §5.1：单条通知收件人上限。
pub const MAX_RECIPIENTS: usize = 500;
/// 协议 §5.1：标题字符上限。
pub const MAX_TITLE_CHARS: usize = 200;
/// 协议 §5.1：正文字符上限。
pub const MAX_BODY_CHARS: usize = 4000;

/// 协议 §5.1 推荐的幂等键前缀：`pm:notification:{notification_id}`。
const DEDUPE_KEY_PREFIX: &str = "pm:notification:";
/// 通知刷新信号（SSE）的 PG NOTIFY 频道（DEV-TASK-188 WP-4；pm-api
/// `notification_stream::CHANNEL` 复用本常量）。
pub const NOTIFICATION_STREAM_CHANNEL: &str = "pm_notification";
/// 信号载荷里的业务事件类别（`integration.notification.kind`）。
const SIGNAL_KIND_RUN_COMPLETED: &str = "run_completed";
const CONNECT_TIMEOUT_SECS: u64 = 2;
const REQUEST_TIMEOUT_SECS: u64 = 5;

/// 收件人（v0.1 仅 `scope_type=user`）。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NotificationRecipient {
    pub user_id: String,
}

/// `POST /notification/internal/notifications` 请求体。
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InternalNotificationRequest {
    pub dedupe_key: String,
    pub title: String,
    pub body: String,
    pub recipients: Vec<NotificationRecipient>,
    pub created_by: String,
}

/// 成功响应（201 新建 / 200 幂等命中）。
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct InternalNotificationAck {
    pub id: i64,
    pub dedupe_key: String,
    pub created: bool,
    pub status: String,
    pub published_at: String,
    pub recipient_count: i64,
}

/// 一次桥接的结果：真正投递成功，或按降级策略跳过（均不报错）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyOutcome {
    Delivered {
        announcement_id: i64,
        created: bool,
        recipient_count: i64,
    },
    Skipped(String),
}

/// 桥接失败（可观测；handler 将其作为 outbox 重试原因）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BridgeError {
    /// service-jwt 铸造失败（token-service 不可用 / bootstrap 被拒）。
    Token(String),
    /// 连接 / 超时 / 网络错误。
    Transport(String),
    /// 4xx 确定性拒绝（400/401/403/409）；重复重试预计仍失败。
    Rejected {
        status: u16,
        code: String,
        message: String,
    },
    /// 5xx / 429 / 其它非预期状态；可重试。
    Upstream {
        status: u16,
        code: String,
        message: String,
    },
    /// 2xx 响应体无法解析。
    Decode(String),
    /// 本地数据库读取失败（解析租户 / 收件人）。
    Database(String),
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BridgeError::Token(msg) => write!(f, "service-jwt mint failed: {msg}"),
            BridgeError::Transport(msg) => write!(f, "transport error: {msg}"),
            BridgeError::Rejected {
                status,
                code,
                message,
            } => write!(f, "rejected HTTP {status} {code}: {message}"),
            BridgeError::Upstream {
                status,
                code,
                message,
            } => write!(f, "upstream HTTP {status} {code}: {message}"),
            BridgeError::Decode(msg) => write!(f, "invalid response: {msg}"),
            BridgeError::Database(msg) => write!(f, "database error: {msg}"),
        }
    }
}

impl std::error::Error for BridgeError {}

/// AI-PM → notification-service 内部投递客户端。
pub struct NotificationBridge {
    base_url: String,
    http: reqwest::Client,
    service_jwt: Arc<ServiceJwtCache>,
}

impl NotificationBridge {
    /// 显式构造（测试 / 非 env 装配用）。
    pub fn new(
        base_url: impl Into<String>,
        token_service_url: impl Into<String>,
        bootstrap_token: String,
        caller_service_name: &str,
    ) -> Self {
        let http = reqwest::Client::builder()
            .no_proxy()
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
            .build()
            .expect("notification bridge reqwest build");
        let service_jwt = Arc::new(ServiceJwtCache::new(
            ServiceJwtConfig {
                token_service_url: token_service_url.into(),
                bootstrap_token,
                caller_service_name: caller_service_name.to_string(),
                // 仅 legacy get() 用；本模块一律走 get_for_tenant。
                caller_tenant: 1,
                refresh_skew: Duration::from_secs(60),
                request_timeout: Duration::from_secs(5),
            },
            http.clone(),
            String::new(), // private key 只服务 test-only sign_local；生产走 HTTP 铸造
        ));
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
            service_jwt,
        }
    }

    /// 从 env 装配：
    /// - `NOTIFICATION_SERVICE_URL`：默认 [`DEFAULT_NOTIFICATION_SERVICE_URL`]；
    ///   显式置空或 `off` ⇒ 关闭（降级为不投递）。
    /// - `SERVICE_BOOTSTRAP_FILE` / `SERVICE_BOOTSTRAP_OWNER`（默认 `pm-api`）：
    ///   缺失 ⇒ 关闭（无法铸造 service-jwt）。
    /// - `AI_PM_TOKEN_SERVICE_URL`：默认 [`DEFAULT_TOKEN_SERVICE_URL`]。
    ///
    /// 关闭时返回 `None` 并 warn；调用方（outbox handler）按降级跳过，不失败。
    pub fn from_env() -> Option<Arc<Self>> {
        let raw_url = std::env::var("NOTIFICATION_SERVICE_URL").ok();
        let Some(base_url) = resolve_base_url(raw_url.as_deref()) else {
            tracing::warn!(
                "notification bridge disabled: NOTIFICATION_SERVICE_URL is empty/off — \
                 business notifications will not be delivered"
            );
            return None;
        };
        // bootstrap_token_from_env 内部已 warn（文件缺失/不可读/缺 owner）。
        let Some(bootstrap_token) = crate::bootstrap_token::bootstrap_token_from_env() else {
            tracing::warn!(
                "notification bridge disabled: no bootstrap token (SERVICE_BOOTSTRAP_FILE) — \
                 business notifications will not be delivered"
            );
            return None;
        };
        let token_service_url = std::env::var("AI_PM_TOKEN_SERVICE_URL")
            .ok()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| DEFAULT_TOKEN_SERVICE_URL.to_string());
        let bridge = Self::new(
            base_url,
            token_service_url,
            bootstrap_token,
            CALLER_SERVICE_NAME,
        );
        tracing::info!(
            base_url = %bridge.base_url,
            caller = CALLER_SERVICE_NAME,
            "notification bridge enabled"
        );
        Some(Arc::new(bridge))
    }

    /// 以 `tenant_tid` 换取 `aud=notification-service` 的 service-jwt 并调用内部
    /// 投递端点（单次尝试，不重试）。
    pub async fn deliver(
        &self,
        tenant_tid: i64,
        request: &InternalNotificationRequest,
    ) -> Result<InternalNotificationAck, BridgeError> {
        let token = self
            .service_jwt
            .get_for_tenant(NOTIFICATION_SERVICE_AUDIENCE, tenant_tid, false)
            .await
            .map_err(|error| BridgeError::Token(error.to_string()))?;
        let url = format!("{}/notification/internal/notifications", self.base_url);
        let response = self
            .http
            .post(&url)
            .bearer_auth(token)
            .json(request)
            .send()
            .await
            .map_err(|error| BridgeError::Transport(error.to_string()))?;
        let status = response.status().as_u16();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| BridgeError::Transport(error.to_string()))?;
        match status {
            200 | 201 => serde_json::from_slice::<InternalNotificationAck>(&bytes)
                .map_err(|error| BridgeError::Decode(error.to_string())),
            // 协议 §7：400/401/403/409 为确定性拒绝（DEDUPE_CONFLICT 可能已生效）。
            400 | 401 | 403 | 409 => {
                let (code, message) = parse_error_body(&bytes);
                Err(BridgeError::Rejected {
                    status,
                    code,
                    message,
                })
            }
            // 429 / 5xx / 其它非预期状态：按可重试处理。
            _ => {
                let (code, message) = parse_error_body(&bytes);
                Err(BridgeError::Upstream {
                    status,
                    code,
                    message,
                })
            }
        }
    }

    /// `RunCompleted` 事件 → `integration.notification(kind='run_completed')` →
    /// 站内通知。调用前提：业务事实事务已提交（`notification_id` 已存在）。
    ///
    /// 幂等键固定为 `pm:notification:{notification_id}`：outbox 重投 / 重试携带
    /// 同一键，notification-service 返回 200 既有记录，不重复创建/推送。
    pub async fn notify_run_completed(
        &self,
        pool: &PgPool,
        project_id: Uuid,
        notification_id: Uuid,
        run_id: Uuid,
        status: Option<&str>,
    ) -> Result<NotifyOutcome, BridgeError> {
        let row = sqlx::query(
            "SELECT p.name, p.tenant_id, t.provider, t.external_key \
               FROM core.project p \
               JOIN core.tenant t ON t.id = p.tenant_id \
              WHERE p.id = $1",
        )
        .bind(project_id)
        .fetch_optional(pool)
        .await
        .map_err(|error| BridgeError::Database(error.to_string()))?;
        let Some(row) = row else {
            return Ok(NotifyOutcome::Skipped(format!(
                "project {project_id} not found"
            )));
        };
        let project_name: String = row.get("name");
        let tenant_id: Uuid = row.get("tenant_id");
        let provider: String = row.get("provider");
        let external_key: String = row.get("external_key");
        if provider != "lmms" {
            return Ok(NotifyOutcome::Skipped(format!(
                "tenant provider `{provider}` is not mapped to lmms"
            )));
        }
        let tid = match external_key.trim().parse::<i64>() {
            Ok(value) if value > 0 => value,
            _ => {
                return Ok(NotifyOutcome::Skipped(format!(
                    "tenant external_key `{external_key}` is not a positive numeric lmms tid"
                )));
            }
        };
        let recipients = load_project_recipients(pool, project_id).await?;
        if recipients.is_empty() {
            return Ok(NotifyOutcome::Skipped(
                "no active human recipients with an lmms identity".to_string(),
            ));
        }
        let request =
            build_run_completed_request(notification_id, run_id, &project_name, status, recipients);
        let ack = self.deliver(tid, &request).await?;
        // 通知已在 notification-service 生效（201 新建 / 200 幂等命中）后才发
        // 刷新信号：避免「信号早于公告落库」的竞态（设计 §4.4 R-3）。信号只是
        // 刷新提示，失败只 warn（通知已生效，不应让 outbox 因信号失败重投）。
        if let Err(error) =
            emit_notification_signal(pool, tenant_id, project_id, SIGNAL_KIND_RUN_COMPLETED).await
        {
            tracing::warn!(
                %project_id,
                error = %error,
                "notification delivered but refresh signal failed"
            );
        }
        Ok(NotifyOutcome::Delivered {
            announcement_id: ack.id,
            created: ack.created,
            recipient_count: ack.recipient_count,
        })
    }
}

/// 发通知刷新信号（`pg_notify('pm_notification', …)`）：仅 tenant/project/kind，
/// 不含标题/正文。
async fn emit_notification_signal(
    pool: &PgPool,
    tenant_id: Uuid,
    project_id: Uuid,
    kind: &str,
) -> Result<(), sqlx::Error> {
    let payload = serde_json::json!({
        "tenant_id": tenant_id.to_string(),
        "project_id": project_id.to_string(),
        "kind": kind,
    })
    .to_string();
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(NOTIFICATION_STREAM_CHANNEL)
        .bind(payload)
        .execute(pool)
        .await
        .map(|_| ())
}

/// `NOTIFICATION_SERVICE_URL` 解析：未设置 ⇒ 默认地址；空串 / `off` ⇒ 关闭；
/// 其它 ⇒ 原样（去尾斜杠）。
fn resolve_base_url(raw: Option<&str>) -> Option<String> {
    match raw.map(str::trim) {
        None => Some(DEFAULT_NOTIFICATION_SERVICE_URL.to_string()),
        Some(value) if value.is_empty() || value.eq_ignore_ascii_case("off") => None,
        Some(value) => Some(value.trim_end_matches('/').to_string()),
    }
}

/// 解析项目收件人：owning Team 的活跃人类成员且具备当前租户口径的 lmms 身份。
/// `subject` 去重（DISTINCT）、升序稳定；超过协议上限截断并 warn。
async fn load_project_recipients(
    pool: &PgPool,
    project_id: Uuid,
) -> Result<Vec<NotificationRecipient>, BridgeError> {
    let subjects: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT pi.subject \
           FROM core.project p \
           JOIN core.team_member tm ON tm.team_id = p.team_id AND tm.tenant_id = p.tenant_id \
           JOIN core.principal pr ON pr.id = tm.principal_id \
           JOIN core.principal_identity pi ON pi.principal_id = pr.id \
          WHERE p.id = $1 \
            AND pr.kind = 'human' \
            AND pr.is_active = true \
            AND pi.provider = 'lmms' \
            AND pi.tenant_id = p.tenant_id \
          ORDER BY pi.subject",
    )
    .bind(project_id)
    .fetch_all(pool)
    .await
    .map_err(|error| BridgeError::Database(error.to_string()))?;
    let mut recipients: Vec<NotificationRecipient> = subjects
        .into_iter()
        .filter(|subject| !subject.trim().is_empty())
        .map(|user_id| NotificationRecipient { user_id })
        .collect();
    if recipients.len() > MAX_RECIPIENTS {
        tracing::warn!(
            %project_id,
            total = recipients.len(),
            kept = MAX_RECIPIENTS,
            "notification recipients exceed protocol limit; truncated"
        );
        recipients.truncate(MAX_RECIPIENTS);
    }
    Ok(recipients)
}

/// `run_completed` 的标题/正文模板：只含项目名、Run id 与终态，不带敏感数据
/// （设计 §4.2）。纯文本；超出协议上限时按字符截断。
pub fn build_run_completed_request(
    notification_id: Uuid,
    run_id: Uuid,
    project_name: &str,
    status: Option<&str>,
    recipients: Vec<NotificationRecipient>,
) -> InternalNotificationRequest {
    let outcome = match status.map(str::trim).filter(|value| !value.is_empty()) {
        Some("succeeded") | Some("completed") => "已完成".to_string(),
        Some(other) => format!("已结束（{}）", other),
        None => "已结束".to_string(),
    };
    let title = truncate_chars("任务执行完成", MAX_TITLE_CHARS);
    let body = truncate_chars(
        &format!(
            "项目「{}」的 Run {} {}。",
            project_name.trim(),
            run_id,
            outcome
        ),
        MAX_BODY_CHARS,
    );
    InternalNotificationRequest {
        dedupe_key: format!("{DEDUPE_KEY_PREFIX}{notification_id}"),
        title,
        body,
        recipients,
        created_by: SYSTEM_CREATED_BY.to_string(),
    }
}

fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars {
        value.to_string()
    } else {
        value.chars().take(max_chars).collect()
    }
}

/// 协议 §5.2 错误体：`{"error":{"code":"...","message":"..."}}`；非该形状时
/// 退化为 `UNKNOWN` + 响应片段（最多 200 字符）。
fn parse_error_body(bytes: &[u8]) -> (String, String) {
    #[derive(Deserialize)]
    struct ErrorBody {
        error: ErrorDetail,
    }
    #[derive(Deserialize)]
    struct ErrorDetail {
        code: String,
        message: String,
    }
    match serde_json::from_slice::<ErrorBody>(bytes) {
        Ok(body) => (body.error.code, body.error.message),
        Err(_) => {
            let text = String::from_utf8_lossy(bytes);
            ("UNKNOWN".to_string(), text.chars().take(200).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_defaults_and_kill_switch() {
        assert_eq!(
            resolve_base_url(None).as_deref(),
            Some(DEFAULT_NOTIFICATION_SERVICE_URL)
        );
        assert_eq!(resolve_base_url(Some("  ")), None);
        assert_eq!(resolve_base_url(Some("off")), None);
        assert_eq!(resolve_base_url(Some("OFF")), None);
        assert_eq!(
            resolve_base_url(Some("http://notify:8083/")).as_deref(),
            Some("http://notify:8083")
        );
    }

    #[test]
    fn run_completed_request_shape_is_stable() {
        let notification_id = Uuid::parse_str("0f4c1a52-1f0e-4c7a-9a0f-0f7d9f7c1a11").unwrap();
        let run_id = Uuid::parse_str("6b1f9f0e-0000-4000-8000-000000000001").unwrap();
        let req = build_run_completed_request(
            notification_id,
            run_id,
            " alpha ",
            Some("succeeded"),
            vec![NotificationRecipient {
                user_id: "u-1".into(),
            }],
        );
        assert_eq!(req.dedupe_key, format!("pm:notification:{notification_id}"));
        assert_eq!(req.title, "任务执行完成");
        assert_eq!(req.body, format!("项目「alpha」的 Run {run_id} 已完成。"));
        assert_eq!(req.created_by, SYSTEM_CREATED_BY);
        assert!(req.created_by.starts_with("system:"));
        assert_eq!(req.recipients.len(), 1);
    }

    #[test]
    fn run_completed_body_carries_non_success_status_and_truncates() {
        let failed =
            build_run_completed_request(Uuid::nil(), Uuid::nil(), "alpha", Some("failed"), vec![]);
        assert!(
            failed.body.contains("已结束（failed）"),
            "body: {}",
            failed.body
        );
        let long = build_run_completed_request(
            Uuid::nil(),
            Uuid::nil(),
            &"项".repeat(5000),
            Some("failed"),
            vec![],
        );
        assert_eq!(long.body.chars().count(), MAX_BODY_CHARS);
        let long_title = truncate_chars(&"标".repeat(300), MAX_TITLE_CHARS);
        assert_eq!(long_title.chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn error_body_parses_protocol_shape_and_falls_back() {
        let (code, message) = parse_error_body(
            br#"{"error":{"code":"DEDUPE_CONFLICT","message":"payload differs"}}"#,
        );
        assert_eq!(code, "DEDUPE_CONFLICT");
        assert_eq!(message, "payload differs");
        let (code, message) = parse_error_body(b"<html>bad gateway</html>");
        assert_eq!(code, "UNKNOWN");
        assert!(message.contains("bad gateway"));
    }
}
