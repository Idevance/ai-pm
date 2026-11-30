# UIUX-01 · 02 信息架构审计

> 审计依据：成熟企业级 SaaS 信息架构规范（导航可见性、入口完备性、面包屑完整性、上下文清晰度、权限映射）+ 本仓 DR 裁决。代码证据以 `文件:行号` 标注；浏览器实测标注 ⌨️（环境：full-dev 真实后端 127.0.0.1:8092，账号 uixaudit/PM-AI 团队）。

> **R1 修订（2026-11-30）**：问题唯一口径 = `10-issue-register-r1.md`；本文数值/分级为原始登记，冲突以主表为准；裁决见 `11-independent-review-r1.md`。

## 1. 结论速览

信息架构骨架（六组侧栏 + 项目域分组 + 页签帧 + ⌘K）方向正确，项目上下文切换有守卫（ProjectSwitchGuardDialog，DR-C6 合规）。但存在 **1 个 P0 断裂（/feeds 未注册）**、**一类系统性弱入口（8 个 auxiliary 页面仅命令面板可达）**、**权限层完全缺位（菜单/路由零过滤）**、**面包屑无全局派生且各页口径漂移** 四类结构性问题。

## 2. 问题登记

### IA-01 · /feeds 路由未注册，信息流域整体断裂【P0】【必须整改】

- 页面：/feeds/work-items/:id、/feeds/activities/:id（详情页已注册）
- 当前行为：两个详情页的「返回」与面包屑首页均指向 `/feeds`（WorkItemDetailView.vue:81、ActivityDetailView.vue:65,76），该路由**未在路由表注册** → 落 404 兜底。
- 代码证据：`router/index.ts` 全文无 /feeds 注册；`views/feeds/FeedsView.vue` 完整实现（PA-05 UI 01/02/03，接真 API `fetchMyFeed` 等）但全仓零非测试引用（孤儿组件）。
- 违反规范：入口完备性（每个已注册页面必须可回退）；「已实现功能必须有可达入口」。
- 建议：注册 `/feeds` → FeedsView；补侧栏入口（global 组「信息流」）或在 /personal 活动卡挂显式入口。
- 验收：从任意 feeds 详情页可一键返回列表；FeedsView 可从至少一个常驻入口到达。
- 裁决：不需要（纯缺陷修复）。

### IA-02 · auxiliaryNavItems 隐藏核心业务页面【P1】【已裁决：模块层级+父级入口优先 → 11 §R2-2】

- 页面：/dashboard（团队看板）、/project/tasks（任务总览）、/project/design（设计分析）、/project/dashboard（执行看板）、/project/products（项目产品）、/project/analysis（分析）、/project/product-cognition（产品认知）、/project/cognition（项目认知）
- 当前行为：8 条 auxiliaryNavItems（navigation.ts L381-462）**不进侧栏**，唯一入口是 ⌘K 命令面板（WorkspaceShell.vue L161-199）。⌘K 是隐藏快捷键，新用户无发现路径（顶栏搜索按钮可打开，但用户需先理解「搜索=导航」）。
- 代码证据：SideNav 仅渲染 mainNavGroups（SideNav.vue L98-102）。
- 违反规范：核心功能必须有一级或二级可见入口；「命令面板是快捷方式而非唯一入口」（成熟 SaaS 惯例，如 Linear/Notion 的 ⌘K 均为补充而非替代）。
- 影响范围：认知域（product-cognition/cognition）、产品域、分析域在侧栏完全不可见——**业务边界无法被用户发现**（KB、PC、Project Cognition、Analysis 四域边界问题直接源于此，见 §5）。
- 建议：产品负责人裁决四个方案之一：A) 提升为侧栏条目；B) 并入项目总控台卡片（已有 baseline 先例）；C) 保持 ⌘K-only 并在总控台/列表页挂显式入口；D) 维持现状并接受可发现性损失。
- 验收：每个业务页面至少一个非命令面板入口。

### IA-03 · 权限层完全缺位：菜单与路由零过滤【P1】【必须整改（需安全侧配合）】

- 当前行为：
  1. 路由守卫只查 token 存在性（router/index.ts L842-867），无角色/权限 meta；
  2. auth store 登录快照保存 roles/permissions（stores/auth.ts L101-103）但**全仓无消费**（死数据）；
  3. 管理组（/admin/settings、/admin/announcements、团队设置）对全部登录用户可见，普通 member 也会看到管理入口，点进去靠后端 403 报错；
  4. /auth/unauthorized 页面存在但**无任何守卫送达**（grep 无 redirect 逻辑）。
