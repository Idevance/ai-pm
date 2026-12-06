# PR #37 独立复审报告 — docs/dev 自管理开发文档

- Review scope: PR #37（`docs/ai-pm-self-managed-development-2026-12-06`）指定 HEAD 全量 diff
- Reviewed HEAD: `75d027ecf87ac71a8af582861d186a1669237588`（= 分支尖端）
- Master 基线: `07f8197bbd47608716669591f9dc2c56bd635efd`；merge-base = master 本身（分支基于最新 master）
- 审查方式: 全新 blobless clone（不依赖既有工作区）；GitHub API 实查（经代理）+ git 命令 + 链接校验脚本
- Observed: 2026-12-07
- Reviewer: 独立 AI Reviewer（只读审查；本记录为审查后经人类授权追加，不改动已审查内容）
- 本审查记录本身在 HEAD `75d027e` 之后追加；以上结论仅适用于该 SHA。

## 1. 范围

37 文件，+1684/−0 行：`AGENTS.md`（+10 行，纯追加第 9 条）、`docs/README.md`（+8 行，新增入口）、其余 35 文件全部为 `docs/dev/**` 新增。无业务代码、Schema/Migration、Runtime、CI 配置、部署配置改动。

## 2. 逐项结论

### 2.1 AGENTS.md — PASS
- 第 8 条完整保留：blob `2a9484e8`→`7661e608`，diff 零删改。
- 第 9 条与第 8 条一致，显式声明 Agent Role 是职责契约、专业执行由第 8 条外部工具承担；无授权边界冲突、无自主权扩大（人类持有 Goal/审批/最终验收；"置信度不构成授权"）。

### 2.2 docs/dev 目录结构 — PASS
- 对象语义正确：Work Item 明确"不是多个 Task 的父容器"；Conversation 不混同 Task/Work Item；Agent Role/Instance 分离。
- 权威分层清晰：docs/dev 只存开发管理记录，多处显式声明不取代 docs/architecture 正式架构决策；Markdown 文件不被当作运行时实体，不重复定义现有领域对象。
- 无空壳抽象：索引 stub 均带语义约束，roles/README 明确"避免为目录完整而制造空壳角色文档"。

### 2.3 五个关联项目登记 — PASS（一处观察后漂移，见 P3-2）
GitHub API 实查（2026-12-07）：六仓存在、默认分支均 `main`、可见性与登记一致（SEM/Artifact/LMMS public；两 Runner + smark-mcp private）。抽样证据全过：SEM main HEAD=`4c4bce70`；PR#28 open/draft/head `a62e728b`、0 submitted review、CI run 47538727335/47538727340 均 success；Linux R2 CI run 47535796118 success；Runner R2 分支 SHA（`da5e49b`/`7d90146`）经公开 SEM R2 报告交叉印证；Open PR 数 SEM=9、Artifact=2、LMMS=0、两 Runner=0/0；ai-pm 13 Open 全 Draft。无 Draft/提案误写为已实现；R2 与审查同工作流已被显式提示"不得当 R3 独立批准"。

### 2.4 本次整改 — PASS
1. 根目录 DEV-TASK-002..006 已不存在（分支历史实证曾存在后删除）；全树无残留引用、无指向已删文件的失效链接。
2. 六个正式 Task（DEV-TASK-001..006）齐在 `docs/dev/tasks/`，契约要素完整。
3. `docs/README.md` 入口链接 `dev/README.md` 解析正确；新增相对链接全量校验可解析。
4. 证据有效：13 个 pinned-SHA（07f8197b）源码/迁移链接在基线全部存在；关键代码级结论独立复核属实（#33/#34 迁移 0063 撞号、`sem_dispatch` 提交先于网络调用且 `claim.rs` 四处谓词仅排除 `executor_kind='sem'`，竞态候选成立且被正确标注"未复现"）。
5. 报告区分事实/推断/风险候选/未知（四层证据规则 + 风险登记表逐条标注）。

### 2.5 范围与安全 — PASS
全部 37 文件为 `.md`；六个关联仓未被修改（仅只读查询）。

## 3. 问题清单（无 P0/P1/P2）

| 级别 | 问题 | 位置 |
|---|---|---|
| P3-1 | 章节编号重复：两个 "## 14"；无编号 "Change history" 插在 §12 与 §13 之间 | `docs/dev/reports/DEV-GOAL-001-current-state-discovery-2026-12-06.md` L202/L222/L267 |
| P3-2 | MCP PR 状态漂移：报告记 smark-mcp "6 Open, all Draft / 合计 17"；实查 9 个 PR 于 2026-12-06T23:24Z（HEAD 提交后约 2 分钟）合并，现 open=1（#10，仍 Draft）。报告已声明 point-in-time，方向性结论不变；"main 无实现代码"因 PAT 无内容权限未能复核当前态 | `docs/dev/projects/mcp.md` L23、landscape §1 |
| P3-3 | `docs/dev/reports/current-state.md` 为孤儿文件，reports/README 索引未列、全仓无引用 | `docs/dev/reports/README.md` |
| P3-4 | 语言不一致：`projects/mcp.md` 全英文、`runner.md` 中英混排 | `docs/dev/projects/` |
| P3-5 | 双角色词汇表并存无映射：AGENTS.md §4.2 与 `docs/dev/agents/role-catalog.md` 命名不同、无对照或优先级说明（均为职责契约框架，无授权冲突） | `AGENTS.md` §4.2 |
| P3-6 | master 存量断链（非本 PR 引入，diff 未触及）：`docs/README.md` → `ART-01-V1-API-ERRATA-001.md` 文件不存在 | 随后续文档批次修复 |
| P3-7 | 分支历史含 5 个同时间戳同消息提交，历史噪声，不影响产物 | `git log origin/master..75d027e` |

未能取得的结果（非缺陷判定）：两 Runner 仓与 smark-mcp 的分支 HEAD/内容——审查用 fine-grained PAT 对这三私有仓 commits/contents 端点 403；已用公开 SEM R2 报告交叉印证关键 SHA，Runner main HEAD 标记 UNVERIFIED。

## 4. CI 真实状态

**CI 尚未运行。** HEAD `75d027e`：combined status 无任何 status、check-runs=0、workflow runs=0；整条分支 run 总数=0。不视为通过。该 PR 为纯文档变更，无 CI 结果不构成阻塞项。

## 5. 结论

**PASS_WITH_FOLLOW_UP** — 无 P0/P1/P2；7 项 P3 不影响交付正确性。

- 建议 Draft → Ready：是。
- 建议合并到 master：是（分支基于最新 master、mergeable=true、纯文档零风险；P3 项可合并后小批次跟进）。
- 依据协作协议 §4.5/4.6：本建议不构成合并授权；转 Ready 与合并需人类项目负责人批准。

## 6. 残余风险与后续行动

1. P3-1/P3-3/P3-5：修章节编号、补 current-state.md 索引、加一行角色词汇表映射（小批次文档修复）。
2. P3-2：下次触碰 MCP 登记时刷新 PR 状态；核验 smark-mcp main 是否仍无实现代码（需有权限凭据）。
3. Runner main HEAD 与 smark-mcp main 内容保持 UNVERIFIED，待具备权限的核查补证。
4. P3-6：master 存量断链另行修复。
