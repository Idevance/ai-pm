//! CutClient: reserve / submit / send_callback / send_task_request.

use core::future::Future;
use core::time::Duration;
use std::sync::Arc;

use crate::error::{CutError, CutErrorKind, Operation};
use crate::retry::RetryPolicy;
use crate::service::{
    CONTRACT_VERSION, RESERVATIONS_PATH, SUBMISSIONS_PATH, ServiceEndpoints, ServiceKind,
};
use crate::token::TokenProvider;
use crate::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use crate::wire::{
    self, CallbackAck, CallbackPayload, Reservation, SubmitAck, TaskRequestAck, TaskRequestPayload,
};

/// Deployment-provided JWT audience literals (never embedded in the SDK).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceAudiences {
    pub kb: String,
    pub pc: String,
    pub projc: String,
    pub ai_pm: String,
}

impl ServiceAudiences {
    pub fn for_service(&self, kind: ServiceKind) -> &str {
        match kind {
            ServiceKind::Kb => &self.kb,
            ServiceKind::Pc => &self.pc,
            ServiceKind::Projc => &self.projc,
        }
    }
}

/// Injectable sleep seam so tests/embedders avoid real waiting.
pub trait Sleeper: Send + Sync {
    fn sleep(&self, duration: Duration) -> impl Future<Output = ()> + Send;
}

/// Default sleeper: no wall-clock delay (caller may supply a tokio sleeper).
pub struct NoopSleeper;

impl Sleeper for NoopSleeper {
    async fn sleep(&self, _duration: Duration) {}
}

/// Generate a random UUIDv4 string. The caller must persist it; the SDK never does.
pub fn uuid_v4() -> String {
    let mut b = [0u8; 16];
    getrandom::fill(&mut b).expect("OS entropy is always available");
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0],
        b[1],
        b[2],
        b[3],
        b[4],
        b[5],
        b[6],
        b[7],
        b[8],
        b[9],
        b[10],
        b[11],
        b[12],
        b[13],
        b[14],
        b[15]
    )
}

/// CUT wire client. Stateless besides configuration.
pub struct CutClient<T, K, S = NoopSleeper> {
    endpoints: ServiceEndpoints,
    audiences: ServiceAudiences,
    transport: T,
    tokens: K,
    retry: RetryPolicy,
    sleeper: S,
    /// Optional one-time re-auth retry on 401 (default off, D-5).
    pub reauth_retry: bool,
}

impl<T: Transport, K: TokenProvider> CutClient<T, K, NoopSleeper> {
    pub fn new(
        endpoints: ServiceEndpoints,
        audiences: ServiceAudiences,
        transport: T,
        tokens: K,
        retry: RetryPolicy,
    ) -> Self {
        Self {
            endpoints,
            audiences,
            transport,
            tokens,
            retry,
            sleeper: NoopSleeper,
            reauth_retry: false,
        }
    }
}

impl<T: Transport, K: TokenProvider, S: Sleeper> CutClient<T, K, S> {
    pub fn with_sleeper(mut self, sleeper: S) -> Self {
        self.sleeper = sleeper;
        self
    }

    fn join(base: &str, path: &str) -> String {
        format!("{}{}", base.trim_end_matches('/'), path)
    }

    async fn token_for(&self, audience: &str) -> Result<String, CutError> {
        self.tokens
            .service_jwt(audience)
            .await
            .map_err(|e| CutError::new(CutErrorKind::AuthenticationFailed, None, e.0))
    }

    fn ctx_headers(token: &str, correlation_id: &str) -> Vec<(String, String)> {
        vec![
            ("Authorization".into(), format!("Bearer {token}")),
            ("Content-Type".into(), "application/json".into()),
            ("Accept".into(), "application/json".into()),
            ("X-Correlation-Id".into(), correlation_id.into()),
        ]
    }

