# UIUX-01 · 03 页面布局审计

> **R1 修订**：问题唯一口径 = `10-issue-register-r1.md`；本章 LAY-11/12 实测数值基线为 2026-11-24 旧镜像（STALE-IMAGE），以 R1-0 复测为准。

> 审计对象：应用壳（WorkspaceShell）+ 全部业务页面。代码证据 `文件:行号`；⌨️ = 真实后端浏览器实测（127.0.0.1:8092）。四栏基线依据：`docs/product/ai-pm-ai-collaboration-workspace-v1.md` §0.2/§5.4 与 `docs/ui/ai-collab/smark-pm-aic-95-decision-record-v1.md` DR-C5/DR-C8（**188/518/446/288 @1440，52px TopBar**）。

## 1. 壳层布局（四栏）与设计基线核对

### 1.1 代码现状（实测与代码一致）

⌨️ 1440×900 实测 `gridTemplateColumns = "232px 474px 446px 288px"`（64 诊断采样一致）。

| 栏 | 代码值 | 定义 | 消费 |
|---|---|---|---|
| Navigation | 232px（折叠 60px） | tokens.css:88-89 | index.css:38,41,53 |
| Main Area | `minmax(0,1fr)`（1440 基准自然=474px） | index.css:42 | — |
| AI Chat | 446px 固定 | tokens.css:91 | index.css:43,61,81,135 |
| Context Panel | 288px 固定 | tokens.css:92 | index.css:44,81,156 |
| TopBar | 52px 横跨 | tokens.css:93 | index.css:45 |

### 1.2 与 DR-C5 基线（188/518/446/288）的差异 —— 【LAY-00 · R1 已裁决：回归 188/518 正式基线，232/474 为实现偏差】

| 项 | DR-C5/DR-C8 目标 | 代码现状 | 差异 |
|---|---|---|---|
| Navigation | 188px（DR-C8 §3：「232px → 188px」） | **232px** | 迁移项未落地 |
| Main Area | 基准 518px（DR-C8 §3：「1fr → 基准 518px」） | **1fr（自然 474px）** | 未落地；`--ws-main-width:474` 无消费点 |
| AI Chat | 446px | 446px | ✓ |
| Context Panel | 288px | 288px | ✓ |
| TopBar | 52px | 52px | ✓ |
| 专注模式 | 临时收起 AI/Context，退出恢复（DR-C8 §4） | 已实现（stores/shell.ts 快照恢复 :108-109） | ✓ |
| History Drawer | 不占第五 Tab（DR-C3） | 栏内覆盖 Drawer ✓ | ✓ |
| Context 四 Tab | Context/Sources/Results/Actions（DR-C3） | 已实现（ContextPanel.vue:24-33） | ✓ |

**判定：AI Chat/Context/TopBar/专注/History/四 Tab 已符合 DR-C8；左右两栏宽度是未完成的迁移项，不是「新裁决」。** 任务书要求「当前代码的 232/474/446/288 不得自动视为正确」——本审计判定：**与已确认 DR 冲突，除非有更晚的用户裁决（未在仓内发现），整改方向应回归 188/518**。**R1 裁决：执行 DR-C5 回归**（188px 下中文导航文案不折行验证列入 LAY-00 验收）；518px 为主区基准而非内容强制最大宽（溢出独立见 LAY-11/12）；四栏适用范围=壳内常驻业务页，管理类两列布局为合规特例。
- 附加缺陷：index.css:31-32 注释算术自相矛盾（「232+446+288=966，1440-922=518」），注释层遗留混乱【LAY-00b P3】。

### 1.3 壳层无响应式断点【LAY-01 · P1】

- 壳相关 `@media` 仅 prefers-reduced-motion（SideNav.vue:475、TopBar.vue:494）——**四栏固定宽无任何视口断点**。
- ⌨️ 实测 1024×768：固定列合计 232+446+288=966px，主区仅剩 **58px**（近不可用）；1024 下违反 DR-C5「1024px Context Panel 默认可折叠、AI Chat 可扩展，不得横向溢出」——不溢出但主区塌陷，等效违规。
- 1280×800 实测：主区 = 1280-966 = **314px**，远小于 DR-C5 要求的「1280 保持四区、压缩留白」的可用宽度（文字列表每行仅 ~5 汉字）。
- 建议：≥1280 视口自动收窄 Context/Chat（CSS 变量断点），1024 默认折叠 Context（与 DR-C5 一致）。
- 裁决：不需要（DR-C5 已规定）。

