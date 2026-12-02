# UIUX-01 · 09 整改任务包（Remediation Backlog）

> **R1 修订声明（2026-11-30）**：本文件的批次结构已被 `12-remediation-plan-r1.md` 取代，问题口径已被 `10-issue-register-r1.md` 取代（唯一主表+映射）。本文保留为**原始登记上下文**；与 R1 三文档冲突处以 R1 为准。§0 计数表为历史口径（含跨章重复与错误头条"34 项"的来源），勿再引用。
> 汇总 02/03/04/05/06 五份审计的全部登记项，按「批次 → 项」组织。每项含：ID、严重程度、页面、当前行为、问题、证据（代码/截图）、违反规范、修复方案、影响范围、验收条件、是否需裁决。
> 本阶段不实施，本文件是整改的唯一输入。**所有 P0/P1 均附修复方案。**

## 0. 问题总账（历史口径 · 已被 10-issue-register-r1.md 取代）

> 下表计数含跨章重复（A11Y-03/04/05/06≡IC 系、IC-03/07/14 并入、RUNTIME-01 三章重复）与错误头条"34 项"；唯一口径见主表：66 唯一问题（P0=1/P1=12/P2=28/P3=23 + 2 已证伪）+ 6 AFF，Gate=13。

| 分类 | 计数 | ID |
|---|---|---|
| 必须整改 | 26 | IA-01、IA-03、LAY-01、LAY-11、LAY-12、DS-01、DS-03、DS-06、DS-07、IC-01、IC-02、IC-04、IC-07、IC-12、IC-13、IC-15、IC-16、IC-20、IC-21、A11Y-01、A11Y-02、A11Y-03、A11Y-04、A11Y-05、A11Y-06、A11Y-07、A11Y-11、RUNTIME-01/03/04 |
| 建议优化 | 21 | IA-04、IA-07、IA-09、IA-12、LAY-02、LAY-04、LAY-06、LAY-07、LAY-09、LAY-10、DS-02、DS-04、DS-05、DS-08、DS-09、IC-05、IC-08、IC-09、IC-11、IC-17、IC-18、IC-19、IC-22、A11Y-08、A11Y-09、A11Y-10 |
| 运行态缺陷 | 3 | RUNTIME-01（品牌标题）、RUNTIME-02（落地 401 噪音）、RUNTIME-03（不可见项目呈现混淆）、RUNTIME-04（原始异常文案直达用户）——计入必须整改 4 项 |
| 设计基线冲突 | 3 | LAY-00（四栏 188/518 vs 232/474）、IA-05（/notifications 占位）、IC-06（分页） |
| 产品决策待确认 | 4 | IA-02（auxiliary 入口）、IA-06（KB/PC/认知/分析边界）、IA-10（URL 项目段）、IA-03 之菜单可见范围 |
| 现有设计合理，无需改动 | 6 | reka 焦点管理、aria-live 策略、reduced-motion 组件级声明、Toast role 语义、行点击键盘等价、防闪烁主题脚本 |

---

## 批次 R1 · 发布阻断修复（P0/P1，估 3~5 人日）

### R1-1 · IA-01 /feeds 路由未注册【P0】

- 页面：/feeds/work-items/:id、/feeds/activities/:id
- 当前行为：详情页「返回」push /feeds → 404；FeedsView 完整实现但路由未注册、组件成孤儿。
- 证据：router/index.ts 全文无 /feeds；WorkItemDetailView.vue:81、ActivityDetailView.vue:65,76；截图 feeds-deadlink-1440x900.png
- 违反：入口完备性/可回退性。
- 修复方案：① router/index.ts 注册 `/feeds` → FeedsView（懒加载）；② global 组增「信息流」项或 /personal 活动卡挂入口；③ feeds 详情面包屑已指向 /feeds 即刻生效。
- 影响：3 文件 + navigation.ts。
- 验收：任一 feeds 详情页可返回列表且不 404；侧栏或 /personal 有常驻入口。
- 裁决：不需要。

### R1-2 · IC-01 未保存变更保护全缺位【P0】

