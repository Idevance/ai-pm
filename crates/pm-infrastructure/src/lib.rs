//! pm-infrastructure: database repositories, external integrations, adapters.

pub mod artifact_gateway;
pub mod artifact_publisher;
pub mod bootstrap_token;
pub mod cut_dispatch;
pub mod docproc_store;
pub mod docproc_worker;
pub mod job_queue;
pub mod kb_read_client;
pub mod outbox;
pub mod outbox_handlers;
pub mod outbox_worker;
pub mod pc_read_client;
pub mod projc_read_client;
pub mod repo_acceptance_read;
pub mod repo_ai_team_monitor;
pub mod repo_cognition;
pub mod repo_customer;
pub mod repo_design_guard;
pub mod repo_guard_query;
pub mod repo_identity;
pub mod repo_lists;
pub mod repo_platform_ops;
pub mod repo_runs;
pub mod repo_team_members;
pub mod repo_viz_read;
pub mod sem_sdk_adapter;
