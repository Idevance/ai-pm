-- 0080_work_package_product_anchors.sql
-- DEV-TASK-140 T-02：WorkPackage 聚合族 Product 锚转换。
--
-- 权威基线：V0.15 §2.3（WP belongs to exactly one Product；跨 Project 组织 Task；
-- Requirement/Milestone/Run 不转 Product）+ 实现规划 V0.1 §5.2 处置矩阵。
--
-- 处置原则：
--   - WP 根与 WP 域内子表：project_id 列删除，project 复合 FK/唯一锚全部换为
--     tenant-safe 锚（根已有 uq_work_package_tenant_id (tenant_id, id)）；
--   - 跨域引用表（work_package_requirement / work_package_milestone /
--     wp_criterion_upstream_ref / task_criterion_delivery_ref / defect_ref）：
--     对端（Requirement/Milestone/Task/Issue）保持 Project 域不动，行内
--     project_id 语义收窄为「对端对象的 Project 来源」，WP 侧引用改 tenant-safe；
--   - work_package_task：PK 改 (tenant_id, task_id)——DB 层直接承载
--     「每 Task 至多一个（Primary）WorkPackage」全局不变式；membership 不转移
--     Owner、不改执行上下文、不授予权限（V0.15 §2.3/§3）；
--   - 0071 Milestone acceptance 族零改动。
--
-- 结构（PostgreSQL 约束依赖顺序）：三段式——
--   §A 卸载全部旧复合 FK（它们依赖将被替换的 project 锚）；
--   §B 卸载旧锚/旧索引/旧列约束；
--   §C 建新锚/新唯一/新索引 → 挂新 FK → 删 project_id 列 → 根收尾。
--
-- 空表前提同 0076；全部为 DDL 交换，无数据重写。

-- ═══════════════════════════ §A 卸载旧复合 FK ═══════════════════════════

ALTER TABLE delivery.work_package DROP CONSTRAINT fk_work_package_current_revision;
ALTER TABLE delivery.work_package DROP CONSTRAINT fk_work_package_current_evaluation;
ALTER TABLE delivery.work_package DROP CONSTRAINT fk_work_package_project;

ALTER TABLE delivery.work_package_revision DROP CONSTRAINT fk_wp_revision_package;

ALTER TABLE delivery.work_package_outcome_criterion
    DROP CONSTRAINT fk_wp_oc_package;
ALTER TABLE delivery.work_package_outcome_criterion DROP CONSTRAINT fk_wp_oc_revision;

ALTER TABLE delivery.work_package_requirement DROP CONSTRAINT fk_wpr_package;
ALTER TABLE delivery.work_package_milestone DROP CONSTRAINT fk_wpm_package;
ALTER TABLE delivery.work_package_decomposition DROP CONSTRAINT fk_wpd_parent;
ALTER TABLE delivery.work_package_decomposition DROP CONSTRAINT fk_wpd_child;
ALTER TABLE delivery.work_package_responsibility DROP CONSTRAINT fk_wpresp_package;

ALTER TABLE delivery.work_package_task DROP CONSTRAINT fk_wpt_task;
ALTER TABLE delivery.work_package_task DROP CONSTRAINT fk_wpt_package;

ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT fk_wpe_package;
ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT fk_wpe_revision;
ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT fk_wpe_criterion;
ALTER TABLE delivery.work_package_evidence_invalidation DROP CONSTRAINT fk_wpei_evidence;

ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT fk_wpoe_package;
ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT fk_wpoe_revision;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    DROP CONSTRAINT fk_woec_evaluation;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    DROP CONSTRAINT fk_woec_criterion;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    DROP CONSTRAINT fk_woee_evaluation;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    DROP CONSTRAINT fk_woee_criterion_result;

