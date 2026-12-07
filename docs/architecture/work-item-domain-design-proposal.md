# WorkItem 领域设计提案：跨 Session 决策整理

**状态：** PROPOSAL（提案，尚未批准；不得作为实施依据）
**整理日期：** 2026-12-07
**整理任务：** DEV-TASK-017（DOCUMENTATION；仅文档变更，不授权任何实现）；DEV-TASK-018（同性质后续整理，增补 Goal / Milestone 领域实体、WorkItem↔注册表关联、Task 重指派等后续确认）；DEV-TASK-019（同性质后续整理，增补 Git Provider-neutral 与 WorkItem 多仓库 Branch 整合模型，§6 扩展）；DEV-TASK-019 扩展批（同日扩展版任务书，增补并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History、Harness / MCP / Runner 执行架构与 V1.0 不采用方案，§6.10–§6.16）
**确认来源：** 项目负责人 2026-12-07 跨 Session 讨论明确确认（DEV-TASK-017、DEV-TASK-018 与 DEV-TASK-019 初批/扩展批任务书）；本提案按任务书确认清单忠实整理，不新增、不改写、不代为裁决
**事实基线：** `master` @ 8e8e22af（github/master，2026-12-07 fetch）实读代码与 migration，核查记录见 §11
**冲突对象：** PA-05（统一事项模型与信息流）、PA-07 §9（Task Dependency）。本提案不修改两者的正式决策内容。

> ⚠️ **本提案仍为 PROPOSAL，尚未形成正式架构基线，不得作为实现、schema 变更或派发的依据。**
> DEV-TASK-018 已确认 WorkItem 领域实体与 PA-05 `core.work_item` 注册表的概念分离及强制一对一注册关联（§4.14），
> 但实现机制、完整状态机转移规则、Goal / Milestone 的注册表映射等仍 OPEN（见 §5、§8）。
> DEV-TASK-019 已确认 Git Integration 核心模型（Provider-neutral、WorkItem–Repository 参与关系、Branch 层级与两阶段整合、多 Repository 非原子性，§6.2–§6.8），扩展批另确认并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History 及 Harness / MCP / Runner 职责边界（§6.10–§6.16）；整合实现机制细节、分支验收后删除策略、MCP 传输协议与工具命名等仍 OPEN / PROPOSED（§6.9、§6.14、§8 #7/#15）。
> 在项目负责人按正式架构决策流程裁决之前，本文档不构成正式架构基线。把本文任何 PROPOSED / OPEN 内容写成 CONFIRMED 均属违规。

## 1. 状态标记约定

本文全部内容按以下四类标记，对应 `docs/governance/documentation-governance.md` §2（文档权威层级）与 §4（决策来源区分）：

| 标记 | 含义 | 能否作为实施依据 |
|---|---|---|
| **CONFIRMED** | 项目负责人 2026-12-07 明确确认的设计决策（DEV-TASK-017、DEV-TASK-018 与 DEV-TASK-019 初批/扩展批任务书，用户明确确认） | 否——尚未形成正式架构基线，仅在裁决后生效 |
| **PROPOSED** | 尚未获得确认的设计建议，含本文为分析冲突列出的候选方向 | 否 |
| **OPEN** | 存在冲突或尚未裁决、需人类或正式流程决定的问题 | 否 |
| **IMPLEMENTATION FACT** | 现有代码、migration 与正式文档在事实基线 HEAD 上已证明的事实 | 仅作为事实依据，不是目标设计 |

CONFIRMED 与 IMPLEMENTATION FACT 严格分开：第 3 节只写现状，第 4 节只写已确认目标设计，两者之间不是「已实现」或「将按此实现」的关系。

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

> 来源标注统一为：DEV-TASK-017 任务书对应章节（§4.1–§4.11）与 DEV-TASK-018 任务书第 3 节对应章节（§4.12–§4.16），均为 2026-12-07 项目负责人确认。本节忠实整理，不扩展、不解释为实现方案。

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

注：本节「归属」是所有权语义，与 PA-05-03「关联关系不改变对象归属」的注册表关系类型不同层（分析见 §5.2 Q4/Q5）。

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

### 4.11 状态语义（部分 CONFIRMED；状态机 OPEN）

