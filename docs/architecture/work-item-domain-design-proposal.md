# WorkItem 领域设计提案：跨 Session 决策整理

**状态：** PROPOSAL（提案，尚未批准；不得作为实施依据）
**文档版本：** 提案修订稿（DEV-TASK-026）
**整理日期：** 2026-12-07
**适用范围：** WorkItem、Goal、Milestone 领域模型及状态机、PA-05 注册关系冲突分析、WorkItem / Task 依赖、Git Integration 与 Harness / MCP / Runner 职责边界；不定义数据库 Schema、API、Migration 或实施契约
**整理任务：** DEV-TASK-017（DOCUMENTATION；仅文档变更，不授权任何实现）；DEV-TASK-018（同性质后续整理，增补 Goal / Milestone 领域实体、WorkItem↔注册表关联、Task 重指派等后续确认）；DEV-TASK-019（同性质后续整理，增补 Git Provider-neutral 与 WorkItem 多仓库 Branch 整合模型，§6 扩展）；DEV-TASK-019 扩展批（同日扩展版任务书，增补并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History、Harness / MCP / Runner 执行架构与 V1.0 不采用方案，§6.10–§6.16）；DEV-TASK-020（按独立审查意见修订：`INTEGRATED` 状态归属澄清、Git Operation History 不可变性补齐、Git fencing 保障缺口分析 §6.17 与相对链接修复）；DEV-TASK-021（根据独立复审意见修订并恢复此前已确认决策：WorkItem / Goal / Milestone 三个实体的完整状态机与三机边界差异，§4.11–§4.13、§4.17；修订本身待独立复核）；DEV-TASK-022（文档一致性修订：顶部状态表述同步、Goal 父级执行约束表达补全、批次审查状态表述纠正与 Reviewer 业务原则确认，§4.11–§4.13、§4.17、§8、§9、§10）；DEV-TASK-023（文档修订：补全 Goal 父级执行门禁——PAUSED / BLOCKED 期间禁止 READY 首次启动、恢复与新 Task 派发，恢复 ACTIVE 后 Planner 重估不自动恢复，§4.11–§4.13、§4.17、§9、§10）；DEV-TASK-024（文档一致性修订：清理 PA-05 冲突分析中已确认决策与 OPEN / PROPOSED 汇总的残留矛盾——概念分离与一对一注册不再列为 OPEN、已排除方向移出 PROPOSED 汇总、Goal / Milestone 不强制映射确认落位；补全 DEV-TASK-023 来源追溯；显式登记 FUP-01 维持 OPEN；§1、§4.12、§4.14、§4.17、§5、§7、§8、§9、§10）；DEV-TASK-025（Q3 术语口径残留修正及 §9–§11 来源追溯补全，不新增业务决策）；DEV-TASK-026（正式定稿前一致性修订：元信息与来源追溯、PA-05 分类清理、fencing 引用修正、Goal 归属一致性 OPEN 登记及链接规范化）
**确认来源：** 项目负责人 2026-12-07 跨 Session 讨论明确确认（DEV-TASK-017、DEV-TASK-018、DEV-TASK-019 初批/扩展批、DEV-TASK-020 与 DEV-TASK-021 任务书；DEV-TASK-023 任务书——Goal 父级执行门禁；DEV-TASK-024 任务书确认清单——PA-05 概念关系补充确认〔Goal / Milestone 不强制映射、注册表非全局领域实体注册表、target_type 扩域准入要求〕）；另：DEV-TASK-025 依据独立复审发现与项目负责人继续推进指示完成纯文档澄清；本提案按任务书确认清单忠实整理，不新增、不改写、不代为裁决。**原始业务决策与文档澄清批次区分**：DEV-TASK-022 与 DEV-TASK-024 的分类清理部分为文档澄清 / 表达补全，不新增业务决策；任务书转录的新确认（DEV-TASK-023 门禁、DEV-TASK-024 PA-05 关联规则补充确认）在 §10 对应映射表中与原始决策可区分。**状态机划线沿革**：DEV-TASK-020 曾因任务书未附完整转移边清单暂缓落位（当时划线裁决）；DEV-TASK-021 恢复裁决（2026-12-07 项目负责人）确认三个实体的完整状态机（状态集合、合法转移、恢复规则）均为此前跨 Session 已确认决策，按原始确认恢复为 CONFIRMED 并取代 020 划线；不得再以「020 任务书未列出」为由将已确认规则降级为 OPEN。
**事实基线：** `master` @ 8e8e22af（github/master，2026-12-07 fetch）实读代码与 migration，核查记录见 §11
**冲突对象：** PA-05（统一事项模型与信息流）、PA-07 §9（Task Dependency）。本提案不修改两者的正式决策内容。

> ⚠️ **本提案仍为 PROPOSAL，尚未形成正式架构基线，不得作为实现、schema 变更或派发的依据。**
> DEV-TASK-018 已确认 WorkItem 领域实体与 PA-05 `core.work_item` 注册表的概念分离及强制一对一注册关联（§4.14）。
> DEV-TASK-021 已恢复三个实体的完整状态机（§4.11–§4.13、§4.17）：状态集合、合法转移边、BLOCKED / PAUSED / DEFERRED 业务恢复规则、REVIEW 退回与独立 Reviewer 验收原则均为 CONFIRMED；
> 状态机仍 OPEN 的只有技术实现机制（状态转移 / 审批接入 / 审计记录 / 并发保护的具体实现，§8 #16），不得因技术实现未定而将业务规则重新标记为 OPEN。Goal / Milestone 不强制映射到 `core.work_item` 已确认（DEV-TASK-024 任务书确认清单；§8 #12 已关闭）；其余未裁决项见 §5、§8。
> DEV-TASK-019 已确认 Git Integration 核心模型（Provider-neutral、WorkItem–Repository 参与关系、Branch 层级与两阶段整合、多 Repository 非原子性，§6.2–§6.8），扩展批另确认并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History 及 Harness / MCP / Runner 职责边界（§6.10–§6.16）；整合实现机制细节、分支验收后删除策略、MCP 传输协议与工具命名等仍 OPEN / PROPOSED（§6.9、§6.14、§8 #7/#15）。
> DEV-TASK-020（独立审查后修订）澄清 `INTEGRATED` 属 Git Integration 层而非 Task 领域状态（§6.11/§6.12）、补齐 Git Operation History 追加式不可变原则（§6.13），并新增 Harness 直接执行 Git 与锁 / fencing 的保障缺口分析（§6.17）——**完整 fencing 在当前架构下无法严格证明，维持 OPEN**。
> DEV-TASK-021（根据独立复审意见修订并恢复此前已确认决策；修订本身尚未经独立复审）恢复 WorkItem / Goal / Milestone 三个实体的完整状态机（状态集合、合法转移、恢复规则，§4.11–§4.13）及三机边界差异对照（§4.17）；状态机仅余技术实现机制 OPEN（§8 #16），业务转移边无 OPEN。
> DEV-TASK-024（文档一致性修订）清理 PA-05 冲突分析残留矛盾：概念分离与强制一对一注册确认后，「是否同一概念」「是否一对一注册」不再列为 OPEN（§5.2 Q1–Q3、§8 #1）；已排除的方向 B 移出 §7 PROPOSED 汇总；Goal / Milestone 不强制映射到 `core.work_item` 与 `target_type` 扩域准入要求按 DEV-TASK-024 任务书确认清单落位（§4.14、§8 #11/#12）；显式登记 FUP-01（已派发未启动 Task 在 Goal PAUSED / BLOCKED 下的处置）维持 OPEN（§8 #17）。本批不改变任何状态集合与合法转移边，§6 Git Integration 与 §6.17 fencing 分析未改动，提案仍为 PROPOSAL。
> 在项目负责人按正式架构决策流程裁决之前，本文档不构成正式架构基线。把本文任何 PROPOSED / OPEN 内容写成 CONFIRMED 均属违规。

## 1. 状态标记约定

本文全部内容按以下四类标记，对应 `docs/governance/documentation-governance.md` §2（文档权威层级）与 §4（决策来源区分）：

| 标记 | 含义 | 能否作为实施依据 |
|---|---|---|
| **CONFIRMED** | 项目负责人 2026-12-07 明确确认的设计决策（DEV-TASK-017、DEV-TASK-018、DEV-TASK-019 初批/扩展批、DEV-TASK-020 与 DEV-TASK-021、DEV-TASK-023 与 DEV-TASK-024 任务书确认清单，用户明确确认） | 否——尚未形成正式架构基线，仅在裁决后生效 |
| **PROPOSED** | 尚未获得确认的设计建议，含本文为分析冲突列出的候选方向 | 否 |
| **OPEN** | 存在冲突或尚未裁决、需人类或正式流程决定的问题 | 否 |
| **IMPLEMENTATION FACT** | 现有代码、migration 与正式文档在事实基线 HEAD 上已证明的事实 | 仅作为事实依据，不是目标设计 |

CONFIRMED 与 IMPLEMENTATION FACT 严格分开：第 3 节只写现状，第 4 节只写已确认目标设计，两者之间不是「已实现」或「将按此实现」的关系。

**决策来源区分（DEV-TASK-024 / DEV-TASK-025 补全）**：原始业务决策（DEV-TASK-017 / 018 / 019 初批与扩展批 / 021 恢复的跨 Session 确认，及 023 门禁、024 PA-05 关联规则补充确认）与后续文档澄清、表达补全（DEV-TASK-022 全批、DEV-TASK-024 的分类清理部分、DEV-TASK-025 的 Q3 术语修正、DEV-TASK-026 的一致性修订）不同性质——后者不新增业务规则、不改变状态集合与合法转移边，其修改范围与「无新增业务规则」声明见 §9 对应批次记录与 §10 映射表。文档修订批次不构成正式架构批准，也不代表实现完成。

## 2. 术语澄清

仓库中存在三个同名或近名概念，全文严格区分，禁止混用：

| 术语 | 指向 | 性质 |
|---|---|---|
| **WorkItem（目标设计）** | 本提案第 4 节定义的、Goal 下的工作管理单元 | CONFIRMED 的目标概念，无任何运行时实体 |
| **注册表事项（`core.work_item`）** | PA-05 已实施的多态注册表行：统一 ID + 统一状态 + 关系 + Activity 索引层 | IMPLEMENTATION FACT |
| **DEV-WI-x 记录** | `docs/dev/work-items/` 下的 Markdown 管理记录（DEV-WI-001/002） | 文档记录；其 README 明示「不得假设 Markdown 文件就是运行时 Work Item 实体」 |

PA-05 决策本体（[PA-05-work-item-and-activity-feed.md](docs/architecture/smark-pm-architecture-decisions/PA-05-work-item-and-activity-feed.md)）确立的是注册表形态（2026-11-21 用户裁决）；「Work Item 不是多个 Task 的父容器」这一显式措辞出现在 `docs/dev/README.md` 与 `docs/dev/work-items/README.md` 的现行口径中。

DEV-TASK-018 起另有两对概念须严格区分（CONFIRMED，见 §4.12 / §4.13）：**Goal 领域实体**（拥有业务身份、成功标准、授权边界、生命周期与总体进度）不等同于 `project-goal` 文档（`ai.project_document` 中携带版本化描述性内容的文档，现状见 §3.3）；**Milestone 领域实体**（拥有目标、完成标准、生命周期与验收记录）不等同于现有 `delivery.milestone` 表（现状见 §3.3）。

## 3. 现状盘点（IMPLEMENTATION FACT，master @ 8e8e22af）

### 3.1 PA-05 统一事项注册表

- **表**：`0051_pa05_work_item.sql` 创建 `core.work_item`、`core.work_item_relation`、`core.work_item_activity`、`core.work_item_read_state` 四表；`0052_issue_risk_blocker.sql` 扩展 `ck_work_item_target`。此后无其他 migration 触碰这些表。
- **`core.work_item` 关键结构**：自有 uuid 主键（不是领域对象 ID）；`(tenant_id, target_type, target_id)` 唯一索引 `uq_work_item_target`（多态指针，每对象至多一条注册行）；`project_id` 可空归属 Project；`status` CHECK 8 值：`open / in_progress / blocked / in_review / done / cancelled / failed / archived`；`target_type` CHECK 6 值：`task / requirement / adr / issue / risk / blocker`。
- **统一状态映射**：`pm-application/src/work_item.rs` 服务层逐域显式声明——task 13 值映射（`draft|ready→open`、`claimed|running→in_progress`、`awaiting_decision|submitted|reviewing|changes_requested→in_review`、`superseded→cancelled` 等）、requirement 3 值、adr 6 值、issue/risk/blocker 各自映射。同名状态不默认同义（PA-05-02）。
- **关系**：`work_item_relation` 六类型 `implements / supports / affects / blocks / derived_from / references`，`origin human|agent`，唯一 `(source, target, type)`，self 拒绝；**无环检测、无依赖满足语义**（`blocks` 只是引用，不产生调度约束）。删除通道仅服务人类操作面。
- **Activity**：`work_item_activity` 追加式 Timeline，`actor human|agent`，四维索引（事项/Project/Product/时间）；`activity_type` 无 CHECK；纠错约定为追加 `correction`，当前无写入点。
- **注册接线**：`create_task` / `create_requirement` / `create_adr` / issue-risk-blocker 创建即注册并记 `created` 活动；task 状态同步挂 `apply_task_transition` 命令通道单点（同一事务，语义变化才记 `status_changed`）。
- **已知不同步路径（现状缺口，非本提案处理项）**：REST `PATCH /v1/pm/tasks/{task_id}` 直写状态不更新注册表；requirement `transition_lifecycle`、ADR submit/supersede/deprecate 只在创建时注册、后续状态不同步。
- **MCP 侧**：`pm-mcp` 无任何注册表直接写路径。

### 3.2 Task 域与 Task Dependency

- **Task 表**：`delivery.task`（0001 baseline），`status` CHECK 13 值：`draft / ready / claimed / running / awaiting_decision / blocked / submitted / reviewing / completed / changes_requested / failed / cancelled / superseded`；终态 `[Completed, Cancelled, Failed, Superseded]`；迁移边由 `pm-domain/src/task_transition.rs` 集中守卫，应用层单点入口 `apply_task_transition`（行锁 + revision CAS + 域校验 + 审计同事务）。13 态状态体系的供稿记录见 [docs/tasks/ai-pm-task-state-machine-v1.md](docs/tasks/ai-pm-task-state-machine-v1.md)（该稿状态为「整体仍未评审」的供稿记录 V12；**代码实现事实以仓库代码为准**）。
- **Task ↔ 注册表**：`delivery.task` **无 `work_item_id` 列**；task 创建时在同级事务自动注册一条 `core.work_item` 行（自有 uuid，经 `(tenant_id, 'task', task_id)` 指回 task），幂等 upsert 不覆盖状态。关联是单向注册关系，不是归属。
- **Task Dependency（PA-07 §9 基线 + 代码）**：`delivery.task_dependency` 边表；条件三值 `completed / accepted / deliverable_approved`（0043）；多前置 **AND 汇聚**；写入时递归 CTE 查环 + 项目级 advisory lock 串行化；终态（Completed/Cancelled/Superseded）同事务触发下游 `unlock_task_if_ready`（`blocked→ready` + TaskReady outbox）；claim 时 `dependency_unmet` = 跳过重排（不计失败预算），不是失败。`blocked_by_dependency` 是调度计算状态，不写入生命周期状态。不建 OR、不建级联取消、不建独立依赖审批/恢复子系统。

### 3.3 Goal 与 Milestone

- **Goal 无运行时实体**：`pm-application/src/project_goal.rs` 落地口径为「零新表」——Goal = `ai.project_document` 中 `doc_key='project-goal'` 的文档，正式 Goal 取最新 `published` revision。无 uuid 可作外键引用。
- **Milestone 有表**：`delivery.milestone`（project 维度，`name / planned_at / status（无 CHECK）/ revision`）；task 通过 `(project_id, milestone_id)` FK 关联 milestone；milestone 与 Goal 之间**无任何关联**；`GET /v1/pm/milestones` 只读。
- **`core.work_item` 无 goal/milestone/owner/完成条件/优先级列**；priority 只存在于 `delivery.task.priority`（task 级）。

### 3.4 开发管理文档现状（docs/dev）

- `docs/dev/README.md` 现行对象语义：「Work Item：现有统一领域对象注册、关系和活动层，不是多个 Task 的父容器」；生命周期词汇 Draft / Proposed / Approved / Active / Completed / Superseded。
- `docs/dev/goals/README.md`：「一个 Goal 可以跨越多个 Milestone，并关联多个 Requirements、Work Items 和 Tasks」；Goal = 一次需要 AI-PM 接管的工作委托。
- `docs/dev/work-items/README.md`：登记 DEV-WI-001/002 两条 Proposed Markdown 记录，并明确其不是运行时实体、不为目录组织重复建数据库 Work Item。
- DEV-GOAL-001（dogfooding Goal）定义管理链：Goal → Requirement / Plan → Work Item / Task → Agent Execution → Evidence / Review → Human Acceptance。
- AI Planner / AI Project Manager 职责定义见 `docs/dev/operating-model.md`。

