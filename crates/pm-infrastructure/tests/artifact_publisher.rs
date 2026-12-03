//! ArtifactPublisher adapter（DelegatingArtifactPublisher）的服务消费者契约测试。
//!
//! 用 wiremock 假 artifact-api 按**请求到达顺序**验证端口实现的线序契约：
//! - `publish_version` = 先 `POST .../versions/{vid}/commit` **再**
//!   `POST .../current-version`（发布 = 服务当前指针切换，顺序不可颠倒）；
//! - `create_artifact_with_version` = 先建 Artifact 再建版本会话，
//!   返回的引用 = 两步响应的 id；
//! - `fetch_spec` = 读版本 manifest；服务 404 信封 → `Ok(None)`（不报错）。
//!
//! 原 pm-application 渲染链测试的「确定性断言思维」（同输入 → 同输出字节）
//! 由本文件与服务侧（smark-artifact-service worker 的 SeeCode adapter /
//! svg safety 同源移植）的契约测试共同承接；AI-PM 侧不再自研渲染。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use serde_json::json;
use uuid::Uuid;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use pm_application::docproc_service::{ArtifactStore, StoreError};
use pm_application::visualization::artifact_service::{
    ArtifactPublisher, ServiceOutputRequest, ServicePublishRequest, ServiceSpecRequest,
};
use pm_infrastructure::artifact_publisher::DelegatingArtifactPublisher;

/// 测试专用 RSA-2048 私钥（PKCS#8；仅测试，勿用于生产）。
const TEST_PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQCOGgbZUmVunL+9
NLOwQRZFwHuSr3TL6wXkwlSCHXjDqtYwB2CNowAcJA62lBsBlR6d3XM5ulrh/cRr
+7gbHjpUBhNRPX91WLrFfcHX+NzRYsaNX7xnmwVc7RvBfCXYCjBDllTWsI/GfT1j
z5at7tV5WT/8ZtFUfPcuH8MOuED8YPwW2KS/ZvBYgRhVlR7h6dB2+MngZRJMGgks
NmhF8koLT9Aejd3g2W/44X0NvvMOwsHdOx4F/iQM+zanPAAbp3gBhnPYt6UYhpOj
/GgUkoiQwDJr4vEnM0fVmBai1+Ouy2PRYLfElQGaaFeJIrKzId6u3ZIGERXKBhax
wUvSd+VBAgMBAAECggEAAOHu78TJBQ0BnLov+SLb2ZW9nLx0y7cNTqmRcNwQD9rK
3RIwKIwKBjq3+czBXs79UVieqH24lpeK66rk5qv3O7YskrowlV72XL90W6gPvsgL
zLUq6luwVq6RL/hKc8EzMdnEQ8+1mmN07Q6tGF4jxrbR+LJOp7U1m6xyQ6g7vNeG
3XPoTjtiIFu79JyhQj3DthEDirXX1MbOjFGEJpeawVXjMr99qcyBlXSo63xUm5JN
xv8kfq5XmVmGKoTpre3z9JI7Z0IfZXqjK9cl1+4MeZHYpRfkrDPKBcr/6z5Pm2Cr
H30YHRAA2wMK1eDGn+QwO6htG+51i6xpgdoWaYbWAQKBgQDFEqM0TRIGOxyX56f3
RqzmepMA2mVeZoKGjjRvZ2/gW7ae6crMf4HY0q7/5oYhWCDZvnXsdX+oGDDWQf4P
Z3poLcqvP2UDAwiNhOAyvPYAjZS9AM6JN/cmzT7Ztw/nWWr/pPOOaq/t99RWG6DX
CAFpSCcAxTo8vzJ4MA7TzIiyQQKBgQC4l4FR7wnnWUn3nOfo5ClFDaZ6jylTFQKP
h7LcyxZjq4nXKYTCimlpiRA7D9U12xaXpH2yIyP+30Ug8XJpKs5XLWrEn+kM0pYz
5CR8NPMhSEoLLzAl6fPB2mbm9N/NhAo+xT2/4n+w+sDp849CxOS/onsK9wNmPEjI
si8l7txzAQKBgEVYco9T01TX9g7J2EPd3bdYSGQTdXoLTkC0x2SwHCDxhMhUciUV
dQZr1GJ9ppMTJLQaHfqvudTXdk/edtzKx7ri6iBSiWPO7HKH4DBaZ6H4L+912jdU
tyYzMLuBfBonT8xXKdDiX7e37kLChA1GZuC6H+dYf06i5Mp/9qe2oB9BAoGAW/71
7nWpg+lWGdfTJJiBkO6qp64ttEBmVE4W8D8u22Gkgt0oUyRUQMqUkjrj0cFs0wqh
smQdDmsLss1ibdNtnrj92xyvMzrIrPfozxY8jbvPWx+baWndmCFW44fq+ivyRzJa
AgXKCdQOzQobvfUO5AsAM4jD4vHsfEmBgfA3YgECgYAZWQOy8ZjPgkqUzRqMa4LU
UBcQR5KhmzVZv2DLTU/rqltx+jBkI9R0ST7oYqePsWW0112CdNXAJWpWUbcI3hse
VJoOiXW4eLDK/99wtcfp0B1oQmAIKZNV7ZtFm71hCVEuX6ZA4ioI357TVBm44vum
/hQT4hfWJjfQYn32zbkKEQ==
-----END PRIVATE KEY-----";

