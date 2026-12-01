# WP-AI-PM-TEST-ARCHITECTURE-01 — 全仓测试架构审计与提速改造规划

- 仓库：`luqizheng/ai-pm`（本任务唯一目标）
- 审计基线：`master` @ `3e5e56d38bc3cc94c5afec3c7471538648fc1e94`
- 审计分支：`docs/wp-ai-pm-test-architecture-01-audit`
- 日期：2026-12-01
- 阶段：只读审计与改造规划；本文件不代表已实施代码改造或已实测全量耗时

## 1. 目标与硬约束

本任务的目标是在不降低业务逻辑测试覆盖率、不减少断言、不改变生产行为的前提下，减少不必要的 PostgreSQL 建库、Migration、连接池、文件系统和外部服务开销。

硬约束：

1. 只修改 AI-PM 仓库；不得把 LMMS、SEM、Artifact Service 的代码或测试纳入本任务。
2. 业务逻辑测试运行真实业务代码；替换的是持久化/外部边界，不是被测业务逻辑。
3. PostgreSQL 仍是生产数据库。SQL、约束、事务、锁、隔离、并发、迁移、租户隔离等必须保留真实 PostgreSQL 验证。
4. 不得把所有测试粗暴改成 Mock；优先使用有状态 InMemory Fake，Mock 仅用于验证明确的交互/故障注入。
5. 不得为了 Fake 而破坏事务原子性、幂等性、并发控制、权限边界或审计行为。
6. 遵循 `AGENTS.md` 与 `docs/architecture/engineering-lifecycle-policy.md`：项目尚未正式发布、无生产历史数据；允许直接重构，但必须检查引用、保持空库初始化和工程质量。
7. 每个改造批次独立提交、可回滚、可验证；不触碰现有未完成 UIUX 等 PR 分支和工作区。

## 2. 当前仓库测试资产盘点

### 2.1 技术与规模

| 范围 | 当前观察 |
|---|---|
| Rust | Cargo workspace：`crates/*` + `apps/*`；核心使用 Tokio、SQLx 0.8、PostgreSQL |
| 前端 | Vue 3 + Vitest；Playwright E2E 独立配置 |
| Rust 测试文件 | 当前 master 递归 Git tree 中，位于 `tests/` 目录的 Rust 文件 216 个（包含 common/辅助模块，不等于测试用例数） |
| 前端单测文件 | 当前 master 中 `ai-frontend/` 下 `.test.* / .spec.*` 文件 254 个（文件数，不等于测试数） |
| DB 测试 | 多个 crate 的测试和源码内测试使用 `#[sqlx::test]`，大量测试依赖真实 PostgreSQL |
| 前端 E2E | Playwright 多套配置（p0/p1/flow/chain/team），应与 Vitest 单测分开计时和执行 |

历史审计文档 `docs/architecture/runner-codebase-baseline-assessment.md`（2026-11-20）记录过 1,275 个 `#[sqlx::test]`、77 个 `#[tokio::test]`、505 个 `#[test]`，以及约 140 个 Playwright test。该文档基线早于本次审计 HEAD，数字仅作历史规模参考，不能冒充 2026-12-01 的精确当前计数。后续实施前应在当前 checkout 用统一脚本重新计数并归档原始输出。

### 2.2 已有提速机制（必须保留并核验）

仓库不是从零开始做测试提速，已有两项重要机制：

1. `scripts/cargo-test.sh` 使用 cargo-nextest 跨测试二进制全局并行，并把 TEMP/TMP 指向系统临时目录。
2. `crates/pm-infrastructure/examples/seed_test_template.rs` 在本地测试库预建 PostgreSQL `template1`，使 `#[sqlx::test]` 创建的测试库直接克隆已迁移模板，跳过每例 Migration。README 记录单 schema 用例由约 5.15s 降至约 0.33s。

这些优化显著降低了 DB 测试固定成本，但它们仍然创建真实数据库；业务逻辑用例数量继续增长时，建库、连接、资源竞争和清理仍会成为成本。模板库只允许本地 dev/test 集群使用，不能扩大到生产或共享实例。

### 2.3 已知测试运行纪律与问题

- `AGENTS.md` 明确要求 Q10 三个竞态测试（`q10_race_closure`、`q10_r3_snapshot_check`、`q10_classify_matrix`）从多包并行全量中排除、单独执行；原因是并行 DB 资源竞争可能导致轮询挂死。
- 当前 `scripts/cargo-test.sh` 默认分支实际执行 `cargo nextest run --workspace --no-fail-fast`，未体现上述 Q10 排除规则；与 `AGENTS.md` 存在执行入口不一致。此项应优先修正并补脚本级验证，不能让常用入口违反仓库测试纪律。
- `AGENTS.md` 明确规定 Docker Desktop 本机端口映射必须使用 `127.0.0.1`，禁止 `localhost`；错误解析到 IPv6 loopback 曾导致 SQLx 测试耗时从秒级膨胀到分钟级。
- 被强制终止的 SQLx 测试可能遗留 `_sqlx_test_*` 数据库；测试运行器需有可观测的清理/诊断方式，不能静默吞掉。
- `ai-frontend/vitest.config.ts` 将 Playwright `e2e/**` 排除在 Vitest 外，单测超时设置为 20s。前端 CI 当前包含依赖安装、token/i18n、typecheck、Vitest、lint、build；不能将前端 CI 成本误算为 Rust 单测成本。

