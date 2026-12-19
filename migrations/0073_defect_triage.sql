-- 0073_defect_triage.sql
-- DEV-TASK-077 增量 1：073 候选稿 §4.2 类型化缺陷引用 + §5.3 分流判定记录
-- （blob 4921fc23；DEV-决策-011 OD-01 载体=既有 Issue / OD-03 任务书缺陷单列 /
-- OD-05 关闭须路由目的地交付并有对照证据 / §13.2 第 1 条字段集；直建目标形态）。
-- 引用不复制内容：判据编号 + 编号所在确切修订（+ 交付方 Task）；判定记录
-- 追加不改写（P5），关闭依据按 OD-05 回填。

-- ───────────────────────── 缺陷引用（073 §4.2：载体默认 Issue）

-- 复合 FK 目标键（同 0071 里程碑做法：0052 时代的表只有 id 主键）
ALTER TABLE delivery.issue
    ADD CONSTRAINT uq_issue_tenant_project_id UNIQUE (tenant_id, project_id, id);

CREATE TABLE delivery.defect_ref (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    issue_id uuid NOT NULL,
    -- ref_kind：引用的判据层级（编号语义随 kind 定：ac/rule/example 的
    -- item_key = 071 content.items 的 id；outcome_criterion 的 item_key =
    -- WP 结果标准 criterion_key；task_criterion 的 item_key = 判据 id）
    ref_kind text NOT NULL,
    item_key text NOT NULL,
    -- 编号所在确切修订（ac/rule/example 必填；outcome_criterion 用 WP 修订）
    requirement_id uuid,
    requirement_revision_id uuid,
    work_package_id uuid,
    work_package_revision_id uuid,
    -- 交付方 Task 及其任务书版本（引用交付方；可空＝尚未定位交付方）
    task_id uuid,
    task_criterion_id uuid,
    recorded_by uuid NOT NULL,
    change_reason text,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT defect_ref_pkey PRIMARY KEY (id),
    CONSTRAINT ck_defect_ref_kind CHECK (
        ref_kind = ANY (ARRAY['ac'::text, 'rule'::text, 'example'::text,
                              'outcome_criterion'::text, 'task_criterion'::text])),
    CONSTRAINT fk_defect_ref_issue
        FOREIGN KEY (tenant_id, project_id, issue_id)
        REFERENCES delivery.issue (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_requirement
        FOREIGN KEY (project_id, requirement_id)
        REFERENCES delivery.requirement (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_requirement_revision
        FOREIGN KEY (requirement_id, requirement_revision_id)
        REFERENCES delivery.requirement_revision (requirement_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_work_package
        FOREIGN KEY (tenant_id, project_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_work_package_revision
        FOREIGN KEY (tenant_id, project_id, work_package_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, project_id, work_package_id, id)
        ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_task
        FOREIGN KEY (project_id, task_id)
        REFERENCES delivery.task (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_ref_task_criterion
        FOREIGN KEY (project_id, task_criterion_id)
        REFERENCES delivery.task_acceptance_criterion (project_id, id) ON DELETE RESTRICT,
    CONSTRAINT ck_defect_ref_ac_revision CHECK (
        ref_kind NOT IN ('ac', 'rule', 'example') OR
        (requirement_id IS NOT NULL AND requirement_revision_id IS NOT NULL)),
    CONSTRAINT ck_defect_ref_oc_revision CHECK (
        ref_kind <> 'outcome_criterion' OR
        (work_package_id IS NOT NULL AND work_package_revision_id IS NOT NULL)),
    CONSTRAINT ck_defect_ref_tc_target CHECK (
        ref_kind <> 'task_criterion' OR task_criterion_id IS NOT NULL),
    CONSTRAINT uq_defect_ref_id UNIQUE (tenant_id, project_id, id),
    -- 同一载体对同一修订同一编号只登记一次（NULL 不视为互异：
    -- 同键重复登记必须被拦，PG15+ 语义）
    CONSTRAINT uq_defect_ref_target UNIQUE NULLS NOT DISTINCT (tenant_id, project_id, issue_id,
                                            ref_kind, item_key,
                                            requirement_revision_id,
                                            work_package_revision_id,
                                            task_criterion_id)
);

CREATE INDEX idx_defect_ref_issue
    ON delivery.defect_ref (tenant_id, project_id, issue_id);

-- ───────────────────────── 分流判定记录（073 §5.3；追加不改写 P5）

CREATE TABLE delivery.defect_triage (
    id uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id uuid NOT NULL,
    project_id uuid NOT NULL,
    issue_id uuid NOT NULL,
    -- 判定所针对的引用（无引用缺陷时为 NULL，见 unref_kind）
    defect_ref_id uuid,
    -- 无引用缺陷的显式标记（073 §4.2：非缺陷关闭 or 走 Phase F/规划路径）
    unref_kind text,
    -- verdict：spec_gap | spec_defect | task_book_defect |
    --          implementation_deviation | non_defect（073 §5.2 判定表）
    verdict text NOT NULL,
    -- 三次对照出处（编号+修订+原文摘录；P6：判定没有对照依据不得作出；
    -- 不适用层填“不适用”+原因，如规格缺口的 C2）
    c1_source text NOT NULL,
    c1_quote text,
    c2_source text NOT NULL,
    c2_quote text,
    c3_source text NOT NULL,
    c3_quote text,
    route text NOT NULL,
    routed_by uuid NOT NULL,
    routed_at timestamptz DEFAULT now() NOT NULL,
    -- OD-05：路由目的地的工作交付并有对照证据后回填（一次；不改写判定）
    closed_at timestamptz,
    closure_evidence text,
    recorded_by uuid NOT NULL,
    created_at timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT defect_triage_pkey PRIMARY KEY (id),
    CONSTRAINT ck_defect_triage_verdict CHECK (
        verdict = ANY (ARRAY['spec_gap'::text, 'spec_defect'::text,
                             'task_book_defect'::text,
                             'implementation_deviation'::text, 'non_defect'::text])),
    CONSTRAINT ck_defect_triage_unref CHECK (
        unref_kind = ANY (ARRAY['non_defect'::text, 'unreferenced'::text])),
    CONSTRAINT ck_defect_triage_ref_or_unref CHECK (
        (defect_ref_id IS NULL) <> (unref_kind IS NULL)),
    CONSTRAINT fk_defect_triage_issue
        FOREIGN KEY (tenant_id, project_id, issue_id)
        REFERENCES delivery.issue (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT fk_defect_triage_ref
        FOREIGN KEY (tenant_id, project_id, defect_ref_id)
        REFERENCES delivery.defect_ref (tenant_id, project_id, id) ON DELETE RESTRICT,
    CONSTRAINT uq_defect_triage_id UNIQUE (tenant_id, project_id, id)
);

CREATE INDEX idx_defect_triage_issue
    ON delivery.defect_triage (tenant_id, project_id, issue_id);
