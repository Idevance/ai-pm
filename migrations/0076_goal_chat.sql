-- DEV-TASK-115 / Goal-chat 1.0 Alpha
-- Migration 0076: Goal-chat persistence foundation.
-- Implemented from the Owner-frozen S0 Alpha physical contract V0.3.
-- PostgreSQL 16 execution and integration validation are required in CI/local test DB.
-- This file is applied only by the normal AI-PM migration runner; do not manually apply to production/shared DB.
--
-- Deliberately excludes OwnerScope authorization locks / permission TOCTOU controls.
-- Goal-chat row locks below are business transaction ordering for messages and Worker state.


CREATE SCHEMA IF NOT EXISTS goal_chat;

CREATE TABLE goal_chat.goal_chat (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL REFERENCES core.tenant(id),
    owner_project_id    uuid,
    owner_product_id    uuid,
    current_subject_id  uuid NOT NULL,
    status              text NOT NULL DEFAULT 'active',
    created_by          uuid NOT NULL REFERENCES core.principal(id),
    revision            bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
    finished_at         timestamptz,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_goal_chat_tenant_id UNIQUE (tenant_id, id),
    CONSTRAINT uq_goal_chat_project_owner_binding UNIQUE (tenant_id, id, owner_project_id),
    CONSTRAINT uq_goal_chat_product_owner_binding UNIQUE (tenant_id, id, owner_product_id),
    CONSTRAINT ck_goal_chat_status
        CHECK (
            (status = 'active' AND finished_at IS NULL)
            OR (status IN ('completed', 'cancelled') AND finished_at IS NOT NULL)
        ),
    CONSTRAINT ck_goal_chat_owner_scope_xor
        CHECK ((owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL)),
    CONSTRAINT fk_goal_chat_project_tenant
        FOREIGN KEY (tenant_id, owner_project_id)
        REFERENCES core.project (tenant_id, id),
    CONSTRAINT fk_goal_chat_product_tenant
        FOREIGN KEY (tenant_id, owner_product_id)
        REFERENCES core.product (tenant_id, id)
);

CREATE TABLE goal_chat.main_conversation (
    id          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id   uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    next_sequence bigint NOT NULL DEFAULT 0 CHECK (next_sequence >= 0),
    created_at  timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_main_conversation_tenant_id UNIQUE (tenant_id, id),
    CONSTRAINT uq_main_conversation_one_per_goal_chat UNIQUE (tenant_id, goal_chat_id),
    CONSTRAINT uq_main_conversation_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_main_conversation_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id)
);

CREATE TABLE goal_chat.subject (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    parent_subject_id   uuid,
    fork_message_id     uuid,
    title               text,
    description         text,
    status              text NOT NULL DEFAULT 'active',
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_subject_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT ck_subject_status CHECK (status IN ('active', 'inactive')),
    CONSTRAINT ck_subject_parent_fork_pair
        CHECK ((parent_subject_id IS NULL) = (fork_message_id IS NULL)),
    CONSTRAINT fk_subject_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_subject_parent_same_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id, parent_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

CREATE UNIQUE INDEX uq_subject_single_root
    ON goal_chat.subject (tenant_id, goal_chat_id)
    WHERE parent_subject_id IS NULL;

CREATE INDEX idx_subject_parent
    ON goal_chat.subject (tenant_id, goal_chat_id, parent_subject_id)
    WHERE parent_subject_id IS NOT NULL;

-- current_subject_id is NOT NULL. The deferred FK permits the create transaction
-- to insert GoalChat first (with a pre-generated Root Subject ID), then insert Subject.
ALTER TABLE goal_chat.goal_chat
    ADD CONSTRAINT fk_goal_chat_current_subject
    FOREIGN KEY (tenant_id, id, current_subject_id)
    REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
    DEFERRABLE INITIALLY DEFERRED;

CREATE TABLE goal_chat.goal (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    title               text,
    description         text,
    background          text,
    expected_outcome    text,
    status              text NOT NULL DEFAULT 'pending',
    revision            bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_goal_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT ck_goal_status CHECK (status IN ('pending', 'confirmed')),
    CONSTRAINT fk_goal_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id)
);

