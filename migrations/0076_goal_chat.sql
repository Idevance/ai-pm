-- 0076_goal_chat.sql
-- HCI-01 Goal-chat 1.0 Alpha S1（DEV-TASK-115 交接包；技术方案 Owner 已确认 2026-12-21）。
-- 设计基线：dev-ai-om docs/设计/HCI-01-Goal-chat-1.0-Alpha-设计基线-V0.1.md；
-- 实现准备设计 V0.2 §3/§4（G-3/G-5）；S0 物理契约候选 V0.3 + DDL 候选 V0.1
--（result/DEV-TASK-115/，技术参考；本迁移为其可执行化，非逐字照抄）。
--
-- 领域边界（Owner 已确认）：
-- - Goal-chat 是 AI-PM 内部独立领域模块，独立建模；不采用旧 ai.conversation 业务实现，
--   不迁移旧 Conversation 状态机（设计基线 §1/§5）。新独立 schema goal_chat。
-- - 一个 Goal-chat 聚合 = 恰好一个 MainConversation + 恰好一个 Root Subject +
--   追加式 Message 历史；Subject 派生用 ParentSubject/ForkMessage 表达，不建 Branch 实体。
-- - OwnerScope = Project / Product 二选一（XOR CHECK + 复合 FK 到 0063 锚），
--   不用裸多态 FK。Product-scoped 访问 = active human + product_member(owner|member)
--   + product.status='normal'（S0 V0.3 §1）；Project-scoped 走既有 owning-Team/
--   ExplicitGrant 谓词。授权并发/TOCTOU fencing 由 Owner 决策排除（S0 V0.3 §8）。
-- - 用户消息幂等：client_submission_id 部分唯一 + request_payload_fingerprint
--   （goal-chat-submit-v1 JCS SHA-256，应用层计算）绑定；同 payload 重放返回原结果，
--   异 payload Conflict，不覆盖不重排（S0 V0.3 §2）。
-- - Execution：一源消息至多一个；同一 Subject 同时至多一个 queued/running
--   （部分唯一索引，HCI-01 同 Subject 串行交互，S0 V0.3 §3/§5）；claim_generation +
--   lease_token_hash + lease_expires_at 三元 fencing（对齐 delivery.task_run 模式，
--   锁序 GoalChat → Execution，实现准备设计 V0.2 §5.2）。
-- - 交接仅 sender-side（S0 V0.3 §6）：handoff 行 = 不可变快照 + fingerprint；
--   Candidate Intake receiver / Receipt 表不在 Alpha（协议 Draft 0.2.7 未启用）。
--
-- 惯例（0068/0075）：UUID PK gen_random_uuid()；tenant_id uuid NOT NULL；
-- 复合 FK 同租户配对、ON DELETE 语义缺省 = NO ACTION（Goal-chat 历史/成果为保留
-- 记录，硬删除不是 Alpha 操作）；CHECK 保证状态-字段矩阵；应用层不变式
--（fork lineage 可见性、Output provenance lineage、Completed 必有 team_reply 等）
-- 由服务层事务与测试保证，DDL 注释逐条留痕。

-- ───────────────────────────────────────────── schema

CREATE SCHEMA IF NOT EXISTS goal_chat;

-- ───────────────────────────────────────────── 聚合根