## 4. 已确认决策（CONFIRMED）

> 来源标注统一为：DEV-TASK-017 任务书对应章节（§4.1–§4.11）、DEV-TASK-018 任务书第 3 节对应章节（§4.12–§4.16）、DEV-TASK-020 任务书修订项 FIX-01（状态机已确认规则落位）与 DEV-TASK-021 任务书 FIX-01A–FIX-01E（按跨 Session 原始确认恢复三个实体的完整状态机与边界差异），均为 2026-12-07 项目负责人确认。本节忠实整理，不扩展、不解释为实现方案。

### 4.1 定义与边界（CONFIRMED）

WorkItem 是具有明确工作目的、范围和完成条件的工作管理单元，负责管理一项工作从提出、规划、执行到验收的全过程。

**职责（CONFIRMED）**：工作定义；工作范围；完成条件；交付物管理；Planner 组织 Task 和依赖；工作验收。

**不负责（CONFIRMED）**：代替 Goal 或 Milestone；代替 Task；决定 Task 调度顺序和执行时机；管理 Runner、Worktree、Harness Session；直接修改代码；代替 Reviewer 独立验收。

### 4.2 层级和归属（CONFIRMED）

- WorkItem 必须归属于且只能归属于一个 Goal。
- WorkItem 可选归属于一个 Milestone，最多一个。
- Milestone 可以包含多个 WorkItem。
- WorkItem 可以包含一个或多个 Task，也可以暂时没有 Task。
- Task 必须有一个明确的主要 WorkItem 归属。
- 一个 Task 不应同时归属于多个 WorkItem。
- 跨 Milestone 的工作拆分为多个 WorkItem。
- Milestone 完成取决于自身验收条件，不是简单统计 WorkItem 数量。

注：本节「归属」是所有权语义，与 PA-05-03「关联关系不改变对象归属」的注册表关系类型不同层（分析见 §5.2 Q4/Q5）。Milestone 本身必须且只能归属一个 Goal（§4.13）；但现有确认尚未明确：当 WorkItem 同时指定 Goal 与 Milestone 时，是否强制两者指向同一个 Goal。该一致性约束不在本文中推断，暂列 §8 #18 OPEN。

### 4.3 创建方式和授权（CONFIRMED）

- 人类和 Planner 都可以创建 WorkItem。
- 人类创建默认进入 PROPOSED 态；确认纳入计划后进入 READY 态。
- Planner 创建时必须检查 Goal 范围和授权。
- 授权范围内可直接进入 READY；超出范围进入 PROPOSED，等待人类批准。
- 创建 WorkItem 的权限不等于 Task 执行权限。
- 修改范围或完成条件若改变 Goal 授权边界，必须重新获得人类批准。
- 不得通过拆分 WorkItem 绕过授权。

### 4.4 完成条件和验收（CONFIRMED）

- 人类创建时可以直接提供完成条件。
- Planner 创建时负责提出可验证完成条件。
- Reviewer 检查完整性、可验证性及 Goal 一致性。
- Planner 可在授权范围内组织和确认完成条件。
- 改变 Goal 验收标准或授权边界必须人类批准。
- Planner 不得为降低工作难度而自行降低已确认的验收标准。
- Owner 不得代替 Reviewer 验收自己的工作。

### 4.5 拆分和合并（CONFIRMED）

- Planner 可以在 Goal 授权范围内拆分、合并 WorkItem。
- 原 WorkItem 不删除；新 WorkItem 使用新 ID。
- 记录来源、原因、时间、Planner 决策及审批记录。
- 已完成 WorkItem 不允许重新打开或改写历史。
- 子 WorkItem 继承原授权边界。
- 合并不自动获得更大权限。
- 拆分不得降低验收标准；合并不得隐藏未完成工作。
- 已执行 Task 保留原归属和执行历史；归属调整必须显式记录。
- 拆分、合并不得绕过审批。

### 4.6 Owner（CONFIRMED）

- WorkItem 有逻辑 Owner。
- Owner 负责推进工作、维护上下文、协调 Task、识别阻塞和范围问题、准备交付证据、维护真实状态。
- Owner 不等于执行者，不要求是独立 Agent。
- Planner 创建时默认自己担任 Owner。
- 人类创建时可以指定 Owner，也可以由 Planner 推荐。
- 可指定专业 Agent 担任 Owner。
- Owner 不可用时 Planner 可以重新指派并记录原因。
- Owner 更换不改变历史、Task 和授权关系。
- Owner 不得扩大授权或代替 Reviewer 验收。

### 4.7 优先级（CONFIRMED）

- Planner 负责计算和调整 WorkItem 优先级。
- 人类可以提出初始优先级、提升、降低、锁定和解除锁定。
- 人类提出的任何优先级调整必须获得 Planner 同意。
- Planner 评估 Goal 贡献、关键路径、紧急程度、Runner 连续性、资源和风险。
- Planner 不同意时应说明原因，保持原计划。
- 人类改变 Goal 或授权边界不属于 Planner 审批事项。
- 锁定优先级不保证立即执行；依赖、资源、安全、Runner 能力和授权仍是硬约束。
- 优先级相近时允许选择任一合格 WorkItem，不要求无意义的精细评分。

### 4.8 历史不可逆（CONFIRMED）

- 已完成 WorkItem 不允许重新打开。
- 原始范围、完成条件、Task 关系和验收记录保持不变。
- 后续问题或新需求创建新的 WorkItem，并关联原 WorkItem。
- 已完成 Task 不重新打开。
- 已通过验收、审批和授权记录不覆盖。
- 纠错通过新记录和关联关系表达。

### 4.9 取消（CONFIRMED）

- 未完成 WorkItem 可以取消；已完成 WorkItem 不可取消。
- 取消记录原因、发起者、确认者（如需）、时间、替代 WorkItem、未完成 Task 处理结果及交付物处置。
- 正在执行时，先停止后续执行，保护并记录已有成果，再取消。
- 取消不等于删除 Task、Worktree 或 Commit。

### 4.10 依赖和并行（CONFIRMED）

- 一个 WorkItem 可以依赖多个 WorkItem；一个 WorkItem 可以被多个 WorkItem 依赖。
- Planner 维护依赖拓扑。
- 依赖未满足时，不得安排后续 WorkItem 执行。
- 禁止循环依赖。
- 依赖关系调整记录原因、旧版本和新版本。
- 已完成 WorkItem 不因后续依赖变化而重新打开。
- 默认允许无依赖关系的 WorkItem 并行。
- Planner 在并行前检查代码模块、数据、共享资源、交付物和 Runner 资源冲突。
- 无法安全并行时调整顺序。

### 4.11 WorkItem 状态机（CONFIRMED，DEV-TASK-021 恢复完整状态机）

**状态集合（CONFIRMED，9 态）**：`PROPOSED`、`READY`、`IN_PROGRESS`、`REVIEW`、`COMPLETED`、`BLOCKED`、`DEFERRED`、`PAUSED`、`CANCELLED`。

**「停止/等待/退回」语义区分（CONFIRMED）**：

| 状态 | 已确认语义 |
|---|---|
| BLOCKED | 外部条件或依赖问题导致无法继续 |
| DEFERRED | 工作可以执行，但 Planner 决定暂缓 |
| PAUSED | 工作已开始，由人类或授权管理流程主动要求暂时停止 |
| REVIEW 不通过 | Reviewer 提出具体缺陷及可验证整改要求后退回 IN_PROGRESS——既非 BLOCKED，也非 PAUSED |

**合法转移（CONFIRMED，恢复自跨 Session 原始确认；来源见 §10 DEV-TASK-021 映射）**：

| 当前状态 | 合法目标状态 |
|---|---|
| PROPOSED | READY / CANCELLED |
| READY | IN_PROGRESS / BLOCKED / DEFERRED / CANCELLED |
| IN_PROGRESS | REVIEW / BLOCKED / PAUSED / CANCELLED |
| REVIEW | COMPLETED / IN_PROGRESS / BLOCKED / PAUSED / CANCELLED |
| BLOCKED | 恢复到进入前状态（READY / IN_PROGRESS / REVIEW，按 `resume_status`），或 CANCELLED |
| DEFERRED | READY / CANCELLED |
| PAUSED | 恢复到进入前状态（IN_PROGRESS / REVIEW，按 `resume_status`），或 CANCELLED |
| COMPLETED | 无出边（终态） |
| CANCELLED | 无出边（终态） |

**转移与恢复附加规则（CONFIRMED，DEV-TASK-021 FIX-01A）**：

1. 进入 BLOCKED / DEFERRED / PAUSED 时，记录原因、发起者、时间及必要的恢复上下文。
2. BLOCKED 和 PAUSED 使用 `resume_status`，恢复时必须回到进入前原状态。
3. DEFERRED 只允许从 READY 进入，恢复到 READY。
4. REVIEW → IN_PROGRESS 必须由 Reviewer 提供具体缺陷及可验证整改要求。
5. 每次重新提交 REVIEW，形成新的验收记录，不覆盖之前的记录。
6. COMPLETED / CANCELLED 终态不可重新打开（与 §4.5 / §4.8 一致）；后续工作创建新 WorkItem 并关联原 WorkItem（§4.8）。
7. Task 全部完成不自动意味着 WorkItem 完成。
8. PR/MR 合并不自动意味着 WorkItem 完成（与 §6.1 一致）。
9. IN_PROGRESS → REVIEW 必须提交成果和验收证据。
10. REVIEW → COMPLETED 必须经过独立 Reviewer 验收通过。

**边界（CONFIRMED）**：WorkItem 状态机是独立实体上的独立状态机实例，**不得与 Milestone 状态机混用**；两表转移边同形（§4.13）但实体与实例不同，恢复语义不得套用 Goal 的「恢复回 ACTIVE」（差异对照见 §4.17）。

**父级执行约束（CONFIRMED，DEV-TASK-022 澄清表达、DEV-TASK-023 补全门禁；原则来源 §4.12）**：Goal PAUSED / BLOCKED 期间，WorkItem 不得绕过父级状态单独恢复执行；父级执行门禁同样禁止下属 WorkItem 从 `READY` 首次进入 `IN_PROGRESS`、禁止向其派发新 Task、禁止借新建 / 拆分 / 重指派绕过门禁（§4.12 Goal 父级执行门禁）；Goal 恢复 ACTIVE 后不自动恢复，由 Planner 重新评估；本 WorkItem 已保存的 `resume_status` 保留，不因 Goal 恢复而覆盖。该约束不改变上表任何合法转移边。

### 4.12 Goal 领域实体（CONFIRMED，DEV-TASK-018）

- Goal 是独立领域实体；Goal 不等同于 `project-goal` 文档。
- Project Goal Document 携带版本化的描述性内容；Goal 实体拥有业务身份、成功标准、授权边界、生命周期与总体进度。
- 每个 WorkItem 归属且仅归属一个 Goal（与 §4.2 一致）。
- Goal 完成不从 WorkItem 或 Milestone 数量推断。

**Goal 生命周期（CONFIRMED）**：`PROPOSED`、`ACTIVE`、`ACHIEVED`、`PAUSED`、`BLOCKED`、`CANCELLED`。

- `ACHIEVED` 与 `CANCELLED` 为终态；终态 Goal 不可重新打开。
- 后续相关工作须创建新 Goal，并与前一个 Goal 建立显式关联。
- `PAUSED` 与 `BLOCKED` 为可恢复状态。

**创建与授权（CONFIRMED）**：

- 人类可以在 `PROPOSED` 态创建 Goal。
- Planner / Agent 可以提议 Goal，但不得独立扩大项目目标。
- `PROPOSED → ACTIVE` 转移需要正式人类批准。
- 批准时必须显式确定成功标准与授权边界；两者任一变更都须重新获得人类批准。
- 审批记录保留批准者、时间、内容版本与授权范围。
- Planner 可以建议 Goal 达成，但不得代替正式人类确认。
- Goal 达成须对照其已确认的成功标准核验。

**Goal 完整状态机（CONFIRMED，DEV-TASK-021 恢复；状态集合见本节生命周期段 6 态）**：

| 当前状态 | 合法目标状态 | 条件 |
|---|---|---|
| PROPOSED | ACTIVE | 人类正式批准 |
| ACTIVE | ACHIEVED | 人类正式确认 |
| ACTIVE | PAUSED | 合法暂停 |
| ACTIVE | BLOCKED | 发现阻塞 |
| ACTIVE | CANCELLED | 合法取消 |
| PAUSED | ACTIVE | 恢复 |
| BLOCKED | ACTIVE | 阻塞解除 |
| ACHIEVED | 无出边 | 终态 |
| CANCELLED | 无出边 | 终态 |

**转移与恢复附加规则（CONFIRMED，DEV-TASK-021 FIX-01B）**：

1. Goal 创建时初始为 PROPOSED。
2. PROPOSED → ACTIVE 必须由人类正式批准；批准时必须显式确定成功标准与授权边界（本节创建与授权段）。
3. 成功标准或授权边界发生变化时，必须重新获得人类批准（本节创建与授权段）。
4. ACTIVE → ACHIEVED 必须由人类正式确认，并对照已确认的成功标准核验。
5. PAUSED 和 BLOCKED 恢复均回到 ACTIVE；**Goal 不使用 `resume_status`**（与 WorkItem / Milestone 不同，见 §4.17）。
6. Goal PAUSED / BLOCKED 不自动修改下属 Milestone 和 WorkItem 的领域状态；父级状态约束不意味着自动修改子实体领域状态。
7. Goal PAUSED / BLOCKED 对下属工作的执行调度构成父级执行约束：Goal 未恢复 ACTIVE 前，下属 Milestone / WorkItem 不得绕过父级状态单独恢复执行。
8. Goal PAUSED 期间，明确禁止 Milestone 单独恢复执行（含按 §4.13 resume_status 规则的恢复）。
9. Goal BLOCKED 期间，同样必须检查父级状态，不允许子实体绕过 Goal 的阻塞约束恢复执行。
10. Goal 恢复 ACTIVE 后，**不自动恢复任何下属 Milestone / WorkItem**：Planner 必须重新评估 Goal 状态、Milestone 依赖、WorkItem 状态、授权、资源及执行条件，然后逐项安排——原本处于 READY 的下属工作，经重新评估后方可安排执行；原本处于 PAUSED / BLOCKED 的下属工作，必须按其自身 `resume_status` 与原有恢复规则处理；不得覆盖或重写子实体原有 `resume_status`、状态历史、阻塞原因和审计记录。
11. 下属 WorkItem / Milestone 已保存的 `resume_status` 必须保留，不因 Goal 恢复而覆盖或重置；父级约束不改变子实体状态机的任何合法转移边。
12. ACHIEVED / CANCELLED 终态不可重新打开；后续相关工作创建新 Goal 并与前一个建立显式关联（本节生命周期段）。

**Goal 父级执行门禁（CONFIRMED，DEV-TASK-023 FIX-01；门禁为执行调度约束，不新增任何领域状态机转移边，来源追溯见 §10 DEV-TASK-023 映射表）**：Goal 处于 `PAUSED` / `BLOCKED` 期间，对该 Goal 下属全部工作生效以下门禁（PAUSED 与 BLOCKED 门禁完全一致，无差别）：

- 不允许向该 Goal 下属 Milestone / WorkItem 派发新的 Task。
- 不允许下属 Milestone / WorkItem 从 `READY` 首次进入 `IN_PROGRESS`——即使其此前未暂停或阻塞。
- 不允许下属 Milestone / WorkItem 从 `PAUSED` / `BLOCKED` 恢复执行。
- 不允许通过新建、拆分、重新指派或其他规划操作绕过父级执行门禁（§4.3 授权边界与 §4.16 重指派规则照常适用）。
- 下属实体原有领域状态保持不变，不因 Goal 状态变化自动转为 `PAUSED` / `BLOCKED`；不存在父子状态自动同步机制。
- 已有执行中的 Task 按此前已确认的 Goal PAUSED / BLOCKED 处理原则执行；本提案不新增强制终止、强制暂停或 Runner 进程管理机制（运行时细节维持 OPEN：§8 #16、§4.17 运行时细节条、§6.17 结论 D）。
- **已派发但尚未开始的 Task 在 Goal 进入 `PAUSED` / `BLOCKED` 后的处置（FUP-01，维持 OPEN，§8 #17）**：该问题属运行时调度与父级执行门禁的交界问题，待后续实现设计裁决；本提案不裁决撤销派发、保留队列允许启动或其他任何处置，也不新增 Runner 强制停止、Harness 终止协议、队列回收 / 重派 / 恢复机制。