    /// One HTTP attempt with optional single re-auth on 401.
    async fn send_once(
        &self,
        url: String,
        body: Vec<u8>,
        audience: &str,
        method: &'static str,
        allow_reauth: bool,
    ) -> Result<HttpResponse, CutError> {
        let cid = uuid_v4();
        let mut token = self.token_for(audience).await?;
        let mut reauthed = false;
        loop {
            let req = HttpRequest {
                method,
                url: url.clone(),
                body: body.clone(),
                headers: Self::ctx_headers(&token, &cid),
            };
            let resp = self.transport.execute(req).await.map_err(map_transport)?;
            if resp.status == 401 && allow_reauth && self.reauth_retry && !reauthed {
                reauthed = true;
                token = self.token_for(audience).await?;
                continue;
            }
            return Ok(resp);
        }
    }

    /// Reserve a request UUID for one (CUT, ServiceKind).
    pub async fn reserve(
        &self,
        kind: ServiceKind,
        tenant_id: &str,
        reservation_key: &str,
    ) -> Result<Reservation, CutError> {
        if tenant_id.is_empty() || reservation_key.is_empty() {
            return Err(CutError::new(
                CutErrorKind::ValidationFailed,
                None,
                "tenant_id and reservation_key must not be empty",
            ));
        }
        let url = Self::join(self.endpoints.service_base(kind), RESERVATIONS_PATH);
        let body = format!(
            "{{\"contract_version\":\"{CONTRACT_VERSION}\",\"tenant_id\":{},\"reservation_key\":{}}}",
            crate::json::quote(tenant_id),
            crate::json::quote(reservation_key)
        )
        .into_bytes();
        let audience = self.audiences.for_service(kind);
        let resp = self
            .idempotent_attempts(Operation::Reserve, url, body, audience)
            .await?;
        let cid = resp.header("X-Correlation-Id").map(str::to_string);
        if resp.status / 100 == 2 {
            Reservation::parse(kind, &resp.body, cid)
        } else {
            Err(wire::parse_error_envelope(&resp.body, resp.status, cid))
        }
    }

    /// Submit a frozen payload under an existing reservation.
    pub async fn submit(
        &self,
        kind: ServiceKind,
        request_uuid: &str,
        tenant_id: &str,
        payload_digest: &str,
        payload_json: &[u8],
    ) -> Result<SubmitAck, CutError> {
        wire::validate_submit_inputs(tenant_id, request_uuid, payload_digest, payload_json)?;
        // Verify the caller-supplied digest matches the canonical bytes.
        let computed = crate::digest::payload_digest(payload_json).map_err(|e| {
            CutError::new(
                CutErrorKind::ValidationFailed,
                None,
                format!("payload: {}", e.0),
            )
        })?;
        if computed != payload_digest {
            return Err(CutError::new(
                CutErrorKind::PayloadDigestMismatch,
                None,
                "payload_digest does not match JCS canonical payload bytes",
            ));
        }
        let url = Self::join(self.endpoints.service_base(kind), SUBMISSIONS_PATH);
        let mut body = Vec::with_capacity(payload_json.len() + 256);
        body.extend_from_slice(
            format!(
                "{{\"contract_version\":\"{CONTRACT_VERSION}\",\"request_uuid\":{},\"tenant_id\":{},\"payload_digest\":{},\"payload\":",
                crate::json::quote(request_uuid),
                crate::json::quote(tenant_id),
                crate::json::quote(payload_digest)
            )
            .as_bytes(),
        );
        body.extend_from_slice(payload_json);
        body.push(b'}');
        let audience = self.audiences.for_service(kind);
        let resp = self
            .idempotent_attempts(Operation::Submit, url, body, audience)
            .await?;
        let cid = resp.header("X-Correlation-Id").map(str::to_string);
        if resp.status / 100 == 2 {
            SubmitAck::parse(&resp.body, cid)
        } else {
            Err(wire::parse_error_envelope(&resp.body, resp.status, cid))
        }
    }