## 2. PageFrame 页面骨架

- 定义：PageFrame.vue（props: breadcrumbs/title/description/narrow；slots: default/actions；页根留白 `padding: var(--space-5) var(--space-8)` :61-76）。
- 使用统计：`<PageFrame` 69 处/71 文件；narrow 变体**业务零使用**（死配置，--ws-page-narrow-width 未定义）【DS-04 关联】。
- **绕开 PageFrame 的业务页**（骨架二）：SettingsAppFrame/SettingsPageLayout（自带同值 padding + 13.5rem 侧栏，SettingsAppFrame.vue:55-59）用于个人设置 5 页 + 项目设置 6 页 + AI 设置 5 页 + 团队 General。
- **设置域内部混用**：SettingsTeamAiView/SettingsTeamMembersView/TeamOwnerSuccessionView/产品 8 页用 PageFrame，General 用 SettingsAppFrame —— 同一域两套页框并存【LAY-05 · P2】。
- 页签帧三兄弟：CollaborationFrame/ExecutionFrame/TasksFrame（+AiTeamFrame）结构相似各自实现【LAY-05 关联，P3 抽公共件】。

## 3. 七类模板盘点结论

| 模板 | 页面 | 布局一致性判定 | 主要问题 |
|---|---|---|---|
| Dashboard | CommandCenter、PersonalHome、TeamDashboard、ExecutionDashboard、TasksOverview、AnalysisHome | 页头/卡墙模式一致 ✓ | CommandCenter 无 PageFrame 标题（自绘 Header，特例登记）；TasksOverview 5 列指标无断点 |
| List+Detail | Requirements、ProjectList、Products、Knowledge、Design designs/adrs、Discovery、AnalysisReport、Execution 6 页、团队产品 9 页 | 主流 `1fr/32%` 或 `minmax(220px,…)+1fr` 双栏 | 右栏宽度各页各异（32%/300px/280px/200px/320px）；AnalysisReport 三栏 200/1fr/320 与他页不同构 |
| Board/Planning | TasksBacklog 5 列、Timeline、DependencyGraph、Relationships、Breakdown、Readiness | 内部滚动 + 1100 断点 | 一致 ✓ |
| Document Editor | Knowledge、ProductCognition、Cognition、Baseline | vditor 渲染 | ✓（Cognition 与 Knowledge tab=pc 双入口见 IA-06） |
| Settings/Form | 个人 5、团队 6、项目设置 6、AI 5、admin 2 | **两套页框混用** | LAY-05 |
| AI Collaboration | CollaborationFrame+9 页签、AssistantView、AssistantColumn、ReviewCenter | 页签+CollabLayout(320px 右栏) | 页内右栏 320px 硬编码与壳 288 无关（注释自认，CollabLayout.vue:29）【LAY-06 P3】 |
| Review/Approval | ReviewCenterPage、RequirementReview、DeliveryReview、HumanIntervention、History 族 | 非模态 Drawer 特例 | ReviewDetailDrawer 自研（720px 非模态、手动 Escape、z60）绕开 Sheet【DS-06 关联】 |

## 4. 页面级布局问题登记