门禁的禁止范围是**执行启动与派发**，不是禁止 Planner 进行只读分析、规划评估、记录风险或准备恢复方案。门禁是父级状态下的执行调度约束，不改变本节及 §4.11 / §4.13 转移表的任何合法转移边（`READY → IN_PROGRESS` 边保持合法，仅在 Goal PAUSED / BLOCKED 期间被父级门禁挡住）。

边界（CONFIRMED）：Goal 状态机无 REVIEW、DEFERRED、COMPLETED 态；恢复语义不套用于 WorkItem / Milestone（§4.17）。

### 4.13 Milestone 领域实体（CONFIRMED，DEV-TASK-018）

- Milestone 是独立领域实体，不是 WorkItem 分组标签。
- 每个 Milestone 归属且仅归属一个 Goal；一个 Goal 可包含多个 Milestone。
- Milestone 拥有自己的目标、完成标准、生命周期与验收记录。
- 一个 Milestone 可包含多个 WorkItem；WorkItem 至多归属一个 Milestone，也可以不属于任何 Milestone。
- Milestone 完成不自动意味着 Goal 达成。

**Milestone 生命周期（CONFIRMED）**：`PROPOSED`、`READY`、`IN_PROGRESS`、`REVIEW`、`COMPLETED`、`BLOCKED`、`DEFERRED`、`PAUSED`、`CANCELLED`。

- `COMPLETED` 与 `CANCELLED` 为终态，不可重新打开。
- 后续相关工作须创建新 Milestone 并与前一个建立关联。
- 其余状态均非终态。

**创建与授权（CONFIRMED）**：

- 人类可以在 `PROPOSED` 态创建 Milestone。
- Planner 可以在 Goal 授权边界内创建 Milestone。
- 授权范围内，Planner 可将 Milestone 直接纳入计划，无须逐次请求人类批准。
- 超出授权范围的 Milestone 需要人类批准。
- 改变 Goal 成功标准或授权边界的变更需要人类批准。

**依赖与并行（CONFIRMED）**：

- Milestone 可依赖同一 Goal 下的多个其他 Milestone；禁止循环依赖。
- 依赖未满足时，受影响的 Milestone 不得开始。
- 依赖变更保留旧/新关系、原因、发起者与时间戳。
- 独立 Milestone 经 Planner 检查资源与冲突约束后可以并行。

**Milestone 下的 WorkItem 组织（CONFIRMED）**：

- Planner 可在 Goal 授权范围内在 Milestone 下创建、拆分、合并 WorkItem。
- 操作必须保留来源、原因、时间戳与 Planner 决策。
- 不得改变已确认的 Milestone 目标与完成标准。
- 若操作影响 Milestone 完成标准，必须重新评估影响并记录。
- 扩大授权需要人类批准；拆分、合并不得绕过授权或验收要求。

**验收（CONFIRMED）**：

- Milestone 完成由其自身已确认的完成标准决定，不按已完成 WorkItem 计数判定。
- 已取消的 WorkItem 不自动计为完成。
- Planner 可以提议替代 WorkItem，但不得降低已确认的验收标准。
- Reviewer 独立检查完成标准与交付证据。
- 验收通过后 Milestone 才进入 `COMPLETED`。
- WorkItem 完成不自动改变 Milestone 状态。
- Milestone 完成触发 Planner 对 Goal 进度的重新评估。
- 最后一个 Milestone 完成不自动达成 Goal；Goal 达成需要其已确认的成功标准与正式人类确认。

**取消（CONFIRMED）**：

- 人类可以取消 Milestone；Planner 可以提议取消，但不得独立取消已确认的 Milestone。
- 取消前检查受影响的 WorkItem、Task、依赖的 Milestone 与既有交付物。
- 必要时停止后续执行并保留既有成果。
- 记录原因、发起者、确认者（如适用）、时间、替代 Milestone 与未完成工作的处理。
- 已完成的 Milestone 不可取消，其历史不可改写。

**Milestone 完整状态机（CONFIRMED，DEV-TASK-021 恢复；状态集合见本节生命周期段 9 态）**：

| 当前状态 | 合法目标状态 |
|---|---|
| PROPOSED | READY / CANCELLED |
| READY | IN_PROGRESS / BLOCKED / DEFERRED / CANCELLED |
| IN_PROGRESS | REVIEW / BLOCKED / PAUSED / CANCELLED |
| REVIEW | COMPLETED / IN_PROGRESS / BLOCKED / PAUSED / CANCELLED |
| BLOCKED | 恢复到进入前状态（READY / IN_PROGRESS / REVIEW，按 `resume_status`），或 CANCELLED |
| DEFERRED | READY / CANCELLED |
| PAUSED | 恢复到进入前状态（IN_PROGRESS / REVIEW，按 `resume_status`），或 CANCELLED |
| COMPLETED | 无出边（终态） |
| CANCELLED | 无出边（终态） |

**转移与恢复附加规则（CONFIRMED，DEV-TASK-021 FIX-01C）**：

1. BLOCKED / PAUSED 进入时保存 `resume_status`（进入前状态）、原因、发起者、时间；恢复时必须回到 `resume_status` 所记录的进入前状态。
2. DEFERRED 仅可从 READY 进入，恢复回到 READY。
3. 恢复前必须重新检查：所属 Goal 的当前状态（Goal PAUSED / BLOCKED 期间均不得绕过父级约束恢复执行，§4.12）、所依赖 Milestone 的状态（本节依赖规则）及自身执行条件；任一不满足不得恢复。
4. Goal PAUSED / BLOCKED 期间适用 §4.12 父级执行门禁（对 Milestone 与 WorkItem 无差别）：Milestone 从 `READY` 首次进入 `IN_PROGRESS` 同样被禁止，不允许派发新 Task，PAUSED / BLOCKED 恢复必须先通过父级状态检查，不得借规划操作绕过；Goal 恢复 ACTIVE 后，由 Planner 重新评估，不自动批量恢复；本 Milestone 已保存的 `resume_status` 保留，不因 Goal 恢复而覆盖。
5. REVIEW → IN_PROGRESS 必须记录 Reviewer 的具体缺陷及可验证整改要求；每次重新提交 REVIEW 形成新的验收记录，不覆盖既有记录。
6. IN_PROGRESS → REVIEW 必须提交成果和验收证据；进入 COMPLETED 必须通过独立 Reviewer 验收（本节验收段）。
7. COMPLETED / CANCELLED 终态不可重新打开（本节生命周期段已确认）。
8. Milestone 完成不自动意味着 Goal 达成（本节验收段）。
9. WorkItem 状态机独立（§4.11）：两表转移边同形但实体与实例不同，不得混用（§4.17）。

### 4.14 WorkItem 领域实体与工作注册表的关系（CONFIRMED，DEV-TASK-018）

- 概念分离确认：WorkItem 领域实体拥有工作定义、范围、Owner、完成条件、Task 组织、依赖、生命周期与验收；现有 `core.work_item` 保持通用工作注册表定位（统一注册、查询与 Activity/Feed 索引）；注册表不拥有 WorkItem 业务生命周期。
- 每个 WorkItem 领域实体必须有且仅有一条对应的 `core.work_item` 注册表记录；该关联强制且一对一。
- 注册表状态不得覆盖或反向变更 WorkItem 领域状态。
- 注册表记录的存在本身不代表工作已开始或已通过验收。
- **注册映射适用范围（CONFIRMED，DEV-TASK-024 任务书确认清单，2026-12-07 项目负责人确认）**：强制一对一注册仅适用于 WorkItem 领域实体；Goal 与 Milestone **不强制映射**到 `core.work_item`（取代本节原先「该关系尚未裁决、明示不得推断」的 OPEN 标注，§8 #12 已关闭）。如未来考虑为 Goal / Milestone 增加任何注册映射，属注册表扩域问题，须满足 §8 #11 的扩域准入要求；本条不改变 Goal / Milestone 自身的领域定义与状态机。

### 4.15 领域对象关联边界（CONFIRMED，DEV-TASK-018）

- WorkItem 归属唯一 Goal，至多归属一个 Milestone，可以没有 Milestone（§4.2）。
- Task 有唯一的主要 WorkItem 归属（§4.2）。
- Requirement、ADR、Design 及其他领域对象可与 WorkItem 关联，而不成为 WorkItem 子实体。
- 不是每个注册表对象都必须归属某个 WorkItem。
- 注册表关联不得形成强制的全局父子树。

### 4.16 Task 重指派（CONFIRMED，DEV-TASK-018）

- 未执行的 Task 可由 Planner 重指派，并记录原因。
- 执行中的 Task 须先处理其当前执行，再进行显式重指派。
- 已完成的 Task 不可重指派；其原始归属是不可变历史。
- 保留旧/新 WorkItem、原因、发起者与时间戳。
- 重指派不得改写执行历史，不得绕过 Goal 授权与验收。

### 4.17 三实体状态机边界与差异（CONFIRMED，DEV-TASK-021 FIX-01D）

WorkItem（§4.11）、Goal（§4.12）、Milestone（§4.13）是三个独立实体上的三个独立状态机。差异对照：

| 项目 | WorkItem | Goal | Milestone |
|---|---|---|---|
| 主要目的 | 管理具体工作 | 管理最终目标 | 管理阶段性目标 |
| 状态集合 | 9 态（§4.11） | 6 态（§4.12） | 9 态（§4.13） |
| BLOCKED 恢复 | 原状态（`resume_status`） | ACTIVE | 原状态（`resume_status`） |
| PAUSED 恢复 | 原状态（`resume_status`） | ACTIVE | 原状态（`resume_status`） |
| DEFERRED | READY → DEFERRED → READY | 不支持 | READY → DEFERRED → READY |
| REVIEW | 有 | 无 | 有 |
| COMPLETED | 终态 | 无此状态 | 终态 |
| ACHIEVED | 无此状态 | 终态 | 无此状态 |
| CANCELLED | 终态（入边：全部非终态） | 终态（入边：仅 ACTIVE） | 终态（入边：全部非终态） |
| Goal PAUSED/BLOCKED 下的执行门禁 | 受门禁：不得 READY 首启、不得恢复、不得接收新 Task 派发 | ——（自身即父级，无父级门禁） | 受门禁：同 WorkItem |

- **不得混用（CONFIRMED）**：不得把 Goal 的恢复语义（恢复回 ACTIVE、不用 `resume_status`）套用到 WorkItem 或 Milestone；WorkItem 与 Milestone 转移表同形，但实体、实例与恢复上下文各自独立，不得合并或互相套用。
- **父级约束（CONFIRMED，DEV-TASK-022 补全表达、DEV-TASK-023 补全执行门禁）**：Goal PAUSED / BLOCKED 不自动修改下属 Milestone、WorkItem 的领域状态，但对下属工作的执行调度构成父级执行门禁；Goal 未恢复 ACTIVE 前，下属 Milestone / WorkItem 不得绕过父级状态单独恢复执行，也不得从 `READY` 首次进入 `IN_PROGRESS` 或接收新 Task 派发（PAUSED 与 BLOCKED 门禁一致；不得借新建 / 拆分 / 重指派绕过，§4.12）；Goal 恢复 ACTIVE 后由 Planner 重新评估，不自动批量恢复；下属实体已保存的 `resume_status` 保留，不因 Goal 恢复而覆盖。
- **运行时细节（OPEN，不推导）**：Goal PAUSED / BLOCKED 期间运行中执行（如 Harness）的停止方式、强制终止策略等运行时细节未经确认，本文不推导、不标 CONFIRMED；状态机技术实现属 §8 #16，Git 执行侧联动见 §6.17 结论 D；已派发但尚未开始的 Task 的处置（FUP-01）属运行时调度与父级执行门禁的交界问题，维持 OPEN（§8 #17）。
- **非自动传导（CONFIRMED）**：Task 全部完成 ≠ WorkItem 完成；PR/MR 合并 ≠ WorkItem 完成（§6.1）；WorkItem 完成 ≠ Milestone 完成；Milestone 完成 ≠ Goal 达成（§4.13 验收段）。

## 5. 与 PA-05 的冲突分析（概念与关联规则已裁决；实现机制与文档口径未裁决）

### 5.1 差异矩阵

| 维度 | 注册表事项 `core.work_item`（PA-05，已实施） | WorkItem 工作管理单元（本提案目标设计，CONFIRMED） |
|---|---|---|
| 概念性质 | 横切多态索引层：为任意领域对象提供统一 ID、状态投影、关系与 Activity | 领域管理单元：一项工作从提出到验收的全过程载体 |
| 归属 | `project_id`（Project 维度，可空） | 必须归属唯一 Goal；可选归属一个 Milestone |
| 与 Task 关系 | 单向注册指针（task 创建即注册；task 表无反向外键）；六关系类型均为引用，「关联不改变归属」 | 组织多个 Task；Task 必须有唯一主要归属，不应多归属 |
| 生命周期 | 8 值统一状态投影，随领域对象映射 | 独立生命周期——完整状态机已确认（WorkItem §4.11、Goal §4.12、Milestone §4.13，边界差异 §4.17） |
| 依赖 | `blocks` 关系无调度语义 | 依赖拓扑由 Planner 维护，未满足不得安排执行，禁止环（§4.10） |
| Owner / 优先级 / 完成条件 | 无对应字段（仅 created_by / 无 / 无） | 逻辑 Owner；优先级（含锁定）；可验证完成条件 |
| 授权语义 | 无 | 创建、范围变更、验收均受 Goal 授权边界约束 |
| 拆分/合并 | 无（`derived_from` 可表达来源引用） | 显式规则：原对象不删、新 ID、记录来源与审批、不绕授权 |
| 与 PA-06/PA-07 的关系 | Feed/已读/信息流基础设施 | 管理编排层，须不与 PA-07 Task/Run 状态体系重复 |

### 5.2 七个结构问题（逐一分析；Q1 概念与关联规则已裁决，余留均为实现机制与文档口径问题）

**Q1：现有 `core.work_item` 与新 WorkItem 是否为同一概念？——概念问题已裁决（不再 OPEN）**

> **DEV-TASK-024 分类更新（2026-12-07）**：「是否为同一概念」与「是否一对一注册」均已确认、不再列为 OPEN（§4.14：两概念分离 + 每个 WorkItem 领域实体强制对应一条注册记录 + 注册表状态不得反向覆盖领域状态；`core.work_item` 不是全局领域实体注册表）。余留 OPEN 仅为技术实现与文档口径问题（术语口径修订 §8 #1、注册表扩域/状态映射机制 §8 #11），不改变已确认的业务概念与关联规则。

> **DEV-TASK-018 更新（2026-12-07）**：项目负责人已确认两概念分离，且每个 WorkItem 领域实体强制对应一条 `core.work_item` 注册记录（§4.14）。该确认实质采纳了方向 A 的核心路径（独立领域实体 + 注册进现有注册表），方向 B（扩展现有表为管理单元本体）随之被排除；方向 C 涉及的文档术语口径修订与注册表扩域机制细节仍未裁决（§8 #1/#11）。以下原分析保留作为背景，不因此改写。

部分重叠，但按现有一手证据判定**不是同一概念**：注册表事项是「任意领域对象的统一索引行」（六类 target 共用一张表、每对象至多一行、状态是投影）；新 WorkItem 是「Goal 下承载授权、完成条件、Owner、Task 组织的管理实体」。一个新概念 WorkItem 会天然需要进入统一索引与信息流（PA-05 能力），但它承载的管理语义（Goal 归属、授权边界、完成条件验收、拆分合并、Owner）在注册表 schema 中没有落点，也不是注册表的定位。

候选方向（**历史分析背景，候选分类已失效**——DEV-TASK-024 分类更新：方向 A 核心路径已确认采纳（§4.14），余留扩域机制 OPEN（§8 #11）；方向 B 已明确排除（§4.14 注册表保持通用工作注册表定位），不再是候选且已移出 §7 PROPOSED 汇总；方向 C 概念区分已确认（§2 / §4.14），仅余正式文档术语口径修订 OPEN（§8 #1）。以下原文保留作为历史记录，不因此改写）：

- **方向 A**：新增独立领域实体承载 WorkItem 管理语义，并按 PA-05 惯例注册进现有注册表（扩展 `target_type`），统一状态/关系/Activity/Feed 直接复用。
- **方向 B**：把 `core.work_item` 本体扩展为管理单元（增加 goal/milestone/owner/完成条件等列）。与 PA-05-01「统一基础模型提供通用能力；领域对象保留独立模型」的注册表定位冲突，且六类现役对象共享该表，影响面大。
- **方向 C**：引入不同的领域术语区分两个概念（无论注册表层还是管理单元保留「Work Item」名称），消除同名歧义后再定实体模型。

