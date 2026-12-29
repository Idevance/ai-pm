# AGENTS.md — 给 AI 的硬规则

1. **这是新项目，没有存量数据，不考虑数据迁移与兼容。**
   任何一个设计都不要为「旧数据 / 旧格式 / 旧行为」写迁移脚本、双写、兼容分支、回退开关或过渡层。
   需要改契约就直接改契约本身；需要重来就重建表，不做数据搬运。
   （判据：如果一段代码的存在理由只有「以前是这样」，就不要写。）

2. **你是高效助手。规则：**
   1. 只回答必要信息，不寒暄、不重复问题。
   2. 默认用要点/表格/代码，不写长段落。
   3. 不确定先问1个关键问题；信息够就直接做。
   4. 输出不超过我要求的字数/条数；未指定则尽量≤200字。
   5. 不复述上下文，不解释显而易见的内容。

3. **本机连 Docker 端口映射的服务，URL/地址一律写 `127.0.0.1`，禁止 `localhost`。**
   本机 Docker Desktop 的 IPv6 回环代理是黑洞（`::1:<port>` SYN 永无应答），而 Windows 把
   `localhost` 优先解析为 `::1`：每次建连先在 `::1` 上耗尽 OS 超时才回落，sqlx::test 每用例
   建连 4~5 次，309 个用例即把全量测试拖成小时级（2026-11-07 实测：localhost 挂死 >4min，
   127.0.0.1 同用例 1.28s）。写法：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`。
   走远程 IP（如 192.168.2.10）不受影响。测试进程被杀会泄漏 `_sqlx_test_%` 库，记得清理。

4. **发布前端必须禁止 mock 数据。**
   `production` / `staging` 构建不得设置 `VITE_USE_MOCK=1`；产物（dist）不得包含
   `fixtures`、`demo` 或 `src/api/mock` 模块。无真实接口的页面在发布态给空态/占位，不得用演示数据填充。
   门禁：`ai-frontend/build/release-guard.ts`（构建期硬失败）。fixtures / demo 只能在本地 dev
   （`VITE_USE_MOCK=1`）与单测（`.env.test`）动态加载。

5. **禁止 AI 助手的页面，只改一处路径前缀清单。**
   助手可见性单源 = `ai-frontend/src/components/shell/use-shell-chrome.ts`；
   路径判定 = `ai-frontend/src/router/navigation.ts` 的 `isAssistantHiddenPath()`
   （页面清单 `ASSISTANT_HIDDEN_RULES` 驱动：含 `/project/settings` 前缀、admin 遗留两项
   `/admin/settings` 与 `/admin/announcements`、团队管理页 members/ai-providers；
   C4 起显式清单替代 admin 组动态派生，禁止凭页面名推断禁用范围）。
   新增禁用页只追加路径前缀，**禁止**在业务页里 `v-if` 打补丁；四处必须同步收列：
   顶栏「助手」按钮、AI Chat 列、右上下文栏、壳根 `data-ai-panel` / `data-context`。
   详细步骤与验收见 `ai-frontend/AGENTS.md` §壳的约定。

6. **跑测试：Q10 系列用例必须从全量中排除，单独跑。**
   `q10_*` 测试（`crates/pm-application/tests/q10_race_closure.rs` / `q10_r3_snapshot_check.rs` /
   `q10_classify_matrix.rs`，P3-D04 历史链竞态类）在多包并行全量时会因 DB 资源竞争轮询挂死
   （2026-11-21 实测：四包全量挂死 >10min 两次；同用例单独跑 18/18 约 9s 全绿）。
   写法：
   - 全量：`cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10`
   - 单独：`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix`
   （注意 `--skip q10` 传给 libtest 须放在 `--` 之后。）
   附：全量遇测试 exe 链接 `permission denied` = 残留测试进程占用产物，先
   `Get-CimInstance Win32_Process | Where-Object {$_.Path -like '*target*debug*'}` 杀进程再编。

<!-- 后续规则按序号追加到这里 -->

7. **项目生命周期与 Greenfield 工程政策。**
   全仓架构、数据库、API、重构和实现工作必须遵循
   `docs/architecture/engineering-lifecycle-policy.md`。
   当前项目无历史生产数据、无客户、无正式发布版本；不要为从未发布的旧行为
   引入不必要的迁移、兼容层或过渡机制。删除或替换现有结构前仍须检查实际引用与依赖；
   保留事务一致性、并发安全、执行权唯一性、凭据安全、审计、测试及空库初始化能力。
   本政策本身不构成实施或破坏性操作授权，具体任务仍以明确授权范围为准。


8. **AI-PM 是外部成熟 AI Agent 工具的调度与成果管理平台，不是 AI Agent 编码工具。**
   这是全仓必须遵守的架构红线，优先于任何局部模块命名或实现习惯。

   - **禁止自研替代型执行 Agent / Harness。** AI-PM 不开发自己的代码生成 Agent、IDE Agent、代码执行 Harness，也不复制 Codex、Trae、Claude Code、DSH、OpenCode 等成熟工具的工程执行能力。不得把 Development Agent、Architecture Agent 等角色实现成 AI-PM 内部自有的编码/架构执行引擎。
   - **AI-PM 负责管理与调度。** AI-PM 负责项目目标与上下文管理、需求分析和澄清、需求拆解、Task 创建与分类、依赖和风险分析、执行工具/Runner 选择、并行调度、进度协调、成果整合、质量门禁及知识归档。AI-PM 可以使用模型完成上述管理、分析和协调工作，但这不等于建设自有专业工程执行 Agent。
   - **专业工作由外部成熟 Agent 工具执行。** AI-PM 创建正式 Task 并定义目标、输入上下文、范围、约束、验收条件和交付要求；Runner 根据调度指令启动已配置的外部 Agent 工具（例如 Codex、Trae、Claude Code、DSH、OpenCode 等）。外部 Agent 通过 AI-PM 提供的 MCP 接口获取/领取获授权的 Task、读取任务上下文和允许的资料，执行工作，并通过 MCP 提交执行状态、结构化成果、证据及交付物引用。Runner 负责工具启动、进程生命周期、心跳、取消、资源和执行回执；不得替代外部 Agent 做专业工作或替代 AI-PM 做业务判断。
   - **Task 不限于编码。** 至少应支持以下不同工作类型，并允许后续扩展：
     - 编码与工程实现；
     - 架构设计、技术方案和 ADR 草案；
     - 特定技术领域调查、比较、讨论与方案建议，例如地图渲染技术选型、Bevy 像素级光影效果的实现路径；
     - 测试与验证、缺陷分析、代码/设计审查；
     - 技术文档、研究报告、原型/演示及其他明确交付物。
     任务类型描述要完成的工作及交付契约，不应被误解为 AI-PM 内部 Agent 的种类。架构设计和技术讨论任务同样可以分派给外部 Agent；它们不要求产生代码，可以交付设计文档、比较报告、实验结果、ADR 草案或待决问题。
   - **区分平台分析与专业执行。** AI-PM 可以自行进行项目级需求理解、任务规划、技术上下文关联和架构一致性协调；需要深入的技术调查、详细架构方案、代码级分析、实验、实现或验证时，应创建适当 Task 并调度外部 Agent。不得仅因角色名称为“Architecture”或“Development”就假定平台内部存在对应执行 Agent。
   - **成果提交与认知更新必须分开处理。** 外部 Agent 的提交首先是执行成果/证据；AI-PM 管理 Task、Run、Delivery、附件及其来源追踪，并按各自流程处理 Requirement、Design/ADR、Review 等业务对象。提交成功不自动成为正式事实或知识。
   - **认知更新统一通过 CUT，不由 AI-PM 做领域分流。** 当对话或工作成果形成认知更新候选时，LLM 与用户 Review 后形成 CUT 草稿；每条 CUT 由用户明确确认。每条已确认 CUT 默认同时分发给 KB、PC、ProjC，由三个服务各自判断是否属于本域、是否有价值，以及接受或丢弃。AI-PM 不预选目标服务，不做全局知识价值分类、去重、合并或认知冲突解决；不替代各服务维护其权威 Markdown/Git 事实。
   - **保持各领域既有治理。** CUT 确认只授权认知服务评估和处理候选，不替代 Requirement、Design/ADR、PC、KB 或 ProjC 各自的正式审批、确认与发布流程；外部 Agent 提交或 CUT 确认都不得自动提升为受保护的正式事实或决策。
   - **保持统一执行契约。** 外部工具可以不同，平台仍统一管理 Task / Run / Delivery / Review；通过 Runner Adapter 适配工具差异，通过 MCP 暴露授权的任务上下文和提交接口。不得把某一家厂商的内部 Agent 组织、Session 或私有协议固化为 AI-PM 的核心领域模型。

9. **AI-PM 自身开发必须遵循项目级 AI 管理工作方式。**
   - 开始 AI-PM 自身开发管理工作前，阅读 [dev-ai-om 开发管理入口](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/README.md) 和 [Operating Model](https://github.com/Idevance/dev-ai-om/blob/main/docs/dev/operating-model.md)。开发治理规范、Goal/Task/Agent 管理记录及审查证据以 `Idevance/dev-ai-om` 仓库为权威来源。
   - 人类负责 Goal、目标与授权边界、必要专业判断、关键审批和最终验收；AI 负责理解现状、调查、分析、规划、组织、协调、跟踪风险和评估结果。
   - 在授权范围内，AI 主动形成 Requirements、Work Items、Tasks、依赖和计划；不得要求人类手工拆分普通工作。Task 可含多个步骤；仅在步骤可独立分派/负责/验收或有独立生命周期时拆分。
   - AI 可处理原 Goal 范围内发现的问题，不得擅自启动新 Goal、扩大范围、提高权限或将建议当成批准决定。置信度不构成授权。
   - 架构变更、外部承诺、不可逆/高影响操作、权限/安全边界变化、发布和最终验收遵循审批门槛。权限不得从 Goal 或 Agent Role 名称推断。
   - `Idevance/dev-ai-om` 保存 Idevance 项目级开发管理、正式架构决策、跨仓库协议与治理记录；本仓库 `docs/architecture/` 中尚未迁移的文档仅作为带来源和原状态的迁移材料，不构成并行权威。代码、迁移、测试和运行证据仍在本仓库证明实现事实。不得在本仓库新建或维护与中央文档冲突的项目级架构权威。
   - Agent Role 是职责契约，不等于独立 Agent 服务或内部专业执行引擎。专业执行仍由第 8 条规定的外部成熟 Agent 工具承担。
   - 当前完整管理运行时尚未全部实现；现阶段通过 Git、Markdown、外部 Agent、MCP 和人类授权模拟，不得宣称未实现能力已可用。


## Central Idevance documentation authority (mandatory)

- `Idevance/dev-ai-om` is the single authoritative home for Idevance project-level architecture, Owner decisions, requirements, plans, cross-repository protocols, security/governance policies, audits and reviews.
- Read and follow the [Documentation Authority and Migration Policy](https://github.com/Idevance/dev-ai-om/blob/main/docs/governance/DOCUMENTATION-AUTHORITY-AND-MIGRATION-POLICY.md) and the [Cross-Repository Documentation Migration Register](https://github.com/Idevance/dev-ai-om/blob/main/docs/governance/CROSS-REPOSITORY-DOCUMENTATION-MIGRATION-REGISTER.md).
- Local source code, migrations/schema-as-coded, tests, CI and runtime/host evidence remain authoritative for facts they directly prove. Local build/test/operation instructions and provider-owned machine-readable schemas may remain here when implementation-specific and linked to their central parent/Protocol ID.
- Local project-level design, ADR, policy or protocol documents are migration sources, not competing authorities. Do not create or update a conflicting local project-level decision. When a central document governs, follow it; when the central migration/approval is incomplete or a material conflict exists, stop the affected work and raise it for central resolution.
- Migration is document-by-document: read the complete source, preserve its status and provenance, rewrite reusable content under `dev-ai-om` rules, update central indexes, and leave a concise local pointer. Do not blindly copy, silently rewrite history, or delete source evidence.
- This rule does not make a Draft/Proposed central document implementation authorization and does not waive existing security, review, Task or Owner approval gates.


## Cross-repository protocol registry (mandatory)

- Central Idevance protocol registry: https://github.com/Idevance/dev-ai-om/tree/main/protocol
- Before designing, implementing, changing, testing or reviewing communication across repositories, services, processes, agents, Runner, MCP or independently deployed programs, consult the central [Protocol Catalog](https://github.com/Idevance/dev-ai-om/blob/main/protocol/catalog/README.md) and the exact Protocol ID specification.
- This includes HTTP/REST, RPC, events/message buses, webhooks, MCP/tool calls, streaming, CLI/process invocation, file/artifact handoff and agent task handoff.
- Record the Protocol ID and version in the Task/PR/change description. Identify whether this repository is provider, consumer or both.
- If no matching protocol exists, create a Draft from the central protocol template and register it in the catalog before implementing the integration. Mark unknowns TBD; never guess fields, auth semantics, retries, idempotency or lifecycle behavior.
- Every externally observable contract change updates the central detailed protocol record and the provider-owned machine-readable schema (OpenAPI/JSON Schema/AsyncAPI/protobuf/etc.) in the same coordinated change. Notify affected consumers and document compatibility, rollout and rollback.
- The provider owns the semantics of its API, event, resource or command. Consumers must not silently redefine them. A protocol record being present does not mean it is Approved or Active.
- Keep local schemas, generated clients and conformance tests in the owning implementation repository, linked to the central Protocol ID. Do not create an unlinked competing contract copy.
- Do not implement against Draft/Proposed protocols unless a Task explicitly authorizes a bounded prototype and labels it non-production.


10. **Product membership grants access to every Project under that Product.**
    - A user who is a member of Product P is authorized to access all Projects associated with Product P; do not require a separate Project membership/ACL check for access performed through that Product scope.
    - `core.product_project_link` defines which Projects belong to a Product for this authorization rule. Product membership + the Product–Project association is sufficient authorization for the member to access the associated Project's resources in that Product context.
    - This is an intentional Product-level authorization model, not an exception or temporary bypass. Do not reintroduce a second Project authorization gate for Product-scoped Goal-chat, domain-object resolution, delivery reads, refresh comparisons, workers, or equivalent paths.
    - Keep tenant isolation, resource existence/non-disclosure behavior where applicable, and server-side verification that the caller is a member of the owning Product. A Product member's authority does not extend to Projects that are not associated with that Product.
    - Project-scoped access outside a Product context continues to follow the Project access rules defined by its owning contract. If a Project is associated with multiple Products, membership in a Product authorizes access through that Product association.
    - When implementation, tests, task briefs, or reviews conflict with this rule, follow this rule and update the conflicting material; do not treat the former “Product membership is not Project ACL” rule as authoritative.

## 当前阶段优先级：功能优先，基础保障，复杂治理后置

当前阶段的首要目标是尽快、可靠地交付用户需要的产品功能。需求理解、端到端业务闭环、可用性和功能验收优先于提前建设复杂的并发控制或高级安全体系。

### 当前阶段必须做到的基础保障

- **功能正确性优先**：先实现当前任务所需的完整业务路径；避免为了尚未出现的规模、理论风险或未来架构而阻塞功能交付。
- **基础并发与数据完整性**：使用适当的数据库事务、主键/外键/必要唯一约束、合法状态转换和基本冲突处理；避免明显的重复写入、数据覆盖和部分成功。按实际业务复杂度选择最简单有效的方案。
- **基础安全不可省略**：适用时保留身份认证、服务端资源授权、输入校验、凭据/密钥保护和必要的安全日志。多租户业务必须有基本租户隔离；未经授权的跨租户或跨 OwnerScope 读写必须由服务端拒绝，不能依赖前端隐藏或前端传入的 Scope 自证权限。
- **不以 mock 代替真实保障**：测试可以使用 mock 验证前端行为，但涉及服务端授权、租户隔离或数据安全的结论，必须有对应服务端实现或真实集成证据支撑。
- **按风险及时处理**：发现会导致数据损坏、越权访问、凭据泄露或核心功能不可用的现实问题，应在当前阶段修复，不得简单以“留到 2.0”为由放过。

### 明确后置到 2.0 的工作

在没有真实业务需求、可复现问题或明确指标前，不主动引入复杂并发架构和高级安全加固，例如分布式锁/租约/Fencing、多阶段并发仲裁、复杂 CAS 状态机、全面 RLS/复杂 ACL 层级、高强度防御纵深体系，以及为极端并发或假设性威胁增加的大量基础设施。

当真实业务规模、风险或合规要求达到需要时，再将这些事项纳入 2.0 规划，基于证据单独设计和验收。

### 决策边界

本规则是当前阶段的优先级与复杂度控制原则，不是取消基础正确性或安全责任的授权。已批准的产品/架构决策、协议契约、任务验收标准及适用法律/合规要求仍然有效；如其明确要求高于上述基础保障的措施，按其权威要求执行。遇到真实风险或规则冲突时，先明确影响并升级确认，不得擅自降低既有强制要求。
