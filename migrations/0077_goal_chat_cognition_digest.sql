-- 0077_goal_chat_cognition_digest.sql
-- HCI-01 Goal-chat 1.0 Alpha S3：Subject 工作认知摘要（设计基线 §2.6）。
--
-- 「工作认知」= LLM 在讨论过程中对当前主题持续、增量维护的结构化理解
--（可含完整对象内容），供 Subject Workspace 的 DDD 区展示（默认摘要、按需
-- 展开）；它不是正式 Domain Object 的第二权威，刷新比较由服务层只读完成
--（HCI-24）。物理 schema 在实现准备设计 V0.2 §2.6 中明确不冻结——本迁移
-- 是实现级最小承载（实现自由度内，不改变产品语义）。
--
-- 每 Subject 一份最新摘要（非历史表）；由 Worker 在每轮 finalize 前以
-- fenced 更新写入。object 形状由服务层 envelope 约定，DB 只约束 JSON object。

ALTER TABLE goal_chat.subject
    ADD COLUMN cognition_digest jsonb,
    ADD CONSTRAINT chk_subject_cognition_object
        CHECK (cognition_digest IS NULL OR jsonb_typeof(cognition_digest) = 'object');
