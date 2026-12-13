-- 0067_pc_doc_template_keys.sql
--
-- 取号史：初取 0063（实施时目录最大 0062 + 1）→ PR #55（TEAM-COLLAB
-- Greenfield）先落地 0063–0066 → 按台账纪律②顺移 0067；预定合并顺序
-- PR #55 → PR #34，本迁移仅 UPDATE pc.object_type 字典行，与 0063–0066
-- 无表级/语义交互。
--
-- PC 首批强模板四类（领域裁决 2026-12-06；就绪度报告
-- docs/audit/pc-markdown-template-readiness-v1.md 阶段 A 范围批准后落地）：
--   business_rule    → business-rule
--   product_decision → product-decision
-- （product_profile / product_vision 的 product-profile / product-vision 键
--   已在 0001 baseline 种子中，此处不动。）
--
-- 语义：
--   * doc_template_key 是模板选择唯一依据（pc-document-format-v1 §2）；
--     模板资产与校验器在 crates/pm-application/src/pc/templates.rs（版本化）。
--   * 仅更新 active 字典行；snapshot 四类（0027 已废弃）与 business_process
--     （第二批）不配置模板键 → 运行时维持自由 Markdown 行为。
--   * 可重入（按 type_key 幂等 UPDATE）；新库/存量库行为一致（0001→0067 顺序回放）。

UPDATE pc.object_type
    SET doc_template_key = 'business-rule'
  WHERE type_key = 'business_rule' AND status = 'active';

UPDATE pc.object_type
    SET doc_template_key = 'product-decision'
  WHERE type_key = 'product_decision' AND status = 'active';