ALTER TABLE delivery.wp_criterion_upstream_ref DROP CONSTRAINT fk_wpup_criterion;
ALTER TABLE delivery.wp_criterion_decomposition_ref DROP CONSTRAINT fk_wpcd_child_criterion;
ALTER TABLE delivery.wp_criterion_decomposition_ref DROP CONSTRAINT fk_wpcd_parent_criterion;
ALTER TABLE delivery.task_criterion_delivery_ref DROP CONSTRAINT fk_tcdr_criterion;
ALTER TABLE delivery.defect_ref DROP CONSTRAINT fk_defect_ref_work_package;
ALTER TABLE delivery.defect_ref DROP CONSTRAINT fk_defect_ref_work_package_revision;

-- ═══════════════════════════ §B 卸载旧锚/旧索引 ═══════════════════════════

-- 根
ALTER TABLE delivery.work_package DROP CONSTRAINT uq_work_package_project_id;
ALTER TABLE delivery.work_package DROP CONSTRAINT uq_work_package_project_code;
ALTER TABLE delivery.work_package DROP CONSTRAINT uq_work_package_evaluation_target;
DROP INDEX IF EXISTS delivery.idx_work_package_project_status_updated;

-- 修订
ALTER TABLE delivery.work_package_revision DROP CONSTRAINT uq_wp_revision_tenant_id;
ALTER TABLE delivery.work_package_revision DROP CONSTRAINT uq_wp_revision_current_target;
ALTER TABLE delivery.work_package_revision DROP CONSTRAINT uq_wp_revision_project_id_id;

-- 结果标准（uq_wp_oc_id 为唯一索引形态）
ALTER TABLE delivery.work_package_outcome_criterion DROP CONSTRAINT uq_wp_oc_revision_key;
ALTER TABLE delivery.work_package_outcome_criterion DROP CONSTRAINT uq_wp_oc_evidence_target;
DROP INDEX IF EXISTS delivery.uq_wp_oc_id;

-- 跨域引用
ALTER TABLE delivery.work_package_requirement DROP CONSTRAINT uq_wpr_id;
DROP INDEX IF EXISTS delivery.uq_wpr_active_link;
ALTER TABLE delivery.work_package_milestone DROP CONSTRAINT uq_wpm_id;
ALTER TABLE delivery.work_package_decomposition DROP CONSTRAINT uq_wpd_id;
DROP INDEX IF EXISTS delivery.uq_wpd_active_edge;
ALTER TABLE delivery.work_package_responsibility DROP CONSTRAINT uq_wpresp_id;
DROP INDEX IF EXISTS delivery.idx_wpresp_package_active;
DROP INDEX IF EXISTS delivery.uq_wpresp_current_accountable;

-- membership
ALTER TABLE delivery.work_package_task DROP CONSTRAINT work_package_task_pkey;
DROP INDEX IF EXISTS delivery.idx_wpt_package_tasks;

-- 证据族
ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT uq_wpe_source;
ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT uq_wpe_id;
ALTER TABLE delivery.work_package_evidence DROP CONSTRAINT uq_wpe_invalidation_target;
ALTER TABLE delivery.work_package_evidence_invalidation DROP CONSTRAINT uq_wpei_id;
ALTER TABLE delivery.work_package_evidence_invalidation DROP CONSTRAINT uq_wpei_source_event;
ALTER TABLE delivery.work_package_evidence_invalidation DROP CONSTRAINT uq_wpei_operation;

-- 评估族
ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT uq_wpoe_no;
ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT uq_wpoe_operation;
ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT uq_wpoe_id;
ALTER TABLE delivery.work_package_outcome_evaluation DROP CONSTRAINT uq_wpoe_tenant_project_id;
ALTER TABLE delivery.work_package_outcome_evaluation
    DROP CONSTRAINT uq_wpoe_aggregate_pointer_target;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    DROP CONSTRAINT uq_woec_unique_result;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion DROP CONSTRAINT uq_woec_id;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    DROP CONSTRAINT uq_woec_evaluation_target;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence DROP CONSTRAINT uq_woee_mapping;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence DROP CONSTRAINT uq_woee_id;

