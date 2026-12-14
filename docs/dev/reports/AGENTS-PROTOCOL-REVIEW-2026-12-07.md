# AI-PM AGENTS.md 开发协作协议（§4.1–4.8）独立审查报告

> **审查类型**：只读治理审查（Governance Review）
> **审查日期**：2026-12-07
> **审查基线**：`luqizheng/ai-pm` @ `feat/pdo-03c-conversation-secret-gate` / `0f5ae261cd11aca767015f5aa94f90e8e83356b5`
> **审查对象**：根 `AGENTS.md` 协作协议 §4.1–4.8（提交 `0f5ae261`，+123 行）
> **审查结论**：**CHANGES REQUIRED**（P0×0 ｜ P1×1 ｜ P2×5 ｜ P3×6）
> **报告落盘说明**：按任务书 §7 于客户端交付后，经人类指示 commit & push 落盘至本路径。

---

## A. 审查基线

| 项 | 值 |
|---|---|
| 仓库 | `luqizheng/ai-pm`（远端 `github`，SSH，单远端） |
| 分支 / HEAD | `feat/pdo-03c-conversation-secret-gate` / `0f5ae261cd11aca767015f5aa94f90e8e83356b5`（与任务书一致，已核实） |
| 协议提交 | `0f5ae261` 仅改 AGENTS.md（+123 行，1 文件）——已证实 |
| 工作区 | 审查期间仅 1 个既有 untracked：`.workbuddy/memory/2026-12-04.md`；审查全程零新增变化——已证实 |

**实际检查的文件**：

- 根 `AGENTS.md`（181 行）
- `ai-frontend/AGENTS.md`（261 行）
- `docs/architecture/engineering-lifecycle-policy.md`
- `docs/governance/documentation-governance.md`
- `docs/architecture/smark-pm-architecture-decisions/PA-06-agent-human-collaboration.md`（前 100 行）
- `README.md`、`.test-env.md`、`.gitignore`
- `.github/workflows/` 全部 3 个文件（frontend-ci / pa07-blast-radius / pa08-registry-portability）
- `ai-frontend/src/router/navigation.ts:493-529`
- 远端分支 `github/master`、`github/docs/harness-task-dispatch-contract` 的 `AGENTS.md` 与 `docs/dev/`（README、operating-model.md、role-catalog.md、standards/tasks/reviews 清单）
- 外部依据：agents.md 官网约定页、Claude Code 官方 memory 文档

**未能检查的范围及原因**：

1. **分支保护实际规则**——`gh api repos/luqizheng/ai-pm/branches/master/protection` 返回 403（PAT 无 admin 读权限），存在性与配置**待验证**。
2. **`docs/dev/` 全量内容**——该目录不在本基线分支，仅抽样远端 `docs/harness-task-dispatch-contract` 分支上的关键文件；未逐篇精读。
3. **各客户端合并算法细节**——agents.md 官网只声明「就近优先、用户对话最高」，单工具实现**待验证**。
4. `.agents/skills/`（35+ 个 SKILL.md）为 ZCode 技能文件，非治理规范，未纳入审查。

---

## B. 总体结论

**CHANGES REQUIRED**

核心理由（GP-01，P1）：**协议自身的 §4.8「全分支强制适用」当前为假**——协议仅存在于本特性分支；`github/master` 的 AGENTS.md 是**另一套版本**（含 rule 8「AI-PM 是外部成熟 AI Agent 工具的调度平台」与 rule 9「AI-PM 自身开发必须遵循项目级 AI 管理工作方式」，行 60/83，**无 §4 协议**）。两版本合流必然冲突，且 §4.2 七角色体系与 master 侧 `docs/dev`（operating-model/role-catalog）的九角色体系术语不一致、互不引用。协议在补齐授权矩阵、Git 纪律、层级冲突处理三章并完成单源收敛前，不具备生效条件。

---

## C. 问题清单

