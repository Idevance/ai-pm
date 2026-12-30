-- 0088：产品级 Visualizations 存储（DEV-TASK-183 Phase B）
-- 版本号由 master 的 0087 顺延：目标分支已占用 0087 作为 V0.4 GoalChat greenfield 迁移。
--
-- 口径（docs/设计/产品级Visualizations-服务调用图-设计候选-V0.1.md）：
--   - 产品级产物独立存于 viz.product_artifact，仅带 product_id，不带 project_id；
--   - artifact-service 保持下层，不感知 project/product；本表 service_* 列仅预留可空引用，
--     跨服务无 FK；
--   - V1 产品级为只读声明式快照（service-call-graph）；不新增产品级 approval/render_output 表；
--   - 复用 VizSpec 结构（VizEdge.metadata 可选承载协议/端点/认证/状态等边详情）。

CREATE TABLE viz.product_artifact (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    product_id uuid NOT NULL,
    slot_key text NOT NULL,
    version_no integer NOT NULL,
    state text DEFAULT 'published' NOT NULL,
    nature text DEFAULT 'business' NOT NULL,
    spec jsonb NOT NULL,
    spec_hash text NOT NULL,
    source_hash text NOT NULL,
    provenance jsonb DEFAULT '{}'::jsonb NOT NULL,
    renderer_id text,
    renderer_version text,
    created_by uuid NOT NULL,
    published_by uuid,
    published_at timestamp with time zone,
    row_revision bigint DEFAULT 1 NOT NULL,
    created_at timestamp with time zone DEFAULT now() NOT NULL,
    updated_at timestamp with time zone DEFAULT now() NOT NULL,
    service_artifact_id uuid,
    service_version_id uuid,
    CONSTRAINT viz_product_artifact_pk PRIMARY KEY (id),
    CONSTRAINT viz_product_artifact_slot_key_check CHECK (length(btrim(slot_key)) > 0),
    CONSTRAINT viz_product_artifact_version_check CHECK (version_no >= 1),
    CONSTRAINT viz_product_artifact_state_check CHECK (state = ANY (ARRAY['draft'::text,'published'::text,'stale'::text,'rejected'::text])),
    CONSTRAINT viz_product_artifact_nature_check CHECK (nature = ANY (ARRAY['business'::text,'explanatory'::text])),
    CONSTRAINT viz_product_artifact_nature_publish_check CHECK (state <> 'published' OR nature = 'business'),
    CONSTRAINT viz_product_artifact_spec_hash_check CHECK (length(btrim(spec_hash)) > 0),
    CONSTRAINT viz_product_artifact_source_hash_check CHECK (length(btrim(source_hash)) > 0),
    CONSTRAINT viz_product_artifact_provenance_check CHECK (jsonb_typeof(provenance) = 'object')
);

CREATE UNIQUE INDEX uq_viz_product_artifact_slot_version
    ON viz.product_artifact (tenant_id, product_id, slot_key, version_no);
CREATE INDEX idx_viz_product_artifact_latest
    ON viz.product_artifact (tenant_id, product_id, slot_key, updated_at DESC);
CREATE INDEX idx_viz_product_artifact_created
    ON viz.product_artifact (tenant_id, product_id, created_at DESC);
CREATE INDEX idx_viz_product_artifact_service_ref
    ON viz.product_artifact (service_artifact_id) WHERE service_artifact_id IS NOT NULL;