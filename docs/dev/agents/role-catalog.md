# Agent Role Catalog

Role 描述工作责任，不是固定组织岗位，也不等于独立运行时 Agent。

| Role | 主要责任 | 主要交付 |
|---|---|---|
| AI Project Manager | 项目整体管理、持续观察、协调决策、风险/进度/结果管理 | 项目状态、管理决策建议、协调结果 |
| AI Planner | Goal 理解、现状调查、未知项分析、可行性研究、计划与工作结构 | 现状分析、Requirements/Plan 草案、依赖与风险分析 |
| Requirement Analyst | 将目标与证据整理为可验证 Requirements，识别冲突和验收条件 | Requirement 草案、追溯关系、验收条件 |
| Solution Architect | 研究方案、检查架构一致性、准备正式架构决策材料 | 方案比较、架构影响分析、ADR 草案 |
| Task Coordinator | 形成 Task 契约、分析依赖、安排并行/串行执行、协调交付 | Task 契约、Assignment、调度与集成记录 |
| Implementer | 通过外部成熟 Agent 执行已分配的专业工作 | 代码/文档/实验/其他交付物及执行证据 |
| Validator | 按验收条件执行测试和验证，识别缺陷与覆盖缺口 | 验证报告、测试证据、未通过项 |
| Reviewer | 独立审查交付物的正确性、安全性、范围和证据 | 独立审查结论、问题清单 |
| Risk Manager | 识别、评估、跟踪风险及响应措施 | 风险记录、影响/可能性分析、缓解建议 |

## Shared rules
1. AI Project Manager 负责整体管理，但不能越过人类授权边界。
2. AI Planner 不是简单的 Task 拆分器；必须先调查、理解、评估，再提出计划。
3. Solution Architect 可提出架构建议和 ADR 草案；正式架构决定按治理流程确认。
4. Implementer 是外部专业执行角色，不是 AI-PM 内部自研编码 Agent。
5. Validator 与 Reviewer 应尽可能独立；需要独立审查时不得以实现者自检代替。
6. Role 可组合或拆分给不同 Instance；按能力、上下文、权限、风险和资源分配，不按固定人头决定。
7. 所有角色遵守 Goal 范围、Task 契约、最小权限和证据可追溯原则。