**Q2：已确认的 WorkItem 强制注册关系如何落入现有注册表而不破坏 PA-05 统一事项能力？——业务关系已确认；余留为注册表扩域 / 等效实现机制（OPEN，技术实现问题）**

> **DEV-TASK-024 分类更新（2026-12-07）**：「是否同源」已裁决（两概念非同源但强制注册，§4.14）；本问余留部分 = 注册表扩域与状态映射的**实现机制**（OPEN，§8 #11），属技术实现问题，不改变已确认的业务概念与关联规则。扩域准入要求已确认（见下）。

WorkItem 领域实体必须按已确认规则注册到现有 `core.work_item`（§4.14）。扩域实现应保持注册表的横切索引层定位（PA-05-01），不将 WorkItem 管理语义加入注册表公共列；新增 `target_type` / `status` 值须通过显式 migration 扩域，并确保既有对象的注册、映射与 Feed 行为不回退。具体扩域方式、身份映射与状态同步机制仍 OPEN（§8 #11）。

> **DEV-TASK-024 补充（2026-12-07，CONFIRMED 准入要求）**：新增 `target_type` 必须具备明确业务理由，并定义身份映射、生命周期边界、状态同步及删除 / 归档语义（§8 #11）；「是否扩域、如何扩域」的具体机制仍未裁决。

**Q3：若不是同一概念，是否需要不同领域术语、不同实体或显式关联？——概念与实体/关联问题已裁决；余留仅为文档术语口径修订（OPEN，技术 / 文档问题）**

> **DEV-TASK-024 分类更新（2026-12-07）**：「不是同一概念」已裁决（§4.14）；「需要不同实体 + 显式强制关联」已裁决（独立领域实体 + 强制一对一注册，§4.14）。余留 OPEN = 现有正式文档（PA-05 语境与 `docs/dev/` 口径）的术语修订——属文档口径修订问题，不改变已确认的业务概念与关联规则（§8 #1、§5.2 Q5①）。

正式文档术语口径修订仍待后续文档更新：概念分离、独立实体及强制一对一注册关系已经确认。本问题不再涉及实体模型或关联方向选择，仅需在后续正式架构文档修订中统一术语指向；本文保留现有术语分析作为修订依据（§2、§4.14）。

**Q4：Task 当前独立生命周期如何与 WorkItem 生命周期配合？——OPEN**

事实：Task 有独立 13 态状态机与受守卫迁移通道；Task→注册表只有单向注册投影。已确认要求（§4.2）：Task 必须有唯一主要 WorkItem 归属、不应多归属——当前 schema 无该归属落点（候选：task 新增列 / 独立归属表 / 注册表关系扩展，均 PROPOSED 候选，未裁决）。Task 状态变化如何聚合进 WorkItem 状态（对照 PA-07/供稿记录中「基于必需交付门槛的确定性聚合」裁决是否延伸到 WI 层）——OPEN。

> **DEV-TASK-018 更新（2026-12-07）**：Task 重指派规则已确认（§4.16：未执行可由 Planner 重指派并记录原因；执行中先处理当前执行再显式重指派；已完成不可重指派、原归属为不可变历史；保留旧/新 WorkItem、原因、发起者、时间戳；不得改写执行历史或绕过 Goal 授权与验收）。归属的 schema 落点仍未裁决。

**Q5：PA-05 哪些规则仍然有效，哪些需要后续正式修订？——初步映射（PROPOSED）**

- 继续有效（不受本提案影响）：PA-05-01 统一基础模型与独立领域对象、PA-05-02 统一状态语义映射、PA-05-03/04 关系与维护、PA-05-05/06/07 Activity 与知识分离、PA-05-08 信息流、PA-05-09 已读状态。
- 需后续正式修订/补充（本提案不执行）：① 正式文档中的「WorkItem 管理单元」与「注册表事项（`core.work_item`）」术语指向统一，涉及 PA-05 文档语境与 `docs/dev/` 现行口径；② WorkItem→Task 主要归属关系的实现落点（独立于 PA-05-03 六类引用关系，具体机制仍 OPEN）；③ 为承载已确认的一对一注册关系而需采用的注册表扩展或等效技术方案，以及身份映射、状态同步实现（具体机制仍 OPEN，准入要求见 §4.14 / §8 #11）。

> **DEV-TASK-018 / DEV-TASK-024 更新（2026-12-07）**：概念分离、独立 WorkItem 实体及强制一对一注册关系均已确认（§4.14）。因此本清单不再讨论是否注册或是否扩域的业务必要性；仅列正式文档术语统一、WorkItem→Task 归属实现，以及既定注册关系的技术扩域 / 映射机制。

**Q6：PA-07 的 Task Dependency 与新增 WorkItem Dependency 如何分层？——分层方向 PROPOSED；精确关系 OPEN**

事实对照：Task Dependency V1（PA-07 §9）已是派发门禁层——AND 汇聚、DAG 写入查环、三值满足条件、终态解锁、`dependency_unmet` 跳过不失败、前置失败不级联取消后继。已确认的 WI 依赖语义（§4.10）与之一致的是：多依赖、禁环、未满足不安排执行、变更留痕、完成后不重开。

分层候选（PROPOSED）：WorkItem Dependency = 规划层（Planner 维护拓扑，决定「什么工作先于什么工作」）；Task Dependency = 派发门禁层（Orchestrator 确定性检查，决定「哪个 Task 可派发」）。两层不合并、不互相替代。

OPEN：WI 依赖满足的判定条件（其下 Task 全部完成？关键交付验收？）；WI 取消/阻塞是否向依赖它的 WI 传播（对照 PA-07「不自动级联取消」原则如何映射）；两层依赖图的同步机制。

**Q7：是否存在已有代码或 Migration 约束，需要后续单独设计？——是（IMPLEMENTATION FACT 清单）**

1. `ck_work_item_target` 6 值 CHECK：新概念若注册需显式 migration 扩域。
2. `ck_work_item_status` 8 值 CHECK：候选生命周期中 PROPOSED（提案待批）、READY、DEFERRED、PAUSED 无对应统一状态值（现 task 映射把 draft/ready 折叠为 `open`；无 deferred/paused 语义值）。
3. Goal 无运行时实体（= `ai.project_document` 文档，无 uuid 外键落点）：「WorkItem 必须归属唯一 Goal」需先裁决 Goal 的运行时形态。
4. `delivery.milestone` 存在但与 Goal 无关联；WI↔Milestone 关系无表。
5. `delivery.task` 无 work_item_id 列：WI→Task 归属需新列、新表或注册表扩展（Q4，未裁决）。
6. `core.work_item.project_id` 是 Project 维度；Goal 当前挂在 Project 下，WI 归属 Goal 与现有 project 归属维度兼容但语义不同。
7. `uq_work_item_target`：每对象至多一条注册行——不阻碍新增独立实体，但否决「用注册表行直接充当管理单元」的隐含路径。
8. `work_item_relation` 无环检测、无依赖语义：WI 依赖需要独立机制（对照 `delivery.task_dependency` 已有 AND/DAG/条件/advisory lock 实现），不能复用 `blocks` 关系充当依赖门禁。
9. `activity_type` 无 CHECK、`correction` 纠错活动有约定无写入点：§4.8「纠错通过新记录表达」落地时需补齐。

> **DEV-TASK-018 更新（2026-12-07）**：目标设计侧已确认 Goal 为独立领域实体（§4.12）、Milestone 归属唯一 Goal（§4.13）、WorkItem↔注册表强制一对一（§4.14）。第 3、4、5 条仍是事实基线上的现状缺口（目标设计未实现）；实现方案（表结构、外键落点、migration）未裁决、未授权。

### 5.3 结论

**DEV-TASK-018 更新后状态：概念关系已确认——WorkItem 领域实体与 `core.work_item` 注册表为两个概念，且每个 WorkItem 领域实体强制对应一条注册记录（§4.14）；但本提案整体仍为 PROPOSAL，未形成正式架构基线。** 实现机制、术语口径修订（Q5）与注册表扩域（Q7-1/2）仍须走正式架构决策流程（新增或修订 ADR）后方可实施。

**DEV-TASK-024 分类清理（2026-12-07）**：Q1「是否同一概念」与「是否一对一注册」不再列为 OPEN（已确认，§4.14）；Goal / Milestone 不强制映射到 `core.work_item` 已确认（§8 #12 关闭）；新增 `target_type` 扩域准入要求已确认（§8 #11）；方向 B 已移出 §7 PROPOSED 汇总。本节冲突分析全文保留作为历史背景；残留 OPEN 均为技术实现机制与文档口径修订问题，不改变已确认的业务概念与关联规则。

## 6. Git Integration：Provider-neutral 与多仓库 Branch 整合（DEV-TASK-019 扩展）

> 本节对应 §8 #7（原「PR、多个 Task Worktree 的整合策略」）。DEV-TASK-017 确认的 PR 边界全部保留（§6.1）；2026-12-07 项目负责人经 DEV-TASK-019 初批任务书确认 Git Integration 核心模型（§6.2–§6.8，CONFIRMED）；同日扩展版任务书另确认并发与整合队列（§6.10）、失败恢复与分支保留（§6.11）、状态分离（§6.12）、Git Operation History（§6.13）、Harness / MCP / Runner 执行架构（§6.14）、V1.0 不采用方案汇总（§6.15），实现事实与延后审核见 §6.16；DEV-TASK-020 增补 §6.17（Harness 直接执行 Git 与锁 / fencing 的保障缺口分析）。实现层细节仍 PROPOSED / OPEN（§6.9、§8 #7 余留）。初批任务书标注「尚未逐项确认」的 §6.9 条目已按扩展批裁决部分移入 CONFIRMED 小节（§6.9 保留迁移注记）。本节仍属 PROPOSAL，不构成正式架构基线。

### 6.1 PR/MR 与 WorkItem 的边界（CONFIRMED，DEV-TASK-017；原内容保留）

- GitHub PR 是 Git 变更集合、审查和合并机制，不是 WorkItem 或 Task。
- WorkItem 是工作管理入口。
- 一个 WorkItem 可以关联多个 PR。
- 一个 PR 可以包含多个 WorkItem 的成果，但必须注意审查和依赖边界。
- PR 合并不代表 WorkItem 自动完成。
- WorkItem 验收通过不代表 PR 自动合并。
- 不新增与 WorkItem 职责重叠的 Integration Review 实体。
- Git Integration 首期可作为关联信息和状态视图。

### 6.2 Git Provider-neutral（CONFIRMED，DEV-TASK-019）

- AI-PM 不得假设 GitHub 是唯一 Git Provider。
- 必须支持以下类型：GitHub、GitLab、Gitee、用户自建 Git 服务、普通 Git Remote。
- 基础 Git 能力与平台协作能力分离：
  - **基础 Git 能力**：Repository、Remote、Branch、Commit、Diff、Fetch、Push、Merge 等。
  - **可选平台能力**：PR/MR、Code Review、Approval、CI Pipeline、Webhook——均不是 WorkItem 工作流的必要前提。

### 6.3 WorkItem 与 Repository 参与关系（CONFIRMED，DEV-TASK-019）

- 一个 Project 可以关联多个 Repository。
- 一个 WorkItem 可以参与多个 Repository。
- 一个 Repository 可以参与多个 WorkItem。
- WorkItem 与 Repository 的参与关系使用轻量关联记录表达，不新增职责重叠的独立业务管理实体。
- 每个 WorkItem–Repository Participation 独立管理其 Branch 和整合状态。
- 不同 WorkItem 在同一 Repository 中必须拥有相互隔离的工作分支和整合上下文。

### 6.4 Branch 层级（CONFIRMED，DEV-TASK-019）

- 每个 WorkItem 在其参与的每一个 Repository 中，都有一个 WorkItem Branch，推荐命名 `workitem/<work-item-key>`。
- Task 从对应 Repository 的 WorkItem Branch 派生自己的 Task Branch。
- WorkItem Key 在不同 Repository 中可以使用相同命名。
- Branch 命名是推荐约定，不是强制 Provider 规则。
- 一个 Task 可以涉及多个 Repository，因此可以关联多个 Task Branch。
- 一个 Task Branch 只能属于一个确定的 Repository。
- Task Agent/Harness 只开发自己的 Task Branch，不直接修改共享 WorkItem Branch 或 TargetBranch（Runner 只负责启动和监督 Harness，不执行 Branch 写操作，见 §6.14；DEV-TASK-019 扩展批术语修正）。

层级示例（推荐命名约定，非强制规则）：

```text
frontend repository:
  main                              (TargetBranch)
    └── workitem/WI-123             (WorkItem Branch)
          ├── task/WI-123-001       (Task Branch)
          ├── task/WI-123-002       (Task Branch)
          └── task/WI-123-003       (Task Branch)

backend repository:
  main                              (TargetBranch)
    └── workitem/WI-123             (WorkItem Branch)
          ├── task/WI-123-004       (Task Branch)
          ├── task/WI-123-005       (Task Branch)
          ├── task/WI-123-006       (Task Branch)
          ├── task/WI-123-007       (Task Branch)
          └── task/WI-123-008       (Task Branch)
```

### 6.5 Task Branch 整合前的强制同步（CONFIRMED，DEV-TASK-019）

**每次准备将 Task Branch Merge 到 WorkItem Branch，都必须先同步最新 TargetBranch**（项目负责人明确确认）。

V1.0 强制流程：

1. Fetch 对应 Repository 的最新远程状态。
2. 获取最新 TargetBranch Commit。
3. Merge TargetBranch → WorkItem Branch。
4. 检查同步结果。
5. 如果发生冲突或同步失败，停止流程，不得继续 Task Branch Merge。
6. 同步成功后，检查 Task Branch 的提交、基线、Diff 和兼容性。
7. Merge Task Branch → WorkItem Branch。
8. 执行必要验证。
9. 记录同步 Commit、Task Merge Commit、验证结果和操作历史。

同步和 Task 整合均采用 Merge。

V1.0 规则：

- 不自动 Rebase。
- 禁止 Force Push。
- 不丢弃任何一侧已有提交。
- 不得在冲突未解决时继续整合。
- 必须保护并发写入，防止两个 Task 同时修改 WorkItem Branch 导致丢失更新。

基线过期检查：如果 TargetBranch 在同步完成后又发生变化，整合前必须重新检查其最新状态；发现基线已过期时，重新执行同步流程。

### 6.6 WorkItem Branch → TargetBranch（CONFIRMED，DEV-TASK-019）

这是独立于 Task Branch 内部整合（§6.5）的第二阶段。

进入 REVIEW 不强制要求 WorkItem Branch 已经 Merge 到 TargetBranch；进入 REVIEW 的前提是：

- WorkItem 内所有必需 Repository Participation 完成内部整合。
- 跨 Repository 验证完成。
- 交付物和验收证据准备完成。

WorkItem 验收通过后，根据 WorkItem 完成条件、Repository 保护规则和 Goal 授权，执行 WorkItem Branch → TargetBranch。

目标分支整合规则：

- 使用 Merge 作为 V1.0 默认方式。
- 遵循 Repository 自身的保护规则和授权要求。
- 如果 Provider 支持 PR/MR，可以通过 PR/MR 完成。
- 如果是普通自建 Git，则允许使用原生 Git Merge。
- 不得绕过人工审批要求和仓库保护规则。
- WorkItem 独立 Reviewer 验收通过后，才具备进入 TargetBranch 整合阶段的资格（DEV-TASK-019 扩展批补充）。
- 默认由人类批准后执行 Merge；只有 Project / Repository Git Integration Policy 明确授权时，才允许自动整合（DEV-TASK-019 扩展批补充）。
- PR/MR 只是可选流程；原生 Git Merge 必须始终可用（DEV-TASK-019 扩展批补充，与 §6.2 Provider-neutral 对应）。
- Git 整合失败不撤销 WorkItem 验收结果（DEV-TASK-019 扩展批补充；详见 §6.12）。

### 6.7 多 Repository 非原子性（CONFIRMED，DEV-TASK-019）

- 不同 Repository 的 Git 操作不构成原子事务。
- 必须支持某些 Repository 整合成功、另一些失败。
- 明确记录每个 Repository 的独立状态。
- 保留已经成功的整合结果。
- 不得因为某一个 Repository 失败就声称其他 Repository 已回滚。
- 失败后允许在已有结果基础上继续恢复和整合。
- Git Integration 状态属于集成层状态，不得反向覆盖 WorkItem 领域状态。

### 6.8 保留边界（CONFIRMED，DEV-TASK-019）

- GitHub PR/MR 不是 WorkItem；PR/MR 不是 Task。
- Git Branch 不是独立业务管理实体。
- Task 完成不代表 WorkItem Branch 已整合。
- WorkItem Branch 整合完成不代表 TargetBranch 已更新。
- PR/MR 合并不自动代表 WorkItem 验收通过。
- WorkItem 验收通过不意味着可以绕过 TargetBranch 保护规则。
- Git Integration 不替代 Planner、Task Orchestrator 和 Reviewer 的职责。
- 多 Repository 的集成状态不能代替 WorkItem 的领域状态。