CREATE TABLE goal_chat.message (
    id                          uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id                   uuid NOT NULL,
    goal_chat_id                uuid NOT NULL,
    conversation_id             uuid NOT NULL,
    subject_id                  uuid NOT NULL,
    sequence                    bigint NOT NULL CHECK (sequence >= 1),
    speaker                     text NOT NULL,
    message_kind                text NOT NULL,
    content                     text NOT NULL,
    metadata                    jsonb NOT NULL DEFAULT '{}'::jsonb,
    attachments                 jsonb NOT NULL DEFAULT '[]'::jsonb,
    actor_principal_id          uuid REFERENCES core.principal(id),
    client_submission_id        uuid,
    request_payload_fingerprint bytea,
    execution_id                uuid,
    created_at                  timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_message_scope_anchor
        UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_message_source_binding
        UNIQUE (tenant_id, goal_chat_id, conversation_id, subject_id, id, message_kind),
    CONSTRAINT uq_message_sequence
        UNIQUE (tenant_id, conversation_id, sequence),
    CONSTRAINT ck_message_speaker_kind
        CHECK (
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
                AND execution_id IS NOT NULL)
        ),
    CONSTRAINT ck_message_metadata_object
        CHECK (jsonb_typeof(metadata) = 'object'),
    CONSTRAINT ck_message_attachments_array
        CHECK (jsonb_typeof(attachments) = 'array'),
    CONSTRAINT fk_message_conversation
        FOREIGN KEY (tenant_id, goal_chat_id, conversation_id)
        REFERENCES goal_chat.main_conversation (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_message_subject
        FOREIGN KEY (tenant_id, goal_chat_id, subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

CREATE UNIQUE INDEX uq_message_client_submission
    ON goal_chat.message (tenant_id, conversation_id, client_submission_id)
    WHERE message_kind = 'user';

CREATE UNIQUE INDEX uq_message_one_team_reply_per_execution
    ON goal_chat.message (execution_id)
    WHERE message_kind = 'team_reply' AND execution_id IS NOT NULL;

CREATE INDEX idx_message_subject_sequence
    ON goal_chat.message (tenant_id, goal_chat_id, subject_id, sequence);

CREATE TABLE goal_chat.execution (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    conversation_id     uuid NOT NULL,
    source_subject_id   uuid NOT NULL,
    source_message_id   uuid NOT NULL,
    source_message_kind text NOT NULL DEFAULT 'user',
    status              text NOT NULL DEFAULT 'queued',
    claim_generation    bigint NOT NULL DEFAULT 0 CHECK (claim_generation >= 0),
    lease_token_hash    bytea,
    lease_owner         text,
    lease_expires_at    timestamptz,
    attempt_count       integer NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    available_at        timestamptz NOT NULL DEFAULT now(),
    failure_code        text,
    failure_detail      text,
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),
    finished_at         timestamptz,

    CONSTRAINT uq_execution_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_execution_reply_binding
        UNIQUE (tenant_id, goal_chat_id, conversation_id, source_subject_id, id),
    CONSTRAINT uq_execution_one_per_source_message
        UNIQUE (tenant_id, goal_chat_id, source_message_id),
    CONSTRAINT ck_execution_status CHECK (
        (status = 'queued'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NULL)
        OR
        (status = 'running'
            AND lease_token_hash IS NOT NULL AND octet_length(lease_token_hash) = 32
            AND lease_owner IS NOT NULL AND lease_expires_at IS NOT NULL
            AND finished_at IS NULL)
        OR
        (status = 'completed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NULL)
        OR
        (status = 'failed'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL
            AND failure_code IS NOT NULL)
        OR
        (status = 'cancelled'
            AND lease_token_hash IS NULL AND lease_owner IS NULL
            AND lease_expires_at IS NULL AND finished_at IS NOT NULL)
    ),
    CONSTRAINT ck_execution_source_kind CHECK (source_message_kind = 'user'),
    CONSTRAINT fk_execution_conversation
        FOREIGN KEY (tenant_id, goal_chat_id, conversation_id)
        REFERENCES goal_chat.main_conversation (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_execution_source_subject
        FOREIGN KEY (tenant_id, goal_chat_id, source_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_execution_source_message
        FOREIGN KEY (
            tenant_id, goal_chat_id, conversation_id,
            source_subject_id, source_message_id, source_message_kind
        )
        REFERENCES goal_chat.message (
            tenant_id, goal_chat_id, conversation_id,
            subject_id, id, message_kind
        )
);

-- HCI-01 V0.1: one outstanding interaction per Subject. A new user Message
-- is rejected while its Subject has a queued/running Execution. A terminal
-- Execution releases the Subject for the next submission.
CREATE UNIQUE INDEX uq_execution_one_active_per_subject
    ON goal_chat.execution (tenant_id, goal_chat_id, source_subject_id)
    WHERE status IN ('queued', 'running');

-- Add after Execution exists: only assistant/team_reply rows may point to an Execution.
ALTER TABLE goal_chat.message
    ADD CONSTRAINT fk_message_execution_same_conversation_subject
    FOREIGN KEY (tenant_id, goal_chat_id, conversation_id, subject_id, execution_id)
    REFERENCES goal_chat.execution (
        tenant_id, goal_chat_id, conversation_id, source_subject_id, id
    );

-- ForkMessage can only be constrained to the same Goal-chat here. Parent-lineage
-- visibility is an application predicate, not a claim made by this FK.
ALTER TABLE goal_chat.subject
    ADD CONSTRAINT fk_subject_fork_message_same_goal_chat
    FOREIGN KEY (tenant_id, goal_chat_id, fork_message_id)
    REFERENCES goal_chat.message (tenant_id, goal_chat_id, id);

CREATE TABLE goal_chat.context_manifest (
    id              uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id       uuid NOT NULL,
    goal_chat_id    uuid NOT NULL,
    execution_id    uuid NOT NULL,
    call_no         integer NOT NULL CHECK (call_no >= 1),
    provider_id     uuid,
    provider_name   text NOT NULL,
    model_name      text NOT NULL,
    manifest        jsonb NOT NULL,
    fingerprint     bytea NOT NULL CHECK (octet_length(fingerprint) = 32),
    created_at      timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_context_manifest_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_context_manifest_call UNIQUE (tenant_id, execution_id, call_no),
    CONSTRAINT ck_context_manifest_object CHECK (jsonb_typeof(manifest) = 'object'),
    CONSTRAINT fk_context_manifest_execution
        FOREIGN KEY (tenant_id, goal_chat_id, execution_id)
        REFERENCES goal_chat.execution (tenant_id, goal_chat_id, id)
);

CREATE TABLE goal_chat.output (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    source_subject_id   uuid NOT NULL,
    title               text NOT NULL,
    content             text NOT NULL,
    maturity            text NOT NULL DEFAULT 'draft',
    retained_at         timestamptz,
    revision            bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_at          timestamptz NOT NULL DEFAULT now(),
    updated_at          timestamptz NOT NULL DEFAULT now(),

    CONSTRAINT uq_output_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT ck_output_maturity CHECK (maturity IN ('draft', 'confirmed')),
    CONSTRAINT fk_output_source_subject
        FOREIGN KEY (tenant_id, goal_chat_id, source_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
);

CREATE TABLE goal_chat.output_source (
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    output_id           uuid NOT NULL,
    source_message_id   uuid NOT NULL,
    ordinal             integer NOT NULL CHECK (ordinal >= 0),

    CONSTRAINT pk_output_source PRIMARY KEY (tenant_id, goal_chat_id, output_id, ordinal),
    CONSTRAINT uq_output_source_message
        UNIQUE (tenant_id, goal_chat_id, output_id, source_message_id),
    CONSTRAINT fk_output_source_output
        FOREIGN KEY (tenant_id, goal_chat_id, output_id)
        REFERENCES goal_chat.output (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_output_source_message
        FOREIGN KEY (tenant_id, goal_chat_id, source_message_id)
        REFERENCES goal_chat.message (tenant_id, goal_chat_id, id)
);

CREATE TABLE goal_chat.handoff (
    id                  uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id           uuid NOT NULL,
    goal_chat_id        uuid NOT NULL,
    handoff_id          uuid NOT NULL,
    actor_principal_id  uuid NOT NULL REFERENCES core.principal(id),
    owner_project_id    uuid,
    owner_product_id    uuid,
    contract_version    text NOT NULL,
    fingerprint         bytea NOT NULL CHECK (octet_length(fingerprint) = 32),
    package_snapshot    jsonb NOT NULL,
    state               text NOT NULL DEFAULT 'prepared',
    created_at          timestamptz NOT NULL DEFAULT now(),
    submitted_at        timestamptz,

    CONSTRAINT uq_handoff_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_handoff_tenant_identity UNIQUE (tenant_id, handoff_id),
    CONSTRAINT ck_handoff_owner_scope_xor
        CHECK ((owner_project_id IS NOT NULL) <> (owner_product_id IS NOT NULL)),
    CONSTRAINT ck_handoff_state
        CHECK (
            (state = 'prepared' AND submitted_at IS NULL)
            OR (state = 'submitted' AND submitted_at IS NOT NULL)
        ),
    CONSTRAINT ck_handoff_snapshot_object
        CHECK (jsonb_typeof(package_snapshot) = 'object'),
    CONSTRAINT fk_handoff_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_handoff_project_owner_binding
        FOREIGN KEY (tenant_id, goal_chat_id, owner_project_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id, owner_project_id),
    CONSTRAINT fk_handoff_product_owner_binding
        FOREIGN KEY (tenant_id, goal_chat_id, owner_product_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id, owner_product_id)
);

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

-- Retention alone determines whether an Output is retained-eligible. Do not add
-- maturity='confirmed' to this index or to discovery predicates: maturity is
-- independent metadata (draft/confirmed), not a privacy or access level.
CREATE INDEX idx_output_retained
    ON goal_chat.output (tenant_id, retained_at DESC)
    WHERE retained_at IS NOT NULL;

CREATE INDEX idx_handoff_goal_chat_created
    ON goal_chat.handoff (tenant_id, goal_chat_id, created_at DESC);

-- No child FK uses ON DELETE CASCADE: Goal-chat history, Messages, Manifests, Outputs and Handoffs are retained records; hard deletion is not an Alpha operation.
--
-- Creation transaction invariant:
-- 1) pre-generate goal_chat_id, main_conversation_id, root_subject_id;
-- 2) insert GoalChat with current_subject_id = root_subject_id;
-- 3) insert exactly one MainConversation and one Root Subject;
-- 4) commit; the deferred current_subject FK is checked at commit.
--
-- Application-only invariants (not expressible by these simple FKs/CHECKs):
-- - Handoff creation requires GoalChat.status = 'completed'.
-- - current_subject_id must point to an active Subject.
-- - child Subject fork_message_id must be visible in parent Subject lineage.
-- - Output source Messages must be visible in source Subject lineage.
-- - completed Execution must have exactly one team_reply; the partial unique index
--   enforces at most one, and finalize transaction + tests enforce existence.
-- - GoalChat must have exactly one MainConversation and at least one Root Subject;
--   unique/partial indexes enforce at most one, while the aggregate creation
--   transaction enforces existence.
-- - Product OwnerScope requires active human + Product Member + Product.status=normal.
-- - Project OwnerScope uses current Team/ExplicitGrant authorization predicates.
--
-- This migration has not yet been executed against PostgreSQL. Validate all DDL,
-- including FK target unique keys, deferred circular reference, partial indexes and
-- CHECKs, with PostgreSQL 16 migration integration tests before treating S1 as complete.

