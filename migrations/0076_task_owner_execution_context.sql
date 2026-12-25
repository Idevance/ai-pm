-- 0076_task_owner_execution_context.sql
-- DEV-TASK-140 T-01：Task 业务 Owner（XOR）与可空 Project 执行上下文。
--
-- 权威基线：Product-owned WorkPackage V0.15 Alpha（dev-ai-om blob d4489ad0…，
-- Owner Accepted WITH CONDITIONS）+ DEV-TASK-140 Alpha 实现规划 V0.1 §5.1
-- （dev-ai-om blob 7b9d0067…，提交 773680e1）。
--
-- 领域规则（V0.15 §2.1，冻结）：
--   - 每个 Task 恰好一个业务 Owner：owner_project_id / owner_product_id 二选一；
--   - Owner 不是 User/Assignee；assignee_id 语义不变；
--   - project_id 保留为可空 Project 执行上下文；Project-owned Task 恒有
--     project_id = owner_project_id（ck_task_project_owned_context）；
--   - Product-owned Task 可无执行上下文创建/编辑（unbound），绑定不改变 Owner。
--
-- 空表前提（Alpha 数据策略）：本迁移以「无 Product-owned 存量行」为前提设计；
-- 已应用迁移一律不改写（0001–0075 原样），schema 演化全部落在本文件及后继迁移。
-- 非空库直接应用需 Owner 批准的 reset/cutover 顺序（见
-- infrastructure/alpha-single-node/cutover-dev-task-140/）。
--
-- 工程决策（实现规划 §5.1 内的授权裁量）：
--   - 不新增 uq_task_tenant_owner_project / uq_task_tenant_owner_product 锚：
--     Alpha 无跨域 FK 以 Owner 列为目标（work_package_task 走 (tenant_id, task_id)
--     → uq_task_tenant_id 既有锚），避免无消费者约束（规划中为可选项）。
--   - Product-owned code 段 = PT-（per tenant+owner_product 连续号），与项目段
--     PM- 并存互斥（owner 维度唯一索引），绑定执行 Project 不改号。
--   - governance.audit_log.project_id 放宽可空：unbound 任务事件以 NULL project
--     + 显式 tenant 落审计（append_audit_product 变体，应用层配套）。
--   - delivery.task_acceptance_criterion.project_id 放宽可空：unbound 任务的
--     验收口径可创建/编辑（V0.15 §2.1 "created, edited"）；FK 对 NULL 不约束。

-- ─────────────────────────── core.product tenant 锚（Owner 复合 FK 目标）
-- 既有迁移已建 uq_product_tenant_id UNIQUE (tenant_id, id)（实测核验），
-- 此处无需重复创建。

-- ─────────────────────────── delivery.task Owner 列与不变量

ALTER TABLE delivery.task ADD COLUMN owner_project_id uuid;
ALTER TABLE delivery.task ADD COLUMN owner_product_id uuid;

ALTER TABLE delivery.task
    ADD CONSTRAINT fk_task_owner_project
        FOREIGN KEY (tenant_id, owner_project_id)
        REFERENCES core.project (tenant_id, id) ON DELETE RESTRICT;
ALTER TABLE delivery.task
    ADD CONSTRAINT fk_task_owner_product
        FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id) ON DELETE RESTRICT;

ALTER TABLE delivery.task
    ADD CONSTRAINT ck_task_owner_xor
        CHECK ((owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL));
ALTER TABLE delivery.task
    ADD CONSTRAINT ck_task_project_owned_context
        CHECK (owner_project_id IS NULL OR project_id = owner_project_id);

ALTER TABLE delivery.task ALTER COLUMN project_id DROP NOT NULL;

-- 回填：本迁移可安全应用于纯 Project-owned 库（所有行补 owner_project_id）。
UPDATE delivery.task
   SET owner_project_id = project_id
 WHERE owner_project_id IS NULL
   AND project_id IS NOT NULL;

-- ─────────────────────────── code 命名空间（PM/P 项目段 + PT 产品段）

ALTER TABLE delivery.task DROP CONSTRAINT ck_task_code_format;
ALTER TABLE delivery.task
    ADD CONSTRAINT ck_task_code_format
        CHECK (code ~ '^(PM|P|PT)-[A-Z0-9]{3,32}$');

-- Product-owned 任务（含绑定后）code 唯一性走 Owner 维度；
-- Project-owned 沿用 0050 uq_task_code_project (project_id, lower(code))。
CREATE UNIQUE INDEX uq_task_code_product
    ON delivery.task (tenant_id, owner_product_id, lower(code))
    WHERE owner_product_id IS NOT NULL;

-- 发号触发器：Product-owned 一律 PT 段（owner 维度连续号），Project-owned
-- 维持 0050 语义（PM 连续号 / P- 短码兜底）。
CREATE OR REPLACE FUNCTION delivery.fill_task_code() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    IF NEW.code IS NOT NULL THEN
        RETURN NEW;
    END IF;
    IF NEW.owner_product_id IS NOT NULL THEN
        BEGIN
            NEW.code := 'PT-' || lpad((
                SELECT COALESCE(MAX(NULLIF(regexp_replace(code, '\D', '', 'g'), '')::bigint), 0) + 1
                FROM delivery.task
                WHERE tenant_id = NEW.tenant_id AND owner_product_id = NEW.owner_product_id
                  AND code ~ '^PT-[0-9]+$')::text, 3, '0');
        EXCEPTION WHEN unique_violation THEN
            NEW.code := 'PT-' || upper(substring(NEW.id::text from 1 for 8));
        END;
        RETURN NEW;
    END IF;
    BEGIN
        -- 项目内连续号：同事务先插的行对本事务可见，批量分解一次建 N 条自然连号。
        NEW.code := 'PM-' || lpad((
            SELECT COALESCE(MAX(NULLIF(regexp_replace(code, '\D', '', 'g'), '')::bigint), 0) + 1
            FROM delivery.task
            WHERE tenant_id = NEW.tenant_id AND project_id = NEW.project_id
              AND code ~ '^PM-[0-9]+$')::text, 3, '0');
    EXCEPTION WHEN unique_violation THEN
        -- 同项目并发创建撞号（罕见）：回退 id 短码，不阻塞创建。
        NEW.code := 'P-' || upper(substring(NEW.id::text from 1 for 8));
    END;
    RETURN NEW;
END;
$$;

-- ─────────────────────────── Task Revision tenant 锚（exact-Revision 复合 FK 目标）

ALTER TABLE delivery.task_revision
    ADD CONSTRAINT uq_task_revision_tenant_task UNIQUE (tenant_id, task_id, id);

-- unbound Product-owned Task 的 Revision 快照行无执行上下文：project_id 可空
-- （tenant FK 既有；快照与指针同事务，创建即冻结 revision_no=1）。
ALTER TABLE delivery.task_revision ALTER COLUMN project_id DROP NOT NULL;

-- ─────────────────────────── unbound 任务事件的可空投影面

-- 审计：unbound 任务（Product-owned 无执行上下文）的事件行 project_id 为 NULL，
-- tenant_id 由应用层显式写入。
ALTER TABLE governance.audit_log ALTER COLUMN project_id DROP NOT NULL;

-- 验收口径：unbound 任务的验收口径行 project_id 为 NULL（tenant 从 Task 取）。
ALTER TABLE delivery.task_acceptance_criterion ALTER COLUMN project_id DROP NOT NULL;
