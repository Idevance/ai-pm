-- 0092_candidate_intake_cut_draft_batch.sql
-- Candidate Intake 阶段 2：已受理 handoff receipt → CUT 草案（0..n 条）。
-- 协议：dev-ai-om protocol/IVP-AI-PM-CANDIDATE-INTAKE-001.md Draft 0.2.8
-- §16.8（Receipt、CUT 草案与 CUT 确认严格分离）、§20.5（后续 CUT drafting 是
-- AI-PM 独立后续流程）。
--
-- 领域边界：
-- - Receipt accepted 不表示 CUT 已创建；CUT 草案是该 receipt 的独立后续产物。
-- - 每个 receipt 至多一次成功生成（0..n 条 CUT 草案，最多 8 条）：
--   UNIQUE (tenant_id, receipt_id) 是并发/重复触发的最终仲裁，重复触发返回既有
--   结果，不产生重复 CUT；生成失败不写任何记录，可重试。
-- - CUT 本体仍保存在既有 cognition.cut（沿用现有 CUT 生命周期、人工确认、冻结
--   与三服务分发）；本迁移只新增来源批次与 CUT 关联，不复制第二套 CUT 表。
-- - 生成批次与 CUT 的关联只用于追溯与幂等，不改变 cognition.cut 的任何状态
--   语义；生成结果只能是 draft，确认仍由用户逐条操作。

CREATE TABLE candidate_intake.cut_draft_batch (
    -- 一次成功生成的批次（0 条 CUT 也落一行：表示「已完成，结果为零条」）。
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL REFERENCES core.tenant(id),
    -- 来源受理回执；同一 receipt 至多一个成功批次（并发最终仲裁）。
    receipt_id          uuid NOT NULL,
    -- 触发本次生成的交互人类（可信上下文 actor）。
    actor_principal_id  uuid NOT NULL REFERENCES core.principal(id),
    created_at          timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT uq_cut_draft_batch_tenant_receipt UNIQUE (tenant_id, receipt_id),
    CONSTRAINT uq_cut_draft_batch_tenant_id UNIQUE (tenant_id, id),
    CONSTRAINT fk_cut_draft_batch_receipt FOREIGN KEY (tenant_id, receipt_id)
        REFERENCES candidate_intake.handoff_receipt (tenant_id, id)
);

CREATE TABLE candidate_intake.cut_draft_link (
    -- 批次 → 已创建 CUT 的关联（ordinal 保留 LLM 原始顺序）。
    tenant_id   uuid NOT NULL,
    batch_id    uuid NOT NULL,
    ordinal     integer NOT NULL,
    cut_id      uuid NOT NULL,
    created_at  timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT cut_draft_link_pkey PRIMARY KEY (tenant_id, batch_id, ordinal),
    CONSTRAINT uq_cut_draft_link_cut UNIQUE (tenant_id, cut_id),
    CONSTRAINT chk_cut_draft_link_ordinal CHECK (ordinal >= 0),
    CONSTRAINT fk_cut_draft_link_batch FOREIGN KEY (tenant_id, batch_id)
        REFERENCES candidate_intake.cut_draft_batch (tenant_id, id),
    CONSTRAINT fk_cut_draft_link_cut FOREIGN KEY (tenant_id, cut_id)
        REFERENCES cognition.cut (tenant_id, id)
);

COMMENT ON TABLE candidate_intake.cut_draft_batch IS
    'Handoff receipt → CUT 草案生成批次：每 receipt 至多一次成功生成（0..n 条），幂等/并发仲裁锚';
COMMENT ON TABLE candidate_intake.cut_draft_link IS
    'CUT 草案来源追溯：批次内 ordinal 顺序关联至既有 cognition.cut（draft）';
