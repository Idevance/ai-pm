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

`Discovery in progress`. Artifact README 描述独立元数据/不可变版本服务，文件正文由 LMMS File Service / RustFS 管理；AI-PM manifest 声明 idevance-artifact-client 0.1（AI-PM workspace 本地 crate）。当前有两个 Open Draft PR（worker heartbeat 生命周期修复、复杂度边界文档）。Artifact plan 记录内网发布路径，并提示 v* tag workflow 存在公网镜像/latest 发布风险。详见 DEV-TASK-004。

## Evidence / Follow-up

- DEV-GOAL-001 / DEV-TASK-004
- 关键待核验：SDK 实际包名/版本、委托 claims/JWKS、File Service 上传下载、Artifact→Delivery→Review→Acceptance、公开 release workflow 风险。
