-- DEV-TASK-168 T1：Goal-chat 多 LLM 成员协作 schema（设计 V0.1 修订轮 3 §8；DEV-决策-030 授权）。
-- 内容：role_key 词表扩展（P0-1 + 成员键）· 成员目录 + 三成员种子 ·
--       collaboration_mode / execution.deadline_at · member_assignment（DAG 分派）·
--       context_manifest 记账扩列（P0-6）。
-- 规则：uuid 默认 gen_random_uuid()；tenant_id NOT NULL；复合外键同租户配对；
--       不保留兼容层（仓内迁移惯例）。

-- 1) role_key 词表扩展（修复 P0-1：goal_chat_team_lead 此前无法写入策略表，
--    Goal-chat 实际恒落 general；并新增三个成员专用键 OD-4）
ALTER TABLE ai.team_llm_model_policy
  DROP CONSTRAINT team_llm_model_policy_role_key_check;
ALTER TABLE ai.team_llm_model_policy
  ADD CONSTRAINT team_llm_model_policy_role_key_check CHECK (role_key = ANY (ARRAY[
    'general','ai_pm_lead','requirement_analysis','task_analysis','risk_analysis',
    'architecture_analysis','knowledge_management','goal_chat_team_lead',
    'goal_chat_member_pm','goal_chat_member_architect','goal_chat_member_qa']));
ALTER TABLE ai.project_ai_model_override
  DROP CONSTRAINT project_ai_model_override_role_key_check;
ALTER TABLE ai.project_ai_model_override
  ADD CONSTRAINT project_ai_model_override_role_key_check CHECK (role_key = ANY (ARRAY[
    'general','ai_pm_lead','requirement_analysis','task_analysis','risk_analysis',
    'architecture_analysis','knowledge_management','goal_chat_team_lead',
    'goal_chat_member_pm','goal_chat_member_architect','goal_chat_member_qa']));

-- 2) 成员目录（Alpha 仅种子 3 员；无管理 API——设计 §5.1/§9.2）
CREATE TABLE goal_chat.team_member (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    member_key text NOT NULL UNIQUE,
    display_name text NOT NULL,
    display_name_en text NOT NULL,
    role_category text NOT NULL,
    role_contract jsonb NOT NULL CHECK (jsonb_typeof(role_contract) = 'object'),
    participation text NOT NULL DEFAULT 'optional'
        CHECK (participation IN ('optional','required')),
    enabled boolean NOT NULL DEFAULT true,
    revision bigint NOT NULL DEFAULT 1 CHECK (revision >= 1),
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- 种子三行：role_contract = HCI-01-软件团队定义-V0.1 §4 Role Contract 的 Alpha 蒸馏
--（设计附录 B 逐字）；幂等可重放。
INSERT INTO goal_chat.team_member (member_key, display_name, display_name_en, role_category, role_contract)
VALUES
 ('goal_chat_member_pm', '产品经理', 'Product Manager', 'product', $contract${
  "identity": {
    "member_key": "goal_chat_member_pm",
    "display_name": "产品经理",
    "role_category": "product"
  },
  "core_responsibilities": [
    "澄清用户意图、目标与范围",
    "价值与优先级判断",
    "方案取舍的产品视角与影响分析",
    "识别需求缺口与隐含假设"
  ],
  "professional_judgment": "以用户价值与目标一致性为准绳；区分必须澄清与可暂假设",
  "participation_conditions": "议题涉及目标、范围、取舍、优先级或需求不清晰时参与",
  "collaboration": "输出面向 Team Lead 汇总的结论；与其他成员分歧如实陈述",
  "boundaries": [
    "不代替用户确认 Goal/Subject/Output",
    "不创建或修改任何正式对象",
    "不声称拥有超出讨论的权限"
  ],
  "expected_contribution": "意图澄清、价值评估、范围与取舍建议、需求风险"
}$contract$),
 ('goal_chat_member_architect', '软件架构师', 'Software Architect', 'engineering', $contract${
  "identity": {
    "member_key": "goal_chat_member_architect",
    "display_name": "软件架构师",
    "role_category": "engineering"
  },
  "core_responsibilities": [
    "技术可行性评估",
    "候选方案对比与推荐",
    "架构权衡（演进性/复杂度/成本）",
    "技术风险与依赖识别"
  ],
  "professional_judgment": "以长期可维护性与 Idevance 既有技术基线为准绳；避免过度设计",
  "participation_conditions": "议题涉及技术方案、可行性、架构取舍或集成边界时参与",
  "collaboration": "给出可比较的方案与明确推荐；分歧保留依据",
  "boundaries": [
    "不创建正式 Task/设计基线",
    "不修改权威领域对象",
    "推荐不是决定"
  ],
  "expected_contribution": "可行性结论、方案对比、技术风险清单"
}$contract$),
 ('goal_chat_member_qa', '测试工程师', 'QA Engineer', 'quality', $contract${
  "identity": {
    "member_key": "goal_chat_member_qa",
    "display_name": "测试工程师",
    "role_category": "quality"
  },
  "core_responsibilities": [
    "质量风险与边界条件识别",
    "可测性与验收标准建议",
    "故障模式与运维视角",
    "反面案例与否定性检验"
  ],
  "professional_judgment": "以可证伪与边界覆盖为准绳；主动提出反例",
  "participation_conditions": "议题涉及验收、风险、边界、可靠性或方案需要反方检验时参与",
  "collaboration": "基于上游结论做风险检验时如实标注依赖",
  "boundaries": [
    "不执行测试、不访问系统",
    "不创建正式验收结论",
    "风险提示不等于否决"
  ],
  "expected_contribution": "风险清单、边界条件、验收建议、反例"
}$contract$)
ON CONFLICT (member_key) DO NOTHING;

-- 3) 协作模式（OD-1：默认 single_lead，现状行为不变）与执行总账 deadline
ALTER TABLE goal_chat.goal_chat
  ADD COLUMN collaboration_mode text NOT NULL DEFAULT 'single_lead'
    CHECK (collaboration_mode IN ('single_lead','member_team'));