### GP-01 ｜ P1 ｜ 根规范已分叉为两个互斥版本，§4.8 全分支适用不可执行

- **文件**：`AGENTS.md`（本分支 3-57 行规则 1-7 + 59-181 行协议）vs `github/master:AGENTS.md`（规则 1-9，行 3/8/15/22/28/38/51/60/83，协议 grep 计数=0）vs `github/docs/harness-task-dispatch-contract:AGENTS.md`（同 master）。**已证实**。
- **冲突**：本分支在 rule 7 后追加 §4；master 在同一位置有 rule 8/9。合流时同区段冲突；且 rule 9「自身开发遵循项目级 AI 管理工作方式」指向的 `docs/dev/operating-model.md` 只存在于另一未合分支，本分支无此文件——**rule 9 在本分支是悬空引用**（同理 operating-model.md §5 引用的「root AGENTS.md rule 8」在本分支不存在）。
- **风险**：从 master 起步的任何 Agent/客户端加载不到协议；§4.2「AI Lead」与 operating-model「AI Project Manager」两套称谓各自演化；AGENTS.md 由「硬规则单一来源」退化为「按分支各取所需」。
- **方向**：先做单源收敛（规则 1-9 + §4 一份权威版本落 master），协议生效声明以 master 为基线。

### GP-02 ｜ P2 ｜ 无授权矩阵与停等规则（REVIEW-01 核心）

- **现状**：仅 AGENTS.md:74「授权高影响及不可逆操作」（未列举）、§4.6:137-146 六条禁止（全部为抽象原则，无操作级界定）。**已证实**：协议全文无 commit/push/PR/merge/部署/凭据的授权级别划分。
- **风险**：「go / 继续 / 同意」可被合理解释为授权该任务全部后续动作（含 push、PR）；委托子 Agent 时权限可能越传越大（§4.3.2「选择合适的专业 Agent 角色」无「委托不升权」约束）。
- **方向**：新增 §4.9 授权矩阵（见本报告 E 节）；补停等触发器：任务范围不明、工作区出现非本任务改动、破坏性操作、规范冲突→一律停并报告。

### GP-03 ｜ P2 ｜ 无 Git 操作与提交纪律条款（REVIEW-02 十项基本全缺）

- **现状**：**已证实**——`grep -cinE "commit|push|rebase|force|reset|branch" AGENTS.md` = **0**。操作前状态确认、保护既有未提交改动、禁 reset/clean/rebase/force-push、commit 范围与任务一致、push 前后 HEAD 核对、禁止删测试降门禁掩盖失败，均无条款。仓库内最接近的只有 harness 分支 `docs/dev/standards/harness-task-dispatch-contract.md`（存在，未精读=待验证其覆盖度）。
- **风险**：REVIEW-02 十项高风险操作全部依赖各 Agent 自觉；多 Agent 并行（§4.8 明示全分支适用）放大误覆盖他人工作区、混入他任务提交的概率。
- **方向**：新增 §4.10，逐条落地 REVIEW-02 十项。

### GP-04 ｜ P2 ｜ 根/子目录规范冲突已实际发生（不是假设）

- **证据链**（**已证实**）：
  - 根 AGENTS.md:31-33（C4 口径）：显式清单 = `/admin/settings`、`/admin/announcements`、`/project/settings`、团队 members/ai-providers；
  - 代码事实 `navigation.ts:499-511`：与根一致（5 条显式路径）；`isManagementPath()` 只是清单的派生包装（518-522）；
  - `ai-frontend/AGENTS.md:193-194` 仍写「已禁用：管理组 `/admin/*`（由 `isManagementPath()` 覆盖）」——**过期口径**；
  - 根 AGENTS.md:36 又声明「详细步骤与验收见 `ai-frontend/AGENTS.md` §壳的约定」——**根规则把细节权威让渡给了过期文档**。
