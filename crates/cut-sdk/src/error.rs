//! Typed error model for the CUT wire protocols (16 canonical §7 codes plus
//! transport, malformed-response, unknown and uncertain-client outcomes).

use std::fmt;

/// Which idempotent operation was left uncertain after retry exhaustion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Reserve,
    Submit,
}

/// Transport-level failure kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportKind {
    Connect,
    Timeout,
    Io,
}

/// All CUT error kinds observed by the SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CutErrorKind {
    AuthenticationFailed,
    AuthorizationDenied,
    ValidationFailed,
    PayloadTooLarge,
    PayloadDigestMismatch,
    ReservationNotFound,
    ReservationExpired,
    ReservationKeyConflict,
    IdempotencyConflict,
    TaskRequestConflict,
    VersionUnsupported,
    RateLimited,
    CallbackConflict,
    CallbackUnknownRequest,
    InternalError,
    ServiceUnavailable,
    /// Transport failure before a usable response was received.
    Transport(TransportKind),
    /// Response could not be parsed or was missing required fields.
    MalformedResponse,
    /// Idempotent call exhausted retries with an unknown outcome.
    Uncertain {
        operation: Operation,
    },
    /// Unknown error code: never auto-retried, original code preserved.
    Unknown {
        code: String,
    },
}

impl CutErrorKind {
    pub fn code(&self) -> &'static str {
        match self {
            CutErrorKind::AuthenticationFailed => "AUTHENTICATION_FAILED",
            CutErrorKind::AuthorizationDenied => "AUTHORIZATION_DENIED",
            CutErrorKind::ValidationFailed => "VALIDATION_FAILED",
            CutErrorKind::PayloadTooLarge => "PAYLOAD_TOO_LARGE",
            CutErrorKind::PayloadDigestMismatch => "PAYLOAD_DIGEST_MISMATCH",
            CutErrorKind::ReservationNotFound => "RESERVATION_NOT_FOUND",
            CutErrorKind::ReservationExpired => "RESERVATION_EXPIRED",
            CutErrorKind::ReservationKeyConflict => "RESERVATION_KEY_CONFLICT",
            CutErrorKind::IdempotencyConflict => "IDEMPOTENCY_CONFLICT",
            CutErrorKind::TaskRequestConflict => "TASK_REQUEST_CONFLICT",
            CutErrorKind::VersionUnsupported => "VERSION_UNSUPPORTED",
            CutErrorKind::RateLimited => "RATE_LIMITED",
            CutErrorKind::CallbackConflict => "CALLBACK_CONFLICT",
            CutErrorKind::CallbackUnknownRequest => "CALLBACK_UNKNOWN_REQUEST",
            CutErrorKind::InternalError => "INTERNAL_ERROR",
            CutErrorKind::ServiceUnavailable => "SERVICE_UNAVAILABLE",
            CutErrorKind::Transport(_) => "TRANSPORT_ERROR",
            CutErrorKind::MalformedResponse => "MALFORMED_RESPONSE",
            CutErrorKind::Uncertain { .. } => "UNCERTAIN",
            CutErrorKind::Unknown { .. } => "UNKNOWN",
        }
    }

    /// Map a protocol error code string (16 canonical codes) to a kind.
    pub fn from_code(code: &str) -> Self {
        match code {
            "AUTHENTICATION_FAILED" => CutErrorKind::AuthenticationFailed,
            "AUTHORIZATION_DENIED" => CutErrorKind::AuthorizationDenied,
            "VALIDATION_FAILED" => CutErrorKind::ValidationFailed,
            "PAYLOAD_TOO_LARGE" => CutErrorKind::PayloadTooLarge,
            "PAYLOAD_DIGEST_MISMATCH" => CutErrorKind::PayloadDigestMismatch,
            "RESERVATION_NOT_FOUND" => CutErrorKind::ReservationNotFound,
            "RESERVATION_EXPIRED" => CutErrorKind::ReservationExpired,
            "RESERVATION_KEY_CONFLICT" => CutErrorKind::ReservationKeyConflict,
            "IDEMPOTENCY_CONFLICT" => CutErrorKind::IdempotencyConflict,
            "TASK_REQUEST_CONFLICT" => CutErrorKind::TaskRequestConflict,
            "VERSION_UNSUPPORTED" => CutErrorKind::VersionUnsupported,
            "RATE_LIMITED" => CutErrorKind::RateLimited,
            "CALLBACK_CONFLICT" => CutErrorKind::CallbackConflict,
            "CALLBACK_UNKNOWN_REQUEST" => CutErrorKind::CallbackUnknownRequest,
            "INTERNAL_ERROR" => CutErrorKind::InternalError,
            "SERVICE_UNAVAILABLE" => CutErrorKind::ServiceUnavailable,
            other => CutErrorKind::Unknown {
                code: other.to_string(),
            },
        }
    }

    /// Protocol `may_have_effect` attribute (unknown/uncertain are conservative).
    pub fn may_have_effect(&self) -> bool {
        match self {
            CutErrorKind::IdempotencyConflict
            | CutErrorKind::TaskRequestConflict
            | CutErrorKind::CallbackConflict
            | CutErrorKind::InternalError
            | CutErrorKind::Transport(_)
            | CutErrorKind::MalformedResponse
            | CutErrorKind::Uncertain { .. }
            | CutErrorKind::Unknown { .. } => true,
            _ => false,
        }
    }

    /// Whether this SDK may automatically retry the operation (only idempotent
    /// reserve/submit; callback/task-request callers decide).
    pub fn retryable_by_sdk(&self) -> bool {
        matches!(
            self,
            CutErrorKind::RateLimited
                | CutErrorKind::ServiceUnavailable
                | CutErrorKind::InternalError
                | CutErrorKind::Transport(_)
        )
    }
}

