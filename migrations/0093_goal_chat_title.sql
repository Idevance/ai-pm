-- 0093：GoalChat 可读标题（LLM 生成 + 用户可改）
--
-- 背景：V0.4 GoalChat 列表此前只能展示 GUID，无法辨认。为目标 GoalChat
-- 增加可选 title：
--   - 生成（方案 A）：Goal 讨论首条用户消息 append 时，服务端调用团队
--     `general` 角色模型同步生成标题；LLM 未配置/失败时静默留 NULL，
--     消息写入本身不受影响（生成发生在消息事务提交之后）；
--   - 用户可改：PATCH /v1/pm/goal-chats/{id}/title 显式改名；
--   - 前端：title 为 NULL 时以创建时间兜底展示，GUID 降级为次要信息。

ALTER TABLE goal_chat.goal_chat
    ADD COLUMN title text;

ALTER TABLE goal_chat.goal_chat
    ADD CONSTRAINT ck_goal_chat_title_len
        CHECK (title IS NULL OR char_length(title) <= 200);

COMMENT ON COLUMN goal_chat.goal_chat.title IS
    'Readable display title; LLM-generated on first goal-discussion user message, user-renamable; NULL until generated';