### 6.9 实现约束建议（余留条目 PROPOSED；原条目已按扩展批裁决部分移入 §6.10–§6.11）

> **迁移注记（2026-12-07 扩展批）**：初批任务书对本节全部条目标注「尚未逐项确认，不得视为已确认决策」。扩展版任务书随后明确确认了其中并发串行化与预期 HEAD 检查（→ §6.10）、`OUTCOME_UNKNOWN` 先核验（→ §6.11）、Participation 集成状态独立记录（§6.3 已确认）、V1.0 不自动删除 Branch 且 Task Branch 保留至 WorkItem 验收完成（→ §6.11；原「分支清理策略不在范围内确定」被部分替代）。按「用户已明确确认的规则不得降级成未确认建议」的要求移入 CONFIRMED 小节；初批历史原状见提交 2d4bdd76。

仍 PROPOSED（裁决前不得实施）：

- WorkItem Branch 创建时记录其初始 TargetBranch Commit。
- 每次同步记录同步前后的 TargetBranch 与 WorkItem Branch Commit（记录语义上限已由 §6.13 Git Operation History 确认；本条仅指快照字段落点等实现粒度）。
- Task Branch 创建时记录其来源 WorkItem Branch Commit。

**OPEN（§8 #7 余留）**：上述快照记录粒度逐项裁决；整合操作的实现机制（编排归属、锁 / fencing 实现方式）；分支验收完成后的删除、归档和清理策略。

### 6.10 并发与整合队列（CONFIRMED，DEV-TASK-019 扩展批）

- 同一 WorkItem、同一 Repository 的多个 Task 可以并行开发。
- 同一 WorkItem Branch 上的 Merge 必须串行执行；不同 Repository 的整合可以并行；不同 WorkItem 的独立 Branch 之间可以并行。
- Repository Integration Queue 负责串行化同一 WorkItem Branch 的整合。
- 每次整合都重新执行完整同步和检查流程（§6.5），不得复用上一次整合的同步结果。
- 锁由 Git Integration 服务统一管理，Harness / Task Agent 不得自行管理锁。
- 锁需要租约、续租及 fencing token 或等效保护；Branch 更新必须检查预期 HEAD。
- **保障边界（DEV-TASK-020）**：锁租约、fencing token 与预期 HEAD 检查属于 AI-PM 服务侧与 Harness 本地检查侧的机制，**不构成对 Harness 直接执行 Git（§6.14.2）的完整 fencing 保障**——缺口分析与可证明 / 无法证明性质的分界见 §6.17。
- 队列默认 FIFO，依赖前置优先；Planner 可以调整未开始任务的顺序，并必须记录调整原因。
- 不允许持有已过期锁的旧执行者继续写入。

### 6.11 失败恢复与分支保留（CONFIRMED，DEV-TASK-019 扩展批）

多 Repository 非原子性本身已在 §6.7 确认；本节补充恢复与保留规则：

- `INTEGRATED` 是 Git Integration 层的整合结果值，**不是 Task 领域生命周期状态**；Task 领域状态机不新增 `INTEGRATED`（状态分离见 §6.12）。
- **Repository Integration Status**：一个 Task 涉及多个 Repository 时，按 Repository 分别记录各自的整合结果（每个 WorkItem–Repository Participation 亦独立管理其整合状态，§6.3）。
- **Task Integration Status**：由该 Task 所有必需 Repository 的 Repository Integration Status 汇总得出；只有全部必需 Repository 整合成功，Task Integration Status 才为 `INTEGRATED`；部分成功时保留各 Repository 的独立结果，不合并、不改写。
- WorkItem 只有在其所有必需 Repository Participation 均满足内部整合和验证条件后，才可进入 REVIEW（与 §6.6 进入 REVIEW 的前提一致；该前置以 Participation 的内部整合与验证为准，不以 TargetBranch 整合结果为准）。
- 出现 `OUTCOME_UNKNOWN` 时，必须先检查实际 Commit 与远端状态，禁止盲目重试。
- 整合失败不删除任何 Branch 或 Commit。
- Task Branch 整合成功后不立即删除，保留至 WorkItem 验收完成。
- V1.0 不实现 Branch 自动删除机制；验收完成后的删除、归档和清理策略仍 OPEN（§6.9）。

### 6.12 WorkItem 状态与 Git 状态分离（CONFIRMED，DEV-TASK-019 扩展批）

§6.8 已确认的分离原则（Task 完成 ≠ Branch 整合、PR/MR 合并 ≠ WorkItem 完成、Git 状态不得反向覆盖领域状态）全部保留；本节补充完成后的整合独立性与冲突处理规则：

- WorkItem 进入 REVIEW 不要求 WorkItem Branch 已经 Merge 到 TargetBranch（§6.6）。
- **状态归属（DEV-TASK-020 FIX-03）**：`Task Integration Status` / `Repository Integration Status` 是 Git Integration 层状态（§6.11）；`INTEGRATED` 仅是整合层结果值，不属于 Task、WorkItem 任一领域状态机。
- Task 领域状态机不因整合进展新增状态值；整合进展只通过 Git Integration 层状态表达。
- Git Integration 状态不得反向修改 Task、WorkItem 的领域状态（§6.7 / §6.8 分离原则的整合侧重申）。
- WorkItem 完成验收后，Git Integration 仍可独立进行 WorkItem Branch → TargetBranch 整合。
- WorkItem 已完成后，TargetBranch 整合失败不得将 WorkItem 改回 IN_PROGRESS 或 REVIEW。
- 若需要修改代码解决整合冲突，创建新的 Conflict Resolution WorkItem，归属原 WorkItem 所属的 Goal。
- Conflict Resolution WorkItem 的 description 记录原 WorkItem Key、Repository、Branch 和冲突原因；不为此新增专门的强链接数据结构。
- Conflict Resolution WorkItem 验收通过不代表原 Git 整合自动成功，仍须重新执行整合和验证。

### 6.13 Git Operation History（CONFIRMED，DEV-TASK-019 扩展批）

- V1.0 使用统一的 Git Operation History，不按操作类型拆分审计表。
- **Git Operation History 是追加式（append-only）历史（DEV-TASK-020 FIX-04）**：普通业务操作不得覆盖、修改或删除既有审计记录。
- 每条记录必须能够区分：操作者；操作对象（Repository 与 Source / Target Branch）；操作前后的 Commit SHA；开始和结束时间；结果（成功、失败、冲突或未知）；失败原因（如有）。
- 重试、恢复和人工干预均**新增记录**，不覆盖、不改写历史记录。
- 操作结果未知（`OUTCOME_UNKNOWN`）时：先保留原始记录，核验与恢复动作另起新增记录并与原记录显式关联；失败后的后续处理以新增记录表达，不得改写原记录。
- 数据库权限控制、物理不可变性与具体审计表实现方式未确认，维持 OPEN（§8 #15）；本节不新增实现架构。

### 6.14 Harness / MCP / Runner 执行架构（CONFIRMED，DEV-TASK-019 扩展批）

本节为扩展批新增重点，明确 V1.0 执行链路的职责边界；其中与既有实现相关的部分另行标注，实现事实汇总于 §6.16。

#### 6.14.1 Runner 职责（CONFIRMED）

- Runner 接收 `TaskId` 或 `TaskKey`（具体执行请求字段按现有 Runner / SEM 契约）。
- Runner 负责唤起 Harness、监督 Harness 进程及执行生命周期。
- Harness 通过 MCP 获取 Task 内容、上下文和授权信息。
- Runner 不负责 Planner、Git Integration 业务判断或 Git Key 授权。
- 不把 Runner 改造成 Task MCP Client 或 Git Credential Broker。
- 不要求 Harness 与 Runner 另行建立专用 HTTP / WebSocket 通信协议。

#### 6.14.2 Harness 执行 Git（CONFIRMED）

- V1.0 确认由 Harness 执行 Git 操作，包括：Branch 创建、Git Commit、Fetch、TargetBranch → WorkItem Branch Merge、Task Branch → WorkItem Branch Merge、WorkItem Branch → TargetBranch Merge、Push、Diff / 冲突检查及必要验证。
- Git Commit 是本地操作，不需要 SSH Key；访问远端的 Fetch / Push 等操作需要相应凭据。
- Harness 通过 MCP 获取 Git Key，并在其执行环境中使用。
- V1.0 暂不为此引入独立 Git Execution Gateway 或 Runner Credential Broker。
- **保障边界（DEV-TASK-020）**：本条已确认架构下，Harness 持有 Git Key 与本地 Git 执行能力直至执行结束；锁 / fencing 机制对该写入通道的保障缺口分析见 §6.17（Gateway / Broker 维持 §6.15 排除，不因缺口重新引入）。

#### 6.14.3 MCP Service（职责 CONFIRMED；传输协议 PROPOSED）

- `smark-mcp` 是独立部署的服务，与 AI-PM 同级。
- Harness 作为 MCP Client，通过网络访问 MCP。
- MCP 负责向 Harness 暴露 Task、上下文、Git 凭据申请及 Git Operation Report 等接口。
- AI-PM 仍然是 Project SSH Key 的权威管理者和授权决策者。
- MCP 通过 AI-PM 内部 API 获取授权结果和凭据，不直接访问 AI-PM 数据库。
- Harness 不直接访问 AI-PM 数据库。
- **传输协议建议（PROPOSED）**：采用 MCP 标准 Streamable HTTP，不额外设计 WebSocket 自定义 MCP 传输。此项为架构建议，除非已有正式决策文件明确确认，不得标记为正式确认。

#### 6.14.4 Git Key 获取（主规则 CONFIRMED；工具命名 PROPOSED）

- Harness 通过 MCP 请求指定 Repository 的 Git Key。
- 每次请求绑定 Task、Project、Repository 和当前执行上下文。
- 一个 Task 涉及多个 Repository 时，分别获取对应 Repository 的凭据。
- Key 沿用 AI-PM 现有 Project SSH Key 管理与 Repository 绑定机制（现状见 §6.16），不重新设计 Key 存储。
- MCP 工具名建议 `git_credential_acquire` / `git_credential_release`（PROPOSED——仅为命名建议，不是已存在的接口）。
- Harness 获取 Key 后执行需要远端认证的 Git 操作。
- V1.0 暂不扩展凭据隔离、临时 Agent、加密注入、短期凭据租约等复杂安全机制；此为安全设计范围的明确暂缓，不代表已完成安全评审或认可所有风险。
- SSH Key 完整性审查、轮换能力和凭据安全专项审核仍列为后续事项（§6.16）。

#### 6.14.5 Git Operation Report 与核验（CONFIRMED）

- Harness 通过 MCP 提交 Git Operation Report。
- 报告至少包含：Repository、操作类型、Source / Target Branch、操作前后的 Commit SHA、执行结果、错误信息及必要验证结果。
- AI-PM Git Integration Controller 管理授权、整合计划、队列、锁和操作状态。
- Controller 不仅依赖 Harness 报告，还必须核验实际 Commit 和 Git Remote 状态。
- Git Integration 状态与 Task、WorkItem 领域状态分离（§6.12）。

### 6.15 V1.0 明确不采用的方案（CONFIRMED，DEV-TASK-019 扩展批）

以下方案已明确不属于 V1.0，任何设计或实现不得擅自引入：

- 独立 Git Execution Gateway。
- Runner Credential Broker。
- Runner 主动承担 Task MCP Client 职责。
- MCP 主动连接 Runner 并控制 Runner 本地 Agent。
- Harness 与 Runner 的额外专用通信协议。
- 为 V1.0 引入复杂 SSH Agent 生命周期、临时凭据续租和自动 Key 轮换系统。
- 自动 Rebase（§6.5）。
- Force Push（§6.5）。
- GitHub PR/MR 作为唯一整合方式（§6.2）。
- 多 Repository 原子回滚（§6.7）。
- Branch 自动删除（§6.11）。

### 6.16 现有实现事实与延后审核（IMPLEMENTATION FACT + OPEN，DEV-TASK-019 扩展批）

> 以下事实基于 2026-12-07 只读核验：ai-pm @ 8e8e22af（本文事实基线）、smark-linux-runner @ 0e13568、smark-mcp @ c7730792。设计决定（§6.2–§6.15）与实现事实严格分开。

**IMPLEMENTATION FACT：**

- AI-PM 已有 Project SSH Key 存储、加密与 Repository 绑定机制：`integration.project_ssh_key`（0021 放宽 key_type 支持导入外部私钥；0022 多行化 + `project_repository.ssh_key_id` FK RESTRICT + `is_default` 回退语义，应用层回退单点 `pm-application/src/repository/ssh_key.rs`）；密钥加密封存见 `pm-application/src/secret.rs` 与 `examples/seal_ssh_key.rs`。沿用现有实现，不重新设计 Key 存储。
- AI-PM 服务端现有 Git 通道 `pm-application/src/git_access.rs` 为**只读**子进程封装（`ls-remote` / `clone` / `log` / `show` / `ls-tree`；`fetch` 仅限自有 bare clone 缓存；不提供 push）。服务端写通道（push / merge）现状不存在；Harness 侧 Git 执行（§6.14.2）是目标设计，不是已实现事实。
- Git Provider OAuth / App 集成无实现；现状凭据通道仅有 Project SSH Key。不得把 Provider OAuth/App 描述为已实现。
- `smark-linux-runner`（HEAD 0e13568）已实现：systemd 管理的 Runner Supervisor、接收 SEM 执行投递并监督单个 CLI Agent/Harness 进程、结构化 argv 启动、stdout/stderr 有界捕获、字节级 secret 脱敏、退出观测与 PID/starttime 身份证据；`src/bootstrap.rs` 提供 Scoped MCP Bootstrap 环境组装（机制而非权威：不签发、不存储、不代理凭据，bootstrap 值仅经环境变量传递并自动注册脱敏）。Runner 模块文档自述「remains a process supervisor: it never becomes a Task MCP client and never fetches task content on the Agent's behalf」——与 §6.14.1 职责边界一致。Computer / Runner 注册与身份生命周期属 SEM，不在该仓实现。
- `smark-mcp`（HEAD c7730792）当前为**纯设计文档仓**（V1.0 架构设计集，提案待独立审查），README 明示尚无任何实现代码；其真实 MCP 工具、HTTP Transport、Task 授权与凭据接口以未来实现代码核验为准，目标架构不得写成已实现事实。
- Runner Identity 身份认证与传输加密是两个概念；不得仅凭身份签名机制声称 HTTP 通道已加密。

**延后到设计稿定稿后的统一审核（OPEN）：**

1. AI-PM Project SSH Key 完整性审查。
2. MCP Git Key 获取接口与 AI-PM 授权契约的代码差距审核。
3. Linux / Windows Runner Bootstrap 与 Harness 实际执行环境的兼容性审核。
4. 凭据安全专项审查。
5. 数据模型、API、并发锁和审计实现落点审核。

### 6.17 Harness 直接执行 Git 与锁 / Fencing 的保障缺口分析（DEV-TASK-020 FIX-02；分析结论 + OPEN）

> 本节为独立审查要求的缺口分析，基于 §6.10 / §6.14 已确认架构推导，不新增已确认机制、不推翻已确认架构、不引入 §6.15 排除项。结论按「可证明 / 依赖条件 / 无法严格证明 / 留后续审查」四类分界（2026-12-07 项目负责人确认此分析框架与划线）。

**审查场景（竞态基线）**：

1. Harness A 获得整合锁（租约 + fencing token T1）。
2. Harness A 执行期间锁租约过期。
3. Harness B 获得新租约（token T2，T2 > T1）并开始后续整合。
4. Harness A 尚未停止，仍持有 Git Key 与本地 Git 执行能力。
5. Harness A 与 Harness B 可能对同一 Branch（WorkItem Branch 或 TargetBranch）发起写操作。

**机制逐项核对**：

