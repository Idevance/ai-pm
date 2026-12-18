-- 0071_work_package_milestone_acceptance.sql
-- DEV-TASK-075 增量 4：里程碑验收基线四表（DEV-计划-002 §4.10 契约；DEV-决策-010
-- 直建目标形态——无 legacy_unconfigured 回填阶段）。全部 append-only/不可变；
-- SignAcceptance 人类红线闸由应用服务承载（DEV-决策-003 §27）。

-- 聚合指针目标键：修订表按 (tenant, project, milestone, id) 复合定位

-- 0071 关系的三列复合目标键（milestone 仅有两列唯一键）
ALTER TABLE delivery.milestone
    ADD CONSTRAINT uq_milestone_tenant_project_id UNIQUE (tenant_id, project_id, id);

CREATE TABLE delivery.milestone_acceptance_revision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    milestone_id uuid NOT NULL,
    acceptance_revision_no integer NOT NULL,
    baseline_status text DEFAULT 'draft'::text NOT NULL,
    content_hash text NOT NULL,
    change_reason text,
    created_by uuid NOT NULL,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT milestone_acceptance_revision_pkey PRIMARY KEY (id),
    CONSTRAINT chk_mar_no CHECK (acceptance_revision_no >= 1),
    CONSTRAINT chk_mar_baseline_status CHECK (
        baseline_status = ANY (ARRAY['draft'::text, 'approved'::text, 'superseded'::text])),
    CONSTRAINT fk_mar_milestone
        FOREIGN KEY (tenant_id, project_id, milestone_id)
        REFERENCES delivery.milestone (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_mar_no UNIQUE (tenant_id, project_id, milestone_id, acceptance_revision_no),
    CONSTRAINT uq_mar_id UNIQUE (tenant_id, project_id, milestone_id, id)
);

CREATE INDEX idx_mar_milestone_status
    ON delivery.milestone_acceptance_revision (tenant_id, project_id, milestone_id, baseline_status);

-- 验收判据（§4.10：不可变；挂确切验收修订）

CREATE TABLE delivery.milestone_acceptance_criterion (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    milestone_id uuid NOT NULL,
    acceptance_revision_id uuid NOT NULL,
    criterion_key text NOT NULL,
    ordinal integer NOT NULL,
    required boolean DEFAULT true NOT NULL,
    criterion_ref text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT milestone_acceptance_criterion_pkey PRIMARY KEY (id),
    CONSTRAINT chk_mac_ordinal CHECK (ordinal >= 1),
    CONSTRAINT chk_mac_key CHECK (length(btrim(criterion_key)) > 0),
    CONSTRAINT fk_mac_revision
        FOREIGN KEY (tenant_id, project_id, milestone_id, acceptance_revision_id)
        REFERENCES delivery.milestone_acceptance_revision (tenant_id, project_id, milestone_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT uq_mac_revision_key UNIQUE (tenant_id, project_id, acceptance_revision_id, criterion_key),
    CONSTRAINT uq_mac_id UNIQUE (tenant_id, project_id, id)
);

-- 正式验收决定（§4.10：不可变决定记录；actor 过既有 SignAcceptance 人类红线闸）

CREATE TABLE delivery.milestone_acceptance (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    milestone_id uuid NOT NULL,
    acceptance_revision_id uuid NOT NULL,
    accepted_by uuid NOT NULL,
    accepted_at timestamptz DEFAULT now() NOT NULL,
    expected_milestone_revision bigint NOT NULL,
    decision_reason text,
    CONSTRAINT milestone_acceptance_pkey PRIMARY KEY (id),
    -- 唯一成功验收：同里程碑 + 同验收修订只允许一条正式验收（幂等重放返回原记录）
    CONSTRAINT uq_ma_milestone_revision UNIQUE (tenant_id, project_id, milestone_id, acceptance_revision_id),
    CONSTRAINT uq_ma_id UNIQUE (tenant_id, project_id, id),
    CONSTRAINT fk_ma_revision
        FOREIGN KEY (tenant_id, project_id, milestone_id, acceptance_revision_id)
        REFERENCES delivery.milestone_acceptance_revision (tenant_id, project_id, milestone_id, id)
        ON DELETE RESTRICT
);

-- 验收证据（§4.10：不可变类型化引用，绑定冻结的验收记录）

CREATE TABLE delivery.milestone_acceptance_evidence (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    milestone_acceptance_id uuid NOT NULL,
    milestone_id uuid NOT NULL,
    acceptance_revision_id uuid NOT NULL,
    evidence_domain text NOT NULL,
    evidence_type text NOT NULL,
    evidence_id text NOT NULL,
    evidence_revision_id text,
    evidence_uri text,
    content_hash text NOT NULL,
    recorded_by uuid NOT NULL,
    recorded_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT milestone_acceptance_evidence_pkey PRIMARY KEY (id),
    CONSTRAINT fk_mae_acceptance
        FOREIGN KEY (tenant_id, project_id, milestone_acceptance_id)
        REFERENCES delivery.milestone_acceptance (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_mae_id UNIQUE (tenant_id, project_id, id)
);

CREATE INDEX idx_mae_acceptance
    ON delivery.milestone_acceptance_evidence (tenant_id, project_id, milestone_acceptance_id);

-- 聚合指针（§4.10）：milestone 增加当前验收修订指针，复合 FK 防跨里程碑引用；
-- 指针更新与 Milestone 乐观 CAS 同事务（应用服务承载）
ALTER TABLE delivery.milestone
    ADD COLUMN current_acceptance_revision_id uuid;

ALTER TABLE delivery.milestone
    ADD CONSTRAINT uq_milestone_acceptance_target UNIQUE (tenant_id, project_id, id, current_acceptance_revision_id);

ALTER TABLE delivery.milestone
    ADD CONSTRAINT fk_milestone_current_acceptance_revision
        FOREIGN KEY (tenant_id, project_id, id, current_acceptance_revision_id)
        REFERENCES delivery.milestone_acceptance_revision (tenant_id, project_id, milestone_id, id)
        ON DELETE RESTRICT;
