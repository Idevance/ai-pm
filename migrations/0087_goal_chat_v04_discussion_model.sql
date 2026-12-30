-- 0087_goal_chat_v04_discussion_model.sql
-- DEV-TASK-176 / HCI-01 V0.4 Greenfield schema transition.
--
-- This project has no GoalChat users or historical business rows. Refuse to
-- transform a populated legacy schema: this migration is a schema replacement,
-- not a data-retention or triage workflow.
--
-- GoalChat work remains PostgreSQL-backed. No RabbitMQ dependency is introduced.
-- Execution claim/lease/fencing remains the existing PostgreSQL worker contract.

BEGIN;

DO $$
DECLARE
    populated boolean;
BEGIN
    SELECT
        EXISTS (SELECT 1 FROM goal_chat.goal_chat) OR
        EXISTS (SELECT 1 FROM goal_chat.main_conversation) OR
        EXISTS (SELECT 1 FROM goal_chat.subject) OR
        EXISTS (SELECT 1 FROM goal_chat.message) OR
        EXISTS (SELECT 1 FROM goal_chat.execution) OR
        EXISTS (SELECT 1 FROM goal_chat.goal) OR
        EXISTS (SELECT 1 FROM goal_chat.output) OR
        EXISTS (SELECT 1 FROM goal_chat.output_source) OR
        EXISTS (SELECT 1 FROM goal_chat.context_manifest) OR
        EXISTS (SELECT 1 FROM goal_chat.handoff) OR
        EXISTS (SELECT 1 FROM goal_chat.subject_domain_object_activation) OR
        EXISTS (SELECT 1 FROM goal_chat.cognition_refresh) OR
        EXISTS (SELECT 1 FROM goal_chat.member_assignment)
    INTO populated;

    IF populated THEN
        RAISE EXCEPTION
            'migration_0087_requires_empty_goal_chat_schema; no legacy-data migration is defined';
    END IF;
END
$$;

-- GoalDiscussion replaces MainConversation and is the single timeline owner
-- for GoalChat-level discussion.
CREATE TABLE goal_chat.goal_discussion (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    next_sequence bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT uq_goal_discussion_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_goal_discussion_one_per_goal_chat UNIQUE (tenant_id, goal_chat_id),
    CONSTRAINT chk_goal_discussion_next_sequence CHECK (next_sequence >= 0),
    CONSTRAINT fk_goal_discussion_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id)
        DEFERRABLE INITIALLY DEFERRED
);

ALTER TABLE goal_chat.goal_chat
    ADD COLUMN goal_discussion_id uuid;

ALTER TABLE goal_chat.goal_chat
    DROP CONSTRAINT fk_goal_chat_current_subject,
    DROP COLUMN current_subject_id,
    ALTER COLUMN goal_discussion_id SET NOT NULL,
    ADD CONSTRAINT uq_goal_chat_one_goal_discussion
        UNIQUE (tenant_id, goal_discussion_id),
    ADD CONSTRAINT fk_goal_chat_goal_discussion
        FOREIGN KEY (tenant_id, id, goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id)
        DEFERRABLE INITIALLY DEFERRED;

-- Subject no longer models a fork point. derived_from_subject_id records
-- subject lineage; each Subject owns exactly one SubjectDiscussion.
ALTER TABLE goal_chat.subject
    DROP CONSTRAINT fk_subject_parent_same_goal_chat,
    DROP CONSTRAINT chk_subject_parent_fork_pair,
    DROP CONSTRAINT chk_subject_status,
    DROP COLUMN fork_message_id;

-- PostgreSQL requires RENAME COLUMN to be a standalone ALTER TABLE statement;
-- it cannot be combined with DROP/ADD column actions in the same command.
ALTER TABLE goal_chat.subject
    RENAME COLUMN parent_subject_id TO derived_from_subject_id;

DROP INDEX goal_chat.uq_subject_single_root;
ALTER INDEX goal_chat.idx_subject_parent RENAME TO idx_subject_derived_from;

