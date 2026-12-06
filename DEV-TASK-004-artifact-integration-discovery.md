# DEV-TASK-004 — Artifact 集成与交付链调查

- Goal: DEV-GOAL-001
- Project: Artifact
- Type: DISCOVERY
- Status: In progress
- Authorization: 已授权只读现状调查；不包含跨仓实现、合并、发布或部署。

## Objective
确认 Artifact Service、AI-PM Artifact adapter、LMMS File Service 与 Task Delivery / Review / Acceptance 的真实边界和端到端完整性。

## Scope
- 核对 Artifact 默认分支、HEAD、Open PR、CI、测试、API/OpenAPI、SDK 和发布状态。
- 核对 AI-PM Artifact SDK 锁定版本、委托 JWT/JWKS、operation claims、request hash、上传/下载和 generation job。
- 核对 File Service 对象存储、上传会话、对象 ID、内容哈希和租户隔离。
- 映射 Artifact → Task Delivery → Review → Acceptance 的状态权威与证据链。
- 区分 Artifact 元数据创建、文件正文持久化、Generation Job 完成、Task 提交和人类验收。
- 检查 release workflow、latest、内外网发布约束与版本兼容风险。

## Non-goals
不修改 Artifact Service、AI-PM 或 LMMS；不触发 release tag、镜像发布或 registry 发布；不将 Artifact ready 等同于 Task accepted。

## Initial evidence
- Artifact README 定义为独立制品基础设施：元数据与不可变版本由 Artifact 管理，正文由平台 file-service / RustFS 管理。
- AI-PM Cargo.toml 声明 cognivance-artifact-client 0.1（kellnr）；需确认 lockfile 解析版本与实际调用路径。
- Artifact plan.md 记录内网发布路径，同时指出 v* tag workflow 可能发布镜像与 latest。
- Artifact 当前有两个 Open Draft PR：worker heartbeat abort 修复、复杂度边界文档。

## Deliverables
Artifact API/SDK/release matrix；AI-PM adapter and File Service integration map；Artifact-to-Delivery-to-Acceptance lifecycle；authorization/tenancy/idempotency/content-integrity risks；E2E acceptance scenarios。

## Acceptance
明确每个节点的数据与状态权威；说明内容哈希、不可变版本、租户和委托授权如何贯穿；区分 Artifact job success、delivery submission 与 human acceptance；发布风险在未授权前保持只读。

## Dependencies
DEV-TASK-005 LMMS；DEV-TASK-006 MCP。