-- 追溯
ALTER TABLE delivery.wp_criterion_upstream_ref DROP CONSTRAINT uq_wpup_id;
ALTER TABLE delivery.wp_criterion_upstream_ref DROP CONSTRAINT uq_wpup_target;
ALTER TABLE delivery.wp_criterion_decomposition_ref DROP CONSTRAINT uq_wpcd_id;
ALTER TABLE delivery.wp_criterion_decomposition_ref DROP CONSTRAINT uq_wpcd_pair;
ALTER TABLE delivery.task_criterion_delivery_ref DROP CONSTRAINT uq_tcdr_id;
ALTER TABLE delivery.task_criterion_delivery_ref DROP CONSTRAINT uq_tcdr_pair;
DROP INDEX IF EXISTS delivery.idx_tcdr_criterion;

-- ═══════════════════════════ §C 新锚/新 FK/列删除 ═══════════════════════════

-- C-1 聚合根：product 归属与 code 唯一
ALTER TABLE delivery.work_package ADD COLUMN product_id uuid NOT NULL;
ALTER TABLE delivery.work_package
    ADD CONSTRAINT uq_work_package_product_code UNIQUE (tenant_id, product_id, code);

-- C-2 修订新锚
ALTER TABLE delivery.work_package_revision
    ADD CONSTRAINT uq_wp_revision_no UNIQUE (tenant_id, work_package_id, revision_no);
ALTER TABLE delivery.work_package_revision
    ADD CONSTRAINT uq_wp_revision_package_id UNIQUE (tenant_id, work_package_id, id);

-- C-3 结果标准新锚（uq_wp_oc_id 兼作跨域指向 FK 目标；evidence_target 兼作证据 FK 目标）
ALTER TABLE delivery.work_package_outcome_criterion
    ADD CONSTRAINT uq_wp_oc_revision_key
        UNIQUE (tenant_id, work_package_revision_id, criterion_key);
CREATE UNIQUE INDEX uq_wp_oc_id
    ON delivery.work_package_outcome_criterion (tenant_id, id);
ALTER TABLE delivery.work_package_outcome_criterion
    ADD CONSTRAINT uq_wp_oc_evidence_target UNIQUE (tenant_id, work_package_revision_id, id);

-- C-4 评估族锚（aggregate_pointer_target 兼作根 current_evaluation FK 目标）
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_no UNIQUE (tenant_id, work_package_id, evaluation_no);
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_operation UNIQUE (tenant_id, operation_id);
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT uq_wpoe_aggregate_pointer_target UNIQUE (tenant_id, work_package_id, id);
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT uq_woec_unique_result UNIQUE (tenant_id, evaluation_id, outcome_criterion_id);
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT uq_woec_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT uq_woec_evaluation_target UNIQUE (tenant_id, evaluation_id, id);
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    ADD CONSTRAINT uq_woee_mapping
        UNIQUE (tenant_id, evaluation_id, evaluation_criterion_id, evidence_id, disposition);
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    ADD CONSTRAINT uq_woee_id UNIQUE (tenant_id, id);

-- C-5 跨域引用新锚/新唯一
ALTER TABLE delivery.work_package_requirement
    ADD CONSTRAINT uq_wpr_id UNIQUE (tenant_id, id);
CREATE UNIQUE INDEX uq_wpr_active_link
    ON delivery.work_package_requirement (tenant_id, work_package_id, requirement_id)
    WHERE valid_to IS NULL;
ALTER TABLE delivery.work_package_milestone
    ADD CONSTRAINT uq_wpm_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.work_package_decomposition
    ADD CONSTRAINT uq_wpd_id UNIQUE (tenant_id, id);
CREATE UNIQUE INDEX uq_wpd_active_edge
    ON delivery.work_package_decomposition (tenant_id, parent_work_package_id, child_work_package_id)
    WHERE valid_to IS NULL;
ALTER TABLE delivery.work_package_responsibility
    ADD CONSTRAINT uq_wpresp_id UNIQUE (tenant_id, id);
CREATE INDEX idx_wpresp_package_active
    ON delivery.work_package_responsibility (tenant_id, work_package_id)
    WHERE valid_to IS NULL;