ALTER TABLE goal_chat.subject
    ADD COLUMN subject_discussion_id uuid,
    ADD COLUMN abolished_at timestamptz,
    ADD COLUMN current_direction_child_subject_id uuid,
    ADD COLUMN final_conclusion_child_subject_id uuid,
    ADD COLUMN official_name_confirmed_by uuid REFERENCES core.principal(id),
    ADD COLUMN official_name_confirmed_at timestamptz,
    ADD COLUMN client_request_id uuid,
    ADD CONSTRAINT chk_subject_status_v04
        CHECK (status IN ('active', 'abolished')),
    ADD CONSTRAINT chk_subject_abolished_shape
        CHECK ((status = 'abolished') = (abolished_at IS NOT NULL)),
    ADD CONSTRAINT chk_subject_official_name_confirmed_shape
        CHECK ((official_name_confirmed_by IS NULL) = (official_name_confirmed_at IS NULL)),
    ADD CONSTRAINT fk_subject_derived_from_same_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id, derived_from_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id);

CREATE TABLE goal_chat.subject_discussion (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    subject_id uuid NOT NULL,
    status text NOT NULL DEFAULT 'active',
    next_sequence bigint NOT NULL DEFAULT 0,
    archived_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT uq_subject_discussion_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_subject_discussion_one_per_subject UNIQUE (tenant_id, subject_id),
    CONSTRAINT chk_subject_discussion_status CHECK (status IN ('active', 'archived')),
    CONSTRAINT chk_subject_discussion_archived_shape
        CHECK ((status = 'archived') = (archived_at IS NOT NULL)),
    CONSTRAINT chk_subject_discussion_next_sequence CHECK (next_sequence >= 0),
    CONSTRAINT fk_subject_discussion_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_subject_discussion_subject
        FOREIGN KEY (tenant_id, goal_chat_id, subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, id)
        DEFERRABLE INITIALLY DEFERRED
);

ALTER TABLE goal_chat.subject
    ALTER COLUMN subject_discussion_id SET NOT NULL,
    ADD CONSTRAINT uq_subject_one_subject_discussion
        UNIQUE (tenant_id, subject_discussion_id),
    ADD CONSTRAINT fk_subject_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id)
        DEFERRABLE INITIALLY DEFERRED,
    ADD CONSTRAINT uq_subject_child_addressable
        UNIQUE (tenant_id, goal_chat_id, derived_from_subject_id, id),
    ADD CONSTRAINT fk_subject_current_direction_direct_child
        FOREIGN KEY (tenant_id, goal_chat_id, id, current_direction_child_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, derived_from_subject_id, id),
    ADD CONSTRAINT fk_subject_final_conclusion_direct_child
        FOREIGN KEY (tenant_id, goal_chat_id, id, final_conclusion_child_subject_id)
        REFERENCES goal_chat.subject (tenant_id, goal_chat_id, derived_from_subject_id, id);

CREATE UNIQUE INDEX uq_subject_client_request
    ON goal_chat.subject (tenant_id, goal_chat_id, client_request_id)
    WHERE client_request_id IS NOT NULL;
CREATE INDEX idx_subject_pointer_current
    ON goal_chat.subject (tenant_id, goal_chat_id, current_direction_child_subject_id)
    WHERE current_direction_child_subject_id IS NOT NULL;
CREATE INDEX idx_subject_pointer_final
    ON goal_chat.subject (tenant_id, goal_chat_id, final_conclusion_child_subject_id)
    WHERE final_conclusion_child_subject_id IS NOT NULL;

