-- 0089：user Message 持久化 execution_id（DEV-TASK-176）。
--
-- 背景：V0.4 append_discussion_message 在同一事务内先 INSERT user Message、
-- 再 INSERT 其 Execution（Execution.source_message_id 反向引用 Message）。
-- Message.execution_id 是「本消息所属/触发的 Execution」的统一读取来源
-- （Timeline、幂等重放、首次响应三个公开入口同源），assistant team_reply
-- 消息已在 INSERT 时持久化该列；user 消息此前被 0076 的
-- chk_message_speaker_kind 强制要求 execution_id IS NULL，无法持久化，
-- 导致三个公开读取入口返回不一致的 execution_id。
--
-- 处置（不削弱任何完整性约束）：
--   1. chk_message_speaker_kind 的 user 分支收紧为 execution_id IS NOT NULL：
--      V0.4 中每条 user 消息在同一事务内创建其 Execution，持久化是模型的
--      一致性要求；assistant 分支不变。
--   2. fk_message_execution_same_discussion 改为 DEFERRABLE INITIALLY
--      DEFERRED，与既有循环外键对（subject ↔ subject_discussion、
--      message/timeline_entry ↔ context_reference）处理方式一致：约束定义、
--      引用目标（uq_execution_reply_binding）与提交时完整性语义不变，仅
--      延迟到事务提交时校验。append-only trigger 与 Execution 侧立即外键
--      不受影响。

ALTER TABLE goal_chat.message
    DROP CONSTRAINT chk_message_speaker_kind;

ALTER TABLE goal_chat.message
    ADD CONSTRAINT chk_message_speaker_kind CHECK (
        (speaker = 'user' AND message_kind = 'user'
            AND actor_principal_id IS NOT NULL
            AND client_submission_id IS NOT NULL
            AND request_payload_fingerprint IS NOT NULL
            AND octet_length(request_payload_fingerprint) = 32
            AND execution_id IS NOT NULL)
        OR
        (speaker = 'assistant' AND message_kind = 'team_reply'
            AND actor_principal_id IS NULL
            AND client_submission_id IS NULL
            AND request_payload_fingerprint IS NULL
            AND execution_id IS NOT NULL));

ALTER TABLE goal_chat.message
    DROP CONSTRAINT fk_message_execution_same_discussion;

ALTER TABLE goal_chat.message
    ADD CONSTRAINT fk_message_execution_same_discussion
    FOREIGN KEY (tenant_id, goal_chat_id, timeline_discussion_kind, timeline_discussion_id, execution_id)
    REFERENCES goal_chat.execution
        (tenant_id, goal_chat_id, source_discussion_kind, source_discussion_id, id)
    DEFERRABLE INITIALLY DEFERRED;