CREATE UNIQUE INDEX uq_wpresp_current_accountable
    ON delivery.work_package_responsibility (tenant_id, work_package_id)
    WHERE role = 'accountable_owner'::text AND valid_to IS NULL;

-- C-6 membership：全局「每 Task 至多一个（Primary）WorkPackage」
ALTER TABLE delivery.work_package_task
    ADD CONSTRAINT work_package_task_pkey PRIMARY KEY (tenant_id, task_id);
CREATE INDEX idx_wpt_package_tasks
    ON delivery.work_package_task (tenant_id, work_package_id);

-- C-7 证据族新锚
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT uq_wpe_source UNIQUE (tenant_id, outcome_criterion_id, evidence_domain,
                                          evidence_type, evidence_id, evidence_revision_id);
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT uq_wpe_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT uq_wpe_invalidation_target
        UNIQUE (tenant_id, work_package_revision_id, outcome_criterion_id, id);
ALTER TABLE delivery.work_package_evidence_invalidation
    ADD CONSTRAINT uq_wpei_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.work_package_evidence_invalidation
    ADD CONSTRAINT uq_wpei_source_event
        UNIQUE (tenant_id, evidence_id, source_domain, source_event_key);
ALTER TABLE delivery.work_package_evidence_invalidation
    ADD CONSTRAINT uq_wpei_operation UNIQUE (tenant_id, operation_id);

-- C-8 追溯新锚/新唯一
ALTER TABLE delivery.wp_criterion_upstream_ref
    ADD CONSTRAINT uq_wpup_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.wp_criterion_upstream_ref
    ADD CONSTRAINT uq_wpup_target
        UNIQUE (tenant_id, outcome_criterion_id, requirement_revision_id, ac_item_key);
ALTER TABLE delivery.wp_criterion_decomposition_ref
    ADD CONSTRAINT uq_wpcd_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.wp_criterion_decomposition_ref
    ADD CONSTRAINT uq_wpcd_pair UNIQUE (tenant_id, child_criterion_id, parent_criterion_id);
ALTER TABLE delivery.task_criterion_delivery_ref
    ADD CONSTRAINT uq_tcdr_id UNIQUE (tenant_id, id);
ALTER TABLE delivery.task_criterion_delivery_ref
    ADD CONSTRAINT uq_tcdr_pair UNIQUE (tenant_id, task_criterion_id, outcome_criterion_id);
CREATE INDEX idx_tcdr_criterion
    ON delivery.task_criterion_delivery_ref (tenant_id, outcome_criterion_id);

