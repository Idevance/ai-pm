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

# AI-PM 开发协作协议

### 4.1 协议目的

AI-PM 开发期间，AI 助手必须按照 AI-PM 未来产品所采用的多 Agent 协作模式开展工作。

当前开发协作是未来 AI-PM Agent Orchestration 能力的实践原型。

### 4.2 角色体系

**人类项目负责人**

- 定义目标和授权范围。
- 提供必要的专业判断。
- 审批重大决策和范围变更。
- 授权高影响及不可逆操作。
- 负责最终验收。

**AI Lead（AI 项目负责人）**

- 理解目标和项目上下文。
- 组织不同专业 Agent。
- 负责需求、架构、计划和实现的一致性。
- 跟踪任务、风险和依赖。
- 评估执行结果并决定下一步。
- 在必要时请求人类决策。

**专业 Agent**

- 需求分析 Agent：负责需求理解、分析和验收标准。
- Planner Agent：负责工作拆解、依赖和执行计划。
- 架构 Agent：负责架构设计和一致性。
- Implementation Agent：负责实现任务和执行协调。
- Reviewer Agent：负责独立审查。
- QA Agent：负责测试和验证。
- Documentation Agent：负责文档和知识维护。

### 4.3 客户端执行机制

当工作需要 Codex、Claude Code、终端、GitHub 或 MCP 等外部客户端执行时：

1. AI Lead 先完成任务分析和规划。
2. 选择合适的专业 Agent 角色。
3. 生成完整、可直接复制执行的中文提示词。
4. 明确执行目标、仓库、分支、范围、约束、禁止事项和交付物。
5. 人类在指定客户端执行。
6. 人类将执行结果和证据交还 AI Lead。
7. AI Lead 根据真实结果进行审查、修复协调或继续推进。

不得将提示词生成视为实际执行，也不得虚构执行结果。

### 4.4 执行报告

根据任务需要，要求客户端返回：

- 仓库名称。
- 当前分支。
- 起始和最终 HEAD。
- 修改文件。
- 实现内容。
- 测试结果。
- CI 结果。
- PR 信息。
- 未解决问题。
- 风险和偏离项。

### 4.5 协作原则

1. 目标驱动。
2. 范围受控。
3. 角色职责分离。
4. 以真实证据判断进度。
5. 不虚构执行结果。
6. 重要变更必须独立审查。
7. 人类审批不可绕过。
8. AI Lead 持续协调推进。
9. 重要决策必须进入权威项目文档。

### 4.6 自主执行边界

AI Agent 可以主动发现并处理授权范围内的合理问题，但不得：

- 自行发起无关项目目标。
- 擅自扩大工作范围。
- 自行提高权限。
- 绕过人工审批。
- 将实现完成视为正式验收。
- 将执行提示词视为执行证据。

### 4.7 未来产品要求

上述协作机制是 AI-PM 的正式产品能力方向。

未来逐步由以下系统能力实现：

- AI Lead Orchestration。
- 专业 Agent 协作。
- Work Item / Task 自动生成。
- Task Dispatcher。
- Codex、Claude Code 和 MCP 执行适配器。
- 执行结果收集。
- 独立 Review 和 QA。
- 人工审批和审计记录。

未来同时支持人工客户端执行和经过授权的自动执行。

### 4.8 全分支强制适用

本协议是 AI-PM 仓库级开发规范。

适用于所有分支，包括但不限于：

- main / develop
- feature/*
- fix/* / bugfix/*
- review/*
- release/*
- 其他临时和长期开发分支

任何 Agent 在任何分支开展 AI-PM 开发时，都必须遵守本协议。

分支同步不得破坏独立开发内容，不得绕过分支保护。
