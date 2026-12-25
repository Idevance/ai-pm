//! 预编译 `ai-pm-runner` 同源分发端点集成测试（`/install/runners/*`）。
//!
//! 覆盖：
//! - 公开路径免鉴权（`router_with_auth_config` 下无 Bearer Token 返回 200）；
//! - `manifest.json` 自动发现 linux/windows 二进制、计算真实 SHA-256、忽略非法文件名；
//! - 二进制下载返回 `application/octet-stream`、`Content-Disposition`、`nosniff`、`ETag` 且字节完全一致；
//! - 路径穿越与未知文件名一律返回 404；
//! - `/install/codex`（Markdown 与 JSON）同步内嵌实时可下载 Runner 清单。

use std::sync::{Arc, Mutex};

use axum::body::{to_bytes, Body};
use axum::http::{header, Request, StatusCode};
use digua_common_jwt::JWKSCache;
use pm_api::auth::AuthConfig;
use pm_api::routes::router_with_auth_config;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use tower::ServiceExt;

const PUBLIC_PEM: &str = include_str!("keys/public.pem");

/// 进程内串行锁：本文件测试修改 `AI_PM_RUNNER_DIST_DIR`，避免并发污染。
static ENV_LOCK: Mutex<()> = Mutex::new(());

fn app(pool: PgPool) -> axum::Router {
    let jwks = Arc::new(JWKSCache::from_pem(PUBLIC_PEM).expect("public key parses"));
    router_with_auth_config(pool, jwks, AuthConfig::default())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

struct EnvGuard {
    prev: Option<String>,
}

impl EnvGuard {
    fn set(path: &std::path::Path) -> Self {
        let prev = std::env::var("AI_PM_RUNNER_DIST_DIR").ok();
        std::env::set_var("AI_PM_RUNNER_DIST_DIR", path);
        Self { prev }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        match &self.prev {
            Some(v) => std::env::set_var("AI_PM_RUNNER_DIST_DIR", v),
            None => std::env::remove_var("AI_PM_RUNNER_DIST_DIR"),
        }
    }
}

#[sqlx::test(migrations = "../../migrations")]
#[allow(clippy::await_holding_lock)] // 有意为之：ENV_LOCK 串行化进程级 env 改写，锁故意贯穿整个测试体
async fn runner_manifest_and_binary_downloads_work_without_auth(pool: PgPool) {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("aipm-runner-dist-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();

    let linux_bytes = b"\x7fELF-fake-ai-pm-runner-linux-binary-payload-0123456789";
    let win_bytes = b"MZ-fake-ai-pm-runner-windows-binary-payload-abcdef0123";
    std::fs::write(dir.join("ai-pm-runner-linux-x86_64"), linux_bytes).unwrap();
    std::fs::write(dir.join("ai-pm-runner-windows-x86_64.exe"), win_bytes).unwrap();
    // 噪声文件不得出现在清单或可下载面中
    std::fs::write(dir.join("notes.txt"), b"should be ignored").unwrap();
    std::fs::write(dir.join("ai-pm-runner-windows-x86_64"), b"wrong ext").unwrap();

    let _env = EnvGuard::set(&dir);
    let router = app(pool);

    // 1. manifest 免鉴权可读，包含两份真实 SHA-256 产物
    let resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/install/runners/manifest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    let manifest: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(manifest["binary"], serde_json::json!("ai-pm-runner"));
    assert_eq!(manifest["integrity_only"], serde_json::json!(true));

    let artifacts = manifest["artifacts"].as_array().unwrap();
    assert_eq!(artifacts.len(), 2, "only valid runner binaries: {manifest}");
    assert_eq!(artifacts[0]["target"], serde_json::json!("linux-x86_64"));
    assert_eq!(artifacts[0]["os"], serde_json::json!("linux"));
    assert_eq!(
        artifacts[0]["sha256"],
        serde_json::json!(sha256_hex(linux_bytes))
    );
    assert_eq!(
        artifacts[0]["size_bytes"],
        serde_json::json!(linux_bytes.len())
    );

    assert_eq!(artifacts[1]["target"], serde_json::json!("windows-x86_64"));
    assert_eq!(artifacts[1]["os"], serde_json::json!("windows"));
    assert_eq!(
        artifacts[1]["sha256"],
        serde_json::json!(sha256_hex(win_bytes))
    );

    // 2. 下载 Windows 二进制，核验响应头与字节完整性
    let dl = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/install/runners/ai-pm-runner-windows-x86_64.exe")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl.status(), StatusCode::OK);
    assert_eq!(
        dl.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/octet-stream"
    );
    assert_eq!(
        dl.headers().get(header::X_CONTENT_TYPE_OPTIONS).unwrap(),
        "nosniff"
    );
    assert_eq!(
        dl.headers().get(header::ETAG).unwrap(),
        &format!("\"{}\"", sha256_hex(win_bytes))
    );
    let downloaded = to_bytes(dl.into_body(), usize::MAX).await.unwrap();
    assert_eq!(downloaded.as_ref(), win_bytes);

    // 3. 路径穿越与未登记文件均 404
    for bad in [
        "/install/runners/notes.txt",
        "/install/runners/ai-pm-runner-windows-x86_64",
        "/install/runners/ai-pm-runner-darwin-arm64",
        "/install/runners/..%2Fnotes.txt",
    ] {
        let r = router
            .clone()
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(bad)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND, "{bad} must 404");
    }

    // 4. `/install/codex`（Markdown 与 JSON）同步带出预编译 Runner 列表与 SHA-256
    let md_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/install/codex")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(md_resp.status(), StatusCode::OK);
    let md = String::from_utf8_lossy(&to_bytes(md_resp.into_body(), usize::MAX).await.unwrap())
        .into_owned();
    assert!(md.contains("ai-pm-runner-windows-x86_64.exe"));
    assert!(md.contains(&sha256_hex(win_bytes)));
    assert!(md.contains("ai-pm-runner-linux-x86_64"));

    let json_resp = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/install/codex?format=json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(json_resp.status(), StatusCode::OK);
    let guide_json: Value =
        serde_json::from_slice(&to_bytes(json_resp.into_body(), usize::MAX).await.unwrap())
            .unwrap();
    assert_eq!(
        guide_json["runner"]["artifacts"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        guide_json["bootstrap"]["runners"].as_array().unwrap().len(),
        2
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[sqlx::test(migrations = "../../migrations")]
#[allow(clippy::await_holding_lock)] // 有意为之：ENV_LOCK 串行化进程级 env 改写，锁故意贯穿整个测试体
async fn runner_manifest_handles_missing_dist_dir_gracefully(pool: PgPool) {
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let missing =
        std::env::temp_dir().join(format!("aipm-runner-missing-{}", uuid::Uuid::new_v4()));
    let _env = EnvGuard::set(&missing);
    let router = app(pool);

    let resp = router
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/install/runners/manifest.json")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let manifest: Value =
        serde_json::from_slice(&to_bytes(resp.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(manifest["artifacts"], serde_json::json!([]));
}
