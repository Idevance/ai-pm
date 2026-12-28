//! Injectable transport and token seams. The SDK core is zero-I/O; callers
//! supply HTTP (ai-pm uses reqwest; congition services reuse their own client)
//! and Service JWT acquisition (platform token-service, TB-002/TB-004).

/// Token acquisition failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenError(pub String);

impl core::fmt::Display for TokenError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "token error: {}", self.0)
    }
}

impl std::error::Error for TokenError {}

/// Obtains a Service JWT for the requested audience. Audience literals are
/// deployment configuration (protocol §14 Q-1), never embedded in the SDK.
pub trait TokenProvider: Send + Sync {
    fn service_jwt(
        &self,
        audience: &str,
    ) -> impl core::future::Future<Output = Result<String, TokenError>> + Send;
}

/// A token provider returning a fixed token (tests / static deployment config).
pub struct StaticTokenProvider(pub String);

impl TokenProvider for StaticTokenProvider {
    async fn service_jwt(&self, _audience: &str) -> Result<String, TokenError> {
        Ok(self.0.clone())
    }
}

/// HTTP request shape understood by [`crate::transport::Transport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: &'static str,
    pub url: String,
    /// Request body bytes (empty for GET).
    pub body: Vec<u8>,
    /// Headers the caller must set (Authorization, Content-Type, X-Correlation-Id,
    /// Idempotency-Key when applicable).
    pub headers: Vec<(String, String)>,
}

/// HTTP response shape returned by a transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Transport-level failure kinds (mapped into `CutErrorKind::Transport`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportError {
    Connect(String),
    Timeout(String),
    Io(String),
}

impl TransportError {
    pub fn kind(&self) -> crate::error::TransportKind {
        match self {
            TransportError::Connect(_) => crate::error::TransportKind::Connect,
            TransportError::Timeout(_) => crate::error::TransportKind::Timeout,
            TransportError::Io(_) => crate::error::TransportKind::Io,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            TransportError::Connect(m) | TransportError::Timeout(m) | TransportError::Io(m) => m,
        }
    }
}

/// Pluggable HTTP transport.
pub trait Transport: Send + Sync {
    fn execute(
        &self,
        request: HttpRequest,
    ) -> impl core::future::Future<Output = Result<HttpResponse, TransportError>> + Send;
}