-- One timeline registry owns sequence uniqueness across both entry kinds.
CREATE TABLE goal_chat.discussion_timeline_entry (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    discussion_kind text NOT NULL,
    discussion_id uuid NOT NULL,
    goal_discussion_id uuid,
    subject_discussion_id uuid,
    sequence bigint NOT NULL,
    entry_kind text NOT NULL,
    message_id uuid,
    context_reference_id uuid,
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT uq_timeline_entry_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_timeline_entry_discussion_sequence
        UNIQUE (tenant_id, discussion_kind, discussion_id, sequence),
    CONSTRAINT uq_timeline_entry_addressable
        UNIQUE (id, tenant_id, goal_chat_id, discussion_kind, discussion_id, sequence),
    CONSTRAINT uq_timeline_entry_message UNIQUE (message_id),
    CONSTRAINT uq_timeline_entry_reference UNIQUE (context_reference_id),
    CONSTRAINT uq_timeline_entry_pair_message UNIQUE (id, message_id),
    CONSTRAINT uq_timeline_entry_pair_reference UNIQUE (id, context_reference_id),
    CONSTRAINT chk_timeline_entry_kind CHECK (entry_kind IN ('message', 'context_reference')),
    CONSTRAINT chk_timeline_entry_sequence CHECK (sequence >= 1),
    CONSTRAINT chk_timeline_entry_discussion_kind CHECK (discussion_kind IN ('goal', 'subject')),
    CONSTRAINT chk_timeline_entry_discussion_shape CHECK (
        (discussion_kind = 'goal' AND goal_discussion_id IS NOT NULL
            AND goal_discussion_id = discussion_id AND subject_discussion_id IS NULL)
        OR
        (discussion_kind = 'subject' AND subject_discussion_id IS NOT NULL
            AND subject_discussion_id = discussion_id AND goal_discussion_id IS NULL)
    ),
    CONSTRAINT chk_timeline_entry_child_shape CHECK (
        (entry_kind = 'message' AND message_id IS NOT NULL AND context_reference_id IS NULL)
        OR
        (entry_kind = 'context_reference' AND context_reference_id IS NOT NULL AND message_id IS NULL)
    ),
    CONSTRAINT fk_timeline_entry_goal_chat
        FOREIGN KEY (tenant_id, goal_chat_id)
        REFERENCES goal_chat.goal_chat (tenant_id, id),
    CONSTRAINT fk_timeline_entry_goal_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_timeline_entry_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_timeline_entry_message
        FOREIGN KEY (tenant_id, goal_chat_id, message_id)
        REFERENCES goal_chat.message (tenant_id, goal_chat_id, id)
        DEFERRABLE INITIALLY DEFERRED
);

CREATE TABLE goal_chat.context_reference (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    timeline_entry_id uuid NOT NULL,
    target_discussion_kind text NOT NULL,
    target_discussion_id uuid NOT NULL,
    target_goal_discussion_id uuid,
    target_subject_discussion_id uuid,
    sequence bigint NOT NULL,
    source_message_id uuid NOT NULL,
    created_by uuid NOT NULL REFERENCES core.principal(id),
    created_at timestamptz NOT NULL DEFAULT now(),
    CONSTRAINT uq_context_reference_scope_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT uq_context_reference_timeline_entry UNIQUE (timeline_entry_id),
    CONSTRAINT chk_context_reference_sequence CHECK (sequence >= 1),
    CONSTRAINT chk_context_reference_discussion_kind
        CHECK (target_discussion_kind IN ('goal', 'subject')),
    CONSTRAINT chk_context_reference_target_shape CHECK (
        (target_discussion_kind = 'goal' AND target_goal_discussion_id IS NOT NULL
            AND target_goal_discussion_id = target_discussion_id AND target_subject_discussion_id IS NULL)
        OR
        (target_discussion_kind = 'subject' AND target_subject_discussion_id IS NOT NULL
            AND target_subject_discussion_id = target_discussion_id AND target_goal_discussion_id IS NULL)
    ),
    CONSTRAINT fk_context_reference_goal_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, target_goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_context_reference_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, target_subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_context_reference_source_message
        FOREIGN KEY (tenant_id, goal_chat_id, source_message_id)
        REFERENCES goal_chat.message (tenant_id, goal_chat_id, id),
    CONSTRAINT fk_context_reference_timeline_entry
        FOREIGN KEY (timeline_entry_id)
        REFERENCES goal_chat.discussion_timeline_entry (id)
        DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT fk_context_reference_timeline_entry_pair
        FOREIGN KEY (timeline_entry_id, id)
        REFERENCES goal_chat.discussion_timeline_entry (id, context_reference_id)
        DEFERRABLE INITIALLY DEFERRED,
    CONSTRAINT fk_context_reference_timeline_entry_anchor
        FOREIGN KEY (timeline_entry_id, tenant_id, goal_chat_id,
                     target_discussion_kind, target_discussion_id, sequence)
        REFERENCES goal_chat.discussion_timeline_entry
        (id, tenant_id, goal_chat_id, discussion_kind, discussion_id, sequence)
        DEFERRABLE INITIALLY DEFERRED
);

ALTER TABLE goal_chat.discussion_timeline_entry
    ADD CONSTRAINT fk_timeline_entry_context_reference
    FOREIGN KEY (tenant_id, goal_chat_id, context_reference_id)
    REFERENCES goal_chat.context_reference (tenant_id, goal_chat_id, id)
    DEFERRABLE INITIALLY DEFERRED;

