//! 预编译 `ai-pm-runner` 二进制同源分发端点（`/install/runners/*`）。
//!
//! 公开路径（`/install/*` 已在 `auth::is_public_path` 放行）：AI Agent 在获取
//! 凭据前即可按 OS/Arch 拉取预编译二进制并核验 SHA-256。
//!
//! 目录来源：`AI_PM_RUNNER_DIST_DIR`（缺省 `/app/dist/runners`）；目录不存在或为空
//! 时清单返回空数组，不影响 `pm-api` 启动。新增平台二进制只需放入目录即可被自动发现。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};
use std::time::UNIX_EPOCH;

use axum::extract::Path as AxumPath;
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use pm_application::onboarding::RunnerArtifact;
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::routes::AppState;

/// 容器镜像内默认的 Runner 分发目录。
pub const DEFAULT_DIST_DIR: &str = "/app/dist/runners";

/// Runner 版本号（与 workspace 同源）。
pub const RUNNER_VERSION: &str = env!("CARGO_PKG_VERSION");

type HashCacheKey = (PathBuf, u64, u128);

fn sha256_cache() -> &'static RwLock<HashMap<HashCacheKey, String>> {
    static CACHE: OnceLock<RwLock<HashMap<HashCacheKey, String>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// 解析当前生效的 Runner 分发目录。
pub fn dist_dir() -> PathBuf {
    match std::env::var("AI_PM_RUNNER_DIST_DIR") {
        Ok(raw) if !raw.trim().is_empty() => PathBuf::from(raw.trim()),
        _ => PathBuf::from(DEFAULT_DIST_DIR),
    }
}

/// 校验并解析 Runner 产物文件名：`ai-pm-runner-<os>-<arch>[.exe]`。
/// 严格限制字符集并拒绝路径分隔符与 `..`，防止路径穿越。
pub fn parse_artifact_filename(filename: &str) -> Option<(String, String, String)> {
    if filename.is_empty()
        || filename.contains('/')
        || filename.contains('\\')
        || filename.contains("..")
        || !filename
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.'))
    {
        return None;
    }
    let stem = filename.strip_prefix("ai-pm-runner-")?;
    let is_exe = stem.ends_with(".exe");
    let target = stem.strip_suffix(".exe").unwrap_or(stem);
    let (raw_os, arch) = target.split_once('-')?;
    if raw_os.is_empty() || arch.is_empty() || arch.contains('.') {
        return None;
    }
    let os = match raw_os {
        "linux" => "linux",
        "windows" => "windows",
        "darwin" | "macos" => "macos",
        _ => return None,
    };
    if os == "windows" && !is_exe {
        return None;
    }
    if os != "windows" && is_exe {
        return None;
    }
    Some((os.to_string(), arch.to_string(), target.to_string()))
}

fn sha256_file_cached(path: &Path, size: u64, mtime_nanos: u128) -> std::io::Result<String> {
    let key = (path.to_path_buf(), size, mtime_nanos);
    if let Ok(guard) = sha256_cache().read() {
        if let Some(hit) = guard.get(&key) {
            return Ok(hit.clone());
        }
    }
    let bytes = std::fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if let Ok(mut guard) = sha256_cache().write() {
        guard.insert(key, digest.clone());
    }
    Ok(digest)
}

/// 列出指定目录内所有合法的预编译 Runner 产物（按 `target` 排序）。
pub fn available_artifacts_in_dir(dir: &Path, base_url: &str) -> Vec<RunnerArtifact> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let base = base_url.trim_end_matches('/');
    let mut items = Vec::new();
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        let Some(filename) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let Some((os, arch, target)) = parse_artifact_filename(&filename) else {
            continue;
        };
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let size_bytes = meta.len();
        if size_bytes == 0 {
            continue;
        }
        let mtime_nanos = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let Ok(sha256) = sha256_file_cached(&path, size_bytes, mtime_nanos) else {
            continue;
        };
        items.push(RunnerArtifact {
            os,
            arch,
            target,
            url: format!("{base}/install/runners/{filename}"),
            filename,
            sha256,
            size_bytes,
        });
    }
    items.sort_by(|a, b| a.target.cmp(&b.target));
    items
}