- **风险**：agents.md 官方约定为「就近的 AGENTS.md 优先」（已证实），Claude Code 子目录文件按需加载且拼接（已证实）——在前端目录工作的 Agent 极可能读到过期规则，按 `/admin/*` 组前缀或独立 `isManagementPath` 机制实现，直接违反根规则 5「只改一处路径前缀清单」。
- **方向**：更新 `ai-frontend/AGENTS.md` §壳的约定为 C4 口径；根→子转引用处加「以根规则为准」从句；建立「根规则更新必须同步子规范」检查项（可并入 §4.13）。

### GP-05 ｜ P2 ｜ 三套协作/授权体系并存，互不引用，术语冲突

- **证据**（**已证实**）：

  | 体系 | 位置 | 角色/边界 |
  |---|---|---|
  | §4.2 协议 | 本分支 AGENTS.md:67-94 | AI Lead + 7 专业 Agent（含 Documentation Agent、QA Agent） |
  | docs/dev | 远端 harness 分支 `operating-model.md` + `role-catalog.md` | AI Project Manager + AI Planner + Requirement Analyst + Solution Architect + Task Coordinator + Implementer + Validator + Reviewer + Risk Manager（**9 角色，无 Documentation**） |
  | PA-06（产品侧，已确认基线 2026-11-20） | `docs/architecture/smark-pm-architecture-decisions/PA-06…:1-5` | PA-06-01~06 业务授权边界 |

  - 另有 `documentation-governance.md:91-98`（§8）声明「PA-06 定义协作授权边界，PA-07 不得改变」，但协议 §4 未引用 PA-06；`docs/README.md` 对 AGENTS.md/协议/docs-dev 均**零引用**（grep 无命中，已证实）。
- **风险**：「AI Lead」vs「AI Project Manager」是否同一职责、QA Agent vs Validator、Documentation Agent 是否存在，无裁决依据；授权边界三处表述深浅不一（PA-06 最细、协议最粗），Agent 可自行挑宽松者。
- **方向**：§4.2 声明角色术语单源（建议以 docs/dev role-catalog 为准做映射表），并显式引用 PA-06 为业务授权边界的权威来源。

### GP-06 ｜ P2 ｜ 独立 Review 与 QA 无可执行验收标准（REVIEW-03）

- **现状**：协议仅 §4.5.6「重要变更必须独立审查」（132 行）、§4.5.4/5「真实证据/不虚构」（130-131 行）。「独立」未定义：Reviewer 与 Implementation 是否须为不同 Instance、是否针对固定 commit SHA、QA 是否须附真实测试输出，均无要求。「测试失败不得通过删除测试或降低门禁掩盖」（REVIEW-02.10）全仓规范无此条。
- **参照**：harness 分支 `role-catalog.md` Shared rules #5 已有正确口径（「需要独立审查时不得以实现者自检代替」）——已证实可引入。
- **风险**：实现者自查即宣称「已审查」；审查对象漂移（审的 SHA 与交付 SHA 不一致）。
- **方向**：新增 §4.12：独立性判据、固定 SHA 审查、证据=真实命令输出（含环境）、禁删测试/降门禁粉饰。

### GP-07 ｜ P3 ｜ §4.4 执行报告字段非强制、无 SHA/规范版本绑定

- `AGENTS.md:112`「**根据任务需要**，要求客户端返回」——可选语气；字段清单（114-123 行）缺：起始工作区状态、所遵守的规范版本/基线 SHA、证据索引位置。**已证实**。
- 方向：改为强制最小字段集 + 报告必含所用规范版本（REVIEW-04 要求）。

### GP-08 ｜ P3 ｜ 协议自身违反文档治理规范

- documentation-governance.md §3（25-39 行）要求实质文档标注状态/版本/日期；§6（69-81 行）要求更新目录 README 与交叉引用（81 行「禁止只新增汇总而不更新正式索引」）。协议（59-181 行）无状态标注；`0f5ae261` 未更新 `docs/README.md` 索引（grep 零命中）。**已证实**。
- 方向：协议头部加状态/版本/基线日期；docs/README.md 建立入口。