-- C-9 挂新 FK（全部 tenant-safe 形态）
ALTER TABLE delivery.work_package
    ADD CONSTRAINT fk_work_package_product
        FOREIGN KEY (tenant_id, product_id)
        REFERENCES core.product (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package
    ADD CONSTRAINT fk_work_package_current_revision
        FOREIGN KEY (tenant_id, id, current_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;
ALTER TABLE delivery.work_package
    ADD CONSTRAINT uq_work_package_evaluation_target
        UNIQUE (tenant_id, id, current_outcome_evaluation_id);
ALTER TABLE delivery.work_package
    ADD CONSTRAINT fk_work_package_current_evaluation
        FOREIGN KEY (tenant_id, id, current_outcome_evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_revision
    ADD CONSTRAINT fk_wp_revision_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_outcome_criterion
    ADD CONSTRAINT fk_wp_oc_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_criterion
    ADD CONSTRAINT fk_wp_oc_revision
        FOREIGN KEY (tenant_id, work_package_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_requirement
    ADD CONSTRAINT fk_wpr_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_milestone
    ADD CONSTRAINT fk_wpm_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_decomposition
    ADD CONSTRAINT fk_wpd_parent
        FOREIGN KEY (tenant_id, parent_work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_decomposition
    ADD CONSTRAINT fk_wpd_child
        FOREIGN KEY (tenant_id, child_work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_responsibility
    ADD CONSTRAINT fk_wpresp_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_task
    ADD CONSTRAINT fk_wpt_task
        FOREIGN KEY (tenant_id, task_id)
        REFERENCES delivery.task (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_task
    ADD CONSTRAINT fk_wpt_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT fk_wpe_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT fk_wpe_revision
        FOREIGN KEY (tenant_id, work_package_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT fk_wpe_criterion
        FOREIGN KEY (tenant_id, work_package_revision_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, work_package_revision_id, id)
        ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_evidence_invalidation
    ADD CONSTRAINT fk_wpei_evidence
        FOREIGN KEY (tenant_id, work_package_revision_id, outcome_criterion_id, evidence_id)
        REFERENCES delivery.work_package_evidence (tenant_id, work_package_revision_id,
                                                   outcome_criterion_id, id) ON DELETE RESTRICT;

ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT fk_wpoe_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_evaluation
    ADD CONSTRAINT fk_wpoe_revision
        FOREIGN KEY (tenant_id, work_package_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT fk_woec_evaluation
        FOREIGN KEY (tenant_id, evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion
    ADD CONSTRAINT fk_woec_criterion
        FOREIGN KEY (tenant_id, work_package_revision_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, work_package_revision_id, id)
        ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    ADD CONSTRAINT fk_woee_evaluation
        FOREIGN KEY (tenant_id, evaluation_id)
        REFERENCES delivery.work_package_outcome_evaluation (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence
    ADD CONSTRAINT fk_woee_criterion_result
        FOREIGN KEY (tenant_id, evaluation_id, evaluation_criterion_id)
        REFERENCES delivery.work_package_outcome_evaluation_criterion (tenant_id, evaluation_id, id)
        ON DELETE RESTRICT;

ALTER TABLE delivery.wp_criterion_upstream_ref
    ADD CONSTRAINT fk_wpup_criterion
        FOREIGN KEY (tenant_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.wp_criterion_decomposition_ref
    ADD CONSTRAINT fk_wpcd_child_criterion
        FOREIGN KEY (tenant_id, child_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.wp_criterion_decomposition_ref
    ADD CONSTRAINT fk_wpcd_parent_criterion
        FOREIGN KEY (tenant_id, parent_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.task_criterion_delivery_ref
    ADD CONSTRAINT fk_tcdr_criterion
        FOREIGN KEY (tenant_id, outcome_criterion_id)
        REFERENCES delivery.work_package_outcome_criterion (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.defect_ref
    ADD CONSTRAINT fk_defect_ref_work_package
        FOREIGN KEY (tenant_id, work_package_id)
        REFERENCES delivery.work_package (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.defect_ref
    ADD CONSTRAINT fk_defect_ref_work_package_revision
        FOREIGN KEY (tenant_id, work_package_id, work_package_revision_id)
        REFERENCES delivery.work_package_revision (tenant_id, work_package_id, id)
        ON DELETE RESTRICT;

-- C-10 project_id 列退场（WP 域内表；跨域引用表保留 project_id = 对端 Project 来源）
ALTER TABLE delivery.work_package_revision DROP COLUMN project_id;
ALTER TABLE delivery.work_package_outcome_criterion DROP COLUMN project_id;
ALTER TABLE delivery.work_package_decomposition DROP COLUMN project_id;
ALTER TABLE delivery.work_package_responsibility DROP COLUMN project_id;
ALTER TABLE delivery.work_package_task DROP COLUMN project_id;
ALTER TABLE delivery.work_package_evidence DROP COLUMN project_id;
ALTER TABLE delivery.work_package_evidence_invalidation DROP COLUMN project_id;
ALTER TABLE delivery.work_package_outcome_evaluation DROP COLUMN project_id;
ALTER TABLE delivery.work_package_outcome_evaluation_criterion DROP COLUMN project_id;
ALTER TABLE delivery.work_package_outcome_evaluation_evidence DROP COLUMN project_id;
ALTER TABLE delivery.wp_criterion_decomposition_ref DROP COLUMN project_id;

-- C-11 聚合根收尾
ALTER TABLE delivery.work_package DROP COLUMN project_id;
CREATE INDEX idx_work_package_product_status_updated
    ON delivery.work_package (tenant_id, product_id, status, updated_at DESC);
