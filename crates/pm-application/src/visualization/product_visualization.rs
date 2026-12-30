//! 产品级 Visualizations 查询与 V1 默认服务调用图（DEV-TASK-183 Phase B）。
//!
//! 口径：
//! - 产品级产物存于 `viz.product_artifact`，只带 `product_id` 与 `tenant_id`；
//! - 所有 SQL 收敛在本模块，handler 层不直写 SQL（仓库门禁）；
//! - V1 的 `service-call-graph` 是 AI-PM 本地声明式快照：优先读取产品级存储行，
//!   缺省回退到内置声明式拓扑（不依赖 artifact-service / SeeCode 管线）。

use sqlx::PgPool;
use uuid::Uuid;

use pm_domain::visualization::{
    Budget, Nature, Provenance, SourceRef, VizEdge, VizMeta, VizNode, VizSpec, VizView,
    SPEC_VERSION,
};

use crate::visualization::queries::SlotSummaryRow;

/// 产品级产物记录（`viz.product_artifact` 投影）。
#[derive(Debug, Clone, sqlx::FromRow, serde::Serialize)]
pub struct ProductArtifactRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub product_id: Uuid,
    pub slot_key: String,
    pub version_no: i32,
    pub state: String,
    pub nature: String,
    pub spec: serde_json::Value,
    pub spec_hash: String,
    pub source_hash: String,
    pub renderer_id: Option<String>,
    pub renderer_version: Option<String>,
    pub service_artifact_id: Option<Uuid>,
    pub service_version_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub published_by: Option<Uuid>,
    pub published_at: Option<chrono::DateTime<chrono::Utc>>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

const PRODUCT_RECORD_COLUMNS: &str =
    "id, tenant_id, product_id, slot_key, version_no, state, nature, \
     spec, spec_hash, source_hash, renderer_id, renderer_version, \
     service_artifact_id, service_version_id, created_by, created_at, \
     published_by, published_at, updated_at";

/// 产品级槽位摘要：每槽位取最新一条。
pub async fn list_product_slot_summaries(
    pool: &PgPool,
    product_id: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<SlotSummaryRow>, sqlx::Error> {
    sqlx::query_as(
        "SELECT DISTINCT ON (a.slot_key) a.slot_key, \
                COALESCE(a.spec->'view'->>'kind', 'unknown') AS view_kind, \
                a.state, a.nature, a.version_no, a.id AS artifact_id, a.updated_at \
           FROM viz.product_artifact a \
          WHERE a.product_id = $1 AND a.tenant_id = $2 \
          ORDER BY a.slot_key, a.created_at DESC",
    )
    .bind(product_id)
    .bind(tenant_id)
    .fetch_all(pool)
    .await
}

/// 按 tenant + product + artifact_id 读取产品级产物；跨范围返回 None（handler 映射 404）。
pub async fn get_product_artifact(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    artifact_id: Uuid,
) -> Result<Option<ProductArtifactRecord>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {PRODUCT_RECORD_COLUMNS} FROM viz.product_artifact \
          WHERE id = $1 AND tenant_id = $2 AND product_id = $3"
    ))
    .bind(artifact_id)
    .bind(tenant_id)
    .bind(product_id)
    .fetch_optional(pool)
    .await
}

/// 读取产品级指定槽位的最新产物（按 updated_at / created_at 倒序）。
pub async fn latest_product_artifact_by_slot(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    slot_key: &str,
) -> Result<Option<ProductArtifactRecord>, sqlx::Error> {
    sqlx::query_as(&format!(
        "SELECT {PRODUCT_RECORD_COLUMNS} FROM viz.product_artifact \
          WHERE tenant_id = $1 AND product_id = $2 AND slot_key = $3 \
          ORDER BY updated_at DESC, created_at DESC LIMIT 1"
    ))
    .bind(tenant_id)
    .bind(product_id)
    .bind(slot_key)
    .fetch_optional(pool)
    .await
}

fn service_node(id: &str, label: &str, kind: &str, source_id: &str) -> VizNode {
    VizNode {
        id: id.to_string(),
        label: label.to_string(),
        kind: kind.to_string(),
        status: Some("active".to_string()),
        nature: Some(Nature::Business),
        source_ref: Some(SourceRef::new("dev-ai-om", "service", source_id)),
        derived: None,
    }
}

