-- 0084: project_cognition 角色接入（DEV-TASK-181 WP-C；设计候选 V0.2 §3.1 / Q-2）
-- 内容：① 新增 ai.ai_role_template 行（category=knowledge，is_system=true，含身份/职责/输入输出契约
--           default_definition；不改既有 5 个种子与 goal_chat_member_* 行）；
--       ② 扩展下游 role_key 枚举 CHECK：team_llm_model_policy_role_key_check 与
--          project_ai_model_override_role_key_check 加入 project_cognition（最新定义见 0083:11-23）；
--       ③ 既有项目回填：为 core.project 中尚无该角色的项目创建 project_ai_role 行及 1.0 初始版本；
--          ensure_project_ai_roles 同时经 AI_ROLE_TEMPLATE_SEED_KEYS 懒补齐（缺哪补哪）。
-- 规则：不保留兼容层；不修改既有行。

-- 1) 模板行
INSERT INTO ai.ai_role_template (id, role_key, name, category, is_system, default_definition)
VALUES (
    '0c0e7e27-3d5a-4c3f-9d2b-7f6a1e8b4c90',
    'project_cognition',
    'Project Cognition Analyst',
    'knowledge',
    TRUE,
    '{
      "identity": {"version": "1.0", "role_key": "project_cognition", "title": "Project Cognition Analyst", "summary": "针对项目仓库源码与提交做只读分析，产出带可核验证据的 CUT 草案"},
      "responsibilities": {
        "responsibilities": [
          "只读分析项目仓库源码、提交与工程约定，识别技术认知、架构与工程约定类知识",
          "为每条认知给出可机械核验的证据（repo/commit/path/line_start/line_end/可选 quote_sha256）",
          "按 AMP-1 CUT payload 内容模型输出候选草案（不改写权威知识，不直接发布）"
        ],
        "constraints": [
          "对仓库严格只读，不回写源码或权威知识仓库",
          "不得虚构证据、提交或引用；不可核验时必须如实标注",
          "不得自动确认或批准 CUT；所有草案必须进入人类确认门",
          "产出仅为草案候选，不承担 dispatch/回调/Task 承接"
        ]
      },
      "capabilities": {"capabilities": ["source_code_analysis", "architecture_extraction", "convention_extraction", "evidence_citation"]},
      "execution": {
        "input_contract": {"repo_id": "string", "project_id": "string", "scope": {"kind": "ref_range|head|paths"}, "focus": "architecture|conventions|decisions|all"},
        "output_contract": "CUT 草案候选 JSON（payload 按 AMP-1 V1.0，evidence[] 五态校验；status 恒 draft，source_kind=source_analysis）",
        "acceptance_criteria": [
          "每条证据均可按 repo/commit/path/line 回查",
          "草案不含自动确认状态，且不写入权威仓库",
          "mismatch 证据阻断确认，unverifiable/error 可重试并标注"
        ]
      },
      "governance": {"risk_level": "medium", "notes": "人类确认权保持；CUT 生命周期权威在 AI-PM"}
    }'::jsonb
)
ON CONFLICT (role_key) DO NOTHING;

-- 2) 下游 role_key 词表扩展（保持 0083 原词表顺序，末尾追加 project_cognition）
ALTER TABLE ai.team_llm_model_policy
  DROP CONSTRAINT team_llm_model_policy_role_key_check;
ALTER TABLE ai.team_llm_model_policy
  ADD CONSTRAINT team_llm_model_policy_role_key_check CHECK (role_key = ANY (ARRAY[
    'general','ai_pm_lead','requirement_analysis','task_analysis','risk_analysis',
    'architecture_analysis','knowledge_management','goal_chat_team_lead',
    'goal_chat_member_pm','goal_chat_member_architect','goal_chat_member_qa',
    'project_cognition']));

ALTER TABLE ai.project_ai_model_override
  DROP CONSTRAINT project_ai_model_override_role_key_check;
ALTER TABLE ai.project_ai_model_override
  ADD CONSTRAINT project_ai_model_override_role_key_check CHECK (role_key = ANY (ARRAY[
    'general','ai_pm_lead','requirement_analysis','task_analysis','risk_analysis',
    'architecture_analysis','knowledge_management','goal_chat_team_lead',
    'goal_chat_member_pm','goal_chat_member_architect','goal_chat_member_qa',
    'project_cognition']));

-- 3) 既有项目回填（幂等：缺哪行补哪行）
INSERT INTO ai.project_ai_role (tenant_id, project_id, role_id, enabled)
SELECT p.tenant_id, p.id, t.id, TRUE
  FROM core.project p
 CROSS JOIN ai.ai_role_template t
 WHERE t.role_key = 'project_cognition'
   AND NOT EXISTS (
       SELECT 1 FROM ai.project_ai_role pr
        WHERE pr.tenant_id = p.tenant_id
          AND pr.project_id = p.id
          AND pr.role_id = t.id
   );

INSERT INTO ai.ai_role_version (project_role_id, version, definition)
SELECT pr.id, '1.0', t.default_definition
  FROM ai.project_ai_role pr
  JOIN ai.ai_role_template t ON t.id = pr.role_id
 WHERE t.role_key = 'project_cognition'
   AND NOT EXISTS (
       SELECT 1 FROM ai.ai_role_version v
        WHERE v.project_role_id = pr.id AND v.version = '1.0'
   );

UPDATE ai.project_ai_role pr
   SET current_version_id = (
           SELECT v.id FROM ai.ai_role_version v
            WHERE v.project_role_id = pr.id
            ORDER BY v.created_at, v.id
            LIMIT 1
       ),
       updated_at = now()
  FROM ai.ai_role_template t
 WHERE t.id = pr.role_id
   AND t.role_key = 'project_cognition'
   AND pr.current_version_id IS NULL;