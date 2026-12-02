//! LMMS `token-service` 服务身份（Bootstrap Token）读取。
//!
//! lmms 1.9.0 起 seed 契约为 JSON 文件（`SERVICE_BOOTSTRAP_FILE`，token-service
//! 只读挂载并按 owner 幂等播种；旧 CSV env `SERVICE_BOOTSTRAP_TOKENS`/`OWNERS`
//! 已下线）。ai-pm 同契约：挂载同一份文件，按 owner 取出自己的 token 换
//! `aud=file-service` 的短时 service-jwt。
//!
//! owner 取 `SERVICE_BOOTSTRAP_OWNER`（缺省 `pm-api`——pm-api / pm-worker /
//! ai-pm-worker 三个进程都以同一身份出站）。
//!
//! 失败语义与旧单 token env 一致：文件缺失 / 解析失败 / 找不到 owner ⇒
//! 返回 `None` 并 warn（调用方把文件/上传代理面降级为 503，不 panic）。

/// bootstrap 文件内的 owner 清单与 ai-pm 消费的键（诊断日志用，不含 token）。
pub const DEFAULT_BOOTSTRAP_OWNER: &str = "pm-api";

/// 读取 `SERVICE_BOOTSTRAP_FILE` 并取出本进程 owner 的 bootstrap token。
///
/// 文件格式（token-service `service-bootstrap.json.example`）：
/// `{"services":[{"owner":"pm-api","token":"..."}, ...]}`。
pub fn bootstrap_token_from_env() -> Option<String> {
    let path = match std::env::var("SERVICE_BOOTSTRAP_FILE") {
        Ok(p) if !p.trim().is_empty() => p,
        _ => {
            tracing::warn!(
                "SERVICE_BOOTSTRAP_FILE unset — file proxy disabled (/v1/file/* → 503)"
            );
            return None;
        }
    };
    let owner = std::env::var("SERVICE_BOOTSTRAP_OWNER")
        .ok()
        .filter(|o| !o.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_BOOTSTRAP_OWNER.to_string());
    match read_owner_token(&path, &owner) {
        Ok(token) => Some(token),
        Err(e) => {
            tracing::warn!(path = %path, %owner, error = %e, "bootstrap file unreadable");
            None
        }
    }
}

/// 解析文件并取指定 owner 的 token（独立成函数便于单测）。
fn read_owner_token(path: &str, owner: &str) -> Result<String, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("read failed: {e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid JSON: {e}"))?;
    let services = value
        .get("services")
        .and_then(|s| s.as_array())
        .ok_or("missing `services` array")?;
    for entry in services {
        if entry.get("owner").and_then(|o| o.as_str()) == Some(owner) {
            let token = entry
                .get("token")
                .and_then(|t| t.as_str())
                .filter(|t| !t.trim().is_empty())
                .ok_or(format!("owner `{owner}` has an empty token"))?;
            return Ok(token.to_string());
        }
    }
    Err(format!("owner `{owner}` not found in bootstrap file"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp(contents: &str) -> String {
        let dir = std::env::temp_dir().join(format!("aipm-bootstrap-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("service-bootstrap.json");
        std::fs::write(&path, contents).unwrap();
        path.to_string_lossy().to_string()
    }

    #[test]
    fn picks_owner_token() {
        let path = write_temp(
            r#"{"services":[{"owner":"iam-service","token":"a"},{"owner":"pm-api","token":"b"}]}"#,
        );
        assert_eq!(read_owner_token(&path, "pm-api").unwrap(), "b");
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn missing_owner_is_error() {
        let path = write_temp(r#"{"services":[{"owner":"iam-service","token":"a"}]}"#);
        assert!(read_owner_token(&path, "pm-api").is_err());
        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn malformed_file_is_error() {
        let path = write_temp("not json");
        assert!(read_owner_token(&path, "pm-api").is_err());
        std::fs::remove_file(&path).ok();
    }
}