/// 列出当前 `AI_PM_RUNNER_DIST_DIR` 下可下载的预编译 Runner 清单。
pub fn available_artifacts(base_url: &str) -> Vec<RunnerArtifact> {
    available_artifacts_in_dir(&dist_dir(), base_url)
}

/// 构造 `manifest.json` 响应体。
pub fn manifest_json(base_url: &str) -> serde_json::Value {
    let artifacts = available_artifacts(base_url);
    json!({
        "binary": "ai-pm-runner",
        "version": RUNNER_VERSION,
        "integrity_only": true,
        "artifacts": artifacts,
    })
}

pub(crate) fn router() -> Router<AppState> {
    Router::new()
        .route("/install/runners/manifest.json", get(manifest_handler))
        .route("/install/runners/{file}", get(download_handler))
}

async fn manifest_handler() -> Response {
    let (base_url, _) = crate::onboarding::platform_base_url();
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        Json(manifest_json(&base_url)),
    )
        .into_response()
}

async fn download_handler(AxumPath(file): AxumPath<String>) -> Response {
    if parse_artifact_filename(&file).is_none() {
        return not_found();
    }
    let root = dist_dir();
    let Ok(canon_root) = std::fs::canonicalize(&root) else {
        return not_found();
    };
    let candidate = canon_root.join(&file);
    let Ok(canon_file) = std::fs::canonicalize(&candidate) else {
        return not_found();
    };
    if !canon_file.starts_with(&canon_root) || !canon_file.is_file() {
        return not_found();
    }
    let Ok(meta) = tokio::fs::metadata(&canon_file).await else {
        return not_found();
    };
    let size = meta.len();
    if size == 0 {
        return not_found();
    }
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let Ok(bytes) = tokio::fs::read(&canon_file).await else {
        return not_found();
    };
    let sha256 = sha256_file_cached(&canon_file, size, mtime_nanos).unwrap_or_else(|_| {
        let mut h = Sha256::new();
        h.update(&bytes);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    });

    let mut resp = (StatusCode::OK, bytes).into_response();
    let headers = resp.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(disp) = HeaderValue::from_str(&format!("attachment; filename=\"{file}\"")) {
        headers.insert(header::CONTENT_DISPOSITION, disp);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(etag) = HeaderValue::from_str(&format!("\"{sha256}\"")) {
        headers.insert(header::ETAG, etag);
    }
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=300"),
    );
    resp
}

fn not_found() -> Response {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "message": "runner binary not found" })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_artifact_filename_validates_strictly() {
        assert_eq!(
            parse_artifact_filename("ai-pm-runner-linux-x86_64"),
            Some((
                "linux".to_string(),
                "x86_64".to_string(),
                "linux-x86_64".to_string()
            ))
        );
        assert_eq!(
            parse_artifact_filename("ai-pm-runner-windows-x86_64.exe"),
            Some((
                "windows".to_string(),
                "x86_64".to_string(),
                "windows-x86_64".to_string()
            ))
        );
        assert_eq!(
            parse_artifact_filename("ai-pm-runner-darwin-aarch64"),
            Some((
                "macos".to_string(),
                "aarch64".to_string(),
                "darwin-aarch64".to_string()
            ))
        );
        // 拒绝路径穿越、错误后缀与非白名单前缀
        assert!(parse_artifact_filename("../etc/passwd").is_none());
        assert!(parse_artifact_filename("ai-pm-runner-windows-x86_64").is_none());
        assert!(parse_artifact_filename("ai-pm-runner-linux-x86_64.exe").is_none());
        assert!(parse_artifact_filename("other-linux-x86_64").is_none());
        assert!(parse_artifact_filename("ai-pm-runner-Linux-x86_64").is_none());
    }
}