CREATE TABLE goal_chat.goal_chat (
    id                 uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id          uuid NOT NULL REFERENCES core.tenant(id),
    -- OwnerScope 恰好一种：Project XOR Product（S0 V0.3 §1；复合 FK → 0063 锚）。
    owner_project_id   uuid,
    owner_product_id   uuid,
    -- 提交后业务约束非空；DEFERRABLE 仅为创建事务内先插聚合根、后插 Root Subject
    -- 的初始化顺序服务（实现准备设计 V0.2 §3.7；DDL 候选同构）。
    current_subject_id uuid NOT NULL,
    status             text DEFAULT 'active' NOT NULL,
    created_by         uuid NOT NULL REFERENCES core.principal(id),
    revision           bigint DEFAULT 1 NOT NULL,
    finished_at        timestamptz,
    created_at         timestamptz DEFAULT now() NOT NULL,
    updated_at         timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT goal_chat_pkey PRIMARY KEY (id),
    CONSTRAINT uq_goal_chat_tenant_id UNIQUE (tenant_id, id),
    -- OwnerScope 绑定锚：给子表 handoff 的同域绑定 FK 提供可引用目标。
    CONSTRAINT uq_goal_chat_project_owner_binding UNIQUE (tenant_id, id, owner_project_id),
    CONSTRAINT uq_goal_chat_product_owner_binding UNIQUE (tenant_id, id, owner_product_id),
    CONSTRAINT chk_goal_chat_revision CHECK (revision >= 1),
    CONSTRAINT chk_goal_chat_status CHECK (
        (status = 'active' AND finished_at IS NULL)
        OR (status IN ('completed', 'cancelled') AND finished_at IS NOT NULL)),
    CONSTRAINT chk_goal_chat_owner_scope_xor CHECK (
        (owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL)),
    CONSTRAINT fk_goal_chat_project_tenant FOREIGN KEY (tenant_id, owner_project_id)
        REFERENCES core.project (tenant_id, id),
    CONSTRAINT fk_goal_chat_product_tenant FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id)
);

-- ───────────────────────────────────────────── 主会话（每聚合恰好一条）

CREATE TABLE goal_chat.main_conversation (
    id            uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id     uuid NOT NULL,
    goal_chat_id  uuid NOT NULL,
    -- sequence 只由持锁事务分配（不接受客户端序号）；0 = 尚无消息。
    next_sequence bigint DEFAULT 0 NOT NULL,
    created_at    timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT main_conversation_pkey PRIMARY KEY (id),
    CONSTRAINT chk_main_conversation_next_sequence CHECK (next_sequence >= 0),
    CONSTRAINT uq_main_conversation_tenant_id UNIQUE (tenant_id, id),
    CONSTRAINT uq_main_conversation_one_per_goal_chat UNIQUE (tenant_id, goal_chat_id),
    CONSTRAINT uq_main_conversation_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_main_conversation_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id)
);

-- ───────────────────────────────────────────── Subject（主题 + 上下文边界）