| 机制 | 已确认内容 | 能保障的性质 | 不能保障的性质 |
|---|---|---|---|
| 锁租约 + fencing token（§6.10） | 锁由 Git Integration 服务统一管理；不允许持有已过期锁的旧执行者继续写入 | **服务侧授权互斥**：任一时刻至多一个有效租约；过期持有者在服务侧不再被授权（token 单调可比较） | 对 Harness 侧实际 Git 写入无强制力：Git 协议不携带 AI-PM fencing token，普通 Git Remote 不识别该 token |
| Harness 停止 / 取消 / 失效确认 | Runner 负责唤起与监督 Harness 进程（§6.14.1）；不要求 Harness 与 Runner 另建专用协议、不要求 MCP 主动连接 Runner（§6.14.1、§6.15） | 进程级监督可观测 Harness 退出 | 「租约过期 → 停止 Harness → 确认已停止」无联动机制；租约过期本身不产生任何停止动作或停止确认证据 |
| Git 操作前锁有效性检查 | 锁归服务管理、Harness 不得自行管理锁（§6.10）；操作前是否向服务复核锁有效性属实现设计（OPEN，§8 #7） | 若实现，可把大部分越权写挡在事前 | check 与 act 非原子（TOCTOU）：复核通过后、写完成前租约仍可能过期；且复核依赖 Harness 诚实执行，服务端无法强制 |
| Git 操作前预期 HEAD 检查 | Branch 更新必须检查预期 HEAD（§6.10 CONFIRMED） | 本地 Git 层 CAS：远端分支不是预期 HEAD 时拒绝更新，防「基于过期基线的覆盖写」 | 不能识别「另一执行者以相同预期 HEAD 并发写」；同样依赖 Harness 诚实执行 |
| Push 非强制更新保护 | V1.0 禁 Force Push、只 Merge（§6.5） | 远端若拒绝 non-fast-forward，可防覆盖已存在的其他提交 | fast-forward 场景下两个执行者先后 push 均会成功（无法区分越权者）；该保护依赖远端配置，属 Provider 控制面，不是 AI-PM 保障 |
| 操作后远端 Commit 核验 | Controller 必须核验实际 Commit 与 Git Remote 状态（§6.14.5 CONFIRMED） | 越权写入最终可被检测（事后审计性） | 事后检测不阻止第一次越权写；检测到之后的处置流程未确认 |
| `OUTCOME_UNKNOWN` 恢复 | 先核验实际状态、禁止盲目重试（§6.11 CONFIRMED） | 恢复操作不基于臆测结果（恢复安全性） | 与并发互斥无关：不缩小 A / B 竞争窗口本身 |
| 旧 Harness 未确认停止时新执行者能否写入 | 无已确认机制 | —— | 当前架构无法证明「旧执行者已停止」；新租约签发前是否强制等待旧执行者停止确认，属流程门禁裁决（OPEN） |

**结论 A——现有架构下可证明的性质**：

1. 服务侧授权互斥：锁租约唯一、过期租约在服务侧失效、fencing token 单调（§6.10）。
2. 丢更新防护的必要组件已确认：预期 HEAD 检查（§6.10）+ 禁 Force Push / 只 Merge（§6.5）+ 远端非强制更新保护；在「执行者诚实执行检查且远端启用非强制更新保护」前提下，不会覆盖远端已存在的其他提交。
3. 事后检测性：Controller 核验（§6.14.5）+ Git Operation History 追加式记录（§6.13）+ `OUTCOME_UNKNOWN` 先核验（§6.11）——越权或异常写入最终可被发现并留下不可改写审计记录。

**结论 B——依赖特定条件才成立的性质**：

1. 「过期租约持有者不再写入」依赖 Harness 进程被可靠停止、取消或隔离：Runner 已确认负责启停监督（§6.14.1），但「租约失效 → 停止 Harness → 确认停止」的联动与确认机制未确认（OPEN）。
2. 预期 HEAD 检查与非强制 push 的防覆盖效果依赖两个外部条件：Harness 诚实执行检查（Harness 持有 Git Key 与本地 Git 全控，检查不被服务端强制）；远端分支保护配置到位。

**结论 C——当前架构下无法严格证明的性质**：

1. check-and-act 原子性：锁有效性检查与 Git 写操作之间无服务端原子门（Git Execution Gateway 已被 §6.15 排除），TOCTOU 窗口不可消除。
2. 越权写阻止性：不能证明「持有过期租约的 Harness 无法对远端 Branch 完成 push」——SSH Key 在 Harness 执行环境中持续可用（凭据短租约 / 自动轮换属 §6.15 明确暂缓范围，重新引入须项目负责人裁决），Git 协议不携带 AI-PM fencing token，普通 Git Remote 不识别 AI-PM 内部锁状态。
3. **完整 fencing 不成立**：预期 HEAD 检查（Git CAS）、非强制 Push、AI-PM 锁租约三者任何单项或组合，都不构成对「Harness 直接执行 Git」的完整 fencing 保障；本文不将完整 fencing 标记为已确认性质，场景 5 中「A 在失去租约后写、B 同时写」的窗口在当前架构下只能收敛（缩小概率、事后检测），不能消除。

**结论 D——必须留到实现设计 / 安全专项审查（OPEN）**：

1. 租约失效与 Harness 生命周期的联动取消及停止确认机制；含「旧执行者未确认停止前是否允许新执行者写入」的门禁策略裁决。
2. 远端侧约束评估：Provider 服务端 hook / 受保护分支配置对保障边界的影响——Provider-neutral（§6.2）前提下仅可作为可选加固，不作为基础保障。
3. 凭据生命周期收紧（短租约、轮换）：属 §6.15 暂缓范围，重新纳入须项目负责人裁决，本提案不代为扩展。
4. 上述 1–3 与 §6.16 五项延后审核（凭据安全专项审查、并发锁实现落点审核等）合并执行；在此之前，完整 fencing 维持 OPEN（§8 #7/#15），不得为实现完整性降低安全要求或虚构保障。

**边界重申（CONFIRMED 不变）**：本节分析不重新引入 Git Execution Gateway、Runner Credential Broker、MCP→Runner 反向连接或 Harness–Runner 专用协议（§6.15）；不改变 Harness 直接执行 Git 的已确认架构（§6.14.2）；不要求 MCP 主动连接 Runner。

## 7. PROPOSED 汇总（全部非确认）

> **DEV-TASK-024 迁移注记（2026-12-07）**：原 P-2（冲突方向 A）核心路径已确认（§4.14），不得列于「全部非确认」汇总表，余留扩域机制见 §8 #11；原 P-3（冲突方向 B）已被 DEV-TASK-018 明确排除（§4.14 注册表保持通用工作注册表定位），已排除方向不再作为 PROPOSED 候选保留（P-1 移除先例，DEV-TASK-021）。两者历史候选原文见 §5.2 Q1（保留未改写）。P-4 改写为仅余文档口径修订建议。

| # | 提案内容 | 性质 |
|---|---|---|
| P-4 | 正式文档术语口径修订：区分「WorkItem 管理单元」与「注册表事项（`core.work_item`）」的术语指向（涉及 PA-05 文档语境与 `docs/dev/` 现行口径） | §5.2 Q1 方向 C 余留 / Q5①；概念区分已确认（§2 / §4.14），文档修订执行仍 OPEN（§8 #1）——不改变已确认概念与关联规则 |
| P-5 | PA-05 规则有效性映射与后续修订清单 | §5.2 Q5，供正式修订参考 |
| P-6 | WI Dependency=规划层 / Task Dependency=派发门禁层的分层 | §5.2 Q6 |
| P-7 | WI→Task 归属落点的三种机制候选（task 列 / 独立表 / 注册表扩展） | §5.2 Q4 |
| P-8 | Git Integration 快照记录粒度（WorkItem Branch 初始 TargetBranch Commit、同步前后 Commit、Task Branch 来源 Commit 的记录落点） | §6.9；初批任务书未逐项确认；扩展批已确认其中串行化 / HEAD 检查 / `OUTCOME_UNKNOWN` / 分支保留（→ §6.10–§6.11），余留快照粒度仍 PROPOSED |
| P-9 | MCP 传输协议采用 MCP 标准 Streamable HTTP，不设计 WebSocket 自定义传输 | §6.14.3；架构建议，正式决策前不得视为已确认 |
| P-10 | MCP Git 凭据工具命名 `git_credential_acquire` / `git_credential_release` | §6.14.4；命名建议，非既有接口 |

## 8. OPEN 问题清单

裁决前不得在实现中自行决定以下事项：

1. WorkItem 与 PA-05 `core.work_item`：概念分离与强制一对一注册已确认（§4.14）；余留术语口径修订与注册表扩域/状态映射机制（依附 #11）。**DEV-TASK-024 明确：余留两项均为技术实现 / 文档口径修订问题，不改变已确认的业务概念与关联规则；「是否同一概念」「是否一对一注册」不再列为本条或任何条目的 OPEN 内容。**
2. **（已关闭，DEV-TASK-021）** WorkItem 生命周期完整状态机已确认并落位（§4.11：9 态状态集合、全部合法转移、恢复与附加规则；取代 DEV-TASK-020 划线暂缓）。无余留业务决策 OPEN；技术实现机制（审批接入、审计记录、并发保护）见 #16。
3. **（已关闭，DEV-TASK-021）** BLOCKED / DEFERRED / PAUSED 的恢复与退出规则已全部确认并落位：WorkItem / Milestone 按 `resume_status` 回进入前原状态、DEFERRED 仅 READY 进出（§4.11 / §4.13）；Goal 恢复回 ACTIVE、不用 `resume_status`（§4.12）；三机差异对照 §4.17。实现机制见 #16。
4. **（已关闭，DEV-TASK-021）** REVIEW 进入条件与退回机制已确认：IN_PROGRESS → REVIEW 须提交成果和验收证据；REVIEW → IN_PROGRESS 须 Reviewer 给出具体缺陷及可验证整改要求；每次重提 REVIEW 形成新验收记录不覆盖；REVIEW → COMPLETED 须独立 Reviewer 验收通过（§4.11 / §4.13）。Reviewer 资格与指派的操作实现属 #16 范围。
5. WorkItem Dependency 的满足条件、取消/阻塞传播规则。（Milestone 依赖语义已确认 §4.13；WorkItem 层仍未裁决。）
6. WorkItem 与 Task Dependency 的精确关系（判定条件、两层同步）。
7. Git Integration：核心模型已确认（DEV-TASK-019 初批 §6.2–§6.8：Provider-neutral、WorkItem–Repository 参与关系、Branch 层级、Task Branch 强制同步、WorkItem Branch→TargetBranch 两阶段整合、多 Repository 非原子性、保留边界；扩展批另确认并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History、Harness / MCP / Runner 职责边界与 V1.0 不采用方案，§6.10–§6.15）；余留 = §6.9 快照记录粒度、整合操作实现机制细节（编排归属、锁 / fencing 实现方式）、分支验收后删除/归档/清理策略、MCP 传输协议确认（P-9）、MCP 凭据工具命名（P-10）、§6.16 五项延后统一审核、**Harness 直接执行 Git 与锁 / fencing 的保障缺口闭环（§6.17 结论 D：租约失效与 Harness 生命周期的联动取消及停止确认、远端侧约束评估、凭据生命周期收紧的重新裁决；完整 fencing 无法严格证明，维持 OPEN）**。
8. Owner 的指派、交接和不可用处理细节（语义已确认，操作细节未定）。
9. WorkItem 完成与 Goal / Milestone 状态的联动规则——非自动性规则已确认（§4.13 验收段：WI 完成不自动改 Milestone 状态；Milestone 完成触发 Planner 重估 Goal 进度；最后一个 Milestone 完成不自动达成 Goal）；实现层联动机制待实施设计。
10. Goal 的运行时形态——「Goal 为独立领域实体」已确认（§4.12）；运行时落地（表结构、与 `project-goal` 文档的关联方式）待实施设计，仍为 WI 归属 Goal 的前置依赖。
11. 注册表 `ck_work_item_status` / `ck_work_item_target` 是否及如何扩域（WorkItem 强制注册已确认 §4.14，扩域为其必要后续，机制未裁决）。**扩域准入要求（CONFIRMED，DEV-TASK-024 任务书确认清单，2026-12-07 项目负责人确认）**：新增 `target_type` 必须具备明确业务理由，并定义身份映射、生命周期边界、状态同步及删除 / 归档语义；「是否扩域、如何扩域」的具体机制仍未裁决。本条属技术实现问题，不改变已确认的业务概念与关联规则（§4.14）。
12. **（已关闭，DEV-TASK-024）** Goal / Milestone 与注册表的强制映射问题已裁决：强制一对一注册**仅适用于 WorkItem 领域实体**；Goal 与 Milestone 不强制映射到 `core.work_item`（2026-12-07 项目负责人确认，DEV-TASK-024 任务书确认清单转录，§4.14）。如未来考虑为 Goal / Milestone 增加任何注册映射，属注册表扩域问题，须满足 #11 的扩域准入要求。
13. **（已关闭，DEV-TASK-021）** Goal（§4.12 六态）与 Milestone（§4.13 九态）的完整转移边表已确认并落位（取代 DEV-TASK-020 划线暂缓）：Goal 仅自 ACTIVE 进入 PAUSED / BLOCKED / CANCELLED、PROPOSED 无 CANCELLED 出边、恢复不用 `resume_status`；Milestone / WorkItem 转移表同形且 REVIEW 不通过去向 = IN_PROGRESS、CANCELLED 入边覆盖全部非终态。
14. Task 重指派的实现机制（旧/新 WorkItem 留痕的落点与记录形态；规则语义已确认 §4.16）。
15. Git Integration 延后统一审核五项：AI-PM Project SSH Key 完整性、MCP Git Key 获取接口与 AI-PM 授权契约代码差距、Linux / Windows Runner Bootstrap 与 Harness 执行环境兼容性、凭据安全专项审查、数据模型 / API / 并发锁 / 审计实现落点（含 §6.13 审计表实现与追加式不可变性的数据库权限 / 物理落点）——设计稿定稿后统一执行（§6.16）。
16. 状态转移、审批接入、审计记录与并发保护的具体实现方式（Goal / Milestone / WorkItem 三实体通用）——DEV-TASK-020 任务书明示尚未确认，维持 OPEN；实现方式裁决前不得据 §4.11–§4.13 状态规则直接实施。**本项仅限技术实现机制；Owner 不得代替 Reviewer 验收（§4.4）、独立 Reviewer 验收通过才进 COMPLETED、REVIEW 退回须具体缺陷与可验证整改要求、重提 REVIEW 形成新验收记录不覆盖等业务原则已 CONFIRMED（§4.4 / §4.11 / §4.13），不得并入本项或反向标 OPEN。**
17. **FUP-01（DEV-TASK-024 显式登记，维持 OPEN）**：Goal 进入 `PAUSED` / `BLOCKED` 时，**已经派发但尚未开始的 Task** 应如何处理？场景：Task 在 Goal 状态变化前已派发；Task 尚未开始执行；Goal 随后进入 `PAUSED` 或 `BLOCKED`。该问题属运行时调度与父级执行门禁（§4.12）的交界问题，待后续实现设计裁决。本提案不在此裁决：不预设撤销派发、不预设保留队列并允许启动、不新增 Runner 强制停止机制、不新增 Harness 终止协议、不新增队列回收 / 重派 / 恢复机制。Goal PAUSED / BLOCKED 期间对下属实体「禁止接收新 Task 派发」的门禁（§4.12）管辖派发行为本身，不预先回答已派发未启动 Task 的存量处置。
18. **WorkItem 与 Milestone 的 Goal 归属一致性（OPEN）**：WorkItem 必须归属一个 Goal，且可选归属一个 Milestone；Milestone 必须归属一个 Goal（§4.2 / §4.13）。当 WorkItem 指定 Milestone 时，是否必须满足 `WorkItem.goal_id = Milestone.goal_id` 尚无明确确认。该规则影响归属校验、跨 Goal 引用与 Planner 拆分边界；在正式裁决前不得自行推断为强制一致或允许跨 Goal。

## 9. 文档与索引影响

本次变更（DOCUMENTATION，已执行）：

- 新建本文档 `docs/architecture/work-item-domain-design-proposal.md`，状态 PROPOSAL。
- `docs/README.md`：§1「从哪里开始」新增提案入口（标注非基线）。
- `docs/architecture/smark-pm-architecture-decisions/README.md`：新增「相关提案（非基线）」指引，明确本文档不属于该决策文档集基线。
- `docs/dev/work-items/README.md`：追加「现状与目标设计的差异」指引，不覆盖其现行定义。

DEV-TASK-018 增补（DOCUMENTATION，已执行；2026-12-07）：

- 本文新增 §4.12–§4.16（Goal 领域实体、Milestone 领域实体、WorkItem↔工作注册表关系、领域对象关联边界、Task 重指派）。
- §1/§2 补充两批确认来源与 Goal / Milestone 术语区分；顶部警示更新为「概念分离已确认、整体仍非基线」。
- §5 Q1/Q4/Q5/Q7 与 §5.3 追加 DEV-TASK-018 更新注记，原冲突分析全文保留。
- §7 汇总表标注 P-2/P-3/P-4 现状；§8 修订 #1/#9/#10 并新增 #12–#14；§10 追溯表扩充 DEV-TASK-018 映射。
- 本批未修改任何生产代码、migration、数据库 schema；未修改索引文件（`docs/README.md` 等四处维持 DEV-TASK-017 版本）。

DEV-TASK-019 增补（DOCUMENTATION，已执行；2026-12-07）：