/// Error returned by every SDK operation. `retryable` mirrors the protocol
/// error attribute for wire errors; locally synthesized errors set it from
/// the kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutError {
    pub kind: CutErrorKind,
    pub status: Option<u16>,
    pub message: String,
    pub retryable: bool,
    pub may_have_effect: bool,
    pub correlation_id: Option<String>,
    pub retry_after_secs: Option<u64>,
}

impl CutError {
    pub fn new(kind: CutErrorKind, status: Option<u16>, message: impl Into<String>) -> Self {
        let retryable = kind.retryable_by_sdk();
        let may_have_effect = kind.may_have_effect();
        Self {
            kind,
            status,
            message: message.into(),
            retryable,
            may_have_effect,
            correlation_id: None,
            retry_after_secs: None,
        }
    }

    pub fn from_code(
        code: &str,
        status: Option<u16>,
        message: impl Into<String>,
        retryable: bool,
        correlation_id: Option<String>,
    ) -> Self {
        let kind = CutErrorKind::from_code(code);
        let mut err = Self::new(kind, status, message);
        // For wire errors honor the protocol attribute, except unknown codes
        // which are always non-retryable.
        err.retryable = retryable && !matches!(err.kind, CutErrorKind::Unknown { .. });
        err.correlation_id = correlation_id;
        err
    }

    pub fn transport(kind: TransportKind, message: impl Into<String>) -> Self {
        Self::new(CutErrorKind::Transport(kind), None, message)
    }

    pub fn malformed(message: impl Into<String>) -> Self {
        Self::new(CutErrorKind::MalformedResponse, None, message)
    }

    pub fn uncertain(operation: Operation, message: impl Into<String>) -> Self {
        Self::new(CutErrorKind::Uncertain { operation }, None, message)
    }
}

impl fmt::Display for CutError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.kind.code())?;
        if let Some(status) = self.status {
            write!(f, " (HTTP {status})")?;
        }
        if !self.message.is_empty() {
            write!(f, ": {}", self.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for CutError {}