**已确认需要区分三个「停止/等待」语义（CONFIRMED）**：

| 状态 | 已确认语义 |
|---|---|
| BLOCKED | 外部条件或依赖问题导致无法继续 |
| DEFERRED | 工作可以执行，但 Planner 决定暂缓 |
| PAUSED | 工作已开始，由人类或授权管理流程主动要求暂时停止 |

**已确认的状态存在性（CONFIRMED）**：人类创建默认 PROPOSED、确认后 READY（§4.3）；CANCELLED 存在（§4.9）。

**生命周期候选序列（PROPOSED，未确认）**：`PROPOSED → READY → IN_PROGRESS → REVIEW → COMPLETED`，另有 BLOCKED、DEFERRED、PAUSED、CANCELLED。

**OPEN**：完整状态机、状态转移边、各停止态恢复与退出条件仍未裁决，见 §8；本文不定稿、不画转移图。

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

### 4.14 WorkItem 领域实体与工作注册表的关系（CONFIRMED，DEV-TASK-018）

- 概念分离确认：WorkItem 领域实体拥有工作定义、范围、Owner、完成条件、Task 组织、依赖、生命周期与验收；现有 `core.work_item` 保持通用工作注册表定位（统一注册、查询与 Activity/Feed 索引）；注册表不拥有 WorkItem 业务生命周期。
- 每个 WorkItem 领域实体必须有且仅有一条对应的 `core.work_item` 注册表记录；该关联强制且一对一。
- 注册表状态不得覆盖或反向变更 WorkItem 领域状态。
- 注册表记录的存在本身不代表工作已开始或已通过验收。
- **明示未决**：不得据此推断 Goal 或 Milestone 也适用同样的强制一对一注册映射——该关系尚未裁决（见 §8 #12）。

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

## 5. 与 PA-05 的冲突分析（未裁决）

### 5.1 差异矩阵

| 维度 | 注册表事项 `core.work_item`（PA-05，已实施） | WorkItem 工作管理单元（本提案目标设计，CONFIRMED） |
|---|---|---|
| 概念性质 | 横切多态索引层：为任意领域对象提供统一 ID、状态投影、关系与 Activity | 领域管理单元：一项工作从提出到验收的全过程载体 |
| 归属 | `project_id`（Project 维度，可空） | 必须归属唯一 Goal；可选归属一个 Milestone |
| 与 Task 关系 | 单向注册指针（task 创建即注册；task 表无反向外键）；六关系类型均为引用，「关联不改变归属」 | 组织多个 Task；Task 必须有唯一主要归属，不应多归属 |
| 生命周期 | 8 值统一状态投影，随领域对象映射 | 独立生命周期（候选序列见 §4.11，完整状态机 OPEN） |
| 依赖 | `blocks` 关系无调度语义 | 依赖拓扑由 Planner 维护，未满足不得安排执行，禁止环（§4.10） |
| Owner / 优先级 / 完成条件 | 无对应字段（仅 created_by / 无 / 无） | 逻辑 Owner；优先级（含锁定）；可验证完成条件 |
| 授权语义 | 无 | 创建、范围变更、验收均受 Goal 授权边界约束 |
| 拆分/合并 | 无（`derived_from` 可表达来源引用） | 显式规则：原对象不删、新 ID、记录来源与审批、不绕授权 |
| 与 PA-06/PA-07 的关系 | Feed/已读/信息流基础设施 | 管理编排层，须不与 PA-07 Task/Run 状态体系重复 |

### 5.2 七个结构问题（逐一分析；全部不裁决）

**Q1：现有 `core.work_item` 与新 WorkItem 是否为同一概念？——OPEN（DEV-TASK-018 部分收敛，见下方更新注记）**

> **DEV-TASK-018 更新（2026-12-07）**：项目负责人已确认两概念分离，且每个 WorkItem 领域实体强制对应一条 `core.work_item` 注册记录（§4.14）。该确认实质采纳了方向 A 的核心路径（独立领域实体 + 注册进现有注册表），方向 B（扩展现有表为管理单元本体）随之被排除；方向 C 涉及的文档术语口径修订与注册表扩域机制细节仍未裁决（§8 #1/#11）。以下原分析保留作为背景，不因此改写。