    /// Service → AI-PM single terminal callback attempt (no auto-retry; the
    /// caller owns its outbox and uses [`crate::retry::callback_backoff`]).
    pub async fn send_callback(&self, cb: &CallbackPayload) -> Result<CallbackAck, CutError> {
        cb.validate()?;
        let url = Self::join(&self.endpoints.ai_pm, cb.service.callback_path());
        let resp = self
            .send_once(url, cb.to_bytes(), &self.audiences.ai_pm, "POST", false)
            .await?;
        let cid = resp.header("X-Correlation-Id").map(str::to_string);
        if resp.status / 100 == 2 {
            CallbackAck::parse(&resp.body, cid)
        } else {
            Err(wire::parse_error_envelope(&resp.body, resp.status, cid))
        }
    }

    /// Service → AI-PM single Task request attempt (no auto-retry).
    pub async fn send_task_request(
        &self,
        tr: &TaskRequestPayload,
    ) -> Result<TaskRequestAck, CutError> {
        tr.validate()?;
        let url = Self::join(&self.endpoints.ai_pm, tr.service.task_request_path());
        let resp = self
            .send_once(url, tr.to_bytes(), &self.audiences.ai_pm, "POST", false)
            .await?;
        let cid = resp.header("X-Correlation-Id").map(str::to_string);
        if resp.status / 100 == 2 {
            TaskRequestAck::parse(&resp.body, cid)
        } else {
            Err(wire::parse_error_envelope(&resp.body, resp.status, cid))
        }
    }

    /// Retry loop for idempotent operations. Retries only network/5xx/429
    /// errors per policy; exhausts into `Uncertain { operation }`.
    async fn idempotent_attempts(
        &self,
        operation: Operation,
        url: String,
        body: Vec<u8>,
        audience: &str,
    ) -> Result<HttpResponse, CutError> {
        let max_attempts = self.retry.max_attempts.max(1);
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            match self
                .send_once(url.clone(), body.clone(), audience, "POST", true)
                .await
            {
                Ok(resp) if resp.status / 100 == 2 => return Ok(resp),
                Ok(resp) => {
                    let cid = resp.header("X-Correlation-Id").map(str::to_string);
                    let err = wire::parse_error_envelope(&resp.body, resp.status, cid);
                    if err.kind.retryable_by_sdk() && attempt < max_attempts {
                        let retry_after = wire::parse_retry_after(&resp);
                        let delay = self.retry.backoff_for_attempt(attempt, retry_after);
                        self.sleeper.sleep(delay).await;
                        continue;
                    }
                    if err.kind.retryable_by_sdk() {
                        return Err(CutError::uncertain(
                            operation,
                            format!(
                                "retry budget exhausted after {attempt} attempts: {}",
                                err.message
                            ),
                        ));
                    }
                    return Err(err);
                }
                Err(err) => {
                    if attempt < max_attempts {
                        let delay = self.retry.backoff_for_attempt(attempt, None);
                        self.sleeper.sleep(delay).await;
                        continue;
                    }
                    return Err(CutError::uncertain(
                        operation,
                        format!(
                            "transport failure after {attempt} attempts: {}",
                            err.message
                        ),
                    ));
                }
            }
        }
    }
}

fn map_transport(e: TransportError) -> CutError {
    let kind = e.kind();
    let msg = e.message().to_string();
    let mut err = CutError::new(CutErrorKind::Transport(kind), None, msg);
    err.may_have_effect = true;
    err
}