CREATE UNIQUE INDEX uq_context_reference_unique_pair
    ON goal_chat.context_reference
       (tenant_id, goal_chat_id, target_discussion_kind, target_discussion_id, source_message_id);
CREATE INDEX idx_context_reference_target_sequence
    ON goal_chat.context_reference
       (tenant_id, goal_chat_id, target_discussion_kind, target_discussion_id, sequence);

-- Re-anchor Message to exactly one Discussion and one timeline entry.
-- The legacy execution source-message FK depends on the message source-binding
-- unique index that is dropped and rebuilt below; remove it first and recreate
-- it after both Message and Execution have been re-anchored.
ALTER TABLE goal_chat.execution
    DROP CONSTRAINT fk_execution_source_message;

ALTER TABLE goal_chat.message
    DROP CONSTRAINT fk_message_execution_same_conversation_subject,
    DROP CONSTRAINT fk_message_conversation,
    DROP CONSTRAINT uq_message_sequence,
    DROP CONSTRAINT fk_message_subject,
    DROP CONSTRAINT uq_message_source_binding;

DROP INDEX goal_chat.uq_message_client_submission;
DROP INDEX goal_chat.idx_message_subject_sequence;

ALTER TABLE goal_chat.message
    ADD COLUMN goal_discussion_id uuid,
    ADD COLUMN subject_discussion_id uuid,
    ADD COLUMN timeline_discussion_kind text,
    ADD COLUMN timeline_discussion_id uuid,
    ADD COLUMN timeline_entry_id uuid,
    DROP COLUMN conversation_id,
    DROP COLUMN subject_id;
-- goal_discussion_id / subject_discussion_id stay nullable: the discussion
-- shape CHECK enforces that exactly one is populated. (DROP NOT NULL actions
-- cannot reference columns added in the same ALTER and were redundant anyway.)

ALTER TABLE goal_chat.message
    ALTER COLUMN timeline_discussion_kind SET NOT NULL,
    ALTER COLUMN timeline_discussion_id SET NOT NULL,
    ALTER COLUMN timeline_entry_id SET NOT NULL,
    ADD CONSTRAINT chk_message_discussion_shape CHECK (
        (timeline_discussion_kind = 'goal' AND goal_discussion_id IS NOT NULL
            AND subject_discussion_id IS NULL AND timeline_discussion_id = goal_discussion_id)
        OR
        (timeline_discussion_kind = 'subject' AND subject_discussion_id IS NOT NULL
            AND goal_discussion_id IS NULL AND timeline_discussion_id = subject_discussion_id)
    ),
    ADD CONSTRAINT uq_message_timeline_entry UNIQUE (timeline_entry_id),
    ADD CONSTRAINT uq_message_source_binding
        UNIQUE (tenant_id, goal_chat_id, timeline_discussion_kind, timeline_discussion_id, id, message_kind),
    ADD CONSTRAINT fk_message_goal_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id),
    ADD CONSTRAINT fk_message_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id),
    ADD CONSTRAINT fk_message_timeline_entry
        FOREIGN KEY (timeline_entry_id)
        REFERENCES goal_chat.discussion_timeline_entry (id)
        DEFERRABLE INITIALLY DEFERRED,
    ADD CONSTRAINT fk_message_timeline_entry_pair
        FOREIGN KEY (timeline_entry_id, id)
        REFERENCES goal_chat.discussion_timeline_entry (id, message_id)
        DEFERRABLE INITIALLY DEFERRED,
    ADD CONSTRAINT fk_message_timeline_entry_anchor
        FOREIGN KEY (timeline_entry_id, tenant_id, goal_chat_id,
                     timeline_discussion_kind, timeline_discussion_id, sequence)
        REFERENCES goal_chat.discussion_timeline_entry
        (id, tenant_id, goal_chat_id, discussion_kind, discussion_id, sequence)
        DEFERRABLE INITIALLY DEFERRED;

CREATE UNIQUE INDEX uq_message_discussion_client_submission
    ON goal_chat.message
       (tenant_id, goal_chat_id, timeline_discussion_kind, timeline_discussion_id, client_submission_id)
    WHERE message_kind = 'user';

