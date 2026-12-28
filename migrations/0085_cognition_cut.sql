-- 0085: AI-PM CUT 管理单表（DEV-TASK-181 WP-B；设计候选 V0.2 §2.1 + Owner 单表口径）
-- 说明：AI-PM 只保存 CUT 本体与各认知服务的预留/提交/回调结果状态；
--       不建 dispatch / 回调日志 / Task 请求等附表；congition 侧无数据迁移。

CREATE SCHEMA IF NOT EXISTS cognition;

CREATE TABLE cognition.cut (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    -- 草案内容
    title text NOT NULL,
    payload jsonb NOT NULL,
    payload_digest text,
    status text NOT NULL DEFAULT 'draft',
    draft_revision integer NOT NULL DEFAULT 1,
    user_edited_revision integer,
    llm_reviewed_revision integer,
    llm_reviewed_at timestamp with time zone,
    source_kind text NOT NULL DEFAULT 'human',
    source_ref jsonb,
    created_by_kind text NOT NULL DEFAULT 'user',
    created_by_id uuid,
    -- 用户确认与冻结（冻结后不可修改内容）
    confirmed_by uuid,
    confirmed_at timestamp with time zone,
    frozen_at timestamp with time zone,
    frozen_payload jsonb,
    frozen_payload_digest text,
    -- 按认知服务记录：{"kb": {reservation_key,request_uuid,expires_at,submit_state,payload_digest,
    --   received_at,callback:{outcome,reason,evidence,decided_at,received_at}}, "pc": {...}, "projc": {...}}
    service_state jsonb NOT NULL DEFAULT '{}'::jsonb,
    created_at timestamp with time zone NOT NULL DEFAULT now(),
    updated_at timestamp with time zone NOT NULL DEFAULT now(),
    CONSTRAINT cut_status_check CHECK (status IN ('draft', 'confirmed', 'abandoned')),
    CONSTRAINT cut_draft_revision_check CHECK (draft_revision >= 1),
    CONSTRAINT cut_llm_review_consistency CHECK (
        llm_reviewed_revision IS NULL OR llm_reviewed_revision <= draft_revision
    ),
    -- 确认守卫：已编辑草稿必须存在对当前 draft_revision 的 LLM 复核；
    -- 任意内容变更递增 draft_revision 后旧复核自动失效。
    CONSTRAINT cut_confirm_guard CHECK (
        status <> 'confirmed'
        OR (
            confirmed_by IS NOT NULL
            AND confirmed_at IS NOT NULL
            AND frozen_payload IS NOT NULL
            AND frozen_payload_digest IS NOT NULL
            AND (
                user_edited_revision IS NULL
                OR llm_reviewed_revision = draft_revision
            )
        )
    ),
    -- draft 不得带确认/冻结字段
    CONSTRAINT cut_draft_no_confirm CHECK (
        status <> 'draft'
        OR (
            confirmed_by IS NULL
            AND confirmed_at IS NULL
            AND frozen_at IS NULL
            AND frozen_payload IS NULL
            AND frozen_payload_digest IS NULL
        )
    ),
    CONSTRAINT cut_service_state_object CHECK (jsonb_typeof(service_state) = 'object'),
    CONSTRAINT cut_tenant_unique UNIQUE (tenant_id, id)
);

CREATE INDEX cognition_cut_tenant_status_idx
    ON cognition.cut (tenant_id, status, created_at DESC);

COMMENT ON TABLE cognition.cut IS
    'AI-PM CUT 管理单表：草案/确认冻结 + 三认知服务预留、提交、回调结果状态（DEV-TASK-181 WP-B）';
COMMENT ON COLUMN cognition.cut.service_state IS
    '按服务键 kb/pc/projc 保存预留 request_uuid、提交状态、终态回调结果；同服务重复同终态幂等、异终态拒绝';