### GP-09 ｜ P3 ｜ §4.8 与仓库事实不符 + 「分支保护」存在性待验证 + CI 门禁覆盖薄

- §4.8:171 列「main / develop」——仓库实际默认分支为 `master`（`github/HEAD -> github/master`），无 main/develop（分支列表已证实）；大量 `docs/*`、`review/*` 类工作分支未收列。
- 「不得绕过分支保护」（180 行）所指的保护规则：API 403 无法核验，**待验证**；仓库内无任何保护配置文件（`.github/` 仅 workflows，已证实）。
- CI 实际约束（已证实）：仅 3 个 workflow——`frontend-ci.yml`（PR/push→master，仅 ai-frontend 路径）、`pa07-blast-radius.yml`（pm-domain/pm-ai 窄路径）、`pa08-registry-portability.yml`（crates/** apps/** 编译面）。**无全量 Rust 测试 CI**；「CI 失败不得掩盖」缺技术兜底。
- 方向：§4.8 改为实际分支模式描述；分支保护核验列为独立验证项；不承诺 CI 不存在时的虚假约束。

### GP-10 ｜ P3 ｜ 未来能力与当前能力边界声明不足（REVIEW-06）

- 好的一面（已证实）：§4.1:65「当前开发协作是…实践原型」、§4.7:148-163 全部以「未来」限定，无「已实现」误述。
- 缺口：§4.2:67-94 以现在时描述七角色协同（「AI Lead 组织不同专业 Agent」），未附 operating-model.md §7 式的「完整运行时尚未实现，当前以 Git/Markdown/外部 Agent/人类授权模拟」现实限制声明（该声明存在于另一分支文档，已证实）。协议自身应内嵌一句，避免被单独加载时（子目录/单文件场景）误读为已有调度系统。
- 方向：§4.2 末尾补一句现状声明；不新增章节。

### GP-11 ｜ P3 ｜ 凭据处理无条款

- 事实（已证实）：本地 `.test-env.md` 含多组服务器口令与 API key（明文，具体值不在本报告中复述），已被 `.gitignore:21` 正确排除、未入库（`git ls-files` 核实）；根 README:20 演示口令入库但自声明仅限演示。全仓规范（协议、lifecycle-policy）无「凭据不读不明文、不入库、变更须单独授权」条款（lifecycle-policy §3 的凭据安全指产品代码，非 Agent 行为）。
- 方向：并入 §4.9 授权矩阵（凭据/权限行）+ 一条「禁止将凭据写入任何仓库文件/报告」。

### GP-12 ｜ P3 ｜ 规范版本与加载机制未约定（REVIEW-04）

- 外部依据（已证实）：
  - agents.md 官网：Codex 等工具读 AGENTS.md；「就近文件优先，用户对话最高」；嵌套 AGENTS.md 自动按目录树就近读取；各工具合并算法未规定（待验证）。
  - Claude Code 官方 memory 文档：**无 CLAUDE.md 时** AGENTS.md 作为回退（v2.1.277+）；子目录 AGENTS.md 打开该目录文件时按需加载；多个文件拼接不覆盖。本仓库无任何 CLAUDE.md（已证实）→ Claude Code 会回退读根 AGENTS.md。
  - ZCode：本会话实测自动加载根 AGENTS.md，未自动加载 `ai-frontend/AGENTS.md`（已证实的本客户端观测）。
  - 旧分支缺最新协议：**已证实**（GP-01，master 无 §4）。
- 缺口：无协议版本号/基线 SHA；任务报告不要求记录所用规范版本。
- 方向：并入 §4.14（版本行 + 客户端加载差异注记 + 报告记录要求）。

---

## D. 建议的协议结构

保留 4.1–4.8 骨架，先做三处修订，再新增六章；所有新章引用既有权威文档而非复制其内容（遵循 documentation-governance §5「同一主题只保留一个当前入口」）：

| 章节 | 动作 | 要点 |
|---|---|---|
| 4.1 协议目的 | 保留 | 不变 |
| 4.2 角色与责任 | **修订** | 术语单源：AI Lead=AI Project Manager，七专业角色映射 docs/dev role-catalog 九角色（Documentation、Task Coordinator、Risk Manager 收编或说明）；末尾补一句「运行时尚未实现，当前为人工协调模拟」（GP-05/10） |
| 4.3 客户端执行机制 | **修订** | 加「委托不升权」：派发给任何子 Agent/客户端的权限不得高于原任务书授权（GP-02） |
| 4.4 执行报告 | **修订** | 「根据任务需要」→强制最小字段集 + 所用规范版本 + 工作区起始状态（GP-07） |
| 4.5 协作原则 | 保留 | 不变 |
| 4.6 自主执行边界 | 保留 | 不变（与 4.9 呼应） |
| 4.7 未来产品要求 | 保留 | 不变（已正确区分未来） |
| 4.8 全分支适用 | **修订** | 改为「单源落 master + 版本号」；修正分支清单为实际模式；分支保护表述改为「如启用」（GP-01/09） |
| **4.9 授权矩阵与停等规则** | 新增 | 见 E 节矩阵 + 五条停等触发器 |
| **4.10 Git 与提交纪律** | 新增 | REVIEW-02 十项逐条落地 |
| **4.11 任务生命周期** | 新增 | 任务 Key + 任务书最低契约（目标/范围/输入/约束/验收/交付/授权清单）；与 §4.7 未来 Task 对象同构，便于未来产品化 |
| **4.12 独立 Review 与 QA** | 新增 | 独立性=不同 Instance、固定 SHA；证据=真实输出；禁删测试/降门禁 |
| **4.13 规范层级与冲突处理** | 新增 | 层级：人类明确授权 > 根 AGENTS.md > 子目录规范 > 任务书 > Agent 习惯；子目录只增专业约束、不得降低根级安全要求；冲突→停 + 登记（引 documentation-governance §2/§4）；业务授权边界显式引用 PA-06 |
| **4.14 规范版本与加载要求** | 新增 | 协议版本行 + 基线 SHA；客户端加载差异注记；任务报告记录所用版本 |

---

## E. 授权矩阵建议（§4.9 内容）

| 操作 | 授权级别 | 说明 |
|---|---|---|
| 读取仓库/文档/代码、grep、只读检查 | **默认允许** | 含 git show/ls-tree/log、只读 API 查询 |
| 运行测试/构建/lint（非破坏性） | 默认允许 | 须遵守仓库测试纪律（如根规则 3/6） |
| 修改任务范围内文件 | **任务授权** | 以任务书范围为准；超出即停 |
| 新建分支 | 任务授权 | 分支名与基线 HEAD 须来自任务书 |
| commit | 任务授权 | subject 必须可追溯到任务 Key；禁止混入他任务改动 |
| push | **显式授权** | 任务书未明示含 push 即须逐次确认；push 后核对双端 HEAD |
| 创建 PR / 修改 PR 状态 / Ready for Review | 显式授权 | 每类单独列出 |
| Merge | **人类单独授权** | 现行惯例即如此，成文 |
| 部署、发布、迁移执行 | 单独授权 | lifecycle-policy:43 同口径（政策本身不构成授权） |
| 凭据/Secrets/权限变更 | 单独授权 | 且禁止读明文凭据、禁止写入仓库文件/报告 |
| 破坏性 git（reset --hard / clean / rebase / force push / 删分支） | 单独授权 | 无例外 |
| 委托子 Agent / 外部客户端 | 任务授权内 | 权限不得高于原任务书（§4.3 修订联动） |

**停等触发器（出现即停并报告，不自行处置）**：

1. 任务范围不明确或与实际发现冲突；
2. 工作区存在非本任务的既有改动（识别并保护，不回退）；
3. 即将执行破坏性/不可逆操作；
4. 规范之间冲突（含根/子目录、协议/任务书）；
5. 授权表达（如「go/继续」）与拟执行操作的层级不匹配——「go」仅绑定当前任务上下文，不外推为后续动作授权。

---

## F. 修正优先级

| 级别 | 项 |
|---|---|
| **必须补强** | GP-01（单源收敛，协议生效前置条件）、GP-02（授权矩阵）、GP-03（Git 纪律）、GP-04（子规范冲突，独立小修可先行）、GP-05（角色/层级单源） |
| **建议补强** | GP-06、GP-07、GP-08、GP-09、GP-10、GP-11、GP-12 |
| **暂不需要增加** | Agent 调度运行时条款（等 §4.7 能力真实落地，避免把设计写成现状——这正是 operating-model §7 的告诫）；复杂审批流系统（documentation-governance §1 已明确小团队不引入）；工具级加载算法的逐工具规定（外部事实，待验证后再写死） |

---

## G. 下一阶段任务建议（不执行）

**建议拆为两个独立任务**：

**TASK-A（必须先做）：AGENTS.md 单源收敛 + 协议补强实施**

- 范围：合并 master（规则 1-9）与本分支（§4.1-4.8）为一份权威 AGENTS.md；按 D 节新增 §4.9-4.14、修订 4.2/4.3/4.4/4.8；同步修复 `ai-frontend/AGENTS.md` §壳的约定过期口径（GP-04）；更新 `docs/README.md` 索引并加协议状态标注（GP-08）。
- 验收标准（可检验）：
  1. master 与协议分支 AGENTS.md blob 一致（`git ls-tree` 核对）；
  2. grep 可验证 §4.9-4.14 存在且含授权矩阵/停等/Git 纪律条款；
  3. `ai-frontend/AGENTS.md` 助手禁用描述与 `navigation.ts:499-511` 逐条一致；
  4. 全部新增引用路径存在（PA-06、documentation-governance、role-catalog）；
  5. 独立 Reviewer 对固定 SHA 复核。

**TASK-B：规范加载与分支保护实证核验**

- 范围：用真实客户端（Codex、Claude Code）实测根/子目录 AGENTS.md 加载行为并记录；以有 admin 权限的凭据核验 master 分支保护规则；结论回填 §4.14 与 GP-09。
- 验收标准：每个工具给出「加载了哪个文件、就近冲突时取谁」的一手证据；分支保护存在性有明确是/否结论。

---

## 交付总结

1. **审查结论**：**CHANGES REQUIRED**——协议方向正确（目的/角色/未来区分的骨架完好），但当前不可生效：自身未达 master 且与 master 版本互斥（P1），授权矩阵、Git 纪律、独立审查机制、层级冲突处理四章缺失（5×P2）。
2. **问题统计**：P0×0 ｜ P1×1 ｜ P2×5 ｜ P3×6。
3. **建议补强章节**：修订 4.2/4.3/4.4/4.8；新增 4.9-4.14。
4. **推荐的下一步实施范围**：TASK-A（单源收敛+补强实施）先行，TASK-B（加载/分支保护实证）并行；均待人类授权后另发任务书。
5. **审查时仓库终态**：分支 `feat/pdo-03c-conversation-secret-gate`；HEAD `0f5ae261cd11aca767015f5aa94f90e8e83356b5`（审查前后未移动）；工作区仅既有 `?? .workbuddy/memory/2026-12-04.md`；审查全程零仓库修改、零 commit/push、零分支/PR 操作。

**证据状态标注汇总**：所有文件/行号/git 证据均为一手实测（已证实）；分支保护规则与单工具加载算法细节为待验证；各工具「就近优先」行为对具体工具实例的落地为合理推断（有官方文档但未逐一实测）。