fn publisher(base_url: &str) -> DelegatingArtifactPublisher {
    DelegatingArtifactPublisher::new(pm_infrastructure::artifact_gateway::ArtifactGatewayConfig {
        base_url: base_url.to_string(),
        issuer: "ai-pm-test".to_string(),
        signing_kid: "test-kid".to_string(),
        private_key_pem: TEST_PRIVATE_KEY_PEM.to_string(),
    })
    .expect("publisher 装配（测试密钥有效）")
}

fn artifact_response(id: Uuid, project_id: Uuid) -> serde_json::Value {
    json!({
        "id": id,
        "tenant_id": Uuid::new_v4(),
        "project_id": project_id,
        "artifact_key": "req-trace",
        "name": "viz/req-trace",
        "description": null,
        "artifact_type": "visualization",
        "category": null,
        "lifecycle_state": "active",
        "current_version_id": null,
        "created_by": "user",
        "created_at": "2026-11-29T00:00:00Z",
        "updated_at": "2026-11-29T00:00:00Z",
        "deleted_at": null,
        "etag": "W/\"1\""
    })
}

fn version_response(artifact_id: Uuid, version_id: Uuid, state: &str) -> serde_json::Value {
    json!({
        "id": version_id,
        "artifact_id": artifact_id,
        "version_number": 1,
        "state": state,
        "source_format": "viz-spec-json",
        "source_object_id": null,
        "source_sha256": "abc",
        "generator_id": null,
        "generator_version": null,
        "adapter_version": null,
        "manifest": { "spec_version": "1.0", "slot_key": "req-trace" },
        "created_by": "user",
        "created_at": "2026-11-29T00:00:00Z",
        "ready_at": null,
        "failure_code": null
    })
}

