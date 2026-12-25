-- 0081_acceptance_revision_evidence_projection.sql
-- DEV-TASK-140 T-03：exact-Revision Product Acceptance + beneficiary provenance
-- + Evidence 最小来源契约 + Product 文档投影扩展。
--
-- 权威基线：V0.15 §4（O-01 Option A：验收绑定精确 Task Revision；Task 根先行锁；
-- current-Revision 门；accepted_by 由认证主体派生）+ §2.4（task_product 为显式
-- beneficiary，provenance 随 unbound 可空）+ §6（Evidence 最小契约）+ §7（Product
-- 文档稳定身份，最小适配器扩展）+ 实现规划 V0.1 §5.4–§5.7。
--
-- 空表前提同 0076/0077。

-- ─────────────────────────── 1. delivery.task_product_acceptance

-- unbound Product-owned Task 的验收 provenance：project_id 可空（tenant FK 已有）
ALTER TABLE delivery.task_product_acceptance
    ALTER COLUMN project_id DROP NOT NULL;

-- 每条正式验收必须绑定本租户、本 Task 的确切 Revision（V0.15 §4 DB 级执法）
ALTER TABLE delivery.task_product_acceptance
    ALTER COLUMN task_revision_id SET NOT NULL;
ALTER TABLE delivery.task_product_acceptance
    ADD CONSTRAINT fk_task_product_acceptance_revision
        FOREIGN KEY (tenant_id, task_id, task_revision_id)
        REFERENCES delivery.task_revision (tenant_id, task_id, id)
        ON DELETE RESTRICT;

-- accepted_by 必须是真实主体（人类 Product Member 由应用层强制；DB 层锚主体存在）
ALTER TABLE delivery.task_product_acceptance
    ALTER COLUMN accepted_by SET NOT NULL;
ALTER TABLE delivery.task_product_acceptance
    ADD CONSTRAINT fk_task_product_acceptance_accepted_by
        FOREIGN KEY (accepted_by) REFERENCES core.principal (id);

-- 每 Revision 每 Product 一票（追加式跨 Revision 历史语义不变）
ALTER TABLE delivery.task_product_acceptance
    ADD CONSTRAINT uq_tpa_revision_product
        UNIQUE (tenant_id, task_id, product_id, task_revision_id);

-- ─────────────────────────── 2. delivery.task_product（beneficiary 独立语义）

-- unbound Task 登记 beneficiary：provenance 为 NULL（owner Product 不自动建行，
-- 由应用层保证；此处仅放宽 provenance）
ALTER TABLE delivery.task_product
    ALTER COLUMN project_id DROP NOT NULL;

-- ─────────────────────────── 3. Evidence 最小来源契约（V0.15 §6）

-- 来源 Project：NULL = 非执行域来源；FK 保 tenant 配对。
ALTER TABLE delivery.work_package_evidence
    ADD COLUMN source_project_id uuid;
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT fk_wpe_source_project
        FOREIGN KEY (tenant_id, source_project_id)
        REFERENCES core.project (tenant_id, id) ON DELETE RESTRICT;

-- authority_status 值域收紧（现网唯一在用值 published；revoked/unavailable 为
-- V0.15 §6 的显式不可用/撤回行为；登记/评估两端由应用层消费）。
ALTER TABLE delivery.work_package_evidence
    ADD CONSTRAINT ck_wpe_authority_status
        CHECK (authority_status = ANY (ARRAY['published'::text, 'revoked'::text,
                                             'unavailable'::text]));

-- ─────────────────────────── 4. Product 文档投影（ai.project_document）

ALTER TABLE ai.project_document ADD COLUMN owner_product_id uuid;
ALTER TABLE ai.project_document
    ADD CONSTRAINT fk_project_document_owner_product
        FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE ai.project_document
    ALTER COLUMN project_id DROP NOT NULL;
-- scope 互斥：work-package 文档归 Product；其余文档类型维持 Project 语义。
ALTER TABLE ai.project_document
    ADD CONSTRAINT ck_project_document_scope CHECK ((
        (doc_type = 'work-package'::text) =
        (owner_product_id IS NOT NULL)));

-- 幂等账本命令白名单：Product-scope WP 投影绑定（0069 同法扩展）
ALTER TABLE ai.knowledge_write_operation
    DROP CONSTRAINT knowledge_write_operation_command_check;
ALTER TABLE ai.knowledge_write_operation
    ADD CONSTRAINT knowledge_write_operation_command_check CHECK ((
        command = ANY (ARRAY['create_document'::text, 'submit_proposal'::text,
                             'confirm_redline'::text, 'veto_revision'::text,
                             'bind_requirement_projection'::text,
                             'bind_work_package_projection'::text,
                             'bind_product_work_package_projection'::text])));

ALTER TABLE ai.knowledge_write_operation ADD COLUMN owner_product_id uuid;
ALTER TABLE ai.knowledge_write_operation
    ADD CONSTRAINT fk_kwo_owner_product
        FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE ai.knowledge_write_operation
    ALTER COLUMN project_id DROP NOT NULL;
ALTER TABLE ai.knowledge_write_operation
    ADD CONSTRAINT ck_kwo_scope_xor
        CHECK ((project_id IS NOT NULL) <> (owner_product_id IS NOT NULL));
