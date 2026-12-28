-- 0086: 退役旧通用分析 Role（Goal-chat 成为需求/Bug 讨论唯一入口）
--
-- 基于 0084_project_cognition_role 的词表，移除 role_key：
--   ai_pm_lead / requirement_analysis / task_analysis /
--   risk_analysis / architecture_analysis
-- 目的：
--   1) 清理 Team 策略与项目覆盖中已失效的旧 Role 行；
--   2) 收缩两张策略表的 role_key CHECK，仅保留实际在用的 Role；
--   3) knowledge_management 保留（外部提交分析等知识同步链路仍消费）；
--   4) project_cognition 保留（迁移 0084 引入）。
-- 说明：历史调用点改用 general 兜底，不再解析已退役 Role。

DELETE FROM ai.project_ai_model_override
 WHERE role_key IN (
   'ai_pm_lead',
   'requirement_analysis',
   'task_analysis',
   'risk_analysis',
   'architecture_analysis'
 );

DELETE FROM ai.team_llm_model_policy
 WHERE role_key IN (
   'ai_pm_lead',
   'requirement_analysis',
   'task_analysis',
   'risk_analysis',
   'architecture_analysis'
 );

ALTER TABLE ai.team_llm_model_policy
  DROP CONSTRAINT team_llm_model_policy_role_key_check;
ALTER TABLE ai.team_llm_model_policy
  ADD CONSTRAINT team_llm_model_policy_role_key_check CHECK (role_key = ANY (ARRAY[
    'general', 'knowledge_management', 'goal_chat_team_lead',
    'goal_chat_member_pm', 'goal_chat_member_architect', 'goal_chat_member_qa',
    'project_cognition'
  ]));

ALTER TABLE ai.project_ai_model_override
  DROP CONSTRAINT project_ai_model_override_role_key_check;
ALTER TABLE ai.project_ai_model_override
  ADD CONSTRAINT project_ai_model_override_role_key_check CHECK (role_key = ANY (ARRAY[
    'general', 'knowledge_management', 'goal_chat_team_lead',
    'goal_chat_member_pm', 'goal_chat_member_architect', 'goal_chat_member_qa',
    'project_cognition'
  ]));