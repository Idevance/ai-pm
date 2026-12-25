//! SEM adapter 与 Artifact gateway 的构造/错误路径冒烟。
//!
//! 不发起网络请求：只验证配置解析、密钥解析、DTO 映射与错误分类。
//! 端到端联调用真 SEM/AS 服务，见 `sem-sdks-integration-guide.md` / D-05 证据。

use pm_application::sem_execution::{SemExecutionPort, SemPortError};
use pm_infrastructure::artifact_gateway::ArtifactGateway;
use pm_infrastructure::sem_sdk_adapter::SemSdkAdapter;

/// D-04 SEC-01 draft test vectors 的 deterministic seed（测试专用，勿用于生产）。
const TEST_SIGNING_SEED_B64: &str = "n4Ni-Hh6SEqVTm50DFtMDoQikTmiCqirVv9mWG9qfSk";
const TEST_PEER_KEY_B64: &str = "bQnCOHoAPXfpR3g8OAtJH5pz8rDnwtsiYb9xfd8DZK0=";

#[test]
fn sem_adapter_constructs_with_valid_keys() {
    let adapter = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    );
    assert!(
        adapter.is_ok(),
        "valid keys should construct: {:?}",
        adapter.err()
    );
}

#[test]
fn sem_adapter_rejects_bad_base_url() {
    let err = SemSdkAdapter::with_https_keys(
        "not a url",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .err()
    .expect("bad base_url must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
}

#[test]
fn sem_adapter_rejects_bad_signing_key() {
    let err = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        "not-base64!!!",
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .err()
    .expect("bad signing key must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
}

#[tokio::test]
async fn sem_adapter_rejects_unknown_supervision_mode() {
    let adapter = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .expect("construct");
    // supervision_mode 在提交前置校验，未触网即失败。
    let request = pm_application::sem_execution::SemExecutionRequest {
        execution_id: uuid::Uuid::new_v4(),
        request_id: uuid::Uuid::new_v4(),
        prompt_content_type: "text/plain; charset=utf-8".to_string(),
        prompt_body: "opaque".to_string(),
        harness_profile: "opencode".to_string(),
        runner_capabilities: vec!["linux".to_string()],
        supervision_mode: "magic".to_string(),
        correlation_id: None,
        bootstrap: None,
        credential: None,
    };
    let err = adapter
        .submit_execution(request)
        .await
        .expect_err("must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
}

/// 成对纪律（WP-B 跨工包口径；PLATFORM-001 0.3 §3.1）：bootstrap 单边在场
/// → 未触网先拒（fail-closed；SEM 受理面对单边本就 400）。
#[tokio::test]
async fn sem_adapter_rejects_unpaired_bootstrap() {
    let adapter = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .expect("construct");
    let request = pm_application::sem_execution::SemExecutionRequest {
        execution_id: uuid::Uuid::new_v4(),
        request_id: uuid::Uuid::new_v4(),
        prompt_content_type: "text/plain; charset=utf-8".to_string(),
        prompt_body: "opaque".to_string(),
        harness_profile: "opencode".to_string(),
        runner_capabilities: vec![],
        supervision_mode: "unattended".to_string(),
        correlation_id: None,
        bootstrap: Some(pm_application::sem_execution::SemExecutionBootstrap {
            bootstrap_reference: uuid::Uuid::new_v4().to_string(),
            instruction_profile: "opencode-cli-bootstrap-v1".to_string(),
            launch_metadata: std::collections::BTreeMap::new(),
        }),
        credential: None,
    };
    let err = adapter
        .submit_execution(request)
        .await
        .err()
        .expect("must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
    assert!(format!("{err:?}").contains("paired"));
}

/// credential 单边在场 → 同款未触网先拒。
#[tokio::test]
async fn sem_adapter_rejects_unpaired_credential() {
    let adapter = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .expect("construct");
    let request = pm_application::sem_execution::SemExecutionRequest {
        execution_id: uuid::Uuid::new_v4(),
        request_id: uuid::Uuid::new_v4(),
        prompt_content_type: "text/plain; charset=utf-8".to_string(),
        prompt_body: "opaque".to_string(),
        harness_profile: "opencode".to_string(),
        runner_capabilities: vec![],
        supervision_mode: "unattended".to_string(),
        correlation_id: None,
        bootstrap: None,
        credential: Some(pm_application::sem_execution::SemExecutionCredential {
            kind: "cpk_api_key".to_string(),
            value: "cpk_test_value".to_string(),
            key_id: "ai-pm-dispatch-test".to_string(),
            mcp_registration: pm_application::sem_execution::SemExecutionMcpRegistration {
                server_name: "idevance".to_string(),
                url: "http://10.1.1.20:8092/gw/mcp".to_string(),
                header_name: "Authorization".to_string(),
                transport: "http".to_string(),
            },
        }),
    };
    let err = adapter
        .submit_execution(request)
        .await
        .err()
        .expect("must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
}

/// kind/transport 词表越值 → Config 拒绝（fail-closed）。
#[tokio::test]
async fn sem_adapter_rejects_unknown_credential_vocabulary() {
    let adapter = SemSdkAdapter::with_https_keys(
        "https://sem.internal.example",
        "ai-pm-key-v1",
        TEST_SIGNING_SEED_B64,
        "sem-key-v1",
        TEST_PEER_KEY_B64,
    )
    .expect("construct");
    let credential =
        |kind: &str, transport: &str| pm_application::sem_execution::SemExecutionRequest {
            execution_id: uuid::Uuid::new_v4(),
            request_id: uuid::Uuid::new_v4(),
            prompt_content_type: "text/plain; charset=utf-8".to_string(),
            prompt_body: "opaque".to_string(),
            harness_profile: "opencode".to_string(),
            runner_capabilities: vec![],
            supervision_mode: "unattended".to_string(),
            correlation_id: None,
            bootstrap: Some(pm_application::sem_execution::SemExecutionBootstrap {
                bootstrap_reference: uuid::Uuid::new_v4().to_string(),
                instruction_profile: "opencode-cli-bootstrap-v1".to_string(),
                launch_metadata: std::collections::BTreeMap::new(),
            }),
            credential: Some(pm_application::sem_execution::SemExecutionCredential {
                kind: kind.to_string(),
                value: "cpk_test_value".to_string(),
                key_id: "ai-pm-dispatch-test".to_string(),
                mcp_registration: pm_application::sem_execution::SemExecutionMcpRegistration {
                    server_name: "idevance".to_string(),
                    url: "http://10.1.1.20:8092/gw/mcp".to_string(),
                    header_name: "Authorization".to_string(),
                    transport: transport.to_string(),
                },
            }),
        };
    let err = adapter
        .submit_execution(credential("api_key_v2", "http"))
        .await
        .err()
        .expect("unknown kind must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
    let err = adapter
        .submit_execution(credential("cpk_api_key", "ws"))
        .await
        .err()
        .expect("unknown transport must fail");
    assert!(matches!(err, SemPortError::Config(_)), "got: {err:?}");
}

/// pm-application 本地引导词表常量与协议 crate 常量等值（sem main `7f1e5c0`
/// `BOOTSTRAP_INSTRUCTION_PROFILE_V1`；pm-application 不依赖协议 crate，
/// 单源语义由本测试钉住——D27-3）。
#[test]
fn instruction_profile_constant_matches_protocol() {
    assert_eq!(
        pm_application::run_dispatch::INSTRUCTION_PROFILE_V1,
        idevance_sem_protocol::BOOTSTRAP_INSTRUCTION_PROFILE_V1
    );
}

#[test]
fn artifact_gateway_rejects_bad_pem() {
    let err = ArtifactGateway::new(pm_infrastructure::artifact_gateway::ArtifactGatewayConfig {
        base_url: "http://artifact-api.internal:8110".to_string(),
        issuer: "ai-pm".to_string(),
        signing_kid: "ai-pm-delegation-v1".to_string(),
        private_key_pem: "not a pem".to_string(),
    })
    .err()
    .expect("bad pem must fail");
    let msg = err.to_string();
    assert!(msg.contains("RSA private key"), "got: {msg}");
}

#[test]
fn artifact_gateway_rejects_empty_issuer() {
    let err = ArtifactGateway::new(pm_infrastructure::artifact_gateway::ArtifactGatewayConfig {
        base_url: "http://artifact-api.internal:8110".to_string(),
        issuer: "  ".to_string(),
        signing_kid: "ai-pm-delegation-v1".to_string(),
        private_key_pem: "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----".to_string(),
    })
    .err()
    .expect("empty issuer must fail");
    let msg = err.to_string();
    assert!(msg.contains("issuer"), "got: {msg}");
}
