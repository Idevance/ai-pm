# Project: Artifact

- Project key: `artifact`
- Repository: [luqizheng/smark-artifact-service](https://github.com/luqizheng/smark-artifact-service)
- Initial default branch: `main` (GitHub 元数据已核验)
- Relationship: AI-PM 的通用 Artifact 服务集成项目

## Purpose

提供通用 Artifact 的存储、不可变版本、内容哈希、引用和访问能力，供 AI-PM 的非 Git 交付及相关业务流程使用。

## Integration Boundaries

- Artifact Service 是文件/产物基础设施，不取代 AI-PM Task、Run、Delivery、Review、Acceptance 的业务权威。
- Artifact 记录本身不等于 Task Delivery 已提交或已验收。
- Artifact 引用应绑定明确版本/内容哈希，并保留来源与授权上下文。
- Mermaid 等特定可视化的生成/预览职责遵循 AI-PM 已确认的产品架构，不在此项目登记中擅自扩张。

## Current Status

`Not yet assessed`. DEV-TASK-001 将核对当前 API/SDK、AI-PM adapter、鉴权授权、版本语义、CI 和端到端交付链。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-001
- 待补充：AI-PM 对接版本、Artifact→Delivery→Review/Acceptance 证据、非 Git 交付验收。