#[tokio::test]
async fn publish_version_commits_then_sets_current_in_order() {
    let server = MockServer::start().await;
    let artifact_id = Uuid::new_v4();
    let version_id = Uuid::new_v4();

    // 两个端点都挂通配 mock（路径精确断言放在事后 received_requests 上，
    // 这样能拿到**全局到达顺序**而非 mock 匹配顺序）
    Mock::given(method("POST"))
        .and(path(format!(
            "/v1/artifacts/{artifact_id}/versions/{version_id}/commit"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(version_response(
            artifact_id,
            version_id,
            "ready",
        )))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/artifacts/{artifact_id}/current-version")))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(artifact_response(artifact_id, Uuid::new_v4())),
        )
        .mount(&server)
        .await;

    publisher(&server.uri())
        .publish_version(ServicePublishRequest {
            tenant_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            subject: "user-1".to_string(),
            lmms_tid: Some("1".to_string()),
            service_artifact_id: artifact_id,
            service_version_id: version_id,
        })
        .await
        .expect("publish_version 成功");

    let received = server
        .received_requests()
        .await
        .expect("wiremock 记录到请求");
    assert_eq!(
        received.len(),
        2,
        "发布恰好两次服务调用（commit + set_current）"
    );
    let commit_path = received[0].url.path().to_string();
    let current_path = received[1].url.path().to_string();
    assert_eq!(
        commit_path,
        format!("/v1/artifacts/{artifact_id}/versions/{version_id}/commit"),
        "第一步必须是 commit"
    );
    assert_eq!(
        current_path,
        format!("/v1/artifacts/{artifact_id}/current-version"),
        "第二步必须是 setCurrent（发布 = 服务当前指针切换）"
    );
}

#[tokio::test]
async fn create_artifact_with_version_returns_service_refs() {
    let server = MockServer::start().await;
    let project_id = Uuid::new_v4();
    let artifact_id = Uuid::new_v4();
    let version_id = Uuid::new_v4();

    Mock::given(method("POST"))
        .and(path("/v1/artifacts"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(artifact_response(artifact_id, project_id)),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/artifacts/{artifact_id}/versions")))
        .respond_with(ResponseTemplate::new(201).set_body_json(version_response(
            artifact_id,
            version_id,
            "pending",
        )))
        .mount(&server)
        .await;

    let refs = publisher(&server.uri())
        .create_artifact_with_version(
            pm_application::visualization::artifact_service::ServiceDraftRequest {
                tenant_id: Uuid::new_v4(),
                project_id,
                subject: "user-1".to_string(),
                lmms_tid: Some("1".to_string()),
                artifact_key: "req-trace".to_string(),
                name: "viz/req-trace".to_string(),
                artifact_type: "visualization".to_string(),
                source_format: "viz-spec-json".to_string(),
                source_sha256: "abc".to_string(),
                spec: json!({ "spec_version": "1.0", "nodes": [], "edges": [] }),
            },
        )
        .await
        .expect("create_artifact_with_version 成功");

    assert_eq!(refs.service_artifact_id, artifact_id);
    assert_eq!(refs.service_version_id, version_id);

    let received = server
        .received_requests()
        .await
        .expect("wiremock 记录到请求");
    assert_eq!(received.len(), 2);
    // 顺序：先建 Artifact，再建版本会话
    assert_eq!(received[0].url.path(), "/v1/artifacts");
    assert_eq!(
        received[1].url.path(),
        format!("/v1/artifacts/{artifact_id}/versions")
    );
    // 请求体携带幂等锚与指纹
    let create_body: serde_json::Value = serde_json::from_slice(&received[0].body).unwrap();
    assert_eq!(create_body["artifact_key"], "req-trace");
    assert_eq!(create_body["artifact_type"], "visualization");
    let version_body: serde_json::Value = serde_json::from_slice(&received[1].body).unwrap();
    assert_eq!(version_body["source_format"], "viz-spec-json");
    assert_eq!(version_body["source_sha256"], "abc");
}

#[tokio::test]
async fn fetch_spec_returns_manifest_and_none_on_missing() {
    let server = MockServer::start().await;
    let artifact_id = Uuid::new_v4();
    let version_id = Uuid::new_v4();

    Mock::given(method("GET"))
        .and(path(format!(
            "/v1/artifacts/{artifact_id}/versions/{version_id}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(version_response(
            artifact_id,
            version_id,
            "ready",
        )))
        .mount(&server)
        .await;

    let spec = publisher(&server.uri())
        .fetch_spec(ServiceSpecRequest {
            tenant_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            subject: "user-1".to_string(),
            lmms_tid: Some("1".to_string()),
            service_artifact_id: artifact_id,
            service_version_id: version_id,
        })
        .await
        .expect("fetch_spec 成功")
        .expect("版本命中 → manifest");
    assert_eq!(spec["spec_version"], "1.0");

    // 服务 404（错误信封）→ Ok(None)，不报错
    let missing = Uuid::new_v4();
    Mock::given(method("GET"))
        .and(path(format!(
            "/v1/artifacts/{artifact_id}/versions/{missing}"
        )))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({
            "error": {
                "code": "RESOURCE_NOT_FOUND",
                "message": "version not found",
                "request_id": null,
                "retryable": false
            }
        })))
        .mount(&server)
        .await;
    let none = publisher(&server.uri())
        .fetch_spec(ServiceSpecRequest {
            tenant_id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            subject: "user-1".to_string(),
            lmms_tid: Some("1".to_string()),
            service_artifact_id: artifact_id,
            service_version_id: missing,
        })
        .await
        .expect("404 → Ok(None)");
    assert!(none.is_none());
}

#[derive(Default)]
struct InMemoryStore {
    objects: Mutex<HashMap<String, Vec<u8>>>,
}

#[async_trait]
impl ArtifactStore for InMemoryStore {
    async fn put(
        &self,
        _tenant_key: &str,
        filename: &str,
        data: Vec<u8>,
    ) -> Result<String, StoreError> {
        let id = format!("file-{filename}");
        self.objects.lock().unwrap().insert(id.clone(), data);
        Ok(id)
    }

    async fn get(&self, _tenant_key: &str, storage_key: &str) -> Result<Vec<u8>, StoreError> {
        self.objects
            .lock()
            .unwrap()
            .get(storage_key)
            .cloned()
            .ok_or_else(|| StoreError::Rejected(format!("not found: {storage_key}")))
    }

    async fn presign(&self, _tenant_key: &str, storage_key: &str) -> Result<String, StoreError> {
        Ok(format!("http://file-service.local/{storage_key}"))
    }
}

#[test]
fn jwks_json_exposes_rsa_public_key_matching_signing_kid() {
    let pub_client = publisher("http://127.0.0.1:8110");
    let jwks = pub_client.jwks_json();
    let keys = jwks["keys"].as_array().expect("keys array");
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0]["kid"], "test-kid");
    assert_eq!(keys[0]["kty"], "RSA");
}

