-- 0070_work_package_evidence_evaluation.sql
-- DEV-TASK-075 增量 3：证据失效 + 确定性评估（DEV-计划-006 §3.2–§3.5、§4.2 契约）。
-- 直建目标形态（DEV-决策-010）；全部 append-only/不可变；无外部适配器调用进事务
-- （§6 preflight/commit 两段由应用服务执行，本迁移只承载状态）。

-- ─────────────────────────────────────────────── 证据（§4.4 + 006 §3.1）

-- 判据表的证据 FK 目标键（含修订身份）
ALTER TABLE delivery.work_package_outcome_criterion
    ADD CONSTRAINT uq_wp_oc_evidence_target UNIQUE (tenant_id, project_id, work_package_revision_id, id);

CREATE TABLE delivery.work_package_evidence (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    evidence_domain text NOT NULL,
    evidence_type text NOT NULL,
    evidence_id text NOT NULL,
    evidence_revision_id text,
    evidence_uri text,
    content_hash text NOT NULL,
    authority_status text NOT NULL,
    recorded_by uuid NOT NULL,
    recorded_at timestamptz DEFAULT now() NOT NULL,
    rationale text,
    CONSTRAINT work_package_evidence_pkey PRIMARY KEY (id),
    CONSTRAINT fk_wpe_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpe_revision
        FOREIGN KEY (tenant_id, project_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpe_criterion
        FOREIGN KEY (tenant_id, project_id, work_package_revision_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, work_package_revision_id, id)
        ON DELETE RESTRICT,
    -- 同一判据上同一源引用只登记一次（append-only；失效后重新登记 = 新行新修订）
    CONSTRAINT uq_wpe_source UNIQUE (tenant_id, project_id, outcome_criterion_id, evidence_domain, evidence_type, evidence_id, evidence_revision_id),
    CONSTRAINT uq_wpe_id UNIQUE (tenant_id, project_id, id)
);

CREATE INDEX idx_wpe_criterion ON delivery.work_package_evidence (work_package_revision_id, outcome_criterion_id);

-- ─────────────────────────────────────────────── 证据失效（§3.2）

-- 失效 FK 的六列目标键（§3.2：精确到证据行）
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT uq_wpe_invalidation_target UNIQUE (tenant_id, project_id, work_package_id, work_package_revision_id, outcome_criterion_id, id);

CREATE TABLE delivery.work_package_evidence_invalidation (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    evidence_id uuid NOT NULL,
    invalidation_kind text NOT NULL,
    source_domain text,
    source_event_key text,
    reason text NOT NULL,
    source_event_hash text,
    recorded_by uuid NOT NULL,
    recorded_at timestamptz DEFAULT now() NOT NULL,
    operation_id text NOT NULL,
    CONSTRAINT work_package_evidence_invalidation_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpei_kind CHECK (
        invalidation_kind = ANY (ARRAY['source_retracted'::text, 'authority_withdrawn'::text,
            'content_hash_mismatch'::text, 'source_revision_declared_invalid'::text,
            'human_invalidated'::text])),
    CONSTRAINT chk_wpei_reason CHECK (length(btrim(reason)) > 0),
    CONSTRAINT fk_wpei_evidence
        FOREIGN KEY (tenant_id, project_id, work_package_id, work_package_revision_id,
                     outcome_criterion_id, evidence_id)
        REFERENCES delivery.work_package_evidence (tenant_id, project_id, work_package_id,
                     work_package_revision_id, outcome_criterion_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpei_id UNIQUE (tenant_id, project_id, id),
    -- 外部事件幂等：同一源事件不能重复失效同一证据行（§3.2）
    CONSTRAINT uq_wpei_source_event UNIQUE (tenant_id, project_id, evidence_id, source_domain, source_event_key),
    -- 人工/系统重试幂等
    CONSTRAINT uq_wpei_operation UNIQUE (tenant_id, project_id, operation_id)
);

-- ─────────────────────────────────────────────── 评估头（§3.3）

CREATE TABLE delivery.work_package_outcome_evaluation (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    evaluation_no integer NOT NULL,
    result text NOT NULL,
    criteria_manifest_hash text NOT NULL,
    evaluator_contract_version integer NOT NULL,
    evidence_set_hash text NOT NULL,
    snapshot_hash text NOT NULL,
    evaluated_by uuid NOT NULL,
    evaluated_at timestamptz DEFAULT now() NOT NULL,
    operation_id text NOT NULL,
    summary text,
    CONSTRAINT work_package_outcome_evaluation_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpoe_result CHECK (result = ANY (ARRAY['passed'::text, 'failed'::text, 'indeterminate'::text])),
    CONSTRAINT fk_wpoe_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpoe_revision
        FOREIGN KEY (tenant_id, project_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpoe_no UNIQUE (tenant_id, project_id, work_package_id, evaluation_no),
    CONSTRAINT uq_wpoe_operation UNIQUE (tenant_id, project_id, operation_id),
    CONSTRAINT uq_wpoe_id UNIQUE (tenant_id, project_id, id)
);

-- ─────────────────────────────────────────────── 逐判据结果（§3.4）

ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_tenant_project_id UNIQUE (tenant_id, project_id, id);
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_aggregate_pointer_target UNIQUE (tenant_id, project_id, work_package_id, id);

CREATE TABLE delivery.work_package_outcome_evaluation_criterion (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    evaluation_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    verdict text NOT NULL,
    verification_kind text NOT NULL,
    verification_contract_version integer NOT NULL,
    input_hash text NOT NULL,
    reason_code text,
    result_summary text,
    CONSTRAINT work_package_outcome_evaluation_criterion_pkey PRIMARY KEY (id),
    CONSTRAINT chk_woec_verdict CHECK (
        verdict = ANY (ARRAY['passed'::text, 'failed'::text, 'indeterminate'::text, 'not_evaluated'::text])),
    CONSTRAINT fk_woec_evaluation
        FOREIGN KEY (tenant_id, project_id, evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, project_id, id) ON DELETE RESTRICT,
    -- 判据必须属于被评估的同一修订
    CONSTRAINT fk_woec_criterion
        FOREIGN KEY (tenant_id, project_id, work_package_revision_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, work_package_revision_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT uq_woec_unique_result UNIQUE (tenant_id, project_id, evaluation_id, outcome_criterion_id),
    CONSTRAINT uq_woec_id UNIQUE (tenant_id, project_id, id)
);

-- ─────────────────────────────────────────────── 判据-证据映射（§3.5）

-- 映射表 FK 的四列目标键
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT uq_woec_evaluation_target UNIQUE (tenant_id, project_id, evaluation_id, id);

CREATE TABLE delivery.work_package_outcome_evaluation_evidence (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    evaluation_id uuid NOT NULL,
    evaluation_criterion_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    evidence_id uuid NOT NULL,
    disposition text NOT NULL,
    reason_code text,
    observed_source_revision_key text,
    observed_content_hash text,
    observed_authority_state text,
    adapter_contract_version text,
    validated_at timestamptz,
    validation_receipt_hash text,
    CONSTRAINT work_package_outcome_evaluation_evidence_pkey PRIMARY KEY (id),
    CONSTRAINT chk_woee_disposition CHECK (disposition = ANY (ARRAY['supporting'::text, 'rejected'::text])),
    CONSTRAINT fk_woee_evaluation
        FOREIGN KEY (tenant_id, project_id, evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_woee_criterion_result
        FOREIGN KEY (tenant_id, project_id, evaluation_id, evaluation_criterion_id)
        REFERENCES delivery.work_package_outcome_evaluation_criterion (tenant_id, project_id, evaluation_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT fk_woee_evidence
        FOREIGN KEY (evidence_id)
        REFERENCES delivery.work_package_evidence (id) ON DELETE RESTRICT,
    -- 同一评估内同一判据对同一证据至多一条映射（含 disposition 维度，§3.5）
    CONSTRAINT uq_woee_mapping UNIQUE (tenant_id, project_id, evaluation_id, evaluation_criterion_id, evidence_id, disposition),
    CONSTRAINT uq_woee_id UNIQUE (tenant_id, project_id, id)
);

-- ─────────────────────────────────────────────── 聚合指针（§4.2）

ALTER TABLE delivery.work_package
    ADD COLUMN current_outcome_evaluation_id uuid;

ALTER TABLE delivery.work_package
    ADD CONSTRAINT uq_work_package_evaluation_target UNIQUE (tenant_id, project_id, id, current_outcome_evaluation_id);

ALTER TABLE delivery.work_package
    ADD CONSTRAINT fk_work_package_current_evaluation
        FOREIGN KEY (tenant_id, project_id, id, current_outcome_evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, project_id, work_package_id, id)
        ON DELETE RESTRICT;