部分重叠，但按现有一手证据判定**不是同一概念**：注册表事项是「任意领域对象的统一索引行」（六类 target 共用一张表、每对象至多一行、状态是投影）；新 WorkItem 是「Goal 下承载授权、完成条件、Owner、Task 组织的管理实体」。一个新概念 WorkItem 会天然需要进入统一索引与信息流（PA-05 能力），但它承载的管理语义（Goal 归属、授权边界、完成条件验收、拆分合并、Owner）在注册表 schema 中没有落点，也不是注册表的定位。

候选方向（均为 PROPOSED，本文不选择）：

- **方向 A**：新增独立领域实体承载 WorkItem 管理语义，并按 PA-05 惯例注册进现有注册表（扩展 `target_type`），统一状态/关系/Activity/Feed 直接复用。
- **方向 B**：把 `core.work_item` 本体扩展为管理单元（增加 goal/milestone/owner/完成条件等列）。与 PA-05-01「统一基础模型提供通用能力；领域对象保留独立模型」的注册表定位冲突，且六类现役对象共享该表，影响面大。
- **方向 C**：引入不同的领域术语区分两个概念（无论注册表层还是管理单元保留「Work Item」名称），消除同名歧义后再定实体模型。

**Q2：若是同源，如何扩展现有注册表而不破坏 PA-05 统一事项能力？——OPEN（依附 Q1）**

若走 A/C 类方向，硬约束是：注册表保持横切索引层定位（PA-05-01）；管理语义不入注册表公共列；新增 target_type / status 值走显式 migration 扩域；既有六类对象的注册、映射、Feed 行为不回退。

**Q3：若不是同一概念，是否需要不同领域术语、不同实体或显式关联？——OPEN**

与 Q1 的方向选择绑定，须由正式架构决策裁决；本文仅登记术语现状（§2）供裁决参考。

**Q4：Task 当前独立生命周期如何与 WorkItem 生命周期配合？——OPEN**

事实：Task 有独立 13 态状态机与受守卫迁移通道；Task→注册表只有单向注册投影。已确认要求（§4.2）：Task 必须有唯一主要 WorkItem 归属、不应多归属——当前 schema 无该归属落点（候选：task 新增列 / 独立归属表 / 注册表关系扩展，均 PROPOSED 候选，未裁决）。Task 状态变化如何聚合进 WorkItem 状态（对照 PA-07/供稿记录中「基于必需交付门槛的确定性聚合」裁决是否延伸到 WI 层）——OPEN。

> **DEV-TASK-018 更新（2026-12-07）**：Task 重指派规则已确认（§4.16：未执行可由 Planner 重指派并记录原因；执行中先处理当前执行再显式重指派；已完成不可重指派、原归属为不可变历史；保留旧/新 WorkItem、原因、发起者、时间戳；不得改写执行历史或绕过 Goal 授权与验收）。归属的 schema 落点仍未裁决。

**Q5：PA-05 哪些规则仍然有效，哪些需要后续正式修订？——初步映射（PROPOSED）**

- 继续有效（不受本提案影响）：PA-05-01 统一基础模型与独立领域对象、PA-05-02 统一状态语义映射、PA-05-03/04 关系与维护、PA-05-05/06/07 Activity 与知识分离、PA-05-08 信息流、PA-05-09 已读状态。
- 需后续正式修订/补充（本提案不执行）：① 「Work Item」术语指向的唯一性（注册表事项 vs 管理单元），涉及 PA-05 文档语境与 `docs/dev/README.md`、`docs/dev/work-items/README.md` 现行口径（「不是多个 Task 的父容器」）；② WI→Task 归属语义超出 PA-05-03 六关系类型的引用语义，需要独立机制或新增关系类型；③ 若新概念入注册表，`ck_work_item_target` / `ck_work_item_status` 值域与逐域状态映射需增补。

> **DEV-TASK-018 更新（2026-12-07）**：概念分离与强制一对一注册已确认（§4.14），①②的前置事实随之明确（注册表保持通用定位；WI→注册表强制关联超出既有六关系类型的引用语义，须独立机制）；但文档口径修订与注册表扩域/状态映射的具体机制仍未裁决，本清单仍作为后续正式修订的输入。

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