## 3. 当前数据访问架构对测试的影响

### 3.1 已有 Repository Port，但覆盖不完整

当前已有 `crates/pm-application/src/repo/`，port trait 放在 pm-application，PostgreSQL 实现在 pm-infrastructure。可见模块包括：

- AcceptanceReadRepo
- AiTeamMonitorRepo
- BaselineRepo
- CognitionRepo
- CustomerRepo
- DesignGuardRepo
- GuardQueryRepo
- IdentityRepo
- KbPcQueryRepo
- PlatformOpsRepo
- RunRepo
- MemberRepo
- PmListRepo

已有模式可复用，不应另起一套平行 DAL。部分 API handler 已经通过这些 port 访问数据。

### 3.2 主要缺口仍在 pm-application 内部

当前 `pm-application/Cargo.toml` 的生产依赖仍包含 SQLx；`pm-application/src` 中大量应用服务直接持有 `PgPool` 并执行 SQL。历史后端重构任务书（2026-11-11）记录约 1,325 处 SQL 调用；该数字是历史盘点值，实施前需按当前 HEAD 重新扫描。

这意味着不少被称为 application/service 的测试实际上同时覆盖业务逻辑与 PostgreSQL 持久化。它们不能通过简单增加 `ITokeStore` 就自动变成内存测试，需要先按业务聚合/事务边界识别可替换的依赖。

### 3.3 不建议的做法

- 不建议每张表都机械创建一个 Store 接口。
- 不建议把 `PgPool` 全局替换成一个巨型 `IDataStore`。
- 不建议将事务中的多表写入拆成多个无事务 Store 调用。
- 不建议用 InMemory Fake 声称验证了 SQL constraint、事务回滚、行锁、SKIP LOCKED、CAS 或并发正确性。
- 不建议所有测试都依赖 Mock Framework；复杂状态行为优先用可复用、行为明确的 Fake。

## 4. 建议的目标测试分层

| 层 | 被测内容 | 数据依赖 | 必须验证的内容 |
|---|---|---|---|
| L0 Domain / Pure Unit | 纯规则、值对象、状态机、转换、校验 | 无 DB；纯内存 | 全部分支、边界、错误语义 |
| L1 Application Service | 应用服务编排、权限/策略决策、业务流程 | InMemory Fake Ports + 必要外部 Fake | 真实业务代码、状态变化、调用顺序、幂等和失败路径 |
| L2 Repository Contract | Repository 对外行为 | 同一契约套件分别跑 Fake 与 PostgreSQL 实现 | 读写语义、排序/分页、缺失记录、唯一冲突、更新语义 |
| L3 PostgreSQL Integration | SQL 与数据库语义 | 真实 PostgreSQL | CRUD、FK/UNIQUE/CHECK、JSONB、事务/回滚、锁、并发、隔离、租户边界、Migration |
| L4 API / System E2E | REST/MCP/Worker/Runner 关键跨层流程 | 真实服务与 PostgreSQL；必要外部服务可用确定性测试替身 | HTTP/MCP 契约、认证授权、关键端到端状态链 |

覆盖原则：业务行为主要由 L0/L1 快速测试高频验证；数据库语义由 L2/L3 精准验证；L4 只保留真正需要跨层证明的关键路径。迁移测试不能因引入 Fake 而删除。

## 5. Store / Port 改造策略

1. 先选一个低耦合、事务边界清晰的垂直切片做试点；不得直接全仓替换。
2. 复用现有 `pm-application/src/repo/` 端口体系，缺失时按聚合/用例职责增加 trait；PostgreSQL 实现继续放在 pm-infrastructure。
3. 先明确每个 Port 的事务语义：单操作、同一事务多操作、幂等写、乐观锁/行锁等。跨多个 Repository 的原子写入需要显式 UnitOfWork/事务上下文设计，不得靠 Fake 掩盖。
4. 对应增加 InMemory Fake：内存 HashMap/有序集合存储实体，确定 ID、排序、分页、唯一键、版本/CAS、删除和错误语义；每个测试实例独立，不写磁盘、不创建 DB。
5. 为每个 Port 建立共享 Contract Tests：相同的行为用例运行 Fake 与 PostgreSQL 实现；数据库专属语义仍由独立 PG Integration Tests 负责。
6. 对业务服务测试迁移时，保留原有场景与断言；先把测试拆分为「业务行为断言」和「数据库行为断言」，再将前者迁入 Fake 路径，后者留在 PG 路径。不得将一个混合测试简单删除或降级为 Mock expectation。
7. `ITokeStore` 仅作为命名示例。是否需要 TokenStore 应由 AI-PM 实际 Token 持久化边界决定，不假定它是本仓核心聚合或第一个改造对象。

