//! Supported Rust client for AI-PM → SEM (Platform→SEM operations).
//!
//! Status: supported client implementation. The public API and signing behavior
//! are defined by the SEM-owned protocol baseline and covered by this crate's
//! wire-level and cryptographic tests.
//!
//! V1 surface (three operations, no more):
//! - [`SemClient::submit_execution`] — `POST /internal/sem/v1/executions`
//! - [`SemClient::get_execution`] — `GET  /internal/sem/v1/executions/{id}`
//! - [`SemClient::request_release`] — `POST /internal/sem/v1/executions/{id}/release`
//!
//! Non-negotiable behavior (D-12 §2/§4/§6):
//! - async but never creates, owns or shuts down a Tokio runtime; never
//!   spawns background workers;
//! - **no automatic retries, ever** — a retry is an AI-PM business decision
//!   and must reuse the exact request identity (`request_id`/`message_id`);
//! - no callback server, no Outbox access, no SQL, no business logic;
//! - every authenticated response is signature-verified before its body is
//!   exposed; unsigned pre-authentication 401/413 surface only as
//!   [`SemSdkError::UnverifiedPreAuthentication`];
//! - transport failures after a request may have been received are
//!   [`SemSdkError::OutcomeUnknown`], never a definitive failure;
//! - TLS verification cannot be disabled through this API (no insecure
//!   escape hatch exists).

pub mod client;
pub mod config;
pub mod error;
pub mod headers;
pub mod signing;
pub mod signing_api;

pub use client::{
    ExecutionRead, GetExecutionRequest, ReleaseExecutionRequest, SemClient, SubmitExecutionRequest,
};
pub use config::{SemClientConfig, TransportSecurity};
pub use error::{FencingConflict, SemSdkError};
pub use idevance_sem_protocol::{
    Acceptance, BoundReleaseRequest, ExecutionAcceptanceEnvelope, ExecutionReleaseRequest,
    ExecutionRequest, ExecutionSnapshotEnvelope, ExpectedBindingBound, ExpectedBindingUnbound,
    InfrastructureState, Prompt, ProtocolErrorEnvelope, ReleaseAcceptanceEnvelope,
    ReleaseDisposition, RunnerRequirements, StopPolicy, StopPolicyMode, SupervisionMode,
    UnboundReleaseRequest, HTTP_API_VERSION,
};
pub use signing::{
    Ed25519RequestSigner, Ed25519RequestVerifier, Ed25519ResponseSigner, Ed25519ResponseVerifier,
    PeerKeyResolver, StaticPeerKeys,
};
pub use signing_api::{
    HttpMessageSigner, HttpMessageVerifier, HttpRequestVerifier, IncomingRequestContext,
    IncomingResponseContext, OutgoingRequestContext, OutgoingResponseContext, SignedHeaders,
    SignedResponseParts, VerifiedRequest, VerifiedResponse,
};

/// Re-export of the canonical wire models. The SDK never maintains duplicate
/// wire types; everything on the wire comes from `sem-protocol`.
pub mod protocol {
    pub use idevance_sem_protocol::*;
}