## 6. Git Integration：Provider-neutral 与多仓库 Branch 整合（DEV-TASK-019 扩展）

> 本节对应 §8 #7（原「PR、多个 Task Worktree 的整合策略」）。DEV-TASK-017 确认的 PR 边界全部保留（§6.1）；2026-12-07 项目负责人经 DEV-TASK-019 初批任务书确认 Git Integration 核心模型（§6.2–§6.8，CONFIRMED）；同日扩展版任务书另确认并发与整合队列（§6.10）、失败恢复与分支保留（§6.11）、状态分离（§6.12）、Git Operation History（§6.13）、Harness / MCP / Runner 执行架构（§6.14）、V1.0 不采用方案汇总（§6.15），实现事实与延后审核见 §6.16。实现层细节仍 PROPOSED / OPEN（§6.9、§8 #7 余留）。初批任务书标注「尚未逐项确认」的 §6.9 条目已按扩展批裁决部分移入 CONFIRMED 小节（§6.9 保留迁移注记）。本节仍属 PROPOSAL，不构成正式架构基线。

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
- 队列默认 FIFO，依赖前置优先；Planner 可以调整未开始任务的顺序，并必须记录调整原因。
- 不允许持有已过期锁的旧执行者继续写入。

### 6.11 失败恢复与分支保留（CONFIRMED，DEV-TASK-019 扩展批）

多 Repository 非原子性本身已在 §6.7 确认；本节补充恢复与保留规则：

- Task 只有在其所有必需 Repository 的整合全部成功后，才标记 `INTEGRATED`。
- WorkItem 只有在其所有必需 Repository Participation 均满足整合和验证条件后，才可进入 REVIEW（与 §6.6 进入 REVIEW 的前提一致）。
- 出现 `OUTCOME_UNKNOWN` 时，必须先检查实际 Commit 与远端状态，禁止盲目重试。
- 整合失败不删除任何 Branch 或 Commit。
- Task Branch 整合成功后不立即删除，保留至 WorkItem 验收完成。
- V1.0 不实现 Branch 自动删除机制；验收完成后的删除、归档和清理策略仍 OPEN（§6.9）。

### 6.12 WorkItem 状态与 Git 状态分离（CONFIRMED，DEV-TASK-019 扩展批）

§6.8 已确认的分离原则（Task 完成 ≠ Branch 整合、PR/MR 合并 ≠ WorkItem 完成、Git 状态不得反向覆盖领域状态）全部保留；本节补充完成后的整合独立性与冲突处理规则：

- WorkItem 进入 REVIEW 不要求 WorkItem Branch 已经 Merge 到 TargetBranch（§6.6）。
- WorkItem 完成验收后，Git Integration 仍可独立进行 WorkItem Branch → TargetBranch 整合。
- WorkItem 已完成后，TargetBranch 整合失败不得将 WorkItem 改回 IN_PROGRESS 或 REVIEW。
- 若需要修改代码解决整合冲突，创建新的 Conflict Resolution WorkItem，归属原 WorkItem 所属的 Goal。
- Conflict Resolution WorkItem 的 description 记录原 WorkItem Key、Repository、Branch 和冲突原因；不为此新增专门的强链接数据结构。
- Conflict Resolution WorkItem 验收通过不代表原 Git 整合自动成功，仍须重新执行整合和验证。

### 6.13 Git Operation History（CONFIRMED，DEV-TASK-019 扩展批）

- V1.0 使用统一的 Git Operation History，不按操作类型拆分审计表。
- 每条记录至少包含：操作类型；Repository；Source / Target Branch；操作前后的 Commit SHA；操作者；开始和结束时间；结果（成功、失败、冲突或未知）；失败原因及后续处理。
- 重试、恢复和人工干预均新增记录，不覆盖历史记录。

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

## 7. PROPOSED 汇总（全部非确认）

