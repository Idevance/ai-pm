-- 0091_candidate_intake_receipt.sql
-- Goal-chat → AI-PM Candidate Intake 服务端受理链路（阶段 1）。
-- 协议：dev-ai-om protocol/IVP-AI-PM-CANDIDATE-INTAKE-001.md Draft 0.2.8
-- §20（进程内物理契约候选）、§21（DEV-TASK-103 源码核验）、§22（最小持久化模型）；
-- HCI-01 Goal-chat 1.0 Alpha 实现准备设计 V0.2 §6（G-6）。
--
-- 领域边界（协议 §20.1 / §22.1）：
-- - AI-PM 拥有单一 Handoff Receipt 聚合：一条持久化记录同时承载受理回执元数据
--   与被接受的不可变候选包快照；候选包与回执不可独立受理/演进/删除。
-- - Receipt 仅表示 durable accepted candidate package；不表示 CUT 已创建、
--   已确认、冻结、分发或 Task 已创建（§20.7）。
-- - Goal-chat 不直接写本表；受控 composition root（pm-api mark-submitted 适配层）
--   以可信上下文 + Goal-chat 已持久化的不可变 sender 快照调用
--   pm-application::candidate_intake（§20.2；无 public endpoint / service-JWT）。
--
-- 实现级绑定（本迁移落定；协议 §22 未冻结项的实现证据）：
-- - 表名 candidate_intake.handoff_receipt；schema candidate_intake 表示 AI-PM
--   Candidate Intake 权威（区别于 Goal-chat 领域 schema goal_chat）。
-- - 唯一性仲裁：UNIQUE (tenant_id, handoff_id)（§22.3）——并发首次提交的最终
--   保护；不同租户可复用同一 handoff_id，互不可读（租户复合 FK 隔离）。
-- - OwnerScope 沿用 0076 惯例：owner_project_id / owner_product_id XOR + 复合 FK
--   （core.project / core.product 同租户锚）；scope kind 与 id 精确且互斥。
-- - content_fingerprint = 服务端权威计算：SHA-256(RFC 8785 JCS canonical envelope)，
--   envelope 覆盖全部语义绑定 + 完整 package snapshot（§20.4）；32 字节 bytea。
-- - retention：Receipt 至少覆盖幂等恢复窗口，Alpha 不设自动删除/归档任务
--   （§22.5；保留期限的运营裁决留给后续 Owner 决策）。
-- - package_payload 上限：应用层 4 MiB（MAX_PACKAGE_BYTES）；jsonb 物理上限
--   远大于此，超限在受理前 Validation 拒绝。
--
-- goal_chat.handoff 受理态扩展：
-- - 新增 receipt_id 列 + accepted 状态：accepted = AI-PM durable acceptance 完成且
--   sender 引用已写入（submitted_at NOT NULL + receipt_id NOT NULL）。
-- - mark-submitted 触发 Candidate Intake；受理失败保持 prepared 可重试，
--   成功后落 accepted。prepared 与 accepted 由约束严格互斥，不保留旧
--   submitted 兼容态。
-- - 中间态（receipt 已提交、handoff 引用未写入）由同 handoff_id 幂等重试恢复
--   （replay 返回原 receipt），唯一约束保证至多一份 receipt。

-- ───────────────────────────────────────────── schema

CREATE SCHEMA IF NOT EXISTS candidate_intake;

-- ───────────────────────────────────────────── Handoff Receipt 聚合（§22.1/§22.2）

CREATE TABLE candidate_intake.handoff_receipt (
    id                  uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id           uuid NOT NULL REFERENCES core.tenant(id),
    -- Goal-chat 生成并在重试中复用的逻辑交接身份（§22.2）；UNIQUE(tenant, handoff)
    -- 为并发仲裁（§22.3）。
    handoff_id          uuid NOT NULL,
    -- 来源 Goal-chat 实例（同租户复合 FK；Goal-chat 聚合为保留记录，NO ACTION）。
    source_goal_chat_id uuid NOT NULL,
    -- 精确且互斥的 Project / Product OwnerScope 快照（XOR；§20.3/§22.2）。
    owner_project_id    uuid,
    owner_product_id    uuid,
    -- 经认证适配器与 human decision gate 得出的 delegating human（§20.2）。
    actor_principal_id  uuid NOT NULL REFERENCES core.principal(id),
    -- 本次受理操作身份：固定 submit_candidate_handoff（§20.4 固定 operation）。
    submit_operation    text NOT NULL,
    -- 候选包解释版本（沿 Goal-chat sender 侧 contract_version，如 goal-chat-handoff-v1）。
    contract_version    text NOT NULL,
    -- 服务端权威计算的规范内容指纹（32B SHA-256；§20.4）。
    content_fingerprint bytea NOT NULL,
    -- 被接受的不可变候选包快照（selected outcomes / candidate materials /
    -- provenance / selection evidence reference；§22.2）。
    package_payload     jsonb NOT NULL,
    accepted_at         timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT handoff_receipt_pkey PRIMARY KEY (id),
    -- 供 goal_chat.handoff 复合 FK 引用的租户锚。
    CONSTRAINT uq_handoff_receipt_tenant_id UNIQUE (tenant_id, id),
    -- 并发首次提交的最终仲裁（§22.3）。
    CONSTRAINT uq_handoff_receipt_tenant_handoff UNIQUE (tenant_id, handoff_id),
    CONSTRAINT chk_handoff_receipt_fingerprint CHECK (octet_length(content_fingerprint) = 32),
    CONSTRAINT chk_handoff_receipt_owner_scope_xor CHECK (
        (owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL)),
    CONSTRAINT chk_handoff_receipt_operation CHECK (submit_operation = 'submit_candidate_handoff'),
    CONSTRAINT chk_handoff_receipt_payload_object CHECK (jsonb_typeof(package_payload) = 'object'),
    CONSTRAINT fk_handoff_receipt_goal_chat FOREIGN KEY (tenant_id, source_goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_handoff_receipt_project FOREIGN KEY (tenant_id, owner_project_id)
        REFERENCES core.project (tenant_id, id),
    CONSTRAINT fk_handoff_receipt_product FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id)
);

-- ───────────────────────────────────────────── goal_chat.handoff 受理态扩展

ALTER TABLE goal_chat.handoff ADD COLUMN receipt_id uuid;

-- 0076 两态约束替换为 prepared / accepted。
ALTER TABLE goal_chat.handoff DROP CONSTRAINT chk_handoff_state;
ALTER TABLE goal_chat.handoff ADD CONSTRAINT chk_handoff_state CHECK (
    (state = 'prepared' AND submitted_at IS NULL AND receipt_id IS NULL)
    OR (state = 'accepted' AND submitted_at IS NOT NULL AND receipt_id IS NOT NULL));

ALTER TABLE goal_chat.handoff
    ADD CONSTRAINT uq_handoff_tenant_receipt UNIQUE (tenant_id, receipt_id);
ALTER TABLE goal_chat.handoff
    ADD CONSTRAINT fk_handoff_receipt FOREIGN KEY (tenant_id, receipt_id)
    REFERENCES candidate_intake.handoff_receipt (tenant_id, id);

COMMENT ON COLUMN goal_chat.handoff.state IS
    'prepared = sender 侧不可变快照待提交；accepted = AI-PM durable acceptance 完成（receipt_id 非空）。';