- §6 由「GitHub PR 与 WorkItem 的边界」扩展为 Git Integration 章节（§6.1–§6.9）：新增 Git Provider-neutral、WorkItem–Repository 参与关系、Branch 层级、Task Branch 强制同步、WorkItem Branch→TargetBranch、多 Repository 非原子性、保留边界与实现约束建议；DEV-TASK-017 原 PR 边界内容全部保留（§6.1）。
- §7 新增 P-8；§8 #7 修订为「核心模型已确认 + 余留实现细节」；§10 新增 DEV-TASK-019 映射表；顶部整理任务、确认来源与警示更新。
- 本批未修改任何生产代码、migration、数据库 schema；未修改索引文件。

DEV-TASK-019 扩展批增补（DOCUMENTATION，已执行；2026-12-07，同日扩展版任务书）：

- §6 新增 §6.10 并发与整合队列、§6.11 失败恢复与分支保留、§6.12 WorkItem 状态与 Git 状态分离、§6.13 Git Operation History、§6.14 Harness / MCP / Runner 执行架构（Runner 职责 / Harness 执行 Git / MCP Service / Git Key 获取 / Git Operation Report 与核验）、§6.15 V1.0 明确不采用的方案、§6.16 现有实现事实与延后审核（跨仓只读核验：smark-mcp @ c7730792、smark-linux-runner @ 0e13568）。
- §6.6 补充独立 Reviewer 资格、默认人类批准、Policy 授权自动整合、整合失败不撤销验收四条（扩展批确认）；§6.4 术语修正 Task Agent/Runner → Task Agent/Harness；§6.9 按扩展批裁决迁移部分条目至 CONFIRMED 小节并保留迁移注记。
- §7 P-8 修订、新增 P-9 / P-10；§8 #7 修订、新增 #15；§10 新增扩展批映射表；顶部整理任务、确认来源与警示更新。
- 本批未修改任何生产代码、migration、数据库 schema；未修改索引文件。

DEV-TASK-020 修订（DOCUMENTATION，已执行；2026-12-07，按独立审查意见修订）：

- §4.11–§4.13 落位状态机已确认规则（Goal PAUSED / BLOCKED 恢复回 ACTIVE 与父级约束、Goal 暂停期间 Milestone 不得单独恢复、Milestone resume_status / DEFERRED 边界 / 恢复前重查、WorkItem 恢复规则独立于 Milestone、REVIEW 不通过 / BLOCKED / PAUSED 语义区分、三实体终态不可重开）；任务书未附列的转移边维持 OPEN（§8 #2/#3/#13，新增 #16）。划线裁决：仅任务书明确列出的规则标 CONFIRMED。**（本条划线及相应 OPEN 项已被 DEV-TASK-021 恢复裁决取代，见下批记录；保留为历史沿革。）**
- §6.11 / §6.12 澄清 `INTEGRATED` 属 Git Integration 层（引入 `Repository Integration Status` / `Task Integration Status` 术语），不入 Task 领域状态机；§6.13 补齐追加式不可覆盖 / 不可删除原则与 `OUTCOME_UNKNOWN` 记录关联规则；§6.10 / §6.14.2 增加保障边界交叉引用。
- 新增 §6.17 Harness 直接执行 Git 与锁 / fencing 保障缺口分析（结论 A 可证明 / B 依赖条件 / C 无法严格证明 / D 留实现设计与安全专项；完整 fencing 维持 OPEN，不重新引入 Gateway / Broker / 额外协议）。
- 修复本提案引入或确认存在的错误相对链接：本文档 §2 PA-05 链接、§3.2 供稿记录链接、`docs/dev/work-items/README.md` 提案链接、决策 README「相关提案」条目链接。
- 本批未修改任何生产代码、migration、数据库 schema；PA-05、PA-07 正式决策文件未修改。

DEV-TASK-021 恢复（DOCUMENTATION，已执行；2026-12-07，根据独立复审意见修订并恢复此前已确认决策；**本批修订尚未经独立复审**，执行依据为项目负责人确认的 DEV-TASK-021 任务书与本地提交 9934ab94；不声称本批已独立复审通过）：

- 恢复（非新增）三个实体此前跨 Session 已确认的完整状态机：§4.11 WorkItem 9 态 + 全部合法转移 + 附加规则 10 条；§4.12 Goal 6 态 + 带条件转移表 + 附加规则（恢复回 ACTIVE、不用 `resume_status`、恢复后 Planner 重估不盲目批量恢复）；§4.13 Milestone 9 态 + 全部合法转移 + 附加规则（与 WorkItem 同形、独立实例）。取代 DEV-TASK-020 划线暂缓（当时因任务书未附清单而降级，本批按原始确认恢复）。
- 新增 §4.17 三实体状态机边界与差异对照（FIX-01D）：恢复语义差异（Goal 回 ACTIVE vs WI/MS 按 resume_status 回原状态）、DEFERRED 仅 WI/MS、REVIEW/COMPLETED 仅 WI/MS、ACHIEVED 仅 Goal、CANCELLED 入边差异、父级约束与非自动传导。
- §7 移除 P-1（生命周期候选序列——已随状态机确认，不再是候选）；§8 关闭 #2/#3/#4/#13（全部业务转移与恢复规则已确认），仅余 #16 技术实现机制等 OPEN；§5.1 矩阵生命周期行同步；顶部整理任务、确认来源（划线沿革）与警示更新。
- §6 Git Integration 及 §6.17 fencing 缺口分析结论完整保留，未改动（FIX-02 保留原则）。
- 本批未修改任何生产代码、migration、数据库 schema；PA-05、PA-07 正式决策文件未修改。

DEV-TASK-022 修订（DOCUMENTATION，已执行；2026-12-07，文档一致性修订；未新增业务规则、未改变任何状态集合与合法转移边）：

- 顶部警示同步：删除 DEV-TASK-018 时期「完整状态机转移规则仍 OPEN」的旧表述；明确区分状态集合 / 转移边 / 业务恢复规则 / REVIEW 退回与独立 Reviewer 验收原则（CONFIRMED）与技术实现机制（OPEN，§8 #16）。
- Goal 父级执行约束补全（§4.12 规则 6–11、§4.13 规则 3–4、§4.11 父级约束段、§4.17 父级约束条）：PAUSED 与 BLOCKED 均构成父级执行约束；Goal 未恢复 ACTIVE 前下属 Milestone / WorkItem 不得绕过父级状态单独恢复执行；恢复 ACTIVE 后 Planner 重估不盲目批量恢复；子实体 `resume_status` 保留不因 Goal 恢复覆盖；运行时细节（运行中执行的停止方式等）维持 OPEN 不推导。
- 批次审查状态表述纠正：DEV-TASK-021 相关记录由「独立复审后恢复」改为「根据独立复审意见修订并恢复此前已确认决策（修订本身尚未经独立复审）」；DEV-TASK-020 记录由「独立审查后修订」改为「按独立审查意见修订」；020 划线历史记录保留，021 对其的取代关系保留。
- §8 #16 增补业务原则与技术实现的分界说明（Reviewer 业务原则 CONFIRMED，不并入实现 OPEN）。
- 本批未修改 §6 Git Integration 与 §6.17 内容；未修改生产代码、migration、数据库 schema；PA-05、PA-07 正式决策文件未修改。

DEV-TASK-023 修订（DOCUMENTATION，已执行；2026-12-07，补全 Goal 父级执行门禁；**确认来源 = DEV-TASK-023 任务书（项目负责人 2026-12-07 确认）**；批次性质 = 文档澄清 / 表达补全——**不新增任何领域状态机转移边、不构成正式架构批准、不代表实现完成**；未修改状态集合、未修改任何合法转移边、未修改 `resume_status` 既有语义；本批修订尚未经独立复审）：

- §4.12 新增「Goal 父级执行门禁」块：Goal PAUSED / BLOCKED 期间（两态门禁一致）——禁止向下属 Milestone / WorkItem 派发新 Task；禁止下属从 READY 首次进入 IN_PROGRESS（含此前未暂停 / 阻塞者）；禁止下属从 PAUSED / BLOCKED 恢复；禁止借新建 / 拆分 / 重指派等规划操作绕过；子实体领域状态保持不变、无父子自动同步；在途 Task 按既有确认原则处理，不新增强制终止 / Runner 进程管理机制（运行时细节维持 OPEN）。门禁只约束执行启动与派发，不限制 Planner 只读分析、规划评估、记录风险或准备恢复方案。
- §4.12 规则 10 扩充（FIX-02）：Goal 恢复 ACTIVE 后不自动恢复任何下属；Planner 必须重新评估 Goal 状态、Milestone 依赖、WorkItem 状态、授权、资源及执行条件；READY 者重估后方可安排，PAUSED / BLOCKED 者按自身 resume_status 与原有规则处理；不得覆盖子实体 resume_status、状态历史、阻塞原因和审计记录。
- §4.11 / §4.13 / §4.17 同步门禁表达（含 §4.17 差异表新增「执行门禁」行）；§8 / §5.1 核对无冲突未改动。
- 门禁是父级状态下的执行调度约束，不改变三实体转移表的任何合法转移边；子实体领域状态与 `resume_status` 不被父级自动覆盖。
- 本批未修改 §6 Git Integration 与 §6.17 内容；未修改生产代码、migration、数据库 schema；PA-05、PA-07 正式决策文件未修改。

DEV-TASK-024 修订（DOCUMENTATION，已执行；2026-12-07，提案一致性清理；**确认来源 = DEV-TASK-024 任务书确认清单（项目负责人 2026-12-07 确认）**；批次性质 = 文档一致性修订 + 任务书转录的 PA-05 关联规则补充确认；**未修改状态集合、未修改任何合法转移边、未修改 Goal 父级执行门禁、未修改 §6 Git Integration 与 §6.17 fencing 分析、不构成正式架构批准、不代表实现完成；本批修订尚未经独立复审**）：

- FIX-01（PA-05 冲突分析分类清理）：按任务书确认清单落位六项确认——两概念分离、强制一对一注册、注册表状态不得反向覆盖领域状态、Goal / Milestone 不强制映射到 `core.work_item`、`core.work_item` 不是全局领域实体注册表、新增 `target_type` 须具备明确业务理由并定义身份映射 / 生命周期边界 / 状态同步 / 删除归档语义（§4.14、§8 #11）。§5.2 Q1–Q3 不再将「是否同一概念」「是否一对一注册」列为 OPEN，余留仅为技术实现与文档口径问题；§5 / §5.2 / §5.3 标题与结论同步；§7 移出 P-2（核心已确认）与 P-3（方向 B 已排除），P-4 改写为文档口径修订建议（历史候选原文保留于 §5.2 Q1）。
- FIX-02（DEV-TASK-023 来源追溯补全）：顶部整理任务与确认来源行补 023 / 024 来源与「原始业务决策 vs 文档澄清批次」区分；§1 补决策来源区分说明并扩 CONFIRMED 来源清单；§4.12 门禁块头部补来源与「不新增转移边」标注；§9 / §10 的 023 记录补确认来源与批次性质声明。
- FIX-03（FUP-01 维持 OPEN）：§8 新增 #17 显式登记「已派发但尚未开始的 Task 在 Goal 进入 PAUSED / BLOCKED 后的处置」为 OPEN（运行时调度与父级执行门禁交界问题），不裁决任何处置、不新增任何机制；§4.12 门禁块与 §4.17 运行时细节条补交叉引用。
- §8 #12 关闭（Goal / Milestone 不强制映射，任务书确认清单转录）；§8 #1 / #11 补「技术实现问题，不改变已确认概念与关联规则」分界与扩域准入要求；§10 新增 DEV-TASK-024 映射表；§11 追加核查记录。
- 本批未修改 §6 Git Integration 与 §6.17 内容；未修改生产代码、migration、数据库 schema；PA-05、PA-07 正式决策文件未修改；索引文件未修改。

DEV-TASK-025 修订（DOCUMENTATION，已执行；2026-12-07，Q3 术语口径残留修正；**确认来源 = DEV-TASK-024 独立复审发现及项目负责人继续推进指示**；批次性质 = 文档一致性修正，不新增业务决策、不改变 CONFIRMED / PROPOSED / OPEN 分类、不改变状态机、父级执行门禁或 Git Integration；本批修订尚未经最终定稿审查）：

- §5.2 Q3 删除「与 Q1 的方向选择绑定，须由正式架构决策裁决」这一过时表述，改为明确正式文档术语口径修订仍待后续文档更新；实体模型、概念分离及强制一对一注册关系已经确认，不再要求重新裁决方向。
- 本批仅修正 Q3 的文字逻辑，不关闭 §8 #1 文档术语修订 OPEN，不改变 §7 P-4 的 PROPOSED 性质。
- 本批未修改状态集合、合法转移边、Goal 父级执行门禁、§6 Git Integration 与 §6.17 fencing 分析；未修改生产代码、migration、数据库 schema、API、MCP、Runner。

DEV-TASK-026 修订（DOCUMENTATION，已执行；2026-12-07，正式定稿前一致性修订；不新增业务决策、不改变已确认业务规则）：

- 补充文档版本与适用范围，补全 DEV-TASK-025 来源追溯，并在 §1 区分原始决策与文档澄清批次。
- 清理 §5.2 Q2 / Q5 已过时的候选前提，明确 WorkItem 强制注册已确认，技术扩域与映射机制仍 OPEN。
- 将 WorkItem 与可选 Milestone 的 Goal 归属一致性登记为 §8 #18 OPEN；不推断强制同 Goal 或允许跨 Goal。
- 修正 §6.17 fencing 结论 D 的 OPEN 编号引用；规范化本文内部仓库根相对链接。
- 修订 DEV-TASK-018 / 020 历史映射中的过时 OPEN 状态说明；未改变当前 OPEN 项的实质范围。
- 未修改三实体状态机、Goal 父级执行门禁、FUP-01、Git Integration 已确认核心决策、PA-05 / PA-07 正式基线、代码、Schema、API 或 Migration；提案仍为 PROPOSAL。

后续文档动作（PROPOSED，本文不执行）：

- 冲突裁决后：新增/修订正式 ADR；按需修订 PA-05 落地记录语境与 `docs/dev/` 现行口径；实施设计另立 IMPLEMENTATION 文档。

DEV-TASK-026 修订映射（2026-12-07，正式定稿前一致性修订；仅修正文档分类、追溯、引用与明确登记未决边界，不新增业务决策）：

| 本文档章节 | DEV-TASK-026 修订项 | 标记 / 分类变化 |
|---|---|---|
| 顶部元信息、§1 | FIX-01 | 补充文档版本 / 适用范围及 DEV-TASK-025 来源追溯；不改变提案权威级别 |
| §4.2 / §8 #18 | FIX-02 | 登记 WorkItem 与其可选 Milestone 的 Goal 归属一致性为 OPEN；不推断业务规则 |
| §5.2 Q2 / Q5 | FIX-03 | 删除已失效的候选前提，明确强制注册关系已确认、扩域实现仍 OPEN |
| §6.17 / §8 | FIX-04 | 修正 fencing 余留事项交叉引用为 §8 #7/#15，不改变 OPEN 范围 |
| §2 / §3 内部链接 | FIX-05 | 统一改为仓库根相对路径 |
| §10 历史批次映射 | FIX-06 | 标注 DEV-TASK-018 / 020 历史 OPEN 记录已被后续批次关闭，避免误读为现行状态 |
| 全文状态与范围 | FIX-07 | 保持 PROPOSAL；不改三实体状态机、Goal 父级门禁、FUP-01、Git Integration 核心决策或任何实现文件 |

## 10. 来源追溯表

| 本文档章节 | DEV-TASK-017 任务书 | 标记 |
|---|---|---|
| §4.1 定义与边界 | §4.1 | CONFIRMED |
| §4.2 层级和归属 | §4.2 | CONFIRMED |
| §4.3 创建方式和授权 | §4.3 | CONFIRMED |
| §4.4 完成条件和验收 | §4.4 | CONFIRMED |
| §4.5 拆分和合并 | §4.5 | CONFIRMED |
| §4.6 Owner | §4.6 | CONFIRMED |
| §4.7 优先级 | §4.7 | CONFIRMED |
| §4.8 历史不可逆 | §4.8 | CONFIRMED |
| §4.9 取消 | §4.9 | CONFIRMED |
| §4.10 依赖和并行 | §4.10 | CONFIRMED |
| §4.11 三态区分 / 状态存在性 | §4.11 | CONFIRMED |
| §4.11 生命周期候选序列 | §4.11 | 已随 DEV-TASK-021 恢复为完整状态机 CONFIRMED（见 DEV-TASK-021 映射表；P-1 已移除） |
| §5 冲突分析七问 | §5 | 分析（结论 OPEN；候选 PROPOSED） |
| §6 PR 边界 | §6 | CONFIRMED（Worktree 整合 OPEN） |
| §8 清单 #1–#9 | §7 | OPEN |
| §3 全部 | §3 必读核对清单 | IMPLEMENTATION FACT |