#[tokio::test]
async fn object_store_uploads_spec_triggers_seecode_and_fetches_svg_output() {
    let server = MockServer::start().await;
    let store = Arc::new(InMemoryStore::default());
    let project_id = Uuid::new_v4();
    let tenant_id = Uuid::new_v4();
    let artifact_id = Uuid::new_v4();
    let version_id = Uuid::new_v4();
    let svg_version_id = Uuid::new_v4();

    Mock::given(method("POST"))
        .and(path("/v1/artifacts"))
        .respond_with(
            ResponseTemplate::new(201).set_body_json(artifact_response(artifact_id, project_id)),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/artifacts/{artifact_id}/versions")))
        .respond_with(ResponseTemplate::new(201).set_body_json(json!({
            "id": version_id,
            "artifact_id": artifact_id,
            "version_number": 1,
            "state": "pending",
            "source_format": "viz-spec-json",
            "source_object_id": "file-req-trace.spec.json",
            "source_sha256": "ignored",
            "generator_id": null,
            "generator_version": null,
            "adapter_version": null,
            "manifest": {},
            "created_by": "user-1",
            "created_at": "2026-11-29T00:00:00Z",
            "ready_at": null,
            "failure_code": null
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("/v1/artifacts/{artifact_id}/generation-jobs")))
        .respond_with(ResponseTemplate::new(202).set_body_json(json!({
            "id": Uuid::new_v4(),
            "artifact_id": artifact_id,
            "target_version_id": null,
            "generator_id": "seecode",
            "status": "queued",
            "error_code": null,
            "attempt_count": 0,
            "max_attempts": 3,
            "caller_request_id": Uuid::new_v4(),
            "cancel_requested": false,
            "created_at": "2026-11-29T00:00:00Z",
            "poll_url": "/v1/generation-jobs/test"
        })))
        .mount(&server)
        .await;

    let spec = json!({
        "spec_version": "1.0",
        "slot_key": "req-trace",
        "view": { "kind": "architecture", "focus": [], "lenses": [] },
        "nodes": [{ "id": "req-1", "label": "Auth", "kind": "requirement" }],
        "edges": [],
        "meta": { "title": "Arch", "budget": "balanced" }
    });
    let client = publisher(&server.uri()).with_object_store(store.clone());
    client
        .create_artifact_with_version(
            pm_application::visualization::artifact_service::ServiceDraftRequest {
                tenant_id,
                project_id,
                subject: "user-1".to_string(),
                lmms_tid: Some("1".to_string()),
                artifact_key: "req-trace".to_string(),
                name: "viz/req-trace".to_string(),
                artifact_type: "visualization".to_string(),
                source_format: "viz-spec-json".to_string(),
                source_sha256: "placeholder".to_string(),
                spec: spec.clone(),
            },
        )
        .await
        .expect("draft with object store");

    let received = server.received_requests().await.unwrap();
    assert_eq!(
        received.len(),
        3,
        "create_artifact + create_version + request_generation"
    );
    let version_body: serde_json::Value = serde_json::from_slice(&received[1].body).unwrap();
    assert_eq!(version_body["source_object_id"], "file-req-trace.spec.json");
    let gen_body: serde_json::Value = serde_json::from_slice(&received[2].body).unwrap();
    assert_eq!(gen_body["generator_id"], "seecode");
    assert_eq!(gen_body["input"]["schema"], "smark.seecode.input");

    // fetch_spec 从 file-service 还原源 spec JSON
    Mock::given(method("GET"))
        .and(path(format!(
            "/v1/artifacts/{artifact_id}/versions/{version_id}"
        )))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": version_id,
            "artifact_id": artifact_id,
            "version_number": 1,
            "state": "ready",
            "source_format": "viz-spec-json",
            "source_object_id": "file-req-trace.spec.json",
            "source_sha256": "abc",
            "generator_id": null,
            "generator_version": null,
            "adapter_version": null,
            "manifest": { "object_id": "file-req-trace.spec.json", "size_bytes": 10 },
            "created_by": "user-1",
            "created_at": "2026-11-29T00:00:00Z",
            "ready_at": "2026-11-29T00:00:01Z",
            "failure_code": null
        })))
        .mount(&server)
        .await;
    let fetched = client
        .fetch_spec(ServiceSpecRequest {
            tenant_id,
            project_id,
            subject: "user-1".to_string(),
            lmms_tid: Some("1".to_string()),
            service_artifact_id: artifact_id,
            service_version_id: version_id,
        })
        .await
        .unwrap()
        .expect("spec downloaded from store");
    assert_eq!(fetched["nodes"][0]["id"], "req-1");

    // fetch_output 拉取 ready seecode 版本的 SVG 字节
    store
        .objects
        .lock()
        .unwrap()
        .insert("svg-obj-1".to_string(), b"<svg/>".to_vec());
    Mock::given(method("GET"))
        .and(path(format!("/v1/artifacts/{artifact_id}/versions")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [{
                "id": svg_version_id,
                "artifact_id": artifact_id,
                "version_number": 2,
                "state": "ready",
                "source_format": null,
                "source_object_id": null,
                "source_sha256": null,
                "generator_id": "seecode",
                "generator_version": "1.0",
                "adapter_version": "svg-as-1",
                "manifest": { "object_id": "svg-obj-1", "content_type": "image/svg+xml" },
                "created_by": "worker",
                "created_at": "2026-11-29T00:00:02Z",
                "ready_at": "2026-11-29T00:00:03Z",
                "failure_code": null
            }],
            "next_cursor": null
        })))
        .mount(&server)
        .await;
    let output = client
        .fetch_output(ServiceOutputRequest {
            tenant_id,
            project_id,
            subject: "user-1".to_string(),
            lmms_tid: Some("1".to_string()),
            service_artifact_id: artifact_id,
            service_version_id: version_id,
            format: "svg".to_string(),
        })
        .await
        .unwrap()
        .expect("svg output fetched");
    assert_eq!(output.bytes, b"<svg/>");
    assert_eq!(output.content_type, "image/svg+xml");
}