-- Re-anchor Execution to the Discussion containing its source message.
ALTER TABLE goal_chat.execution
    DROP CONSTRAINT fk_execution_conversation,
    DROP CONSTRAINT fk_execution_source_subject,
    DROP CONSTRAINT uq_execution_reply_binding,
    DROP COLUMN conversation_id,
    DROP COLUMN source_subject_id,
    ADD COLUMN source_discussion_kind text NOT NULL,
    ADD COLUMN source_discussion_id uuid NOT NULL,
    ADD COLUMN source_goal_discussion_id uuid,
    ADD COLUMN source_subject_discussion_id uuid,
    ADD COLUMN context_sequence bigint NOT NULL CHECK (context_sequence >= 0),
    ADD CONSTRAINT chk_execution_source_discussion_kind
        CHECK (source_discussion_kind IN ('goal', 'subject')),
    ADD CONSTRAINT chk_execution_source_discussion_shape CHECK (
        (source_discussion_kind = 'goal' AND source_goal_discussion_id IS NOT NULL
            AND source_goal_discussion_id = source_discussion_id AND source_subject_discussion_id IS NULL)
        OR
        (source_discussion_kind = 'subject' AND source_subject_discussion_id IS NOT NULL
            AND source_subject_discussion_id = source_discussion_id AND source_goal_discussion_id IS NULL)
    ),
    ADD CONSTRAINT uq_execution_reply_binding
        UNIQUE (tenant_id, goal_chat_id, source_discussion_kind, source_discussion_id, id),
    ADD CONSTRAINT fk_execution_source_goal_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, source_goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id),
    ADD CONSTRAINT fk_execution_source_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, source_subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id),
    ADD CONSTRAINT fk_execution_source_message
        FOREIGN KEY (tenant_id, goal_chat_id, source_discussion_kind, source_discussion_id,
                     source_message_id, source_message_kind)
        REFERENCES goal_chat.message
            (tenant_id, goal_chat_id, timeline_discussion_kind, timeline_discussion_id,
             id, message_kind);

ALTER TABLE goal_chat.message
    ADD CONSTRAINT fk_message_execution_same_discussion
    FOREIGN KEY (tenant_id, goal_chat_id, timeline_discussion_kind, timeline_discussion_id, execution_id)
    REFERENCES goal_chat.execution
        (tenant_id, goal_chat_id, source_discussion_kind, source_discussion_id, id);

-- uq_execution_one_active_per_subject indexed source_subject_id and is dropped
-- automatically with that column above; no explicit DROP INDEX is needed.
CREATE UNIQUE INDEX uq_execution_one_active_per_discussion
    ON goal_chat.execution
       (tenant_id, goal_chat_id, source_discussion_kind, source_discussion_id)
    WHERE status IN ('queued', 'running');

-- Output provenance follows a Discussion, not a Subject.
ALTER TABLE goal_chat.output
    DROP CONSTRAINT fk_output_source_subject,
    DROP COLUMN source_subject_id,
    ADD COLUMN provenance_goal_discussion_id uuid,
    ADD COLUMN provenance_subject_discussion_id uuid,
    ADD CONSTRAINT chk_output_provenance_xor
        CHECK ((provenance_goal_discussion_id IS NOT NULL) <> (provenance_subject_discussion_id IS NOT NULL)),
    ADD CONSTRAINT fk_output_provenance_goal_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, provenance_goal_discussion_id)
        REFERENCES goal_chat.goal_discussion (tenant_id, goal_chat_id, id),
    ADD CONSTRAINT fk_output_provenance_subject_discussion
        FOREIGN KEY (tenant_id, goal_chat_id, provenance_subject_discussion_id)
        REFERENCES goal_chat.subject_discussion (tenant_id, goal_chat_id, id);

-- Single sequence allocator for Message and ContextReference entries.
-- Callers create the child row in the same transaction; deferred FKs bind the pair.
CREATE FUNCTION goal_chat.append_discussion_timeline_entry(
    p_entry_id uuid,
    p_tenant_id uuid,
    p_goal_chat_id uuid,
    p_discussion_kind text,
    p_discussion_id uuid,
    p_entry_kind text,
    p_message_id uuid,
    p_context_reference_id uuid
) RETURNS bigint
LANGUAGE plpgsql
AS $$
DECLARE
    v_goal_status text;
    v_subject_status text;
    v_discussion_status text;
    v_sequence bigint;
