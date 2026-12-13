# DEV-GOAL-001 — 持续开发与完善 AI-PM

- Status: Active (project-level development Goal; detailed plan pending)
- Trigger: Human-directed project dogfooding decision, 2026-12-06
- Owner: Human goal owner; AI management responsibility is simulated until runtime capabilities exist
- Repository: luqizheng/ai-pm
- Baseline commit: 07f8197bbd47608716669591f9dc2c56bd635efd

## Goal
持续开发和完善 AI-PM，使其成为符合已确认产品定位的 AI-native 项目管理与工作编排平台：人类管理目标并掌握授权和最终结果，AI-PM 理解目标、管理工作、组织协作并推进项目，成熟外部 Agent 完成专业执行。AI-PM 自身开发也采用其计划实现的 Goal-driven、Human-triggered / AI-driven 管理方式，以本项目作为首个 dogfooding 项目。

## Intended outcomes
1. 按已确认的产品定位和架构决策持续交付 AI-PM 能力。
2. 建立可追溯的 Goal → Requirement / Plan → Work Item / Task → Agent Execution → Evidence / Review → Human Acceptance 管理链。
3. AI 在授权范围内承担理解、规划、协调、跟踪、风险管理和结果评估，不把人类变成手工 Task 调度员。
4. 外部成熟 Agent 工具承担专业工程执行，AI-PM 负责管理、调度和成果治理。
5. 保持产品、架构、实现和验证证据一致，并评估交付价值和管理质量。

## Scope
In scope: AI-PM 产品能力、架构、后端、前端、集成、测试、文档、部署准备和质量改进；现有代码/文档调查、差距识别、需求澄清、方案比较和分阶段规划；在授权范围内管理 Requirements、Plans、Work Items、Tasks 和 Agent Assignments；通过外部成熟 Agent、Runner、MCP 和 GitHub 工作流执行专业任务。

Out of scope unless separately authorized: 擅自改变已确认产品目标或正式架构决策；扩大到新的独立 Goal 或外部客户承诺；未授权生产破坏性操作、不可逆数据操作或发布；开发替代 Codex、Claude Code、Trae、DSH、OpenCode 的自有专业编码 Agent/Harness；将规划能力描述为已实现运行时能力。

## Initial authorization boundary
本 Goal 授权 AI 管理和规划 AI-PM 自身的持续开发，并开展现状调查、识别问题、提出 Requirements / Plans / Tasks 和建议执行顺序。本次明确授权的第一批实际变更仅包括建立开发管理文档体系、更新根目录 Agent 工作规则、建立首个 Goal 和初始项目现状基线。后续具体实现按 Task 契约和对应授权执行。

正式架构决策变更、权限/安全边界变化、破坏性或不可逆操作、生产环境操作、外部承诺、发布和最终验收仍需人类明确审批。

## Current proposed requirements and work

- [DEV-REQ-001 — Conversation-to-Work Intelligence](../requirements/DEV-REQ-001-conversation-to-work-intelligence.md) → [DEV-WI-001](../work-items/DEV-WI-001-conversation-to-work-intelligence.md)
- [DEV-REQ-002 — Repository and Task Workspace Lifecycle](../requirements/DEV-REQ-002-repository-workspace-lifecycle.md) → [DEV-WI-002](../work-items/DEV-WI-002-repository-workspace-lifecycle.md)

These are proposed development records derived from owner discussion. They do not represent approved runtime architecture or implementation authorization. Related discovery/design Tasks are indexed in docs/dev/tasks/README.md.

## Success and acceptance
最终成功条件由 Planner 调查产品定位、已确认架构、当前代码、测试和实际运行状态后提出可验证的分阶段验收方案，并由人类确认。

初始管理体系阶段验收：AGENTS.md 引用开发管理模式；docs/dev/ 具有索引、Operating Model、Goal、Agent Role、现状报告和证据入口；不复制/覆盖正式架构决策；现状报告区分事实、推断和未知项；不创建未经分析的实现 Task，不修改业务代码。

## Constraints
产品长期适用范围为 any；AI 自主程度为 adaptive；第一性对象为 Goal。近期重心遵循已确认的 AI-PM 产品定位和软件开发管理首期范围，不因长期愿景无限扩张。人类负责 Goal、授权、专业判断、关键确认和最终验收；AI 管理工作，外部成熟 Agent 执行专业工作。置信度不能替代授权；任务完成声明不能替代验证证据。正式架构以 docs/architecture/ 有效决策为准。

## Open items for Planner
- 建立当前产品能力与已批准目标架构的覆盖矩阵。
- 调查实现、CI、运行环境和 PR 状态，区分已实现、部分实现、设计中、未开始及阻断。
- 识别最高价值和最高风险工作，而非按目录或文档数量排序。
- 提出分阶段 Milestones / Requirements / Plans，标注依赖、风险、估算依据和需人类决策项。
- 确认后续阶段可验证的成功标准。

Change history:
- 2026-12-06 — 首个 dogfooding Goal 建立；初始授权限于开发管理文档和项目调查/规划。
- 2026-12-07 — 登记 DEV-REQ-001/002、DEV-WI-001/002、DEV-TASK-010–014 和两项 owner-discussed working directions；均保持 Proposed / approval pending。
