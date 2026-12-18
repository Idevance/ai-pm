-- 0072_work_package_traceability.sql
-- DEV-TASK-076 增量 1：标准级追溯三种指向（072 候选稿 §4.2 blob 4921fc23/54e84b91；
-- DEV-决策-010 OD-01 类型化指向记录 / OD-02 键跨修订稳定 / OD-03 无上游类别 /
-- OD-04 支撑性；§13.2 第 1 条一等关系记录字段集）。
-- 指向是引用不复制内容；随所属对象修订冻结；上游出现新修订时不改写既有指向。

-- ───────────────────────── 上游指向（§4.2：WP 结果标准 → 需求修订 AC 条目）

CREATE TABLE delivery.wp_criterion_upstream_ref (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    requirement_id uuid NOT NULL,
    requirement_revision_id uuid NOT NULL,
    ac_item_key text NOT NULL,
    recorded_by uuid NOT NULL,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT wp_criterion_upstream_ref_pkey PRIMARY KEY (id),
    CONSTRAINT fk_wpup_criterion
        FOREIGN KEY (tenant_id, project_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, id)
        ON DELETE RESTRICT,
    -- 钉住确切 Requirement 修订（§13.2/§17.2）
    CONSTRAINT fk_wpup_requirement
        FOREIGN KEY (project_id, requirement_id)
        REFERENCES delivery.requirement (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpup_requirement_revision
        FOREIGN KEY (requirement_id, requirement_revision_id)
        REFERENCES delivery.requirement_revision (requirement_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpup_id UNIQUE (tenant_id, project_id, id),
    -- 同一判据对同一修订同一 AC 键只登记一次
    CONSTRAINT uq_wpup_target UNIQUE (tenant_id, project_id, outcome_criterion_id,
                                       requirement_revision_id, ac_item_key)
);

CREATE INDEX idx_wpup_requirement
    ON delivery.wp_criterion_upstream_ref (project_id, requirement_id, requirement_revision_id)
    WHERE true;

-- ───────────────────────── 分解指向（§4.2：子包判据 → 上级包判据）

CREATE TABLE delivery.wp_criterion_decomposition_ref (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    child_work_package_id uuid NOT NULL,
    child_revision_id uuid NOT NULL,
    child_criterion_id uuid NOT NULL,
    parent_work_package_id uuid NOT NULL,
    parent_revision_id uuid NOT NULL,
    parent_criterion_id uuid NOT NULL,
    recorded_by uuid NOT NULL,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT wp_criterion_decomposition_ref_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpcd_no_self CHECK (child_work_package_id <> parent_work_package_id),
    CONSTRAINT fk_wpcd_child_criterion
        FOREIGN KEY (tenant_id, project_id, child_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT fk_wpcd_parent_criterion
        FOREIGN KEY (tenant_id, project_id, parent_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, id)
        ON DELETE RESTRICT,
    -- 双方须有真实分解边（方向/存在性由服务层 TR5 复核）
    CONSTRAINT uq_wpcd_id UNIQUE (tenant_id, project_id, id),
    CONSTRAINT uq_wpcd_pair UNIQUE (tenant_id, project_id, child_criterion_id, parent_criterion_id)
);

-- ───────────────────────── 交付指向（§4.2：Task 验收标准 → WP 结果标准）

CREATE TABLE delivery.task_criterion_delivery_ref (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    task_id uuid NOT NULL,
    task_criterion_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    outcome_criterion_id uuid NOT NULL,
    recorded_by uuid NOT NULL,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT task_criterion_delivery_ref_pkey PRIMARY KEY (id),
    CONSTRAINT fk_tcdr_task
        FOREIGN KEY (project_id, task_id)
        REFERENCES delivery.task (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_tcdr_task_criterion
        FOREIGN KEY (project_id, task_criterion_id)
        REFERENCES delivery.task_acceptance_criterion (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_tcdr_criterion
        FOREIGN KEY (tenant_id, project_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, project_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT uq_tcdr_id UNIQUE (tenant_id, project_id, id),
    CONSTRAINT uq_tcdr_pair UNIQUE (tenant_id, project_id, task_criterion_id, outcome_criterion_id)
);

CREATE INDEX idx_tcdr_criterion
    ON delivery.task_criterion_delivery_ref (tenant_id, project_id, outcome_criterion_id);

-- ───────────────────────── 支撑性标记（§4.2 OD-04：零交付指向时必填理由）

ALTER TABLE delivery.task_acceptance_criterion
    ADD COLUMN supportive boolean DEFAULT false NOT NULL,
    ADD COLUMN supportive_reason text;
