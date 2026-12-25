-- 0078_goal_chat_domain_context.sql
-- HCI-01 Goal-chat 1.0 Alpha / DEV-TASK-119：Domain Context 数据契约与工作认知刷新。
--
-- 权威契约：dev-ai-om docs/设计/HCI-01-Goal-chat-Domain-Context-数据契约与工作认知刷新-V0.1.md
--（Draft；上位基线 = UI 交互规范 V1.0 §7.2/§13、可视化契约 V0.1 §3/§10、Owner 任务契约 2026-12-22）。
--
-- Domain Context 是两种数据体系的并列展示（Owner 契约）：LLM 维护的非权威工作认知
--（cognition_digest，0077）与来自权威来源的正式领域对象（本迁移只承载 Goal-chat 侧
-- 的引用/绑定事实，不承载任何权威对象数据——权威数据仍由原权威系统实时解析提供）。
-- 本迁移不触碰 kb/pc/projc/正式领域对象的任何权威结构（HCI-24）。
--
-- 三件事：
-- 1) subject.cognition_digest_version：工作认知信封版本计数。两条写入路径
--   （chat_finalize / cognition_refresh）各自 +1；刷新写回以「读到时的版本」作 CAS
--   比较，期间被 finalize 推进 → 0 行 → 刷新失败 digest_superseded，原认知保留
--  （Owner 验收 14：并发刷新不旧盖新）。
-- 2) subject_domain_object_activation：Subject × 正式领域对象绑定（Goal-chat 侧独立
--   事实，可视化契约 §3.3/§10.1）。这是「相关领域对象列表」的唯一来源；禁止从
--   cognition_digest 推断对象（UI 规范 §13）。deactivate 落显式 inactive 行保留
--   历史（可视化契约 O-2 提议）；激活不改任何正式对象。
-- 3) cognition_refresh：用户主动刷新工作认知的工作单。fencing 三元照抄
--   goal_chat.execution（delivery.task_run 模式；明文 token 不落库/日志，只存
--   SHA-256）；部分唯一索引保证每 Subject 至多一条在途（入口串行化）。

ALTER TABLE goal_chat.subject
    ADD COLUMN cognition_digest_version bigint NOT NULL DEFAULT 0,
    ADD CONSTRAINT chk_subject_cognition_digest_version
        CHECK (cognition_digest_version >= 0);