| # | 提案内容 | 性质 |
|---|---|---|
| P-1 | 生命周期候选序列 `PROPOSED → READY → IN_PROGRESS → REVIEW → COMPLETED` + BLOCKED/DEFERRED/PAUSED/CANCELLED | 初步候选，完整状态机 OPEN |
| P-2 | 冲突方向 A：独立领域实体 + 注册进现有注册表 | §5.2 Q1 候选；**核心已被 DEV-TASK-018 确认**（§4.14：独立实体 + 强制一对一注册），扩域/映射机制细节仍 OPEN |
| P-3 | 冲突方向 B：扩展 `core.work_item` 本体为管理单元 | §5.2 Q1 候选（与 PA-05-01 定位冲突，风险已注明）；**已被 DEV-TASK-018 排除**（确认注册表保持通用工作注册表定位，§4.14） |
| P-4 | 冲突方向 C：两概念采用不同领域术语 | §5.2 Q1 候选；概念命名已随 §4.14 区分，文档口径修订仍 OPEN |
| P-5 | PA-05 规则有效性映射与后续修订清单 | §5.2 Q5，供正式修订参考 |
| P-6 | WI Dependency=规划层 / Task Dependency=派发门禁层的分层 | §5.2 Q6 |
| P-7 | WI→Task 归属落点的三种机制候选（task 列 / 独立表 / 注册表扩展） | §5.2 Q4 |
| P-8 | Git Integration 快照记录粒度（WorkItem Branch 初始 TargetBranch Commit、同步前后 Commit、Task Branch 来源 Commit 的记录落点） | §6.9；初批任务书未逐项确认；扩展批已确认其中串行化 / HEAD 检查 / `OUTCOME_UNKNOWN` / 分支保留（→ §6.10–§6.11），余留快照粒度仍 PROPOSED |
| P-9 | MCP 传输协议采用 MCP 标准 Streamable HTTP，不设计 WebSocket 自定义传输 | §6.14.3；架构建议，正式决策前不得视为已确认 |
| P-10 | MCP Git 凭据工具命名 `git_credential_acquire` / `git_credential_release` | §6.14.4；命名建议，非既有接口 |

## 8. OPEN 问题清单

裁决前不得在实现中自行决定以下事项：

1. WorkItem 与 PA-05 `core.work_item`：概念分离与强制一对一注册已确认（§4.14）；余留术语口径修订与注册表扩域/状态映射机制（依附 #11）。
2. WorkItem 生命周期完整状态机和转移规则。（Goal 与 Milestone 的状态集已确认 §4.12/§4.13，但其转移边同样未定稿，见 #13。）
3. BLOCKED / DEFERRED / PAUSED 的恢复与退出规则。（Goal 的 PAUSED/BLOCKED 可恢复已确认 §4.12；Milestone 三态非终态已确认 §4.13；恢复与退出细节仍未裁决。）
4. REVIEW 的进入条件、Reviewer 角色和退回机制。（Milestone 验收流程语义已确认 §4.13；WorkItem REVIEW 与具体转移条件仍未裁决。）
5. WorkItem Dependency 的满足条件、取消/阻塞传播规则。（Milestone 依赖语义已确认 §4.13；WorkItem 层仍未裁决。）
6. WorkItem 与 Task Dependency 的精确关系（判定条件、两层同步）。
7. Git Integration：核心模型已确认（DEV-TASK-019 初批 §6.2–§6.8：Provider-neutral、WorkItem–Repository 参与关系、Branch 层级、Task Branch 强制同步、WorkItem Branch→TargetBranch 两阶段整合、多 Repository 非原子性、保留边界；扩展批另确认并发与整合队列、失败恢复与分支保留、状态分离、Git Operation History、Harness / MCP / Runner 职责边界与 V1.0 不采用方案，§6.10–§6.15）；余留 = §6.9 快照记录粒度、整合操作实现机制细节（编排归属、锁 / fencing 实现方式）、分支验收后删除/归档/清理策略、MCP 传输协议确认（P-9）、MCP 凭据工具命名（P-10）、§6.16 五项延后统一审核。
8. Owner 的指派、交接和不可用处理细节（语义已确认，操作细节未定）。
9. WorkItem 完成与 Goal / Milestone 状态的联动规则——非自动性规则已确认（§4.13 验收段：WI 完成不自动改 Milestone 状态；Milestone 完成触发 Planner 重估 Goal 进度；最后一个 Milestone 完成不自动达成 Goal）；实现层联动机制待实施设计。
10. Goal 的运行时形态——「Goal 为独立领域实体」已确认（§4.12）；运行时落地（表结构、与 `project-goal` 文档的关联方式）待实施设计，仍为 WI 归属 Goal 的前置依赖。
11. 注册表 `ck_work_item_status` / `ck_work_item_target` 是否及如何扩域（WorkItem 强制注册已确认 §4.14，扩域为其必要后续，机制未裁决）。
12. Goal / Milestone 是否同样适用「每实体强制一条注册表记录」的一对一映射——明确未裁决（§4.14 明示不得推断）。
13. Goal 生命周期（§4.12 六态）与 Milestone 生命周期（§4.13 九态）的转移边、恢复与退出规则细节。
14. Task 重指派的实现机制（旧/新 WorkItem 留痕的落点与记录形态；规则语义已确认 §4.16）。
15. Git Integration 延后统一审核五项：AI-PM Project SSH Key 完整性、MCP Git Key 获取接口与 AI-PM 授权契约代码差距、Linux / Windows Runner Bootstrap 与 Harness 执行环境兼容性、凭据安全专项审查、数据模型 / API / 并发锁 / 审计实现落点——设计稿定稿后统一执行（§6.16）。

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

