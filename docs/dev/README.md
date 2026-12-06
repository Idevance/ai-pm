# AI-PM 自身开发管理

本目录是 AI-PM 自身开发项目的操作记录区，记录目标、规划、工作组织、Agent 分工、执行状态、审查和证据；不是产品运行时数据，也不是正式架构决策库。

## 管理方式
本项目采用 Human-triggered、AI-driven 模式：人类触发 Goal 并定义授权；AI 先理解现状、调查未知项、分析可行性，再形成 Requirements、Plans、Work Items 和 Tasks；AI 在授权范围内组织外部成熟 Agent，跟踪风险、依赖、交付和验证。AI 不得启动新 Goal 或擅自扩大范围。Agent 输出首先是候选成果/证据，不自动成为正式需求、架构决策或已验收交付。完整约定见 operating-model.md。

## 权威来源
| 内容 | 权威来源 |
|---|---|
| 项目目标、范围和管理状态 | 本目录对应 Goal / Plan / Task；授权以人类明确决定为准 |
| 正式产品和架构决策 | docs/product/、docs/architecture/ 及正式索引 |
| 代码实现事实 | 源代码 |
| 自动化验证事实 | 测试、CI、运行证据 |
| Agent 角色职责 | docs/dev/agents/roles/ |
| Agent 实际分配 | docs/dev/agents/assignments/ 和对应 Task |

## 目录职责
| 目录 | 用途 |
|---|---|
| goals/ | 人类触发的工作委托及目标边界 |
| projects/ | DEV-GOAL-001 管理的关联项目与 Git 仓库登记（SEM、Runner、Artifact、LMMS、MCP） |
| requirements/ | 达成 Goal 的条件、能力、约束和验收条件 |
| plans/ | 阶段计划、依赖、顺序、资源与调整 |
| work-items/ | Work Item 索引及关系；不是 Task 容器 |
| tasks/ | Task 契约、执行步骤、状态、交付与验证链接 |
| standards/ | AI-PM 开发管理与外部 Harness 派发标准 |
| agents/ | Agent Role 职责契约、Role Catalog 和 Assignment |
| decisions/ | 开发管理/执行决策；正式架构决策仍写入 docs/architecture/ |
| reviews/ | 独立审查、验证和验收记录 |
| reports/ | 项目状态、风险、进展和管理质量报告 |
| evidence/ | 可核验的执行证据索引 |

## 对象语义
- Goal：一次需要 AI-PM 接管、组织并最终完成的工作委托。
- Requirement：达成 Goal 必须满足的条件、能力或约束。
- Milestone：阶段性交付点，不与 Goal 强制一一对应。
- Task：可分派、跟踪、交付和验收的工作契约；可含多个步骤，仅在步骤可独立分派/负责/验收或有独立生命周期时拆分。
- Work Item：现有统一领域对象注册、关系和活动层，不是多个 Task 的父容器。
- Conversation：交互载体，不等于 Task 或 Work Item。
- Agent Role：职责契约，不等于常驻 Agent 实例或微服务。
- Agent Instance：实际运行的外部 Agent 工具/执行实例。
- Assignment：把 Role 与 Task、Instance、权限和执行窗口绑定。

Task 一级类型沿用 DISCOVERY、ANALYSIS、DESIGN、IMPLEMENTATION、VALIDATION、REVIEW、DOCUMENTATION、OPERATION。

## 生命周期和维护
状态区分 Draft / Proposed / Approved / Active / Completed / Superseded；文件存在不代表已批准。AI 更新记录保留来源和人类确认；Agent 可提交状态与证据，但不能自行批准架构决策、权限提升或最终验收。计划变化记录原因、影响和授权。Task 必须包含目标、范围、输入、约束、验收、交付和授权。重要工作应由独立 Reviewer 审查。

## 当前现实限制
完整项目管理运行时尚未全部实现。本目录现阶段通过 Git、Markdown、外部 Agent、MCP 和人类授权模拟，不得把目标架构或手工流程描述为已上线能力。