CREATE TABLE goal_chat.subject_domain_object_activation (
    id           uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id    uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    subject_id   uuid NOT NULL,
    -- canonical ref 三元组（契约 §2.1：authority/object_type 小写起始段，
    -- object_id 不得含 canonical 分隔符 '/'）。
    authority    text NOT NULL,
    object_type  text NOT NULL,
    object_id    text NOT NULL,
    state        text DEFAULT 'active' NOT NULL,
    created_by   uuid,
    created_at   timestamptz DEFAULT now() NOT NULL,
    updated_at   timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT subject_domain_object_activation_pkey PRIMARY KEY (id),
    -- 同一 (Subject, ref) 只保留一行当前状态；激活历史 = state 翻转，不删行。
    CONSTRAINT uq_subject_domain_object_activation_ref UNIQUE (
        tenant_id, goal_chat_id, subject_id, authority, object_type, object_id),
    CONSTRAINT chk_activation_authority_shape CHECK (authority ~ '^[a-z][a-z0-9_-]*$'),
    CONSTRAINT chk_activation_object_type_shape CHECK (object_type ~ '^[a-z][a-z0-9_-]*$'),
    CONSTRAINT chk_activation_object_id_shape CHECK (
        length(btrim(object_id)) > 0 AND position('/' in object_id) = 0),
    CONSTRAINT chk_activation_state CHECK (state IN ('active', 'inactive')),
    CONSTRAINT fk_activation_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_activation_subject FOREIGN KEY (tenant_id, goal_chat_id, subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

CREATE INDEX idx_activation_subject_active
    ON goal_chat.subject_domain_object_activation
        (tenant_id, goal_chat_id, subject_id, updated_at DESC)
    WHERE state = 'active';

CREATE TABLE goal_chat.cognition_refresh (
    id           uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id    uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    subject_id   uuid NOT NULL,
    status       text DEFAULT 'queued' NOT NULL,
    -- fencing 三元（goal_chat.execution 模式）。
    claim_generation    bigint DEFAULT 0 NOT NULL,
    lease_token_hash    bytea,
    lease_owner         text,
    lease_expires_at    timestamptz,
    attempt_count       integer DEFAULT 0 NOT NULL,
    -- Alpha 无自动重试：任何失败都是终态 failed（清晰失败状态 + 可追踪记录，
    -- Owner 契约 §五）；用户重新触发 = 新刷新单。
    -- 刷新开始时读到的 digest 版本（running 期写入；CAS 依据）。
    digest_version_before bigint,
    -- completed 时写回后的 digest 版本；failed 必空（digest 未动）。
    digest_version_after  bigint,
    -- 比较对象快照：[{ref:{authority,object_type,object_id}, authority_version,
    --   previous_authority_version, availability, unavailable_reason, change}]
    --（change ∈ first_observation|none|changed|unavailable；契约 §5.1）。
    compared_objects    jsonb,
    -- 刷新结果：{affected: [{ref, digest_object_keys, reason}], digest_update 元数据}
    --（completed 必有；受影响项是 LLM 比较提示，不构成权威判定，契约 R-4）。
    result              jsonb,
    failure_code        text,
    created_by          uuid,
    created_at          timestamptz DEFAULT now() NOT NULL,
    updated_at          timestamptz DEFAULT now() NOT NULL,
    finished_at         timestamptz,
    CONSTRAINT cognition_refresh_pkey PRIMARY KEY (id),
    CONSTRAINT uq_cognition_refresh_scope_anchor
        UNIQUE (tenant_id, goal_chat_id, subject_id, id),
    -- 状态-租约/字段矩阵（goal_chat.execution 模式；无 cancelled——用户建单后
    -- 终态只能由系统写：completed/failed；失败不覆盖原认知 → after 必空）。
    CONSTRAINT chk_cognition_refresh_status CHECK (
        (status = 'queued'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NULL
            AND compared_objects IS NULL AND result IS NULL
            AND digest_version_before IS NULL AND digest_version_after IS NULL)
        OR (status = 'running'
            AND lease_token_hash IS NOT NULL AND octet_length(lease_token_hash) = 32
            AND lease_owner IS NOT NULL AND lease_expires_at IS NOT NULL
            AND finished_at IS NULL
            AND digest_version_before IS NOT NULL AND digest_version_after IS NULL)
        OR (status = 'completed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NULL AND result IS NOT NULL
            AND compared_objects IS NOT NULL
            AND digest_version_before IS NOT NULL AND digest_version_after IS NOT NULL)
        OR (status = 'failed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NOT NULL AND result IS NULL
            AND digest_version_after IS NULL)),
    CONSTRAINT chk_cognition_refresh_claim_generation CHECK (claim_generation >= 0),
    CONSTRAINT chk_cognition_refresh_attempt_count CHECK (attempt_count >= 0),
    CONSTRAINT fk_cognition_refresh_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_cognition_refresh_subject FOREIGN KEY (tenant_id, goal_chat_id, subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

-- 每 Subject 至多一条在途刷新（Owner 验收 14 第一道：入口串行化）。
CREATE UNIQUE INDEX uq_cognition_refresh_one_active_per_subject
    ON goal_chat.cognition_refresh (tenant_id, goal_chat_id, subject_id)
    WHERE status IN ('queued', 'running');

CREATE INDEX idx_cognition_refresh_claimable
    ON goal_chat.cognition_refresh (created_at)
    WHERE status = 'queued';

CREATE INDEX idx_cognition_refresh_expired_lease
    ON goal_chat.cognition_refresh (lease_expires_at)
    WHERE status = 'running';

CREATE INDEX idx_cognition_refresh_subject_history
    ON goal_chat.cognition_refresh (tenant_id, goal_chat_id, subject_id, created_at DESC);