- 页面：全部设置/编辑页（SettingsProjectGeneral、AiModelPolicies、PersonalProfile/Security、需求 EditSheet 等）
- 当前行为：0 处 onBeforeRouteLeave/beforeunload；三选一对话框组件已实现仅设计原型页接线。
- 证据：grep 全量 0；SettingsUnsavedChangesDialog.vue 仅 views/design/settings/* 引用；SettingsProjectGeneralView.vue:50（dirty 已追踪）
- 违反：成熟 SaaS 交互通则（防数据丢失）。
- 修复方案：新建 `useDirtyGuard()` composable（注册 dirty 状态）+ router.beforeEach 消费 + SettingsUnsavedChangesDialog 全局挂载；首期接入 5 个有 dirty 追踪的页面；beforeunload 兜底。
- 影响：1 composable + router 守卫 + 5~8 页面接线。
- 验收：任一已接线页面有未保存变更 → 路由离开出现三选一；刷新出现浏览器原生提醒。
- 裁决：不需要。

### R1-3 · A11Y-01 viewport 禁用缩放【P1】

- 页面：全局
- 当前行为：`maximum-scale=1.0, user-scalable=0`
- 证据：index.html:10-13
- 违反：WCAG 1.4.4。
- 修复：viewport 改 `width=device-width, initial-scale=1.0`。
- 验收：移动/触屏设备可捏合缩放；HTML lint 通过。
- 裁决：不需要。

### R1-4 · A11Y-02/03 + DS-06 + IC-02 浮层归一与焦点管理【P1】

- 页面：全部使用 ConfirmationDialog 的 25+ 文件、⌘K SearchPalette、ReviewDetailDrawer
- 当前行为：ConfirmationDialog 勾选框无状态绑定（摆设）+ 无 trap/Escape/初始焦点/还焦；SearchPalette aria-modal 无 trap；三套模态/两套抽屉并存（z 50/51/60/100/120 各自维护）。
- 证据：ConfirmationDialog.vue:50-110,77；SearchPalette.vue:194,232,268-270；ReviewDetailDrawer.vue:44-60,91-92；截图 drawer-review-detail-1440x900.png
- 违反：WCAG 2.1.2/2.4.3；交互一致性。
- 修复方案（分两步）：
  1. 【最小修复，随 R1 发】ConfirmationDialog 重构为 reka AlertDialog 封装（获得 trap/Escape/还焦），确认勾选框接 v-model 语义 `confirmChecked`；SearchPalette 补 focus trap + 关闭还焦。
  2. 【随 R3】ReviewDetailDrawer 迁移到 Sheet 的非模态模式或保留自研但补 trap/Escape/还焦；z-index 收编 DS-03。
- 验收：Tab 在弹层内循环；Escape 关闭；关闭后焦点回触发元素；勾选框勾选才可确认（配置 requireCheck 时）。
- 裁决：不需要。

### R1-5 · IC-04 AI 面板停止生成【P1】

- 页面：AssistantColumn/AssistantView
- 当前行为：无 AbortController/停止按钮；发送后仅能等轮询或切会话。
- 证据：useAssistantConversation.ts（grep abort 0）
- 违反：AI 交互通则（生成可中断）。
- 修复：轮询链路加 AbortController + CommandBar/Composer 发送态显示「停止」按钮；中断保留已到消息并标记 interrupted。
- 验收：生成中可停止；停止后可继续会话；无悬挂 pending 态。
- 裁决：不需要。

### R1-6 · IC-07 + DS-07 Table/Select 状态位【P1】

- 页面：约 10 个手写原生 table 的视图 + 全部 Select 使用方
- 当前行为：Table 族薄封装无 loading/empty/error；Select 无空态无 loading。
- 证据：ui/table/Table.vue:12-18；Select.vue（grep empty 0）
- 违反：组件状态完备性（任务书 §C 九态要求）。
- 修复：Table 增加 loading（Skeleton 行）与 empty（EmptyState 插槽）能力；Select 补空态文案与 loading；手写表格逐步迁回组件（先迁 4 个高频页）。
- 验收：九态矩阵（Default/Hover/Focus/Active/Disabled/Loading/Success/Error/Empty）在组件文档可勾选。
- 裁决：不需要。

### R1-7 · A11Y-04/05/06/07 键盘与读屏四项【P1~P2】

- A11Y-04 Skip link：WorkspaceShell `<a class="skip-link" href="#workspace-main">` + main id + :focus-visible 显示。验收：首 Tab 即 Skip。P2。
- A11Y-05 必填标识：FormField 星号加 `aria-hidden` 移除，label 追加「（必填）」sr-only 文本或 aria-required="true"。验收：读屏朗读必填。P2。
- A11Y-06 html lang：setLocale 内同步 `document.documentElement.lang = locale`。验收：切英文后 lang="en"。P2。
- A11Y-07 路由焦点：router.afterEach 聚焦 main landmark（tabindex=-1）+ 可选 live region 宣告页面 title。验收：路由切换读屏播报新标题。P2。
- A11Y-11 时间戳对比度：requirements 组件 5 处 `var(--text-disabled)` 改 `var(--text-secondary)` 并核对 4.5:1（AiAssistBar.vue:144、ContextSidePanel.vue:283/344/363、RequirementDetail.vue:601）。P2。
- 裁决：均不需要。

### R1-8 · LAY-01 壳层响应式【P1】

- 当前行为：壳四栏固定，1024 视口主区仅 58px（截图 tasks-planning-graph-1024x768.png 等佐证）；违反 DR-C5「1024 Context 可折叠、不溢出」精神。
- 修复方案：index.css 增加壳断点：`@media (max-width:1360px)` Context 默认折叠（shell store 初始化感知视口）；`(max-width:1180px)` AI Chat 自动收起为可展开态；保持 ≥1280 四栏可用。与 DR-C5 1280/1024 条款对齐。
- 验收：1280×800 主区 ≥ 480px；1024×768 Context 默认收起、主区 ≥ 640px；无横向溢出。
- 裁决：不需要（DR-C5 已有条款）。

### R1-9 · 品牌标题【R1 已证伪撤销 → 改立 RUNTIME-05】

- **R1 复核结论**：代码无缺陷——index.html:11 已是 `<title>Cognivance</title>`（3f997f1d），locales auth.yaml:3/shell.yaml:180 与 TopBar 品牌图均已 Cognivance。原观测（title/可见品牌 "AI R&D Workspace"）来自 8092 的**陈旧镜像**（构建于 11-24 17:43+08，早于 rebrand 5 提交）。
- RUNTIME-01A/01B 撤销；新立 **RUNTIME-05**（部署镜像陈旧，P1/Gate=R1）：按 7fc02cc7 固化引用更新部署，并重跑 `evidence/scripts/` 复测（R1-0 前置）。
- 原"index.html:14"行号引用系旧镜像 served HTML，弃用。
- 裁决：不需要（发布工程动作）。

### R1-10 · IC-12/13/15 表单三小项【P2，随 R1 顺带】

- IC-12 必填（见 A11Y-05 同一修复）；IC-13 RequirementCreateDialog 加 submitting+loading（Button 已支持）；IC-15 公告 publish/revoke 加 ConfirmationDialog + toast（组件已具备）。
- 验收：双击不可重复提交；公告操作有确认与反馈。
- 裁决：不需要。

### R1-12 · LAY-11/LAY-12 主区内容最小宽超限【P1】

- 页面：1440 四栏下 8 页横向溢出——tasks-backlog(785px)、tasks-readiness(661)、command-center(610)、visualizations(570)、discovery(502)、tasks-relationships(518)、tasks-planning-graph(491)、settings/personal 四页(496~559)。
- 当前行为：⌨️ 真实数据实测 `.workspace-main-scroll` 内部出现横向滚动条（mainScrollW > mainClientW=474）。按 DR-C5 主区 518px 基线同样装不下（785/661/610 严重超）。
- 证据：截图 tasks-backlog-1440x900.png、tasks-readiness-1440x900.png、command-center-1440x900.png；evidence.json mainOverflowX 44 组。
- 修复方案（三层）：
  1. 页面级：上述页面内容网格增加窄容器适配——容器查询（`@container (max-width: 560px)`）或把看板 5 列降为横向滚动带/2 列堆叠；AnalysisReportDetailView 的 1280/860 断点改为容器查询；
  2. 壳级：与 R1-8（壳断点）联动，窄主区时默认收起 Context（1280 以下）；
  3. 基线：与 R2-1 裁决联动——若选 A 案（518px），本项是前置；若选 B 案，仍需让 474px 可用。
- 验收：1440 四栏下上述 8 页 mainOverflowX=false；1280 下收 Context 后 mainOverflowX=false。
- 裁决：页面适配本身不需要；与 R2-1 联动部分需要。

### R1-13 · RUNTIME-03/04 不可见项目呈现与异常文案【P2】

- RUNTIME-03：owner/成员对不可见项目，/projects 显示「还没有项目，创建你的第一个项目」（误导：非「无权限」）；项目深链显示「该数据源暂时不可用，请稍后重试」（误导为瞬态故障）。截图 member-projects-empty-1440x900.png、member-project-inaccessible-1440x900.png。
- 修复：区分「无项目」/「无权访问」两态（后端 403/404 语义映射）；不可访问页给出「无权访问此项目」+ 切换项目出口。
- RUNTIME-04：/admin/settings 对非管理员渲染原始异常「加载失败：HttpError: embedding config requires a system administrator」（截图 member-admin-settings-1440x900.png）。
- 修复：错误归一层映射 i18n 文案（复用 AuthError 模式）；原始 message 仅进控制台。
- 验收：member 打开两场景均见人话文案与出口；无英文异常类名直达 UI。
- 裁决：不需要。
- 附 P3（IA-12）：对不可访问项目侧栏仍渲染项目分组导航（?project_id 写入 currentProjectId 不校验可见性）。

### R1-11 · IC-20/21 IME 与 lang【P2，随 R1 顺带】

- IC-20：InlineEditor.vue:100、TextFeedbackControl.vue:59 补 `event.isComposing` 判断（对齐 CommandBar.vue:104-109 口径）。
- IC-21 = A11Y-06 同一修复。
- 裁决：不需要。

---

## 批次 R2 · 基线裁决与信息架构（估 2~3 人日 + 裁决周期）

### R2-1 · LAY-00 四栏宽度基线【已裁决：回归 188/518 正式基线】

- **裁决（R1）**：188/518/446/288 为唯一正式基线（DR-C5/DR-C8）；232/474/446/288 为实现偏差（LAY-00，P1/必须整改/R2 回归），"二选一"表述废止。
- 回归工件：tokens.css:88-90、index.css:38-53、layout.test.ts:12-13,53-56（测试断言随改）、WorkspaceShell.vue:24-25、stores/shell.ts:9-10、stores/reviewCenter.ts:80、index.css:31-32 注释（LAY-00B）、DS-04 死 token 随处置。
- 边界明示：518=主区基准，**非内容强制最大宽**（LAY-11/12 独立适配）；四栏适用范围=壳内常驻业务页，管理类两列布局为合规特例；窄屏 AI Chat/Context 转 Drawer/Overlay 策略评估=R2-E1。
- 验收：1440 grid 实测 188/518/446/288；188px 下中文导航不折行；折叠/展开回归通过；layout.test.ts 更新。

### R2-2 · IA-02 auxiliary 八页入口【已裁决 → 11 §R2-2 矩阵】

- 四方案（见 02 §IA-02）供裁决；建议 C（总控台卡片 + 关键页侧栏化）最小代价。
- 验收：/dashboard、/project/products、/project/cognition 等每页 ≥1 非命令面板入口。

### R2-3 · IA-03 权限过滤【必须整改：实现入 R1 门禁，矩阵终态 R2 → 11 §R2-5】

- 修复：meta.permission 声明 → 守卫消费 auth store permissions → 菜单过滤 → 403 → /auth/unauthorized。
- 验收：member 不可见管理组；直 URL 落 403 页。
- 裁决：需要产品负责人确认 member 可见菜单范围；需要后端确认权限面接口（auth store 已存 permissions）。

### R2-4 · IA-05 /notifications 占位【已裁决：移除侧栏入口 → 11 §R2-3】

- 三选一：planned 徽标 / 落地真页面 / 移除入口。裁决：需要产品负责人。

### R2-5 · IA-06 四域边界【部分已裁决 + 残留决策 D1~D3 → 11 §R2-4】

- 见 02 §IA-06。建议：认知域并入知识页作页签，/project/cognition 与 /project/product-cognition 保留 URL 重定向。
- 裁决：需要产品负责人。

### R2-6 · IA-10 URL 项目段【长期待裁决，短期随 R2-6 → 11 §R2-4】

- /project/:code/... 结构升级（大重构）；短期先补「项目切换时同步 replace query」防深链丢上下文。
- 裁决：需要产品负责人。

---

## 批次 R3 · 组件与设计系统收敛（估 4~6 人日）

| ID | 级别 | 项 | 修复方案 | 验收 |
|---|---|---|---|---|
| DS-01 | P2 | 48 处未定义变量 | 跑 scripts/check-prism-tokens.js 清零（多数为改名：--font-family-mono→--font-mono 等） | 门禁违规 0 |
| DS-03 | P2 | z-index token 化 | 定义 --z-panel/dropdown/sticky/overlay/modal/toast/tooltip/skip；28 处收编 | 裸 z-index 0 |
| DS-08 | P2 | 6 组重复组件收敛 | SearchPalette/NotificationItem/HumanApprovalIndicator/MenuItem/Command 归一至 ui 口径；删除残留 | grep 双实现 0 |
| DS-04 | P3 | 死 token 清理 | --ws-main-width 随 LAY-00 裁决处置；narrow 宽度定义或移除；330px 残留删除 | token 清单无死项 |
| DS-05 | P3 | FIGMA-SYNC.md 刷新 | 色值段随 V2 重写 | 文档与 token 一致 |
| DS-02/09 | P3 | 裸 px 收编；Label/Separator 处置 | 门禁白名单外清零；死组件删除或启用 | 同上 |
| LAY-05 | P2 | 设置域两套页框 | SettingsTeamAi/Members/Succession/产品 8 页迁至 SettingsAppFrame（或反向统一），保留双页框需写明约定 | 同域单页框 |
| LAY-10 | P2 | 断点体系 | 收敛 4 档 token 化断点（1600/1280/1100/900）+ 壳断点（R1-8） | 断点清单唯一 |
| LAY-03 | P2 | 页内多栏 token 化 | 抽 --col-aside-* 变量族，7 处消费 | 硬编码 0 |
| IC-08 | P2 | Toast 队列 | useToast 单例改队列（≤3 堆叠） | 批量操作不丢消息 |
| IC-18 | P2 | 静默 catch | 建立 logger 薄层；133 处分类：加诊断/注释豁免 | 静默处必有豁免注释 |
| IC-19/17 | P2/P3 | 筛选/选中持久化 | 高频三页（ProjectList/Requirements/TasksList）筛选进 URL query | 刷新保持筛选 |

---

## 批次 R4 · 打磨与增强（估 3~5 人日，可排发布后）

- IA-04 面包屑全局派生（PageFrame 默认推导）。
- IC-05 AI 时间线自动滚底；IC-06 分页决策落地；IC-09 Skeleton 推广；IC-11 聚焦首错推广；IC-22 全局 reduced-motion 兜底；A11Y-08/09/10 复核项；LAY-02/04/06/07/09 布局打磨；IA-07 visualizations 入口或删除；IA-09 /inbox 字面量。
- RUNTIME-02（新登记）：落地页控制台 2×401 噪音——定位首屏对 /v1/pm/* 的预取时序（token 就绪前发起），补 await 或静默重试。

---

## 1. 实施顺序 —— 【已被 12-remediation-plan-r1.md 取代】

裁决会已完成（R1 五项裁决落定，见 11 §二）。最终顺序、依赖、进入条件与发布门禁以 `12-remediation-plan-r1.md` 为准：R1（12 项产品 Gate + 前置 R1-0 审计环境镜像更新）→ R2（裁决落地）→ R3 → R4；**R1 完成不等于所有 P1 解除**（IA-02/LAY-00 属 R2）。估算总量约 12~19 人日。

## 2. 每项验收通用门禁

1. `pnpm check:i18n`、`check-prism-tokens.js`、release-guard 全绿；
2. tokens.test.ts / layout.test.ts 契约测试随改动同步更新；
3. 涉及截图证据的项，修复后在同一视口复截对比图；
4. 不引入 mock（遵守 AGENTS.md 规则 4）。