// Silence unused-import warnings for HttpResponse/Arc when compiled without tests.
#[allow(dead_code)]
fn _unused(_: Option<Arc<()>>, _: Option<HttpResponse>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::token::StaticTokenProvider;
    use crate::transport::HttpResponse;
    use crate::wire::SubmitState;
    use std::sync::Mutex;

    struct MockTransport {
        responses: Mutex<Vec<Result<HttpResponse, TransportError>>>,
        seen: Mutex<Vec<HttpRequest>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<HttpResponse, TransportError>>) -> Self {
            Self {
                responses: Mutex::new(responses),
                seen: Mutex::new(Vec::new()),
            }
        }
    }

    impl Transport for MockTransport {
        async fn execute(&self, request: HttpRequest) -> Result<HttpResponse, TransportError> {
            self.seen.lock().unwrap().push(request);
            let mut q = self.responses.lock().unwrap();
            if q.len() > 1 {
                q.remove(0)
            } else {
                q[0].clone()
            }
        }
    }

    fn endpoints() -> ServiceEndpoints {
        ServiceEndpoints {
            kb: "http://kb".into(),
            pc: "http://pc".into(),
            projc: "http://projc".into(),
            ai_pm: "http://ai-pm".into(),
        }
    }

    fn audiences() -> ServiceAudiences {
        ServiceAudiences {
            kb: "kb-aud".into(),
            pc: "pc-aud".into(),
            projc: "projc-aud".into(),
            ai_pm: "ai-pm-aud".into(),
        }
    }

    fn ok(status: u16, body: &str) -> Result<HttpResponse, TransportError> {
        Ok(HttpResponse {
            status,
            headers: vec![("X-Correlation-Id".into(), "cid-1".into())],
            body: body.as_bytes().to_vec(),
        })
    }

    #[test]
    fn reserve_uses_service_route_and_body() {
        let mock = MockTransport::new(vec![ok(
            201,
            r#"{"request_uuid":"u1","service":"pc","expires_at":"2026-12-28T00:15:00.000Z"}"#,
        )]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let r = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(client.reserve(ServiceKind::Pc, "tenant-1", "key-1"))
            .unwrap();
        assert_eq!(r.request_uuid, "u1");
        assert_eq!(r.service, "pc");
        let seen = client.transport.seen.lock().unwrap();
        assert_eq!(seen[0].url, "http://pc/v1/cut/reservations");
        assert!(String::from_utf8_lossy(&seen[0].body).contains("\"reservation_key\":\"key-1\""));
        assert_eq!(
            seen[0]
                .headers
                .iter()
                .find(|(k, _)| k == "Authorization")
                .unwrap()
                .1,
            "Bearer tok"
        );
    }

    #[test]
    fn reserve_retry_exhaustion_is_uncertain_and_same_key_replayed() {
        let mock = MockTransport::new(vec![
            Err(TransportError::Timeout("t".into())),
            Err(TransportError::Timeout("t".into())),
            Err(TransportError::Timeout("t".into())),
        ]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let err = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(client.reserve(ServiceKind::Kb, "tenant-1", "same-key"))
            .unwrap_err();
        assert_eq!(
            err.kind,
            CutErrorKind::Uncertain {
                operation: Operation::Reserve
            }
        );
        let seen = client.transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        for req in seen.iter() {
            assert!(
                String::from_utf8_lossy(&req.body).contains("\"reservation_key\":\"same-key\"")
            );
            assert_eq!(req.url, "http://kb/v1/cut/reservations");
        }
    }

    #[test]
    fn rate_limited_honors_retry_after_then_succeeds() {
        let mock = MockTransport::new(vec![
            Ok(HttpResponse {
                status: 429,
                headers: vec![("Retry-After".into(), "1".into())],
                body: br#"{"error":{"code":"RATE_LIMITED","message":"slow","retryable":true}}"#
                    .to_vec(),
            }),
            ok(
                200,
                r#"{"request_uuid":"u2","service":"projc","expires_at":"t"}"#,
            ),
        ]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let r = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(client.reserve(ServiceKind::Projc, "tenant-1", "key-1"))
            .unwrap();
        assert_eq!(r.request_uuid, "u2");
        assert_eq!(client.transport.seen.lock().unwrap().len(), 2);
    }

    #[test]
    fn submit_replays_same_uuid_and_payload_and_rejects_bad_digest() {
        let payload = br#"{"b":1,"a":2}"#;
        let digest = crate::digest::payload_digest(payload).unwrap();
        let mock = MockTransport::new(vec![
            Err(TransportError::Timeout("t".into())),
            ok(
                202,
                r#"{"request_uuid":"u1","state":"submitted","payload_digest":"sha256:0000000000000000000000000000000000000000000000000000000000000000","received_at":"t"}"#,
            ),
        ]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let bad =
            rt.block_on(client.submit(ServiceKind::Kb, "u1", "tenant-1", "sha256:bad", payload));
        assert_eq!(bad.unwrap_err().kind, CutErrorKind::ValidationFailed);
        let ack = rt
            .block_on(client.submit(ServiceKind::Kb, "u1", "tenant-1", &digest, payload))
            .unwrap();
        assert_eq!(ack.state, SubmitState::Submitted);
        let seen = client.transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].body, seen[1].body);
    }

    #[test]
    fn callback_validation_and_route_per_service() {
        let mock = MockTransport::new(vec![ok(200, r#"{"acknowledged":true}"#)]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        for kind in ServiceKind::ALL {
            let evidence = match kind {
                ServiceKind::Kb => crate::wire::CallbackEvidence::Kb {
                    git_commit_sha: "abc".into(),
                    changed_paths: vec!["k.md".into()],
                    paths_truncated: false,
                },
                ServiceKind::Pc => crate::wire::CallbackEvidence::Pc {
                    git_commit_sha: "abc".into(),
                    anchor_kind: "product".into(),
                    anchor_id: "p1".into(),
                    changed_paths: vec!["p.md".into()],
                    paths_truncated: false,
                },
                ServiceKind::Projc => crate::wire::CallbackEvidence::Projc {
                    git_commit_sha: "abc".into(),
                    project_id: "p1".into(),
                    changed_paths: vec!["j.md".into()],
                    paths_truncated: false,
                },
            };
            let cb = CallbackPayload {
                service: kind,
                request_uuid: "u1".into(),
                outcome: crate::wire::CallbackOutcome::Accepted { evidence },
                decided_at: "2026-12-28T00:00:00.000Z".into(),
            };
            rt.block_on(client.send_callback(&cb)).unwrap();
        }
        let seen = client.transport.seen.lock().unwrap();
        assert_eq!(seen[0].url, "http://ai-pm/v1/cut/callbacks/kb");
        assert_eq!(seen[1].url, "http://ai-pm/v1/cut/callbacks/pc");
        assert_eq!(seen[2].url, "http://ai-pm/v1/cut/callbacks/projc");
    }

    #[test]
    fn task_request_rejects_bad_ref_kind_and_routes() {
        let mock = MockTransport::new(vec![ok(
            200,
            r#"{"source_request_id":"s1","accepted":true}"#,
        )]);
        let client = CutClient::new(
            endpoints(),
            audiences(),
            mock,
            StaticTokenProvider("tok".into()),
            RetryPolicy::default(),
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let bad = TaskRequestPayload {
            service: ServiceKind::Kb,
            source_request_id: "s1".into(),
            tenant_id: "t1".into(),
            source_cut_id: None,
            purpose: "p".into(),
            title: "ti".into(),
            description: "d".into(),
            related_refs: vec![crate::wire::Ref::new("proposal", "x")],
            scope_id: None,
        };
        assert_eq!(
            rt.block_on(client.send_task_request(&bad))
                .unwrap_err()
                .kind,
            CutErrorKind::ValidationFailed
        );
        let good = TaskRequestPayload {
            related_refs: vec![crate::wire::Ref::new("cut", "c1")],
            ..bad
        };
        rt.block_on(client.send_task_request(&good)).unwrap();
        assert_eq!(
            client.transport.seen.lock().unwrap()[0].url,
            "http://ai-pm/v1/cut/task-requests/kb"
        );
    }

    #[test]
    fn uuid_v4_shape() {
        let u = uuid_v4();
        assert_eq!(u.len(), 36);
        assert_eq!(u.as_bytes()[14], b'4');
        assert!(matches!(u.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
}