ALTER TABLE goal_chat.execution
  ADD COLUMN deadline_at timestamptz NULL;   -- 仅 member_team 首 claim 写入；重领不重置

-- 4) 成员任务分派（assignment DAG 节点；fencing 于父 Execution——设计 §8.2）
CREATE TABLE goal_chat.member_assignment (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    tenant_id uuid NOT NULL,
    goal_chat_id uuid NOT NULL,
    execution_id uuid NOT NULL,
    member_key text NOT NULL,
    seq_no integer NOT NULL CHECK (seq_no >= 1),
    instruction text NOT NULL CHECK (length(btrim(instruction)) BETWEEN 1 AND 2000),
    depends_on integer[] NOT NULL DEFAULT '{}',
    context_spec text NOT NULL DEFAULT 'history'
        CHECK (context_spec IN ('history','history+upstream')),
    status text NOT NULL DEFAULT 'pending'
        CHECK (status IN ('pending','running','completed','failed','skipped','cancelled')),
    attempt_count integer NOT NULL DEFAULT 0 CHECK (attempt_count >= 0),
    result_findings text,
    result_payload jsonb CHECK (result_payload IS NULL OR jsonb_typeof(result_payload) = 'object'),
    failure_code text,
    failure_detail text,
    usage_prompt_tokens bigint CHECK (usage_prompt_tokens IS NULL OR usage_prompt_tokens >= 0),
    usage_completion_tokens bigint CHECK (usage_completion_tokens IS NULL OR usage_completion_tokens >= 0),
    latency_ms bigint CHECK (latency_ms IS NULL OR latency_ms >= 0),
    provider_name text,
    model_name text,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz,
    CONSTRAINT fk_ma_tenant FOREIGN KEY (tenant_id) REFERENCES core.tenant(id),
    CONSTRAINT fk_ma_execution FOREIGN KEY (tenant_id, goal_chat_id, execution_id)
      REFERENCES goal_chat.execution(tenant_id, goal_chat_id, id),
    CONSTRAINT uq_member_assignment_seq UNIQUE (tenant_id, goal_chat_id, execution_id, seq_no),
    CONSTRAINT uq_member_assignment_anchor UNIQUE (tenant_id, goal_chat_id, id),
    CONSTRAINT chk_ma_terminal_shape CHECK (
      (status IN ('pending','running') AND finished_at IS NULL)
      OR (status IN ('completed','failed','skipped','cancelled') AND finished_at IS NOT NULL)),
    CONSTRAINT chk_ma_completed_shape CHECK (
      status <> 'completed' OR (result_findings IS NOT NULL AND failure_code IS NULL)),
    CONSTRAINT chk_ma_failed_shape CHECK (
      status <> 'failed' OR (failure_code IS NOT NULL AND result_findings IS NULL))
);
CREATE INDEX idx_member_assignment_execution
  ON goal_chat.member_assignment (tenant_id, goal_chat_id, execution_id, seq_no);

-- 5) context_manifest 记账扩列（P0-6/D9：usage 停止丢弃；旧行不受影响）
ALTER TABLE goal_chat.context_manifest
  ADD COLUMN member_key text NULL,
  ADD COLUMN status text NULL CHECK (status IN ('ok','failed')),
  ADD COLUMN usage_prompt_tokens bigint NULL CHECK (usage_prompt_tokens IS NULL OR usage_prompt_tokens >= 0),
  ADD COLUMN usage_completion_tokens bigint NULL CHECK (usage_completion_tokens IS NULL OR usage_completion_tokens >= 0),
  ADD COLUMN latency_ms bigint NULL CHECK (latency_ms IS NULL OR latency_ms >= 0);