BEGIN
    SELECT status INTO v_goal_status
      FROM goal_chat.goal_chat
     WHERE tenant_id = p_tenant_id AND id = p_goal_chat_id
     FOR UPDATE;
    IF NOT FOUND OR v_goal_status <> 'active' THEN
        RAISE EXCEPTION 'goal_chat_not_active' USING ERRCODE = 'P0001';
    END IF;

    IF p_discussion_kind = 'goal' THEN
        UPDATE goal_chat.goal_discussion
           SET next_sequence = next_sequence + 1
         WHERE tenant_id = p_tenant_id AND goal_chat_id = p_goal_chat_id
           AND id = p_discussion_id
         RETURNING next_sequence INTO v_sequence;
    ELSIF p_discussion_kind = 'subject' THEN
        SELECT status INTO v_subject_status
          FROM goal_chat.subject
         WHERE tenant_id = p_tenant_id AND goal_chat_id = p_goal_chat_id
           AND id = (
               SELECT subject_id FROM goal_chat.subject_discussion
                WHERE tenant_id = p_tenant_id AND goal_chat_id = p_goal_chat_id
                  AND id = p_discussion_id
           )
         FOR UPDATE;
        IF NOT FOUND OR v_subject_status <> 'active' THEN
            RAISE EXCEPTION 'discussion_archived' USING ERRCODE = 'P0001';
        END IF;

        SELECT status INTO v_discussion_status
          FROM goal_chat.subject_discussion
         WHERE tenant_id = p_tenant_id AND goal_chat_id = p_goal_chat_id
           AND id = p_discussion_id
         FOR UPDATE;
        IF NOT FOUND OR v_discussion_status <> 'active' THEN
            RAISE EXCEPTION 'discussion_archived' USING ERRCODE = 'P0001';
        END IF;

        UPDATE goal_chat.subject_discussion
           SET next_sequence = next_sequence + 1
         WHERE tenant_id = p_tenant_id AND goal_chat_id = p_goal_chat_id
           AND id = p_discussion_id AND status = 'active'
         RETURNING next_sequence INTO v_sequence;
    ELSE
        RAISE EXCEPTION 'invalid_discussion_kind' USING ERRCODE = 'P0001';
    END IF;

    IF v_sequence IS NULL THEN
        RAISE EXCEPTION 'discussion_not_found' USING ERRCODE = 'P0001';
    END IF;

    INSERT INTO goal_chat.discussion_timeline_entry (
        id, tenant_id, goal_chat_id, discussion_kind, discussion_id,
        goal_discussion_id, subject_discussion_id, sequence, entry_kind,
        message_id, context_reference_id
    ) VALUES (
        p_entry_id, p_tenant_id, p_goal_chat_id, p_discussion_kind, p_discussion_id,
        CASE WHEN p_discussion_kind = 'goal' THEN p_discussion_id END,
        CASE WHEN p_discussion_kind = 'subject' THEN p_discussion_id END,
        v_sequence, p_entry_kind, p_message_id, p_context_reference_id
    );

    RETURN v_sequence;
END;
$$;

CREATE FUNCTION goal_chat.reject_discussion_history_mutation()
RETURNS trigger
LANGUAGE plpgsql
AS $$
BEGIN
    RAISE EXCEPTION 'discussion_history_is_append_only' USING ERRCODE = 'P0001';
END;
$$;

CREATE TRIGGER trg_discussion_timeline_entry_immutable
    BEFORE UPDATE OR DELETE ON goal_chat.discussion_timeline_entry
    FOR EACH ROW EXECUTE FUNCTION goal_chat.reject_discussion_history_mutation();

CREATE TRIGGER trg_context_reference_immutable
    BEFORE UPDATE OR DELETE ON goal_chat.context_reference
    FOR EACH ROW EXECUTE FUNCTION goal_chat.reject_discussion_history_mutation();

CREATE TRIGGER trg_discussion_message_immutable
    BEFORE UPDATE OR DELETE ON goal_chat.message
    FOR EACH ROW EXECUTE FUNCTION goal_chat.reject_discussion_history_mutation();

-- The former MainConversation table is no longer part of the model.
DROP TABLE goal_chat.main_conversation;

COMMIT;
