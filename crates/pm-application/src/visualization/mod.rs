//! Visualization Engine 应用层：词表加载与图形输入指纹。
//!
//! 定位（ADR-VIZ-001）：共享基础设施，不是独立业务域。本模块**只读**业务域数据，
//! 不提供任何业务写路径（AC-16：接受图形不改变业务事实）。
//!
//! 分层：
//! - [`registry_loader`]：Relation Registry 加载与结构校验（fail-fast）。
//! - [`source_hash`]：图形输入指纹（stale 判定依据）。

pub mod artifact_service;
pub mod data_conformance;
pub mod live_graph;
pub mod product_visualization;
pub mod projection;
pub mod queries;
pub mod registry_loader;
pub mod resolver;
pub mod seecode_compiler;
pub mod source_hash;

// 自研渲染链（adapter_contract / render_job / artifact_safety 与其测试
// viz_render_job / viz_artifact_safety）已于 artifact-service 接线时下线：
// 渲染与产物安全检查归独立部署的 smark-artifact-service（SeeCode adapter /
// render sandbox / svg safety 同源移植在其 worker 内）。原测试的「确定性断言
// 思维」由服务消费者的契约测试承接（artifact-client SDK 契约 + artifact-api
// 消费者测试），AI-PM 侧只断言 port 调用序列（tests/viz_artifact_service.rs）。

pub use artifact_service::{
    create_draft, decide_approval, get_artifact, mark_stale, request_approval, ArtifactRecord,
    CreateDraftInput, VizError,
};
pub use data_conformance::{
    check_relation_data, is_conformant, summary as conformance_summary, ConformanceViolation,
};
pub use live_graph::{build_task_dag_spec, build_trace_spec, LIVE_EDGE_LIMIT};
pub use product_visualization::{
    default_service_call_graph_spec, get_product_artifact, latest_product_artifact_by_slot,
    list_product_slot_summaries, ProductArtifactRecord,
};
pub use projection::{
    project_spec, Consistency, ProjectionContext, ProjectionReport, ReadStrategy, VisibleCounts,
};
pub use queries::{
    approval_project, count_artifacts, list_artifacts_page, list_slot_summaries, ArtifactFilter,
    ArtifactListRow, SlotSummaryRow,
};
pub use registry_loader::{load_registry, load_registry_from_path, parse_registry, REGISTRY_FILE};
pub use resolver::{probe_visible_objects, CallerScope, InMemoryObjectResolver, SourceKey};
pub use seecode_compiler::{compile as compile_for_seecode, CompileError, CompiledSpec};
pub use source_hash::source_hash;
