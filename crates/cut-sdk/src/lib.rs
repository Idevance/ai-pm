//! Stateless CUT wire-protocol client (DEV-TASK-180 WP-B).
//!
//! The SDK carries no lifecycle authority and persists no identity: callers
//! generate/persist `reservation_key`, `request_uuid` and `source_request_id`.
//! Auto-retry is limited to idempotent reserve/submit operations; when retry
//! budget is exhausted with an unknown outcome the SDK returns
//! [`CutError`] with [`crate::error::CutErrorKind::Uncertain`] carrying the
//! operation so the caller replays the correct recovery key.

#![forbid(unsafe_code)]

pub mod client;
pub mod digest;
pub mod error;
pub mod jcs;
pub mod json;
pub mod retry;
pub mod service;
pub mod token;
pub mod transport;
pub mod wire;

pub use client::{CutClient, NoopSleeper, ServiceAudiences, Sleeper, uuid_v4};
pub use digest::{DigestError, canonicalize, is_valid_digest_form, payload_digest};
pub use error::{CutError, CutErrorKind, Operation, TransportKind};
pub use retry::{RetryPolicy, callback_backoff};
pub use service::{
    CONTRACT_VERSION, RESERVATIONS_PATH, SUBMISSIONS_PATH, ServiceEndpoints, ServiceKind,
};
pub use token::{StaticTokenProvider, TokenError, TokenProvider};
pub use transport::{HttpRequest, HttpResponse, Transport, TransportError};
pub use wire::{
    CallbackAck, CallbackEvidence, CallbackOutcome, CallbackPayload, Outcome, Ref, Reservation,
    SubmitAck, SubmitState, TaskRequestAck, TaskRequestPayload, TerminalSummary,
};