## 6. 实施阶段与顺序

### Phase 0 — Baseline 与运行器纪律（优先）

- 在当前 HEAD 固化测试计数脚本：Rust test attribute、测试文件、测试目标、SQLx 测试、Vitest、Playwright 分层计数。
- 采集全量与分层测试耗时：cargo-nextest 各 profile、DB 用例、Q10、Vitest、Playwright；至少重复 3 次，记录中位数与机器/数据库配置。
- 修正 `scripts/cargo-test.sh` 与 `AGENTS.md` 的 Q10 规则不一致；明确 fast / db-integration / q10 / e2e 命令。
- 输出耗时 Top N 测试目标与数据库连接/建库/Migration 固定成本，不凭感觉选择试点。

### Phase 1 — Port/Fake 基础设施与试点

- 选择一个真实业务域作为试点（根据 Phase 0 的耗时、依赖复杂度和事务边界选定）。
- 建立 Fake Store 测试支持模块与统一 Test Data Builder。
- 增加 Port Contract Tests，验证 Fake 与 PG 实现的共同语义。
- 把试点业务服务的纯逻辑/编排测试迁为 InMemory；保留 PG CRUD/约束/事务测试。
- 证明测试耗时下降、断言数不减、业务覆盖不降。

### Phase 2 — 按域迁移

- 以业务聚合和事务边界分批推进，不按表名机械切割。
- 每批完成：Port + PG 实现 + Fake + Contract Tests + 业务测试迁移 + 原 PG 专属测试保留 + 依赖方向检查。
- 不新增兼容层；旧实现确认无引用后直接删除。
- 逐步减少 pm-application 生产代码对 SQLx 的直接依赖，但只有在该域完整迁出 SQL 后才调整 crate 依赖。

### Phase 3 — CI 与测试入口收敛

- CI 分为快速门禁、PG Integration、Q10 concurrency、E2E。
- 快速门禁默认执行 L0/L1，不依赖 PostgreSQL；PG 集成仍作为必需门禁，可按变化范围/CI 阶段组织，但不能被省略。
- Q10 独立执行，避免与全量多包并行争抢 DB。
- 保留 nextest、template1 机制，加入耗时趋势与失败诊断。
- 对比基线与最终中位数、CPU 时间、DB 建库次数、Migration 次数。

## 7. 验收标准

### 正确性（硬门槛）

- [ ] 原有业务场景和断言逐项映射到新测试；无无故删除、跳过或弱化。
- [ ] L0/L1 使用真实业务代码与 InMemory Fake，不连接 PostgreSQL、不运行 Migration、不写磁盘。
- [ ] L2 同一 Contract Tests 覆盖 Fake 和 PostgreSQL 实现。
- [ ] L3 覆盖 SQL CRUD、约束、事务、回滚、锁、并发、租户隔离、Migration。
- [ ] L4 关键 REST/MCP/Worker/Runner 流程仍有真实跨层验证。
- [ ] 空库 Migration 与部署初始化仍通过。
- [ ] 权限、租户隔离、审计、幂等、CAS、执行权唯一性没有回归。
- [ ] CI 与本地命令遵守 Q10 单独执行纪律。

### 性能（需实测，不预设倍数）

- [ ] 报告改造前后各测试层中位数与总耗时。
- [ ] L0/L1 快速测试无需数据库服务即可运行。
- [ ] 业务逻辑测试的 PostgreSQL 建库次数显著减少。
- [ ] 总测试覆盖不降，完整 CI 仍运行全部必要层级。
- [ ] 记录慢测试 Top N 与回归阈值。

## 8. 审计结论

1. 用户提出的方向正确：将业务逻辑测试与 SQL 持久化测试分离，能够减少大量重复 PostgreSQL 测试固定开销。
2. AI-PM 已有 Repository Port 基础，但覆盖不完整；当前 pm-application 仍有大量 SQL 直接访问，Fake 化需要按域改造，而不是简单替换测试夹具。
3. 仓库已经有 nextest + template1 的 DB 测试提速；应保留。下一阶段主要收益来自把不需要数据库的业务测试从 SQLx 测试中拆出来。
4. Q10 运行器规则存在文档与脚本不一致，应先修复。
5. 推荐顺序：**Phase 0 → Phase 1 试点 → Phase 2 分域迁移 → Phase 3 CI 收敛**。在 Phase 0 完成当前基线和耗时画像前，不指定 TokenStore 或其他域作为试点。

**当前状态：AUDIT DRAFT / READY FOR REVIEW。** 本次仅审计仓库结构、配置和既有文档；没有执行本机测试、没有测量当前全量耗时、没有改生产代码。