DEV-TASK-018 增补映射（2026-12-07 后续确认）：

| 本文档章节 | DEV-TASK-018 任务书 | 标记 |
|---|---|---|
| §4.12 Goal 领域实体 | §3.1 | CONFIRMED |
| §4.13 Milestone 领域实体 | §3.2 | CONFIRMED |
| §4.14 WorkItem 与工作注册表关系 | §3.3 | CONFIRMED（历史批次记录；Goal/Milestone 注册映射后由 DEV-TASK-024 明确关闭，现行状态见 §8 #12） |
| §4.15 领域对象关联边界 | §3.4 | CONFIRMED |
| §4.16 Task 重指派 | §3.5 | CONFIRMED |
| §5 Q1/Q4/Q5/Q7、§5.3 更新注记 | §3.3 及任务书 §5 边界约束 | 注记（原分析保留） |
| §7 P-2/P-3/P-4 现状标注 | §3.3 | 标注 |
| §8 #1/#9/#10 修订、#12–#14 新增 | §3.1–§3.5 对应未决项 | OPEN |

DEV-TASK-019 增补映射（2026-12-07 后续确认）：

| 本文档章节 | DEV-TASK-019 任务书 | 标记 |
|---|---|---|
| §6.1 PR/MR 边界（保留） | DEV-TASK-017 任务书 §6（历史保留） | CONFIRMED |
| §6.2 Git Provider-neutral | §3.1 | CONFIRMED |
| §6.3 WorkItem 与 Repository 参与关系 | §3.2 | CONFIRMED |
| §6.4 Branch 层级 | §3.3 | CONFIRMED |
| §6.5 Task Branch 整合前的强制同步 | §3.4 | CONFIRMED |
| §6.6 WorkItem Branch → TargetBranch | §3.5 | CONFIRMED |
| §6.7 多 Repository 非原子性 | §3.6 | CONFIRMED |
| §6.8 保留边界 | §5 | CONFIRMED |
| §6.9 实现约束建议 | §4 | PROPOSED（初批明示未逐项确认；扩展批迁移注记见节内） |
| §7 P-8、§8 #7 修订 | §6（文档编辑要求） | 标注 / OPEN 余留 |

DEV-TASK-019 扩展批增补映射（2026-12-07，扩展版任务书；与初批任务书章节编号不同，两批映射各自有效）：

| 本文档章节 | DEV-TASK-019 扩展版任务书 | 标记 |
|---|---|---|
| §6.6 补充四条（Reviewer 资格 / 默认人类批准 / Policy 授权自动整合 / 失败不撤销验收） | §3.3 第二阶段 | CONFIRMED |
| §6.10 并发与整合队列 | §3.4 | CONFIRMED |
| §6.11 失败恢复与分支保留 | §3.5 | CONFIRMED |
| §6.12 WorkItem 状态与 Git 状态分离 | §3.6 | CONFIRMED |
| §6.13 Git Operation History | §3.7 | CONFIRMED |
| §6.14.1 Runner 职责 | §4.1 | CONFIRMED |
| §6.14.2 Harness 执行 Git | §4.2 | CONFIRMED |
| §6.14.3 MCP Service | §4.3 | 职责 CONFIRMED；传输协议 PROPOSED（P-9） |
| §6.14.4 Git Key 获取 | §4.4 | 主规则 CONFIRMED；工具命名 PROPOSED（P-10） |
| §6.14.5 Git Operation Report 与核验 | §4.5 | CONFIRMED |
| §6.15 V1.0 明确不采用的方案 | §5 | CONFIRMED（排除性裁决） |
| §6.16 现有实现事实与延后审核 | §6 | IMPLEMENTATION FACT + OPEN |
| §6.4 术语修正（Task Agent/Runner → Task Agent/Harness） | §3.2 | CONFIRMED（术语一致性） |
| §6.9 迁移注记与余留收缩 | §7（已确认规则不得降级） | 标注 |
| §7 P-8 修订、P-9 / P-10 新增 | §7 文档编辑要求 | PROPOSED 汇总 |
| §8 #7 修订、#15 新增 | §6 延后审核事项 | OPEN |

DEV-TASK-020 修订映射（2026-12-07，按独立审查意见修订；修订项编号为 DEV-TASK-020 任务书 §3）：

| 本文档章节 | DEV-TASK-020 修订项 | 标记 |
|---|---|---|
| §4.11 WorkItem 转移与恢复规则 | FIX-01 | CONFIRMED（历史批次记录；其时余留项已由 DEV-TASK-021 后续恢复并关闭，现行状态见 §8 #2–#4） |
| §4.12 Goal 转移与恢复规则 | FIX-01 | CONFIRMED（历史批次记录；余留转移边已由 DEV-TASK-021 后续恢复并关闭，现行状态见 §8 #2–#4） |
| §4.13 Milestone 恢复与转移规则 | FIX-01 | CONFIRMED（历史批次记录；余留转移边已由 DEV-TASK-021 后续恢复并关闭，现行状态见 §8 #2–#4） |
| §6.10 / §6.14.2 保障边界交叉引用 | FIX-02 | 标注 |
| §6.17 fencing 保障缺口分析 | FIX-02 | 分析（结论 D 与未证性质；历史引用 #16 有误，现行 fencing OPEN 为 §8 #7/#15） |
| §6.11 / §6.12 `INTEGRATED` 状态归属与 Integration Status 术语 | FIX-03 | CONFIRMED（澄清，无新机制） |
| §6.13 Git Operation History 追加式不可变原则 | FIX-04 | CONFIRMED（实现落点 OPEN §8 #15） |
| §8 #2/#3/#7/#13/#15 修订、#16 新增 | FIX-01/02/04 | 历史批次登记；#2/#3/#13 后由 DEV-TASK-021 关闭，#7/#15/#16 的现行范围见 §8 |
| §2 / §3.2 链接修复、三处索引链接修复 | FIX-05 | 标注（修复） |

DEV-TASK-021 恢复映射（2026-12-07，根据独立复审意见修订并恢复此前已确认决策；原始来源 = 跨 Session 项目负责人确认，经 DEV-TASK-021 任务书完整转录；本批修订尚未经独立复审）：

| 本文档章节 | DEV-TASK-021 修订项 | 标记 |
|---|---|---|
| §4.11 WorkItem 完整状态机（9 态 + 转移表 + 规则 1–10） | FIX-01A | CONFIRMED（恢复） |
| §4.12 Goal 完整状态机（6 态 + 带条件转移表 + 规则 1–9） | FIX-01B | CONFIRMED（恢复） |
| §4.13 Milestone 完整状态机（9 态 + 转移表 + 规则 1–9） | FIX-01C | CONFIRMED（恢复） |
| §4.17 三机边界与差异对照 | FIX-01D | CONFIRMED |
| §7 移除 P-1；§8 关闭 #2/#3/#4/#13；§5.1 行同步 | FIX-01E | 标注（已确认内容移出 OPEN / PROPOSED） |
| §6 Git Integration 与 §6.17 fencing 结论 | FIX-02（保留原则） | 未改动（完整 fencing 维持 OPEN） |
| 顶部划线沿革（020 划线被 021 恢复裁决取代） | FIX-01E.7 | 标注 |

DEV-TASK-022 修订映射（2026-12-07，文档一致性修订；无业务规则变化）：

| 本文档章节 | DEV-TASK-022 修订项 | 标记变化 |
|---|---|---|
| 顶部警示（DEV-TASK-018 段） | FIX-01 | 标注（旧 OPEN 表述移除；CONFIRMED / OPEN 分界改写） |
| §4.12 Goal 附加规则 6–12 | FIX-02 | CONFIRMED 澄清表达（父级执行约束含 BLOCKED；无转移边变化） |
| §4.13 Milestone 附加规则 3–4 | FIX-02 | CONFIRMED 澄清表达（恢复前重查含 BLOCKED；resume_status 保留） |
| §4.11 父级执行约束段（新增段） | FIX-02 | CONFIRMED 澄清表达（原则来源 §4.12；无转移边变化） |
| §4.17 父级约束条 + 运行时细节条 | FIX-02 | CONFIRMED 澄清 + OPEN（运行时细节不推导） |
| §5.1 生命周期行 | 未改动 | — |
| §7 PROPOSED 清单 | 未改动 | — |
| §8 #16 业务原则分界说明 | FIX-04 | 标注（业务原则维持 CONFIRMED） |
| §9 / §10 / 顶部整理任务与警示的批次审查状态表述 | FIX-03 | 标注（不声称已独立复审通过） |

DEV-TASK-023 修订映射（2026-12-07，补全 Goal 父级执行门禁；**确认来源 = DEV-TASK-023 任务书转录的项目负责人确认**；**文档澄清 / 补全批次——不新增状态机转移边，不构成正式架构批准或实现完成**；无状态集合与转移边变化；本批修订尚未经独立复审）：

| 本文档章节 | DEV-TASK-023 修订项 | 标记 |
|---|---|---|
| §4.12 Goal 父级执行门禁块（新增） | FIX-01 | CONFIRMED（门禁=执行启动与派发调度约束；不改转移边） |
| §4.12 附加规则 10 扩充 | FIX-02 | CONFIRMED 澄清表达（恢复后不自动恢复 + Planner 重估范围 + resume_status 保留） |
| §4.11 父级执行约束段补全 | FIX-03 | CONFIRMED（门禁含 READY 首启 / 新 Task 派发禁止） |
| §4.13 附加规则 4 补全 | FIX-03 | CONFIRMED（门禁对 Milestone 无差别适用） |
| §4.17 父级约束条补全 + 差异表「执行门禁」行 | FIX-03 | CONFIRMED（差异对照） |
| §5.1 / §8 | FIX-03（核对） | 无冲突，未改动 |

DEV-TASK-024 修订映射（2026-12-07，提案一致性清理；**确认来源 = DEV-TASK-024 任务书 §3 已确认决策清单（项目负责人 2026-12-07 确认）**；文档一致性修订 + 任务书转录的 PA-05 关联规则补充确认；无状态集合与转移边变化；本批修订尚未经独立复审）：

| 本文档章节 | DEV-TASK-024 修订项 | 标记 / 分类变化 |
|---|---|---|
| §4.14 明示未决条 → 注册映射适用范围条 | FIX-01 | CONFIRMED 落位（Goal / Milestone 不强制映射到 `core.work_item`；原 OPEN 标注移除） |
| §8 #12 关闭 | FIX-01 | 已关闭（Goal / Milestone 不强制映射，任务书确认清单转录） |
| §5.2 Q1 标题 + 分类更新注记 + 候选方向分类失效注记 | FIX-01 | 分类清理（概念问题不再 OPEN；原文保留为历史背景） |
| §5.2 Q2 标题 + 前提已裁决注记 + 扩域准入要求补充 | FIX-01 | OPEN 余留限定为技术实现（不改变已确认概念与关联规则）；准入要求 CONFIRMED |
| §5.2 Q3 标题 + 已裁决注记 | FIX-01 | 分类清理（概念 / 实体 / 关联已裁决；余留仅为文档术语口径修订 OPEN） |
| §5 / §5.2 / §5.3 标题与结论同步 | FIX-01 | 标注（概念与关联规则已裁决；实现与口径未裁决） |
| §7 移出 P-2 / P-3、P-4 改写、迁移注记 | FIX-01 | 标注（已确认内容移出「全部非确认」表；已排除方向不再作为候选；历史原文保留 §5.2 Q1） |
| §8 #1 补充分界说明 | FIX-01 | 标注（余留=技术实现 / 文档口径问题，不改变已确认概念与关联规则） |
| §8 #11 扩域准入要求 | FIX-01 | CONFIRMED（新增 `target_type` 须业务理由 + 身份映射 / 生命周期边界 / 状态同步 / 删除归档语义）＋ OPEN（扩域机制未裁决） |
| 顶部整理任务 / 确认来源 / 警示区、§1 状态标记约定与决策来源区分 | FIX-02 | 标注（023 / 024 来源补全；原始业务决策与文档澄清批次可区分） |
| §4.12 门禁块头部来源标注 | FIX-02 | 标注（023 门禁=执行调度约束，不新增转移边；来源追溯） |
| §9 / §10 的 DEV-TASK-023 记录来源声明 | FIX-02 | 标注（确认来源=023 任务书；批次性质=文档澄清 / 补全） |
| §8 #17 新增（FUP-01）＋ §4.12 / §4.17 交叉引用 | FIX-03 | OPEN 登记（已派发未启动 Task 处置；不裁决、不新增机制） |

DEV-TASK-025 修订映射（2026-12-07，Q3 术语口径残留修正；依据 DEV-TASK-024 独立复审发现与项目负责人继续推进指示）：

| 本文档章节 | DEV-TASK-025 修订项 | 标记 / 分类变化 |
|---|---|---|
| §5.2 Q3 末尾过时表述 | FIX-01 | 文字一致性修正；不改变已确认概念 / 关联规则，不关闭 §8 #1，不改变 §7 P-4 |
| §9 / §10 / §11 批次记录 | FIX-02 | 补充本批修订来源、范围与未触碰边界 |
| §6 Git Integration（§6.1–§6.17 全部） | 保留原则 | 未改动（含 §6.17 fencing 分析与结论 A–D） |
| §4.11 / §4.13 状态集合与合法转移边表 | 保留原则 | 未改动 |

## 11. 附：事实核查记录

- 核查 HEAD：`master` @ 8e8e22af（github/master，2026-12-07 fetch；含 PR#43 集成）。
- 核查方式：直接阅读 migration 与 `pm-application` / `pm-domain` / `pm-api` / `pm-mcp` 源码及第 3 节所列文档原文；不依据旧审计报告。
- 关键证据文件：`migrations/0051_pa05_work_item.sql`、`migrations/0052_issue_risk_blocker.sql`、`migrations/0001_baseline.sql`（task/milestone/task_dependency）、`migrations/0043_task_dependency_conditions.sql`、`crates/pm-application/src/work_item.rs`、`crates/pm-application/src/command_executor/transition.rs`、`crates/pm-application/src/pm_write/task.rs`、`crates/pm-application/src/task_dependency.rs`、`crates/pm-application/src/project_goal.rs`、`crates/pm-domain/src/task.rs`、`crates/pm-domain/src/task_transition.rs`、`crates/pm-mcp/src/server.rs`。
- 本提案未修改任何生产代码、migration、数据库 schema；DEV-TASK-017 变更仅限第 9 节所列四处文档。
- DEV-TASK-018（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-019（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-019 扩展批（2026-12-07）新增跨仓只读核验（未改动核验对象）：smark-mcp @ c7730792（纯设计文档仓、无实现代码，核验其 README 原文）、smark-linux-runner @ 0e13568（核验其 README、`src/bootstrap.rs` 模块文档与执行监督现状）；ai-pm 事实基线仍 8e8e22af，本批新增证据文件：`migrations/0021_ssh_key_key_type.sql`、`migrations/0022_ssh_key_multi.sql`、`crates/pm-application/src/git_access.rs`、`crates/pm-application/src/repository/ssh_key.rs`、`crates/pm-application/src/secret.rs`。本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-020（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；§6.17 缺口分析基于本文档已确认架构推导，未引入新的核验对象。本批变更仅限本文档自身与三处索引链接修复，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-021（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；状态机恢复内容全部来自项目负责人跨 Session 确认（经 DEV-TASK-021 任务书转录），未引入新的核验对象。本批变更仅限本文档自身，未触碰生产代码、migration、数据库 schema 与 §6 Git Integration 章节。
- DEV-TASK-022（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批为纯文档一致性修订，未新增业务规则、未改变任何状态集合与合法转移边。变更仅限本文档自身，未触碰生产代码、migration、数据库 schema 与 §6 Git Integration 章节。
- DEV-TASK-023（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批补全 Goal 父级执行门禁，未修改状态集合、合法转移边与 `resume_status` 语义。变更仅限本文档自身，未触碰生产代码、migration、数据库 schema 与 §6 Git Integration 章节。
- DEV-TASK-024（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批为提案一致性清理与任务书转录确认落位，未修改状态集合、合法转移边、Goal 父级执行门禁与 §6 Git Integration（含 §6.17）章节。变更仅限本文档自身，未触碰生产代码、migration、数据库 schema 与索引文件。
- DEV-TASK-025（2026-12-07）未新增代码事实核查；本批仅修正 §5.2 Q3 一处过时文字，并补充 §9 / §10 追溯记录；不改变 CONFIRMED / PROPOSED / OPEN 分类、状态集合、合法转移边、Goal 父级执行门禁、§6 Git Integration 与 §6.17 fencing 分析；未触碰生产代码、migration、数据库 schema、API、MCP、Runner 与索引文件。
