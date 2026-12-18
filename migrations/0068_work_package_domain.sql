-- 0068_work_package_domain.sql
-- DEV-TASK-075：WorkPackage 聚合族与类型化关系（DEV-计划-002 §4.1–4.9 契约；
-- 006 §4.1 验证投影字段按 DEV-决策-010"直建目标形态"并入本迁移）。
-- 约定（DEV-计划-002 §3）：UUID PK；tenant_id+project_id 全覆盖；复合 FK；
-- ON DELETE RESTRICT；可变根用整型 revision 乐观并发；修订/关系历史不可改写。
--
-- 已确认不变式来源：DEV-决策-003 §13/§17/§23/§30（"至少一条 required 判据"
-- 属修订校验面：应用服务与后续评估门执行；本迁移保证判据行级 required 非空）；
-- DEV-决策-010（直建目标形态，无迁移过渡层）。

-- ─────────────────────────────────────────────── 聚合根（§4.1）

CREATE TABLE delivery.work_package (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    code text NOT NULL,
    status text DEFAULT 'draft'::text NOT NULL,
    revision bigint DEFAULT 1 NOT NULL,
    doc_key text NOT NULL,
    current_revision_id uuid,
    outcome_achieved_at timestamptz,
    created_by uuid,
    updated_by uuid,
    created_at timestamptz DEFAULT now() NOT NULL,
    updated_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_pkey PRIMARY KEY (id),
    CONSTRAINT chk_work_package_status CHECK (
        status = ANY (ARRAY['draft'::text, 'planned'::text, 'in_progress'::text,
                            'outcome_achieved'::text, 'cancelled'::text, 'superseded'::text])),
    CONSTRAINT chk_work_package_code_len CHECK (length(btrim(code)) > 0),
    -- 无 accepted 状态（DEV-计划-002 §4.1：正式验收仅存在于合同/显式业务边界）
    CONSTRAINT fk_work_package_project
        FOREIGN KEY (tenant_id, project_id)
        REFERENCES core.project (tenant_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_work_package_tenant_id UNIQUE (tenant_id, id),
    CONSTRAINT uq_work_package_project_id UNIQUE (tenant_id, project_id, id),
    CONSTRAINT uq_work_package_project_code UNIQUE (tenant_id, project_id, code)
);

CREATE INDEX idx_work_package_project_status_updated
    ON delivery.work_package (tenant_id, project_id, status, updated_at DESC);

-- ─────────────────────────────────────────────── 修订（§4.2，不可变）

CREATE TABLE delivery.work_package_revision (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    revision_no integer NOT NULL,
    doc_key text NOT NULL,
    document_store_ref text NOT NULL,
    document_path text NOT NULL,
    git_commit_sha text NOT NULL,
    content_hash text NOT NULL,
    change_reason text,
    authored_by uuid,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_revision_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wp_revision_no CHECK (revision_no >= 1),
    CONSTRAINT chk_wp_revision_git_sha CHECK (length(btrim(git_commit_sha)) >= 7),
    CONSTRAINT fk_wp_revision_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wp_revision_tenant_id UNIQUE (tenant_id, project_id, work_package_id, revision_no),
    CONSTRAINT uq_wp_revision_project_id_id UNIQUE (tenant_id, project_id, id)
);

-- 聚合根 current_revision_id 的复合目标键（含包身份，防跨包选修订，§4.1）
ALTER TABLE delivery.work_package_revision
    ADD CONSTRAINT uq_wp_revision_current_target UNIQUE (tenant_id, project_id, work_package_id, id);

ALTER TABLE delivery.work_package
    ADD CONSTRAINT fk_work_package_current_revision
        FOREIGN KEY (tenant_id, project_id, id, current_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, project_id, work_package_id, id)
        ON DELETE RESTRICT;

-- ─────────────────────────────────────────────── 结果标准（§4.3 + 006 §4.1）

CREATE TABLE delivery.work_package_outcome_criterion (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    work_package_revision_id uuid NOT NULL,
    criterion_key text NOT NULL,
    ordinal integer NOT NULL,
    required boolean DEFAULT true NOT NULL,
    criterion_ref text,
    verification_kind text,
    verification_config jsonb DEFAULT '{}'::jsonb NOT NULL,
    verification_contract_version integer,
    criterion_definition_hash text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_outcome_criterion_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wp_oc_ordinal CHECK (ordinal >= 1),
    CONSTRAINT chk_wp_oc_key_len CHECK (length(btrim(criterion_key)) > 0),
    CONSTRAINT fk_wp_oc_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wp_oc_revision
        FOREIGN KEY (tenant_id, project_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, project_id, id) ON DELETE RESTRICT,
    -- DEV-决策-010 OD-02：criterion_key 修订内唯一；跨修订稳定（只增不减、
    -- 不复用）由服务层在创建新修订时校验
    CONSTRAINT uq_wp_oc_revision_key UNIQUE (tenant_id, project_id, work_package_revision_id, criterion_key)
);

CREATE UNIQUE INDEX uq_wp_oc_id ON delivery.work_package_outcome_criterion (tenant_id, project_id, id);

-- ─────────────────────────────────────────────── realizes（§4.5）

CREATE TABLE delivery.work_package_requirement (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    requirement_id uuid NOT NULL,
    requirement_revision_id uuid NOT NULL,
    relation_type text DEFAULT 'realizes'::text NOT NULL,
    valid_from timestamptz DEFAULT now() NOT NULL,
    valid_to timestamptz,
    recorded_by uuid,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_requirement_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpr_relation_type CHECK (relation_type = 'realizes'::text),
    CONSTRAINT fk_wpr_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpr_requirement
        FOREIGN KEY (project_id, requirement_id)
        REFERENCES delivery.requirement (project_id, id) ON DELETE RESTRICT,
    -- 修订 FK 含其所属 Requirement 身份（DEV-计划-002 §4.5）
    CONSTRAINT fk_wpr_requirement_revision
        FOREIGN KEY (requirement_id, requirement_revision_id)
        REFERENCES delivery.requirement_revision (requirement_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpr_id UNIQUE (tenant_id, project_id, id)
    -- 同一 (工作包, 需求) 至多一条有效链接；重钉 = 关旧开新（§4.5，不改写历史）
);

-- 至多一条有效链接用部分唯一索引承载（PG 表级 UNIQUE 约束不支持 WHERE）
CREATE UNIQUE INDEX uq_wpr_active_link
    ON delivery.work_package_requirement (tenant_id, project_id, work_package_id, requirement_id)
    WHERE valid_to IS NULL;

CREATE INDEX idx_wpr_requirement_active
    ON delivery.work_package_requirement (tenant_id, project_id, requirement_id)
    WHERE valid_to IS NULL;

-- ─────────────────────────────────────────────── 分解 DAG（§4.6）

CREATE TABLE delivery.work_package_decomposition (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    parent_work_package_id uuid NOT NULL,
    child_work_package_id uuid NOT NULL,
    valid_from timestamptz DEFAULT now() NOT NULL,
    valid_to timestamptz,
    recorded_by uuid,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_decomposition_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpd_no_self_edge CHECK (parent_work_package_id <> child_work_package_id),
    CONSTRAINT fk_wpd_parent
        FOREIGN KEY (tenant_id, project_id, parent_work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpd_child
        FOREIGN KEY (tenant_id, project_id, child_work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpd_id UNIQUE (tenant_id, project_id, id)
);

-- ─────────────────────────────────────────────── contributes_to（§4.7）

CREATE TABLE delivery.work_package_milestone (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    milestone_id uuid NOT NULL,
    contribution_ref jsonb,
    valid_from timestamptz DEFAULT now() NOT NULL,
    valid_to timestamptz,
    recorded_by uuid,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_milestone_pkey PRIMARY KEY (id),
    CONSTRAINT fk_wpm_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpm_milestone
        FOREIGN KEY (project_id, milestone_id)
        REFERENCES delivery.milestone (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpm_id UNIQUE (tenant_id, project_id, id)
);

-- ─────────────────────────────────────────────── 主归属（§4.8）

CREATE TABLE delivery.work_package_task (
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    task_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    assigned_by uuid,
    assigned_at timestamptz DEFAULT now() NOT NULL,
    reason text,
    CONSTRAINT work_package_task_pkey PRIMARY KEY (tenant_id, project_id, task_id),
    CONSTRAINT fk_wpt_task
        FOREIGN KEY (project_id, task_id)
        REFERENCES delivery.task (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpt_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT
);

CREATE INDEX idx_wpt_package_tasks
    ON delivery.work_package_task (tenant_id, project_id, work_package_id);

-- ─────────────────────────────────────────────── 责任（§4.9，类型化两表）

CREATE TABLE delivery.requirement_responsibility (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    requirement_id uuid NOT NULL,
    principal_id uuid NOT NULL,
    role text NOT NULL,
    valid_from timestamptz DEFAULT now() NOT NULL,
    valid_to timestamptz,
    assigned_by uuid,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT requirement_responsibility_pkey PRIMARY KEY (id),
    CONSTRAINT chk_rr_role CHECK (
        role = ANY (ARRAY['accountable_owner'::text, 'contributor'::text, 'domain_reviewer'::text])),
    CONSTRAINT fk_rr_requirement
        FOREIGN KEY (project_id, requirement_id)
        REFERENCES delivery.requirement (project_id, id) ON DELETE RESTRICT,
    -- 全局主体引用走既有 core.principal(id)（§3.1）；角色资格由写服务校验
    CONSTRAINT fk_rr_principal FOREIGN KEY (principal_id) REFERENCES core.principal (id) ON DELETE RESTRICT,
    CONSTRAINT uq_rr_id UNIQUE (tenant_id, project_id, id)
    -- 至多一个当前 accountable_owner（§4.9；恰好一个的延迟校验在写服务）
);

CREATE TABLE delivery.work_package_responsibility (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    work_package_id uuid NOT NULL,
    principal_id uuid NOT NULL,
    role text NOT NULL,
    valid_from timestamptz DEFAULT now() NOT NULL,
    valid_to timestamptz,
    assigned_by uuid,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT work_package_responsibility_pkey PRIMARY KEY (id),
    CONSTRAINT chk_wpresp_role CHECK (
        role = ANY (ARRAY['accountable_owner'::text, 'contributor'::text, 'domain_reviewer'::text])),
    CONSTRAINT fk_wpresp_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_wpresp_principal FOREIGN KEY (principal_id) REFERENCES core.principal (id) ON DELETE RESTRICT,
    CONSTRAINT uq_wpresp_id UNIQUE (tenant_id, project_id, id)
);

CREATE INDEX idx_wpresp_package_active
    ON delivery.work_package_responsibility (tenant_id, project_id, work_package_id)
    WHERE valid_to IS NULL;

CREATE UNIQUE INDEX uq_wpd_active_edge
    ON delivery.work_package_decomposition (tenant_id, project_id, parent_work_package_id, child_work_package_id)
    WHERE valid_to IS NULL;

CREATE UNIQUE INDEX uq_rr_current_accountable
    ON delivery.requirement_responsibility (tenant_id, project_id, requirement_id)
    WHERE role = 'accountable_owner'::text AND valid_to IS NULL;

CREATE UNIQUE INDEX uq_wpresp_current_accountable
    ON delivery.work_package_responsibility (tenant_id, project_id, work_package_id)
    WHERE role = 'accountable_owner'::text AND valid_to IS NULL;