| ID | 级别 | 页面 | 问题 | 证据 |
|---|---|---|---|---|
| LAY-02 | P2 | ProjectCreateView | 唯一 1700px 断点，与其余断点体系脱节 | :427 |
| LAY-03 | P2 | 页内多栏布局全部硬编码（无 token）：CollabLayout 320px、AnalysisReport 200/320px、CommandCenter 264px、Requirements 32%、ExternalCommits 5fr/7fr | 调整需改 N 处 | 各文件行号见附录 B |
| LAY-04 | P3 | AnalysisReportDetailView 私有 CSS 470 行（全库最大），1280/860 断点独有 | 维护面大 | :1646,:1837-1855 |
| LAY-05 | P2 | 设置域两套页框混用 | 同域不一致 | §2 |
| LAY-06 | P3 | 页内右栏 320px vs 壳 288px 双口径 | 注释已声明「有意」，但视觉相邻时宽度跳变 | CollabLayout.vue:29 |
| LAY-07 | P2 | 滚动模型双轨：壳级 `.workspace-main-scroll` 唯一滚动容器 vs 6 页内部滚动（AssistantView/ExternalCommits/Timeline/DependencyGraph/ContextPanel/AiMonitor）——内部滚动页在窄视口出现双滚动条 | index.css:125-129 | ⌨️ 实测 Timeline/Graph 1024 双滚动 |
| LAY-08 | P3 | 内容最大宽度：壳页无 max-width（全宽拉伸），Dashboard 卡墙 3 列在 1920 拉伸出超宽行；narrow 死配置 | PersonalHomeView.vue:669 | ⌨️ 1920 实测 |
| LAY-09 | P3 | 页头操作按钮位置一致（PageHeader #actions）✓；但 CollaborationFrame 9 页签无页头 actions，操作散落页内 | CollaborationFrame.vue:125-182 | 建议优化 |
| LAY-11 | P1 | **个人设置四页在 1440 设计基准下主区内容横向溢出**：⌨️ 实测 mainScrollW/clientW = 559/474（profile）、496/474（security）、501/474（preferences、notifications）——SettingsAppFrame 双栏（13.5rem 侧栏+内容+可选 aside）最小宽度 > 主区 474px，出现内部横向滚动 | 截图 settings-profile-1440x900.png 等；evidence.json | 必须整改（同域最小宽适配 474 主区，或这些页退出四栏（收 AI 列）） |
| LAY-12 | P1 | **1440 设计基准下 8 个核心业务页主区横向溢出（内部滚动条）**：⌨️ 实测（真实数据）tasks-backlog **785**/474、tasks-readiness **661**/474、command-center **610**/474、visualizations **570**/474、discovery **502**/474、tasks-relationships **518**/474、tasks-planning-graph **491**/474、+settings 四页（LAY-11）。**按 DR-C5 主区 518px 基线同样装不下（看板 785、就绪 661、总控台 610 均超）**——这些页面内容最小宽是为宽主区设计的 | 截图 tasks-backlog-1440x900.png 等；evidence.json mainOverflowX | 必须整改：每页内容网格增加窄容器适配（容器查询/单列化），或裁决主区加宽+专注模式作为常态 |

## 5. 筛选/搜索/操作位置惯例核验

- 筛选搜索位置：页头下工具条（ProjectToolbar/ReviewFilterBar/RequirementsList 内嵌）——一致 ✓。
- 主次操作：PageHeader actions 放主操作、行内 DropdownMenu 放次操作——一致 ✓。
- 例外：FeedsView 视角 tabs 在标题下方（无 PageFrame title 时位置漂移）；AdminAnnouncementsView 操作按钮在列表行内而非页头（新建公告按钮位置与他页「页头主操作」惯例不一致）。

## 6. 响应式断点体系现状

- 断点值散布：1700 / 1280 / 1100（主流，15+ 文件）/ 900（协作 3 页）/ 880 / 640；容器查询试点 5 文件；壳零断点。
- 判定：**断点不成体系**【LAY-10 P2】——建议收敛为 4 档 token 化断点（1600/1280/1100/900）+ 壳层断点，纳入 09 任务包。

## 7. 实测补充 ⌨️

- 1920×1080：Dashboard/PersonalHome 卡墙拉伸但无溢出（docOverflowX=false 全页集）；主区从 474px → 954px，AI/Context 固定不变——四栏「主区弹性」符合 DR-C5「支持合理宽度调整」。
- 1280×800 / 1024×768：主区 314px / 58px（§1.3）；文档级无横向溢出（fixed 列+1fr 收缩），但**主区内部内容横向溢出**（requirements/tasks/design/knowledge 等约 20 页在 1024 出现主区横向滚动条，tasks 族在 1280 也溢出，见 07）。
- 1440×900：个人设置四页主区内部横向溢出（LAY-11）。
- 管理类助手隐藏页实测列宽：`232px 1208px`（两列，AI+Context 全关）✓ 与 use-shell-chrome 设计一致；`/project/assistant` 会话页 `232px 920px 288px`（AI 列并入主区、Context 保留）✓。
- 详表与逐视口数据见 07-responsive-audit.md。
