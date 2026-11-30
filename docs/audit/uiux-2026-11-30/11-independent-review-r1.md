# UIUX-01-R1 · 11 独立复审意见收敛（Independent Review R1）

> 本文档记录对原审计（基线 `3e5e56d3`，代码基线 `7fc02cc7`）的独立复审结论：五项核心产品裁决、证据纠正、优先级调整、WCAG 合规声明修订、原报告结论保留/修改/撤销清单。
> 问题登记一律以 `10-issue-register-r1.md`（下称"主表"）为唯一口径。

## §一、复审基线核对（任务 §三）

| 项 | 结论 |
|---|---|
| 提交关系 | `3e5e56d3` 是 `7fc02cc7` 的**直接子提交**（parent=7fc02cc795ba…） |
| 审计材料文件 | `7fc02cc7..3e5e56d3` diff = 173 文件，**全部位于 docs/audit/uiux-2026-11-30/**（业务代码 0 文件，仅插入 1435 行 + 截图二进制） |
| 实际审计代码对象 | `7fc02cc7` 树（审计时工作树 ai-frontend 与 HEAD 零差异） |
| 原审计是否错误引用代码版本 | **部分成立**：代码级引用（文件:行号、grep 证据）全部对 `7fc02cc7` 有效；但 `index.html` 行号引用（:10-13/:14）与品牌结论实际来自 **8092 部署镜像的 served HTML**，该镜像构建于 2026-11-24 17:43+08（≈`f083f971`），早于 79cdfc2b 与 4 个品牌提交——原审计"镜像与 HEAD 一致"的核验方法（`git diff 0764df37..master -- ai-frontend`）只证明了提交区间干净，**未证明镜像内容与 HEAD 一致**，属核验方法缺陷 |
| 审计后代码变更是否使结论失效 | master 自 `3e5e56d3` 后无新提交，无审计后代码漂移。但**实测证据基线（旧镜像）落后代码基线 5 个提交**（79cdfc2b 字体/本地化对齐 164 文件 + 品牌 4 提交）：布局结构性结论不受影响；**溢出数值/文本度量类结论标注 STALE-IMAGE，须复测**（主表 LAY-11/12、RUNTIME-02、07 章） |
| 审计文档提交与代码基线 | 已区分：`3e5e56d3` 仅审计材料；代码基线保持 `7fc02cc7` 不变 |

**证据完整性（任务 §九）**：163 张截图索引与文件存在性复核通过（08 章引用 170 处全存在）；原始证据 `evidence.json` / `zoom-evidence.json` / `a11y.json` 与 9 个 Playwright 驱动脚本已补录入库（`evidence/` 目录 + README 复现说明），无虚构数据。ego-browser 对本应用 captureScreenshot 持续挂死（含原始 CDP），审计改用 ai-frontend 自带 playwright-core(channel=msedge)——已记录于 evidence/README.md。

## §二、五项核心产品裁决

### R2-1 · 四栏布局基线 —— **已裁决：188/518/446/288 为唯一正式基线**

来源：AI Collaboration Workspace V1.0 C5 决策及正式决策记录（DR-C5/DR-C8）。

裁决落地要求（逐条）：

1. 原审计"188/518 与 232/474 二选一待产品确认"表述**删除**（03 §1.2、00、09 R2-1 已同步修订）。
2. **188/518/446/288 是当前正式设计基线**。
3. 232/474/446/288 是**现有实现偏差**（主表 LAY-00，P1/必须整改/R2），不是另一套有效基线。
4. 偏差涉及工件全部登记：`tokens.css:88-90`、`index.css:38-53`、`layout.test.ts:12-13,53-56`（测试固化偏差值）、`WorkspaceShell.vue:24-25`、`stores/shell.ts:9-10`、`stores/reviewCenter.ts:80`、`index.css:31-32` 注释（LAY-00B）。
5. 契约测试通过不构成对偏差的认可——`layout.test.ts` 断言值随回归一并修改。
6. **518px 是主区基准宽度，不是全部页面内容的强制最大宽度**；内容超限问题独立登记（LAY-11/LAY-12）。
7. 复杂业务页面横向溢出独立记录于 LAY-11/LAY-12（含 DR-C5 518 基线下同样超限的说明：785/661/610 > 518）。
8. **四栏适用范围 = 壳内常驻业务页**；管理类页面（assistant hidden 清单）的两列布局（如 `232px 1208px`）是既有合规特例，不强制迁回四栏。
9. 窄屏策略：**评估 AI Chat / Context Panel 在窄视口转 Drawer/Overlay** 的方案（登记为 R2-E1 评估任务，产出实现任务包；与 LAY-01 的 1024 默认折叠条款衔接 DR-C5）。

### R2-2 · auxiliary 页面入口 —— **已裁决：命令面板仅为效率入口；模块层级+父级入口优先，不机械提升侧栏**

逐页矩阵（✅=建议采纳方向）：

| 页面 | 业务职责 | 正式父级模块 | 主导航入口（建议） | 应进侧栏? | 父级卡片/页签? | 仅辅助快捷入口? | 功能重复 | 路由与权限 |
|---|---|---|---|---|---|---|---|---|
| /dashboard 团队总览 | 团队级聚合看板（TeamDomainTabs Overview） | 全局工作区 | 侧栏全局组「团队看板」✅ | 是 | 页内已有 TeamDomainTabs | ⌘K 保留 | 与 /personal 团队区轻重叠 | /dashboard；登录+团队成员 |
| /project/tasks 任务总览 | S04 任务域页签载体（list/backlog/planning/readiness/breakdown） | 项目·开发域 | 侧栏开发组「任务」✅ | 是 | TasksFrame 页内页签 | ⌘K 保留 | 与执行中心任务卡轻重叠 | /project/tasks；登录+项目成员（projectScoped） |
| /project/dashboard 执行看板 | 执行指标卡墙 | 项目·总控台 | 总控台卡片 ✅ | 否 | 总控台卡 | 是 | **与 CommandCenter 指标卡中度重叠**→落地时评估合并 | /project/dashboard；登录+项目成员 |
| /project/design 设计域 | S03 设计（分析/技术设计/ADR/就绪） | 项目·开发域 | 侧栏开发组「设计」✅ | 是 | DesignFrame 页内页签 | ⌘K 保留 | 无 | /project/design；登录+项目成员 |
| /project/products 项目产品 | 项目维度产品列表/详情 | 产品域 | 总控台卡片 ✅ | 否 | 总控台卡 | 是 | **与 /settings/team/products（团队级）两套列表**→边界随 IA-06 澄清 | /project/products；登录+项目成员 |
| /project/analysis 分析 | 分析任务发起+报告列表 | 知识域关联 | 知识页入口+总控台卡 ✅ | 否 | 知识域页签/总控台卡 | 是 | **报告列表与 KnowledgeView ?tab=reports 重复**→随 IA-06 归一 | /project/analysis；登录+项目成员 |
| /project/cognition 项目认知 | PC 项目维度浏览视图 | 知识域（PC） | KnowledgeView ?tab=pc 归一 ✅ | 否 | 知识页页签 | 是 | **与 tab=pc 同源双视图**→归一 | /project/cognition；登录+项目成员 |
| /project/product-cognition 产品认知 | PC 产品维度视图 | 产品详情/知识域 | ProductDetailView 页签 ✅ | 否 | 产品详情页签 | 是 | 同 PC 数据 | /project/product-cognition；登录+项目成员 |

落地原则：侧栏仅提升 3 个（团队看板/任务/设计）；其余 5 个以父级卡片/页签承载；全部保留 ⌘K。落地明细与验收归 R2（主表 IA-02）。

### R2-3 · /notifications 占位页 —— **已裁决：移除正式侧栏入口（建议方案采纳）**

核对结果：路由（navigation.ts L128-132）→ PlaceholderView；侧栏 global 组入口存在且**无 planned 徽标**；TopBar NotificationDropdown 为真实通知交互；后端通知能力存在（feeds/notifications API 与 NotificationRecord 等页面）。

裁决落地：

1. 占位页**不视为已实现的通知中心**（原审计表述与代码一致，无需修正）。
2. **移除侧栏「通知」入口**为当前建议方案（R2 落地）。
3. TopBar 通知入口保留，能力不回退。
4. 未来全页通知中心 = 单独登记的实现需求（不占本审计整改范围）。
5. 不删除任何通知数据或交互能力。
6. 原报告 IA-05 与代码一致，仅裁决状态更新。

### R2-4 · KB / PC / 项目认知 / 产品认知 / Analysis 边界

领域边界矩阵（推荐基线）：

| 领域 | 权威对象 | 主要操作 | 生命周期 | 推荐导航归属 | 与其他领域关系 |
|---|---|---|---|---|---|
| KB | kb.document + kb.document_revision（正式知识文档及版本） | 浏览/提案/评审/确认/发布/检索 | draft→review→committed(发布) | 知识页 KB 页签 | 发布后的分析知识进入 KB；不与 PC 混同 |
| PC | pc.cognition_object(+object_type/relationship_type/source)（项目结构化认知对象） | 浏览/溯源/确认；证据链 | cognition_revision 演进 | 知识页 PC 页签 + 溯源页 | 项目认知/产品认知是 PC 的维度视图，**不另建实体模型** |
| 项目认知 | = PC 的项目维度视图 | 浏览/管理 | 随 PC | 知识页 PC 页签（归一） | 与 /project/cognition 双视图归一（IA-06） |
| 产品认知 | = PC 的产品维度视图 | 浏览 | 随 PC | 产品详情页签 | **产品范围与项目范围关系待裁决**（决策问题 D1） |
| Analysis | 分析任务/过程/结果/报告（analysis 域） | 发起/运行/查看/关闭 | running→completed→report | 知识域关联入口+总控台卡 | 正式发布后的分析知识可入 KB；**同一报告不得在两域持有冲突编辑权威**（决策问题 D2） |

不得事项（复核通过，写入整改约束）：不把 KB 与 PC 合并为同一对象；不把 Analysis 改名 KB；不让同一认知对象在多页持有独立权威状态。

**NEEDS EVIDENCE（未经代码证据确认，不得假设已统一）**：pc/kb/analysis 三域的**后端数据投影统一性**未核证（知识页 reports 页签与 analysis/reports 是否同一数据源、认知对象在双视图间是否同投影）——主表 IA-06 NEE。

**残留决策问题（需产品负责人逐项裁决，R2 落地前完成）**：

- D1：产品认知的产品范围（产品维度认定的权威来源）与项目维度的从属/引用关系。
- D2：分析报告的编辑权威唯一归属（analysis 域 vs KB 发布副本的只读语义）。
- D3：/project/cognition 独立路由去留（归一后保留为深链重定向 or 删除）。

### R2-5 · member 可见菜单范围 —— **已裁决：按有效权限过滤，禁止 role==='member' 简单判断**

模型原则：菜单显示取决于**有效 permissions**；项目内菜单叠加项目成员身份与项目权限；Owner/管理员/项目成员权限交集明确；无权限管理入口不显示；直访无权路由统一无权限页；**后端授权是安全边界，前端过滤仅为 UX**（非安全控制替代）。

权限可见性矩阵（UX 目标态；后端语义未核证处标「待核」）：

| 页面/入口 | 普通用户(member) | 项目成员 | 项目管理员 | 团队管理员(Owner) | 平台管理员 | 判定依据 |
|---|---|---|---|---|---|---|
| 团队成员管理 /settings/team/members | ✗ | ✗ | ✗ | ✓ | ✓ | 页内 Owner 门控已有（teamStore.teamRole）；后端成员管理接口权限待核 |
| 团队 AI 配置 /settings/team/ai-providers | ✗ | ✗ | ✗ | ✓ | ✓ | 同上；LLM provider 接口为 team 管理面 |
| 平台管理·系统设置 /admin/settings | ✗ | ✗ | ✗ | ✗ | ✓ | 后端实证：embedding config 403 requires system administrator（RUNTIME-04 截图） |
| 公告管理 /admin/announcements | ✗ | ✗ | ✗ | ◐（待裁决） | ✓ | 现后端语义未核（待核）；现状前端全员可见=缺陷 |
| 项目设置 /project/settings/* | ✗ | 只读◐（待核） | ✓ | ✓ | ✓ | 项目内 owner 角色门控部分存在；成员可见性语义待核 |
| 项目业务模块 /project/* | ✗（非成员） | ✓ | ✓ | ✓ | ✓ | project_member 可见性实证（404 project not found / 成员行后可见） |
| 个人工作台 /personal、/settings/personal/* | ✓ | ✓ | ✓ | ✓ | ✓ | 全部登录用户 |
| 团队通用设置 /settings/team/general | 只读◐ | 只读◐ | 只读◐ | ✓（编辑） | ✓ | 页内 Owner 门控已有 |

配套实现约束：auth store permissions（stores/auth.ts:101-103，现为死数据）必须接入消费；`meta.permission` 声明 + 守卫过滤 + 403 统一落地 `/auth/unauthorized`；实现归 **R1 发布门禁**（IA-03），矩阵终态归 R2。

## §三、证据纠正

| # | 原结论 | 复审结论 | 处置 |
|---|---|---|---|
| 1 | document.title = "AI R&D Workspace"（代码缺陷） | **证伪**：master 代码 index.html:11 已是 `<title>Cognivance</title>`（3f997f1d）；观测来自 11-24 旧镜像 | RUNTIME-01A 撤销 |
| 2 | 可见品牌 "AI R&D Workspace"（登录页/顶栏/页脚，代码缺陷） | **证伪**：locales zh-CN auth.yaml:3、shell.yaml:180、version 串、TopBar cognivance-symbol.svg 均已 Cognivance；同属旧镜像产物。复审线索"可见品牌仍可能是旧文案"对**代码**不成立，仅对**旧部署**成立 | RUNTIME-01B 撤销 |
| 3 | （由 1/2 合成）新立 RUNTIME-05：full-dev 前端容器运行 11-24 旧构建，未随 0764df37/1.0.0 镜像引用更新 | **R1-FIX1 拆分**：证据仅证明**审计环境**陈旧 → 定性为「审计环境验收门槛」（R1-0 前置，不计产品 Release Gate）；正式产品部署是否陈旧 = NOT VERIFIED（间接线索 Harbor 1.0.0 批次对应 0764df37，未核验镜像内容）。实测证据基线落后代码 5 提交的事实不变 | 新立并纳入 R1（R1-0 前置）；Gate 标记由「是」改「否（产品 Gate 待核）」 |
| 4 | "8092 镜像与 HEAD 一致"核验 | 核验方法缺陷：diff 提交区间≠镜像内容校验 | 方法修正写入 evidence/README.md |
| 5 | index.html 行号引用（:2/:10-13/:14） | 对码修正：lang=:2、viewport=:8-9、title=:11（Cognivance） | 主表 A11Y-01 证据已更新 |
| 6 | "34 项问题"头条 | 无口径错误数字（26+21+3+4+6=60 且含跨章重复） | 主表 §4 对账；唯一口径=主表 |
| 7 | 布局/溢出/探针实测数值 | 有效但基线为旧镜像（差 5 提交：字体/本地化+品牌） | LAY-11/12、RUNTIME-02、07 章标 STALE-IMAGE，R1-0 复测 → **R1-0 复测已完成（2026-11-30，`7fc02cc7` 独立审计环境）**：LAY-11 CONFIRMED（四页逐位一致）、LAY-12 4/7 CONFIRMED + 3 页受测 NOT_REPRODUCED（历史保留）、LAY-01/缩放观测 CONFIRMED、RUNTIME-02 PARTIALLY（1×401）、RUNTIME-03/04 CONFIRMED、RUNTIME-05 审计环境部分解除；详见 `r1-0/WP-UIUX-01-R1-0-RETEST-REPORT.md` |

## §四、优先级复核（任务 §六 18 项逐条）

| 问题 | 复审建议 | 最终裁定 | 理由 |
|---|---|---|---|
| 未保存保护 | P0，限定真实 dirty 页 | **P0 维持，范围限定** | dirty 追踪页清单明确（General/AiModelPolicies/PersonalProfile/Security/EditSheet）；SSH 两段式页不需 dirty 守卫；数据丢失风险最高 |
| /feeds 死链 | 暂定 P1，V1 核心可升 P0 | **P1** | PA-05 交付范围含信息流，但需求/任务/评审主流程不依赖它；**升级条件**：若 V1 验收将信息流列为核心流程则升 P0 |
| 1440 核心页横向溢出 | P1 | **P1 维持** | 7 页数值证据（STALE-IMAGE 待复测）；DR-C5 518 基线下仍超 |
| 1280/1024 壳层挤压 | P1 | **P1 维持** | DR-C5 1280/1024 条款明确 |
| member 管理菜单可见 | P1 | **P1 维持** | 实证 + 权限模型要求 |
| 管理页原始异常信息 | P1/P2 按影响面 | **P2 + Gate=是** | legacy admin 页、member 误入场景，影响面中等；但为用户可见的工程素养缺陷，列入 R1 |
| SearchPalette 焦点管理 | P1 | **P1 维持** | aria-modal 语义承诺未兑现 |
| ConfirmationDialog 焦点管理 | P1 | **P1 维持** | 25+ 业务页使用面 |
| ReviewDetailDrawer 焦点行为 | 定向整改，不强制模态 trap | **采纳** | 非模态语义有产品合理性；补初始焦点/还焦/aria 状态即可（DS-06 子项） |
| AI 停止生成 | 暂定 P1，核实后端取消语义 | **P1（前端停止轮询）+ NEE（服务端取消端点）**；**FIX6 语义拆分**：①前端停止轮询（可先行）②服务端取消生成（未核证）③Runner 终止（未核证）——服务端取消可用前，前端按钮语义须与实际行为一致（「停止获取」而非「停止生成」），且禁止清 pending 伪造取消；验收分前端/服务端/Runner 三层 | 三层语义未核证前不声称「真正停止生成」 |
| Table/Select 状态能力 | P2 按实际使用核对 | **P1→P2** | 页级 EmptyState 已兜底空态；数据量小 |
| Pagination 业务使用 | P3/待规模验证 | **P2→P3 待规模验证** | 同上 |
| 未定义 Token | P2 确认实际影响 | **P2 维持 + NEE（逐项影响）** | 48 处计数可靠，视觉影响未逐项验证 |
| z-index Token 化 | P2/P3 依据真实冲突 | **P2→P3** | 仅 1 处潜在冲突（vsb120>Confirm100），无实际冲突案例 |
| 时间戳对比度 | P1/P2，真实 AA 失败必须修 | **P2 + Gate=是** | 真实 WCAG 1.4.3 失败（3.12~3.61:1）；元数据文本影响中等；修复 5 处 CSS |
| viewport 禁止缩放 | P1 | **P1 维持** | 一行修复，触屏基本可用性 |
| 可见品牌不统一 | P2，修正证据 | **撤销并拆分** | 代码已统一；余量=部署陈旧（RUNTIME-05 P1） |
| Skip link 缺失 | P2 | **P2 维持** | 2.4.1；不在 R1 清单 → R3 |
| Checkbox 16px | 待核验，不直接认定违规 | **采纳：NEE** | 2.5.8 spacing exception 可能适用，禁止凭感觉判违规 |

## §五、WCAG 2.2 AA 结论修订（任务 §八）

### 5.1 已采用验证方法与覆盖面（如实声明）

| 方法 | 覆盖 |
|---|---|
| 代码/DOM·ARIA 静态检查 | 全仓（aria 811 处、role 135、label 关联机制、图标按钮 aria-label TS 强制） |
| 自动化 token 对比度断言 | tokens.test.ts（token 级，非运行时全组合） |
| 键盘实际操作 | **抽样**：6 页 × Tab 15 步（焦点可见 14/15 步）——非全站键盘路径 |
| 视觉对比度检测 | **抽样**：6 页 × ~60 文本节点（含 alpha 合成）；发现 1 类真实失败（A11Y-11） |
| 屏幕阅读器验证 | **未执行** |
| 真实用户操作路径 | **未执行**（member 视角 4 场景为辅助抽样） |

### 5.2 明确未覆盖（不得推断为合规）

320px 视口 · 全站键盘路径 · 屏幕阅读器 · 全部 Dialog/Drawer 焦点行为 · 图板复杂交互键盘替代 · 全部业务页运行时对比度。以上均未验证，**本审计不构成"全站通过 WCAG 2.2 AA"的结论**。

### 5.3 具体更正

- **1.4.4（缩放）**：桌面浏览器缩放至 200% 可用（125%/150% 仿真已测，150% 四栏不可用属布局问题非 AT 限制）；**违规范围限定为触屏**（viewport 禁捏合），修复=一行。
- **2.4.7（焦点可见）**：判定基于 6 页抽样，表述由"实测通过"改为"抽样通过"。
- **2.5.8（目标尺寸）**：Checkbox 16px **不认定违规**（spacing exception 待核验，A11Y-10 NEE）。
- **1.4.3（对比度）**：唯一确认失败=A11Y-11（需求页时间戳 3.12~3.61:1）；token 级断言通过≠运行时组合全合规。

## §六、原报告结论处置清单

**保留（核心结论复核成立）**：/feeds 死链（IA-01）· 未保存保护缺位（IC-01）· 壳零断点（LAY-01）· 1440/1280/1024 溢出与挤压（LAY-11/12/01）· 权限过滤缺位（IA-03）· ConfirmationDialog/SearchPalette 焦点（IC-02/A11Y-02）· AI 无停止（IC-04）· Table/Select 状态缺口（DS-07）· 48 未定义 token（DS-01）· Skip link（IC-16）· 必填不可感知（IC-12）· html lang（IC-21）· IME Ctrl+Enter（IC-20）· 时间戳对比度（A11Y-11）· 重复组件清单（DS-08）· 两套页框（LAY-05）· 其余 P2/P3 全量维持（除 §四 调整项）。

**修改**：R2-1 由"二选一待裁决"改为"188/518 正式基线回归"（LAY-00 转必须整改）· IA-02/IA-05/IA-06/IA-10 裁决状态更新（§二）· IC-06/DS-03/DS-06/DS-07 降级（§四）· IC-01 范围限定 · RUNTIME-04 定 P2+Gate · 全部章节问题引用指向主表。

**撤销**：RUNTIME-01A/01B（品牌/标题代码缺陷，证伪）· "34 项"头条统计 · "镜像与 HEAD 一致"核验声明 · "全站 token 对比度断言通过=对比度合规"的隐含表述。

**维持不变的原审计边界**：本任务仍为审计/复审文档任务，未修改任何业务代码；终态 `READY FOR INDEPENDENT REVIEW`，不宣称整改完成、WCAG 全站通过、R1 通过验收或达到发布标准。