- 违反规范：「菜单正确反映实际权限」（任务书 §A）；企业 SaaS 惯例 = 无权限条目隐藏或禁用 + 403 统一落地页。
- 注：navigation.ts L515-516 自我声明「isAssistantHiddenPath 是 UX 可见性判定，不是权限控制」——即当前**没有任何**权限控制存在。
- 建议：meta.permission 声明 + 守卫消费 auth store permissions + 菜单过滤 + 403 统一跳 /auth/unauthorized。与后端权限交集模型（DR-C2）对齐。
- 验收：member 账号不显示管理组；直接输入 /admin/* URL 落 403 页。
- 裁决：需要产品负责人确认「member 可见的菜单范围」。

### IA-04 · 面包屑无全局派生，同层口径漂移【P2】【建议优化】

- 当前行为：面包屑全部由页面手工传 i18n 数组（约 60+ 文件）；同属任务域：RequirementsView 传 `[Projects→/projects]`，TasksOverviewView 传 `[taskManagement]`（无链接），ExecutionCenterView 传 `[s05.execution.module]`（无链接）——同层级有时可点回、有时不可点。
- 证据：01 文档 §5；project/settings/shared.ts 是唯一动态派生（Projects→当前项目名→当前节）。
- 违反规范：面包屑反映 IA 层级且非末项可点（ Nielsen/企业规范）。
- 建议：在 PageFrame 提供默认面包屑推导（shell 上下文：工作台/项目名/页名），页面仅补差异化层级。
- 验收：所有 shell 内页面面包屑非末项可点击，且同层标签一致。

### IA-05 · /notifications 侧栏入口指向占位页【P2】【已裁决：移除侧栏入口 → 11 §R2-3】

- 当前行为：侧栏 global 组「通知」→ /notifications → PlaceholderView；真正的通知面是 TopBar 铃铛下拉（NotificationDropdown）。两个「通知」并存且语义不同。
- 代码证据：navigation.ts L128-132；PlaceholderView.vue L20-23。
- 违反规范：一级导航不应指向占位页（诚实占位应有 planned 徽标——/notifications 项**无** planned 标记，对比 /settings/team/credentials 有 planned 徽标）。
- 建议：a) 给侧栏项加 planned 徽标；或 b) /notifications 直接渲染 NotificationCenter 全页（复用下拉数据源）；或 c) 移除侧栏项。
- 裁决：需要产品负责人选型。

### IA-06 · KB / PC / Project Cognition / Analysis 四域边界混乱【P1→P2】【部分裁决+残留 D1~D3 → 11 §R2-4】

- 当前行为：
  - /project/knowledge 一页三域：`?tab=kb|pc|reports`（KnowledgeView L257-274），侧栏仅一个「知识」入口；
  - /project/product-cognition（产品认知）与 /project/cognition（项目认知）两页分立且都只在 ⌘K；
  - /project/analysis 独立入口（⌘K + 仓库页跳转），产出报告落在 /project/analysis/reports/:id，但报告**又**在 knowledge 页 reports tab 出现；
  - /project/cognition 与 /project/knowledge?tab=pc 数据同源（pc.cognition_object）但入口、呈现、URL 各一套。
- 违反规范：同一业务对象群应有稳定唯一的信息架构归属；「产品认知 vs 项目认知 vs 知识」三概念对用户不可区分。
- 建议：产品负责人裁决域归属（例如：知识=文档与报告的正式库；认知=从仓库/活动派生的对象视图，可作为知识域子页签而非独立顶级页）。
- 验收：每个认知/知识页面有唯一明确入口与一致 URL 结构。

### IA-07 · /project/visualizations 孤立页【P2】【建议优化】

- 当前行为：路由注册（L659-664）但零入口、无面包屑、无返回；ContextPanel Graph 页签是**内嵌组件**不导航（ContextPanel.vue:508）。注释声称入口=右栏页签，与实现不符。
- 建议：补页头面包屑+返回总控台；或删除路由（若内嵌形态即产品形态）。
- 裁决：需要产品负责人确认该页面是否保留独立路由。

### IA-08 · 双页签导航与侧栏重复【P3】【建议优化】

- 当前行为：TeamDomainTabs（Overview=/dashboard、Members=/settings/team/members）与 ProductTabs 在页面顶部重复实现侧栏已有目标；页签条与侧栏高亮可同时指向不同位置（如侧栏高亮「团队设置>成员」，页签高亮「团队看板」）。
- 建议：保留页签（上下文内切换合理），但需与侧栏 active 状态一致性测试；或将团队域收敛为单一模块。
- 裁决：不需要，按现有布局修复一致性即可。

### IA-09 · 遗留路径字面量 /inbox【P3】【建议优化】

- PersonalHomeView.vue L389 仍 push "/inbox"（依赖 L612-615 重定向）。功能正常但字面量易在重构中漏改。
- 建议：改为目标常量或直跳 /notifications。

### IA-12 · 不可访问项目仍渲染项目导航分组 ⌨️【P3】【建议优化】

- 实测（uixmember，团队 member 无项目成员）：带 ?project_id 深链访问不可访问项目时，侧栏渲染出该项目全部业务分组（项目总览/开发/知识/环境），而所有页面内容为错误态。
- 建议：currentProjectId 写入前校验可见性（配合 RUNTIME-03 一并修复）。

### IA-10 · 项目上下文标识（实测）⌨️【P2】【建议优化】

- 实测：ProjectSwitcher/TeamSwitcher 在顶栏可见（正）；但业务页面 URL 无项目段（/project/requirements?project_id=…），query 丢失即回落默认项目，深链分享脆弱；面包屑中项目层只有项目设置域有（useProjectSettingsFrame），其他项目页无项目层。
- 违反规范：深链应编码完整上下文（成熟 SaaS 惯例 /project/:code/requirements）。
- 建议：评估路由结构升级为 /project/:projectId/... （需较大重构，可与后端协调排期）。
- 裁决：需要产品负责人确认（涉及 URL 契约变更）。

## 3. 实测记录（真实后端浏览器）⌨️

| 项 | 结果 |
|---|---|
| 登录落地页 | 实际 = **/personal**（设计文档 Q-08 声称 /dashboard）；TeamDashboard 仅 ⌘K 可达 → 新用户第一屏不知道团队看板存在 |
| ⌘K 打开 | 正常，8 auxiliary 条目可见 |
| /feeds 直达 | 404 兜底页（PlaceholderView 渲染 route.meta.title） |
| /notifications 直达 | 占位文案页 |
| /no-such-page-404 | 兜底页正常 |
| /auth/unauthorized 直达 | 页面正常渲染（但正常流程永远不会到达） |
| member 视角侧栏 | **管理组对 member 完全可见**（IA-03 实锤，截图 member-admin-settings-1440x900.png）；/admin/settings 渲染原始异常文案（RUNTIME-04） |
| member 项目深链 | 全部页面错误态但侧栏项目分组照常渲染（IA-12）；「总控台加载失败/该数据源暂时不可用，请稍后重试」误导为瞬态故障（RUNTIME-03） |