后续文档动作（PROPOSED，本文不执行）：

- 冲突裁决后：新增/修订正式 ADR；按需修订 PA-05 落地记录语境与 `docs/dev/` 现行口径；实施设计另立 IMPLEMENTATION 文档。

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
| §4.11 生命周期候选序列 | §4.11 | PROPOSED |
| §5 冲突分析七问 | §5 | 分析（结论 OPEN；候选 PROPOSED） |
| §6 PR 边界 | §6 | CONFIRMED（Worktree 整合 OPEN） |
| §8 清单 #1–#9 | §7 | OPEN |
| §3 全部 | §3 必读核对清单 | IMPLEMENTATION FACT |

DEV-TASK-018 增补映射（2026-12-07 后续确认）：

| 本文档章节 | DEV-TASK-018 任务书 | 标记 |
|---|---|---|
| §4.12 Goal 领域实体 | §3.1 | CONFIRMED |
| §4.13 Milestone 领域实体 | §3.2 | CONFIRMED |
| §4.14 WorkItem 与工作注册表关系 | §3.3 | CONFIRMED（Goal/Milestone 注册映射未决 → §8 #12） |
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

## 11. 附：事实核查记录

- 核查 HEAD：`master` @ 8e8e22af（github/master，2026-12-07 fetch；含 PR#43 集成）。
- 核查方式：直接阅读 migration 与 `pm-application` / `pm-domain` / `pm-api` / `pm-mcp` 源码及第 3 节所列文档原文；不依据旧审计报告。
- 关键证据文件：`migrations/0051_pa05_work_item.sql`、`migrations/0052_issue_risk_blocker.sql`、`migrations/0001_baseline.sql`（task/milestone/task_dependency）、`migrations/0043_task_dependency_conditions.sql`、`crates/pm-application/src/work_item.rs`、`crates/pm-application/src/command_executor/transition.rs`、`crates/pm-application/src/pm_write/task.rs`、`crates/pm-application/src/task_dependency.rs`、`crates/pm-application/src/project_goal.rs`、`crates/pm-domain/src/task.rs`、`crates/pm-domain/src/task_transition.rs`、`crates/pm-mcp/src/server.rs`。
- 本提案未修改任何生产代码、migration、数据库 schema；DEV-TASK-017 变更仅限第 9 节所列四处文档。
- DEV-TASK-018（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-019（2026-12-07）未新增代码事实核查，事实基线仍为 8e8e22af；本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
- DEV-TASK-019 扩展批（2026-12-07）新增跨仓只读核验（未改动核验对象）：smark-mcp @ c7730792（纯设计文档仓、无实现代码，核验其 README 原文）、smark-linux-runner @ 0e13568（核验其 README、`src/bootstrap.rs` 模块文档与执行监督现状）；ai-pm 事实基线仍 8e8e22af，本批新增证据文件：`migrations/0021_ssh_key_key_type.sql`、`migrations/0022_ssh_key_multi.sql`、`crates/pm-application/src/git_access.rs`、`crates/pm-application/src/repository/ssh_key.rs`、`crates/pm-application/src/secret.rs`。本批变更仅限本文档自身，未触碰生产代码、migration 与数据库 schema。