CREATE TABLE goal_chat.subject (
    id                uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id         uuid NOT NULL,
    goal_chat_id      uuid NOT NULL,
    -- Root：两者皆空；派生：两者同非空（设计基线 §2.3）。
    parent_subject_id uuid,
    fork_message_id   uuid,
    title             text,
    description       text,
    status            text DEFAULT 'active' NOT NULL,
    created_at        timestamptz DEFAULT now() NOT NULL,
    updated_at        timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT subject_pkey PRIMARY KEY (id),
    CONSTRAINT uq_subject_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT chk_subject_status CHECK (status IN ('active', 'inactive')),
    CONSTRAINT chk_subject_parent_fork_pair CHECK (
        (parent_subject_id IS NULL) = (fork_message_id IS NULL)),
    CONSTRAINT fk_subject_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    -- 父 Subject 必须同 Goal-chat（跨聚合派生拒绝）。
    CONSTRAINT fk_subject_parent_same_goal_chat FOREIGN KEY (tenant_id, goal_chat_id, parent_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

-- 每个 Goal-chat 至多一个 Root（数据库"至多一个"；"至少一个"由创建事务保证）。
CREATE UNIQUE INDEX uq_subject_single_root
    ON goal_chat.subject (tenant_id, goal_chat_id)
    WHERE parent_subject_id IS NULL;

CREATE INDEX idx_subject_parent
    ON goal_chat.subject (tenant_id, goal_chat_id, parent_subject_id)
    WHERE parent_subject_id IS NOT NULL;

-- current_subject_id 复合 FK（禁跨 tenant/GoalChat 指针）；创建事务内 DEFERRED，
-- 提交时必须通过。
ALTER TABLE goal_chat.goal_chat
    ADD CONSTRAINT fk_goal_chat_current_subject
    FOREIGN KEY (tenant_id, id, current_subject_id)
    REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
    DEFERRABLE INITIALLY DEFERRED;

-- ───────────────────────────────────────────── Goal（聚合内轻量目标，非正式 Goal）

CREATE TABLE goal_chat.goal (
    id               uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id        uuid NOT NULL,
    goal_chat_id     uuid NOT NULL,
    title            text,
    description      text,
    background       text,
    expected_outcome text,
    status           text DEFAULT 'pending' NOT NULL,
    revision         bigint DEFAULT 1 NOT NULL,
    created_at       timestamptz DEFAULT now() NOT NULL,
    updated_at       timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT goal_pkey PRIMARY KEY (id),
    CONSTRAINT uq_goal_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT chk_goal_revision CHECK (revision >= 1),
    CONSTRAINT chk_goal_status CHECK (status IN ('pending', 'confirmed')),
    CONSTRAINT fk_goal_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id)
);

-- ───────────────────────────────────────────── Message（追加式，正文只存一份）

CREATE TABLE goal_chat.message (
    id                          uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id                   uuid NOT NULL,
    goal_chat_id                uuid NOT NULL,
    conversation_id             uuid NOT NULL,
    subject_id                  uuid NOT NULL,
    -- MainConversation 内严格递增唯一；因果排序只认 sequence（设计基线 §2.4）。
    sequence                    bigint NOT NULL,
    -- 合法组合恰两种：user/user、assistant/team_reply；生命周期/审计事件不入对话流
    --（S0 V0.3 §5）。user 行三绑定字段非空且指纹 32B；team_reply 必须引用 Execution。
    speaker                     text NOT NULL,
    message_kind                text NOT NULL,
    content                     text NOT NULL,
    metadata                    jsonb DEFAULT '{}'::jsonb NOT NULL,
    attachments                 jsonb DEFAULT '[]'::jsonb NOT NULL,
    actor_principal_id          uuid REFERENCES core.principal(id),
    client_submission_id        uuid,
    request_payload_fingerprint bytea,
    -- 仅 team_reply 反向引用其 Execution（唯一最终回复）。
    execution_id                uuid,
    created_at                  timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT message_pkey PRIMARY KEY (id),
    CONSTRAINT uq_message_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    -- 可被 Execution source 复合 FK 引用的源锚（S0 V0.3 §3 交叉绑定）。
    CONSTRAINT uq_message_source_binding UNIQUE (
        tenant_id, goal_chat_id, conversation_id, subject_id, id, message_kind),
    CONSTRAINT uq_message_sequence UNIQUE (tenant_id, conversation_id, sequence),
    CONSTRAINT chk_message_speaker_kind CHECK (
        (speaker = 'user' AND message_kind = 'user'
            AND actor_principal_id IS NOT NULL
            AND client_submission_id IS NOT NULL
            AND request_payload_fingerprint IS NOT NULL
            AND octet_length(request_payload_fingerprint) = 32
            AND execution_id IS NULL)
        OR
        (speaker = 'assistant' AND message_kind = 'team_reply'
            AND actor_principal_id IS NULL
            AND client_submission_id IS NULL
            AND request_payload_fingerprint IS NULL
            AND execution_id IS NOT NULL)),
    CONSTRAINT chk_message_metadata_object CHECK (jsonb_typeof(metadata) = 'object'),
    CONSTRAINT chk_message_attachments_array CHECK (jsonb_typeof(attachments) = 'array'),
    CONSTRAINT fk_message_conversation FOREIGN KEY (tenant_id, goal_chat_id, conversation_id)
        REFERENCES goal_chat.main_conversation (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_message_subject FOREIGN KEY (tenant_id, goal_chat_id, subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

-- 同一逻辑提交的网络重试复用同一 client_submission_id：同 payload 重放返回原行。
CREATE UNIQUE INDEX uq_message_client_submission
    ON goal_chat.message (tenant_id, conversation_id, client_submission_id)
    WHERE message_kind = 'user';

-- 每个 Execution 至多一条最终团队回复（"至多一条"由索引保证；
-- "Completed 必有回复"由 finalize 事务 + 测试保证，实现准备设计 V0.2 §3.5）。
CREATE UNIQUE INDEX uq_message_one_team_reply_per_execution
    ON goal_chat.message (execution_id)
    WHERE message_kind = 'team_reply' AND execution_id IS NOT NULL;

CREATE INDEX idx_message_subject_sequence
    ON goal_chat.message (tenant_id, goal_chat_id, subject_id, sequence);

-- ───────────────────────────────────────────── Execution（durable 后台执行）

CREATE TABLE goal_chat.execution (
    id                  uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    conversation_id     uuid NOT NULL,
    source_subject_id   uuid NOT NULL,
    source_message_id   uuid NOT NULL,
    source_message_kind text DEFAULT 'user' NOT NULL,
    status              text DEFAULT 'queued' NOT NULL,
    -- fencing 三元（delivery.task_run 模式；明文 token 不落库/日志，只存 SHA-256）。
    claim_generation    bigint DEFAULT 0 NOT NULL,
    lease_token_hash    bytea,
    lease_owner         text,
    lease_expires_at    timestamptz,
    -- 成功 claim/reclaim 次数（Alpha 自动重试预算由 Worker 运行时配置裁决，
    -- S0 V0.3 §5 不写数据库硬上限）。
    attempt_count       integer DEFAULT 0 NOT NULL,
    -- 可重试失败的下次可领取时间（退避）。
    available_at        timestamptz DEFAULT now() NOT NULL,
    failure_code        text,
    failure_detail      text,
    created_at          timestamptz DEFAULT now() NOT NULL,
    updated_at          timestamptz DEFAULT now() NOT NULL,
    finished_at         timestamptz,
    CONSTRAINT execution_pkey PRIMARY KEY (id),
    CONSTRAINT uq_execution_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_execution_reply_binding UNIQUE (
        tenant_id, goal_chat_id, conversation_id, source_subject_id, id),
    -- 一条源用户消息至多一个 Execution。
    CONSTRAINT uq_execution_one_per_source_message UNIQUE (tenant_id, goal_chat_id, source_message_id),
    -- 状态-租约/字段矩阵（S0 V0.3 §5；queued 无租约，running 必持有，
    -- 终态清租约；completed 无失败码，failed 必有失败码）。
    CONSTRAINT chk_execution_status CHECK (
        (status = 'queued'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NULL)
        OR (status = 'running'
            AND lease_token_hash IS NOT NULL AND octet_length(lease_token_hash) = 32
            AND lease_owner IS NOT NULL AND lease_expires_at IS NOT NULL
            AND finished_at IS NULL)
        OR (status = 'completed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NULL)
        OR (status = 'failed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NOT NULL)
        OR (status = 'cancelled'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL)),
    CONSTRAINT chk_execution_claim_generation CHECK (claim_generation >= 0),
    CONSTRAINT chk_execution_attempt_count CHECK (attempt_count >= 0),
    CONSTRAINT chk_execution_source_kind CHECK (source_message_kind = 'user'),
    CONSTRAINT fk_execution_conversation FOREIGN KEY (tenant_id, goal_chat_id, conversation_id)
        REFERENCES goal_chat.main_conversation (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_execution_source_subject FOREIGN KEY (tenant_id, goal_chat_id, source_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id),
    -- 源交叉绑定：同时锁死源消息的 tenant/GoalChat/Conversation/Subject/ID/kind
    --（S0 V0.3 §3；源消息先于 Execution 插入，同一事务，无需 DEFERRABLE）。
    CONSTRAINT fk_execution_source_message FOREIGN KEY (
            tenant_id, goal_chat_id, conversation_id,
            source_subject_id, source_message_id, source_message_kind)
        REFERENCES goal_chat.message (
            tenant_id, goal_chat_id, conversation_id,
            subject_id, id, message_kind)
);

-- HCI-01 同一 Subject 串行交互：同时至多一个 queued/running；终态后 Subject
-- 才接受下一条非重放提交（S0 V0.3 §3/§5；属业务串行约束，非授权并发控制）。
CREATE UNIQUE INDEX uq_execution_one_active_per_subject
    ON goal_chat.execution (tenant_id, goal_chat_id, source_subject_id)
    WHERE status IN ('queued', 'running');

-- 仅 assistant/team_reply 行可指向 Execution（指向绑定 = 该 Execution 的源上下文）。
ALTER TABLE goal_chat.message
    ADD CONSTRAINT fk_message_execution_same_conversation_subject
    FOREIGN KEY (tenant_id, goal_chat_id, conversation_id, subject_id, execution_id)
    REFERENCES goal_chat.execution (
        tenant_id, goal_chat_id, conversation_id, source_subject_id, id);

-- fork_message 同 Goal-chat 约束；「在 Parent 当时可见 lineage 内」是应用层
-- 谓词，不由 FK 声明（实现准备设计 V0.2 §3.3）。
ALTER TABLE goal_chat.subject
    ADD CONSTRAINT fk_subject_fork_message_same_goal_chat
    FOREIGN KEY (tenant_id, goal_chat_id, fork_message_id)
    REFERENCES goal_chat.message (tenant_id, goal_chat_id, id);

-- ───────────────────────────────────────────── Context Manifest（S3 启用消费）

CREATE TABLE goal_chat.context_manifest (
    id            uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id     uuid NOT NULL,
    goal_chat_id  uuid NOT NULL,
    execution_id  uuid NOT NULL,
    call_no       integer NOT NULL,
    provider_id   uuid,
    provider_name text NOT NULL,
    model_name    text NOT NULL,
    -- 不可变调用事实（输入来源/顺序/转换摘要）；重试产生新 call_no，不覆盖。
    manifest      jsonb NOT NULL,
    fingerprint   bytea NOT NULL,
    created_at    timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT context_manifest_pkey PRIMARY KEY (id),
    CONSTRAINT chk_context_manifest_call_no CHECK (call_no >= 1),
    CONSTRAINT chk_context_manifest_fingerprint CHECK (octet_length(fingerprint) = 32),
    CONSTRAINT chk_context_manifest_object CHECK (jsonb_typeof(manifest) = 'object'),
    CONSTRAINT uq_context_manifest_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_context_manifest_call UNIQUE (tenant_id, execution_id, call_no),
    CONSTRAINT fk_context_manifest_execution FOREIGN KEY (tenant_id, goal_chat_id, execution_id)
        REFERENCES goal_chat.execution (tenant_id, goal_chat_id, id)
);

-- ───────────────────────────────────────────── Discussion Output（讨论成果）

CREATE TABLE goal_chat.output (
    id                uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id         uuid NOT NULL,
    goal_chat_id      uuid NOT NULL,
    source_subject_id uuid NOT NULL,
    title             text NOT NULL,
    content           text NOT NULL,
    -- 成熟度只是元数据，不是隐私/权限级别；发现资格仅看 retained_at（S0 V0.3 §6）。
    maturity          text DEFAULT 'draft' NOT NULL,
    -- IS NOT NULL = 用户明确保留；未保留草稿不持久化为独立行（HCI-09）。
    retained_at       timestamptz,
    revision          bigint DEFAULT 1 NOT NULL,
    created_at        timestamptz DEFAULT now() NOT NULL,
    updated_at        timestamptz DEFAULT now() NOT NULL,
    CONSTRAINT output_pkey PRIMARY KEY (id),
    CONSTRAINT uq_output_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT chk_output_revision CHECK (revision >= 1),
    CONSTRAINT chk_output_maturity CHECK (maturity IN ('draft', 'confirmed')),
    CONSTRAINT fk_output_source_subject FOREIGN KEY (tenant_id, goal_chat_id, source_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

-- 来源关系：创建后不被普通编辑路径改写（update 命令不接受 source 字段；
-- provenance 行应用写路径禁 UPDATE/DELETE，实现准备设计 V0.2 §3.6）。
CREATE TABLE goal_chat.output_source (
    tenant_id         uuid NOT NULL,
    goal_chat_id      uuid NOT NULL,
    output_id         uuid NOT NULL,
    source_message_id uuid NOT NULL,
    ordinal           integer NOT NULL,
    CONSTRAINT pk_output_source PRIMARY KEY (tenant_id, goal_chat_id, output_id, ordinal),
    CONSTRAINT chk_output_source_ordinal CHECK (ordinal >= 0),
    CONSTRAINT uq_output_source_message UNIQUE (tenant_id, goal_chat_id, output_id, source_message_id),
    CONSTRAINT fk_output_source_output FOREIGN KEY (tenant_id, goal_chat_id, output_id)
        REFERENCES goal_chat.output (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_output_source_message FOREIGN KEY (tenant_id, goal_chat_id, source_message_id)
        REFERENCES goal_chat.message (tenant_id, goal_chat_id, id)
);

-- ───────────────────────────────────────────── Handoff（仅 sender-side，S0 V0.3 §6）

CREATE TABLE goal_chat.handoff (
    id                 uuid DEFAULT gen_random_uuid() NOT NULL,
    tenant_id          uuid NOT NULL,
    goal_chat_id       uuid NOT NULL,
    -- Goal-chat 生成、首次发送前持久化；重试复用同一 handoff_id + 同一快照
    --（内容变化 = 新 handoff_id）；UNIQUE(tenant_id, handoff_id) 为并发仲裁。
    handoff_id         uuid NOT NULL,
    actor_principal_id uuid NOT NULL REFERENCES core.principal(id),
    -- exact OwnerScope 快照（XOR），绑定锚 FK → 聚合根绑定锚。
    owner_project_id   uuid,
    owner_product_id   uuid,
    contract_version   text NOT NULL,
    fingerprint        bytea NOT NULL,
    package_snapshot   jsonb NOT NULL,
    -- prepared = sender 侧不可变快照；submitted 仅表示发送动作已被调用方确认，
    -- 不代表接收端 Receipt 存在或成功（Candidate Intake receiver 不在 Alpha）。
    state              text DEFAULT 'prepared' NOT NULL,
    created_at         timestamptz DEFAULT now() NOT NULL,
    submitted_at       timestamptz,
    CONSTRAINT handoff_pkey PRIMARY KEY (id),
    CONSTRAINT uq_handoff_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_handoff_tenant_identity UNIQUE (tenant_id, handoff_id),
    CONSTRAINT chk_handoff_fingerprint CHECK (octet_length(fingerprint) = 32),
    CONSTRAINT chk_handoff_owner_scope_xor CHECK (
        (owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL)),
    CONSTRAINT chk_handoff_state CHECK (
        (state = 'prepared' AND submitted_at IS NULL)
        OR (state = 'submitted' AND submitted_at IS NOT NULL)),
    CONSTRAINT chk_handoff_snapshot_object CHECK (jsonb_typeof(package_snapshot) = 'object'),
    CONSTRAINT fk_handoff_goal_chat FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_handoff_project_owner_binding FOREIGN KEY (tenant_id, goal_chat_id, owner_project_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id, owner_project_id),
    CONSTRAINT fk_handoff_product_owner_binding FOREIGN KEY (tenant_id, goal_chat_id, owner_product_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id, owner_product_id)
);

-- ───────────────────────────────────────────── 索引

CREATE INDEX idx_goal_chat_owner_project
    ON goal_chat.goal_chat (tenant_id, owner_project_id, updated_at DESC)
    WHERE owner_project_id IS NOT NULL;

CREATE INDEX idx_goal_chat_owner_product
    ON goal_chat.goal_chat (tenant_id, owner_product_id, updated_at DESC)
    WHERE owner_product_id IS NOT NULL;

CREATE INDEX idx_execution_claimable
    ON goal_chat.execution (available_at, created_at)
    WHERE status = 'queued';

CREATE INDEX idx_execution_expired_lease
    ON goal_chat.execution (lease_expires_at)
    WHERE status = 'running';

-- 发现资格仅 retained_at；不把 maturity 并入谓词（S0 V0.3 §6 注释原样保留）。
CREATE INDEX idx_output_retained
    ON goal_chat.output (tenant_id, retained_at DESC)
    WHERE retained_at IS NOT NULL;

CREATE INDEX idx_handoff_goal_chat_created
    ON goal_chat.handoff (tenant_id, goal_chat_id, created_at DESC);

-- 应用层不变式（由服务层事务与测试保证，本迁移不声称由约束证明）：
-- - 创建事务原子性：GoalChat + MainConversation + Root Subject 同事务；
--   提交时 deferred current_subject FK 通过（实现准备设计 V0.2 §3.7）。
-- - current_subject_id 必须指向 active Subject；subject 请求写入仅限当前 Subject。
-- - 子 Subject fork_message 必须在 Parent 当时可见 lineage 内。
-- - Output 来源消息必须在 source Subject lineage 内；provenance 不可被编辑改写。
-- - Completed Execution 必有恰好一条 team_reply。
-- - OwnerScope 授权谓词（S0 V0.3 §1）在所有入口请求时校验，fail-closed 404 不泄露。
