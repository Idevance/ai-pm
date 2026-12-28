//! Service abstraction and route constants for the three CUT boundaries.
//!
//! Routes and literals are frozen by the boundary protocols:
//! IVP-AI-PM-PC-CUT-001 0.1.1, IVP-AI-PM-PROJC-CUT-001 0.1.0 and
//! IVP-AI-PM-KB-CUT-001 0.1.1. Base URLs/audiences are deployment
//! configuration (D15-4: never hard-coded here).

/// Wire contract version sent with every request.
pub const CONTRACT_VERSION: &str = "1.0";

/// Reservation route shared in shape by all three services (own base URL each).
pub const RESERVATIONS_PATH: &str = "/v1/cut/reservations";
/// Submission route shared in shape by all three services (own base URL each).
pub const SUBMISSIONS_PATH: &str = "/v1/cut/submissions";

/// The three independent cognition services.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceKind {
    Kb,
    Pc,
    Projc,
}

impl ServiceKind {
    pub const ALL: [ServiceKind; 3] = [ServiceKind::Kb, ServiceKind::Pc, ServiceKind::Projc];

    /// Wire `service` literal.
    pub const fn id(self) -> &'static str {
        match self {
            ServiceKind::Kb => "kb",
            ServiceKind::Pc => "pc",
            ServiceKind::Projc => "projc",
        }
    }

    /// Service-side literal callback route (self-reported boundary).
    pub const fn callback_path(self) -> &'static str {
        match self {
            ServiceKind::Kb => "/v1/cut/callbacks/kb",
            ServiceKind::Pc => "/v1/cut/callbacks/pc",
            ServiceKind::Projc => "/v1/cut/callbacks/projc",
        }
    }

    /// Service-side literal Task-request route (self-reported boundary).
    pub const fn task_request_path(self) -> &'static str {
        match self {
            ServiceKind::Kb => "/v1/cut/task-requests/kb",
            ServiceKind::Pc => "/v1/cut/task-requests/pc",
            ServiceKind::Projc => "/v1/cut/task-requests/projc",
        }
    }

    /// `ref_kind` vocabulary allowed for Task requests from this service.
    pub const fn ref_kinds(self) -> &'static [&'static str] {
        match self {
            ServiceKind::Kb => &["cut", "kb_document"],
            ServiceKind::Pc => &["cut", "proposal", "pc_object"],
            ServiceKind::Projc => &["cut", "proposal", "projc_object", "projc_relationship"],
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "kb" => Some(ServiceKind::Kb),
            "pc" => Some(ServiceKind::Pc),
            "projc" => Some(ServiceKind::Projc),
            _ => None,
        }
    }
}

/// Deployment-provided base URLs. No environment address is embedded in the SDK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceEndpoints {
    pub kb: String,
    pub pc: String,
    pub projc: String,
    pub ai_pm: String,
}

impl ServiceEndpoints {
    pub fn service_base(&self, kind: ServiceKind) -> &str {
        match kind {
            ServiceKind::Kb => &self.kb,
            ServiceKind::Pc => &self.pc,
            ServiceKind::Projc => &self.projc,
        }
    }
}