## 4. 建议导航树（目标态）

```text
侧栏
├─ 工作台
│  ├─ 个人工作台        /personal
│  ├─ 团队看板          /dashboard          ← 由 ⌘K 提升为一级（IA-02）
│  └─ 信息流            /feeds              ← 新增（IA-01）
├─ 项目（projectScoped）
│  ├─ 总控台            /project/command-center
│  ├─ 需求              /project/requirements
│  ├─ 设计              /project/design          ← 视 IA-02 裁决
│  ├─ 任务              /project/tasks
│  ├─ 执行              /project/execution
│  ├─ 人机协作          /project/collaboration
│  ├─ 知识              /project/knowledge（KB/PC/报告三页签 + 认知并入，IA-06）
│  ├─ 分析              /project/analysis        ← 视 IA-02 裁决
│  ├─ 评审中心          /project/review-center
│  ├─ 产品              /project/products        ← 视 IA-02 裁决
│  ├─ 仓库              /project/settings/repositories
│  └─ 开发环境          /project/settings/devenv
├─ 通知（planned 徽标或落地真页面，IA-05）
└─ 管理（按权限过滤，IA-03）
   ├─ 团队设置（general/members/products/ai-providers/credentials）
   └─ 平台管理（admin/settings、admin/announcements）
```

原则：不合并合理业务差异；此树为「入口补全」而非布局重设计。

## 5. KB/PC/Project Cognition/Analysis 业务边界核验结论

| 域 | 侧栏体现 | 页面 | 边界问题 |
|---|---|---|---|
| KB（知识库） | 「知识」tab=kb | /project/knowledge | 与 PC 报告域共用一页，可接受但 URL 应含 tab 深链（已支持 ?tab=） |
| PC（产品认知） | **无** | /project/knowledge?tab=pc + /project/product-cognition | 同数据两入口两呈现 |
| Project Cognition | **无** | /project/cognition | 独立页但 ⌘K-only |
| Analysis | **无**（仅仓库页跳转） | /project/analysis(+/reports/:id) | 报告详情在分析域与知识域双归属 |

结论：四域在 IA 上不可发现、不可区分（对应任务书 §A 重点核查项，判定：**未正确体现业务边界**）。

## 6. 菜单是否正确反映实际权限

判定：**否**。无权限过滤（IA-03）。管理组、团队设置、AI 供应商对 member 全可见。