fn call_edge(id: &str, from: &str, to: &str, label: &str, metadata: serde_json::Value) -> VizEdge {
    VizEdge {
        id: id.to_string(),
        from: from.to_string(),
        to: to.to_string(),
        relation: "calls".to_string(),
        label: Some(label.to_string()),
        nature: Some(Nature::Business),
        derived: None,
        metadata: Some(metadata),
    }
}

/// V1 默认服务调用图（声明式、准静态；非实时 telemetry）。
pub fn default_service_call_graph_spec() -> VizSpec {
    let nodes = vec![
        service_node("ai-pm", "AI-PM", "service", "service/ai-pm"),
        service_node(
            "artifact-service",
            "Artifact Service",
            "service",
            "service/artifact-service",
        ),
        service_node(
            "artifact-worker",
            "Artifact Worker / SeeCode Adapter",
            "component",
            "service/artifact-service/worker",
        ),
        service_node(
            "seecode-cli",
            "SeeCode CLI",
            "component",
            "service/artifact-service/seecode-cli",
        ),
        service_node(
            "lmms-file-service",
            "LMMS File Service",
            "store",
            "service/lmms-file-service",
        ),
        service_node(
            "cognition-pc",
            "Cognition PC",
            "service",
            "service/cognition-pc",
        ),
        service_node(
            "cognition-projc",
            "Cognition ProjC",
            "service",
            "service/cognition-projc",
        ),
        service_node(
            "cognition-kb",
            "Cognition KB",
            "service",
            "service/cognition-kb",
        ),
        service_node("sem-runner", "SEM Runner", "service", "service/sem-runner"),
        service_node(
            "runner-harness",
            "Runner Harness (OpenCode)",
            "component",
            "service/sem-runner/harness",
        ),
        service_node("postgres", "PostgreSQL", "store", "service/postgres"),
        service_node("redis", "Redis", "store", "service/redis"),
    ];

    let edges = vec![
        call_edge(
            "ai-pm->artifact-service",
            "ai-pm",
            "artifact-service",
            "HTTP · generation-jobs / outputs",
            serde_json::json!({
                "protocol": "HTTP",
                "method": "POST/GET",
                "endpoint": "/v1/artifacts/{artifact_id}/generation-jobs · /v1/generation-jobs/{job_id}",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->lmms-file-service",
            "ai-pm",
            "lmms-file-service",
            "HTTP · file upload/download",
            serde_json::json!({
                "protocol": "HTTP",
                "endpoint": "/v1/files/*",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->cognition-pc",
            "ai-pm",
            "cognition-pc",
            "HTTP · PC read BFF",
            serde_json::json!({
                "protocol": "HTTP",
                "endpoint": "/v1/pc/*",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->cognition-projc",
            "ai-pm",
            "cognition-projc",
            "HTTP · ProjC read BFF",
            serde_json::json!({
                "protocol": "HTTP",
                "endpoint": "/v1/projc/*",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->cognition-kb",
            "ai-pm",
            "cognition-kb",
            "HTTP · KB read BFF",
            serde_json::json!({
                "protocol": "HTTP",
                "endpoint": "/v1/kb/*",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->sem-runner",
            "ai-pm",
            "sem-runner",
            "HTTP · dispatch / supervise",
            serde_json::json!({
                "protocol": "HTTP",
                "mode": "async",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "sem-runner->runner-harness",
            "sem-runner",
            "runner-harness",
            "CLI/process · launch harness",
            serde_json::json!({
                "protocol": "CLI",
                "mode": "sync",
                "auth": "local-process",
                "status": "active"
            }),
        ),
        call_edge(
            "runner-harness->ai-pm",
            "runner-harness",
            "ai-pm",
            "MCP · task context / progress",
            serde_json::json!({
                "protocol": "MCP over HTTP",
                "endpoint": "/mcp",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "artifact-service->artifact-worker",
            "artifact-service",
            "artifact-worker",
            "PostgreSQL job queue · claim / heartbeat",
            serde_json::json!({
                "protocol": "PostgreSQL job queue",
                "mode": "async",
                "auth": "service-credential",
                "status": "active"
            }),
        ),
        call_edge(
            "artifact-worker->seecode-cli",
            "artifact-worker",
            "seecode-cli",
            "CLI · render spec.json → SVG",
            serde_json::json!({
                "protocol": "CLI",
                "method": "exec",
                "endpoint": "seecode render / export --formats svg",
                "mode": "sync",
                "auth": "local-process",
                "status": "active"
            }),
        ),
        call_edge(
            "artifact-worker->lmms-file-service",
            "artifact-worker",
            "lmms-file-service",
            "HTTP · upload rendered SVG",
            serde_json::json!({
                "protocol": "HTTP",
                "endpoint": "/v1/files/*",
                "mode": "sync",
                "auth": "service-jwt",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->postgres",
            "ai-pm",
            "postgres",
            "SQL · AI-PM schema",
            serde_json::json!({
                "protocol": "PostgreSQL wire",
                "mode": "sync",
                "auth": "service-credential",
                "status": "active"
            }),
        ),
        call_edge(
            "artifact-service->postgres",
            "artifact-service",
            "postgres",
            "SQL · artifact schema",
            serde_json::json!({
                "protocol": "PostgreSQL wire",
                "mode": "sync",
                "auth": "service-credential",
                "status": "active"
            }),
        ),
        call_edge(
            "ai-pm->redis",
            "ai-pm",
            "redis",
            "Cache / coordination",
            serde_json::json!({
                "protocol": "Redis",
                "mode": "sync",
                "auth": "service-credential",
                "status": "active"
            }),
        ),
    ];

    let mut edge_specs = edges;
    // 统一 relation 字段：api 依赖类边也用 calls 以外的语义会降低 lens 可用性；
    // 这里保持 calls 为主，依赖存储的边改为 depends_on。
    for edge in &mut edge_specs {
        if edge.id.ends_with("->postgres") || edge.id.ends_with("->redis") {
            edge.relation = "depends_on".to_string();
        }
    }

    VizSpec {
        spec_version: SPEC_VERSION.to_string(),
        slot_key: "service-call-graph".to_string(),
        view: VizView {
            kind: "service-call-graph".to_string(),
            focus: vec!["ai-pm".to_string()],
            lenses: vec![],
            layout_hint: Some("layered-lr".to_string()),
        },
        nodes,
        edges: edge_specs,
        meta: VizMeta {
            title: Some("服务调用图".to_string()),
            lang: Some("zh-CN".to_string()),
            budget: Budget::Balanced,
            nature: Some(Nature::Business),
            registry_version: Some("v1".to_string()),
            provenance: Some(Provenance {
                source_domain: "dev-ai-om".to_string(),
                source_object_ids: vec![
                    "protocol/catalog".to_string(),
                    "docs/设计/产品级Visualizations-服务调用图-设计候选-V0.1.md".to_string(),
                ],
                source_revision_refs: vec![],
                source_snapshot_hash: None,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_service_call_graph_has_nodes_edges_and_metadata() {
        let spec = default_service_call_graph_spec();
        assert_eq!(spec.view.kind, "service-call-graph");
        assert!(spec.nodes.iter().any(|n| n.id == "ai-pm"));
        assert!(spec.edges.iter().any(|e| e.id == "ai-pm->artifact-service"));
        let edge = spec
            .edges
            .iter()
            .find(|e| e.id == "ai-pm->artifact-service")
            .expect("artifact-service edge");
        let metadata = edge.metadata.as_ref().expect("edge metadata");
        assert_eq!(metadata["protocol"], "HTTP");
        assert_eq!(metadata["mode"], "sync");
        assert_eq!(metadata["auth"], "service-jwt");
    }

    #[test]
    fn default_service_call_graph_round_trips_as_vizspec() {
        let spec = default_service_call_graph_spec();
        let json = serde_json::to_value(&spec).expect("serialize");
        let back: VizSpec = serde_json::from_value(json).expect("deserialize");
        assert_eq!(back, spec);
    }
}
