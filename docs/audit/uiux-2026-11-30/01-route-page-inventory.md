# UIUX-01 · 01 路由与页面完整清单

> 审计对象：`luqizheng/ai-pm` master（工作树 HEAD `7fc02cc7`，前端与 master HEAD 无未提交差异；8092 运行镜像内容与 HEAD 经 `git diff 0764df37..master -- ai-frontend` 核验为空）。
> 路由单源：`ai-frontend/src/router/navigation.ts`（菜单树）→ `router/index.ts` `buildRoutes()`（L85-767）+ 手工段。路由**全部平铺、无 children 嵌套**（index.ts L44-46 注释明示）；L3 层页签由页内组件承载（TasksFrame/ExecutionFrame/DesignFrame/CollaborationFrame/AiTeamFrame/TeamDomainTabs/ProductTabs）。
> `meta` 仅有 `title`（i18n key）与 `layout`（auth/bare/design）两种；**无 permission/hidden/requiresAuth meta**。

## 1. 全局导航派生路由

| route | page | domain | component (src/ 下) | entry | parent | layout | status | permission | orphan |
|---|---|---|---|---|---|---|---|---|---|
| /personal | 个人工作台 | global | views/personal/PersonalHomeView.vue | 侧栏「个人工作台」；登录后实际落地页 | global | shell | 已实现 | 登录 | 否 |
| /notifications | 通知中心 | global | views/placeholder/PlaceholderView.vue | 侧栏「通知」 | global | shell | **占位页** | 登录 | 否（有入口无实现） |
| /projects | 项目列表 | global | views/project/list/ProjectListView.vue | 侧栏「项目」；TopBar 新建项目回流 | global | shell | 已实现 | 登录 | 否 |
| /project/command-center | 项目总控台 | project | views/project/command-center/CommandCenterView.vue | 侧栏（projectScoped）；ProjectSwitcher 进入 | projectOverview | shell | 已实现 | 登录（无权限过滤） | 否 |
| /project/settings/repositories | 项目仓库 | project settings | views/project/settings/SettingsProjectRepositoriesView.vue | 侧栏「仓库」(manualRoute)；⌘K | environment | shell | 已实现 | 登录 | 否 |
| /project/discovery | 项目发现 | project | views/project/discovery/DiscoveryView.vue | 侧栏 | development | shell | 已实现 | 登录 | 否 |
| /project/requirements | 需求 | project | views/project/requirements/RequirementsView.vue | 侧栏 | development | shell | 已实现 | 登录 | 否 |
| /project/execution | 执行 | project | views/project/execution/ExecutionCenterView.vue | 侧栏 | development | shell | 已实现 | 登录 | 否 |
| /project/collaboration | 人机协作 | project | views/project/collaboration/CollaborationOverviewView.vue | 侧栏 | development | shell | 已实现 | 登录 | 否 |
| /project/knowledge | 知识（KB+PC+报告三合一 ?tab=） | knowledge | views/project/knowledge/KnowledgeView.vue | 侧栏 | knowledge | shell | 已实现 | 登录 | 否 |
| /project/review-center | 评审中心 | knowledge | views/project/review-center/ReviewCenterPage.vue | 侧栏 + 动态徽标（SideNav.vue L125-131） | knowledge | shell | 已实现 | 登录 | 否 |
| /settings/team | → redirect /settings/team/general | admin | — | 侧栏「团队设置」 | administration | shell | redirect | 登录 | — |
| /settings/team/general | 团队通用设置 | admin | views/settings/team/SettingsTeamGeneralView.vue | 侧栏子项 | administration | shell | 已实现 | 登录（Owner 控件页面内门控） | 否 |
| /settings/team/members | 团队成员 | admin | views/settings/team/SettingsTeamMembersView.vue | 侧栏子项 | administration | shell | 已实现 | 登录（无路由权限过滤，助手隐藏清单在列） | 否 |
| /settings/team/products | 产品列表 | admin | views/settings/team/products/ProductsListView.vue | 侧栏子项 | administration | shell | 已实现 | 登录 | 否 |
| /settings/team/ai-providers | AI 供应商 | admin | views/settings/SettingsTeamAiView.vue | 侧栏子项 | administration | shell | 已实现 | 登录（助手隐藏清单在列） | 否 |
| /settings/team/credentials | Git 凭据 | admin | views/placeholder/PlaceholderView.vue | 侧栏子项（planned 徽标） | administration | shell | **PLANNED 占位** | 登录 | 否（诚实占位） |
| /admin/settings | 管理设置 | admin | views/admin/AdminSettingsView.vue | 侧栏管理组（默认折叠，legacyPending 徽标） | administration | shell | 部分实现（NAV-0103） | 登录（无权限门） | 否 |
| /admin/announcements | 公告管理 | admin | views/admin/AdminAnnouncementsView.vue | 侧栏管理组 | administration | shell | 已实现（缺陷见 04） | 登录（无权限门） | 否 |
| /dashboard | 团队看板 | auxiliary | views/dashboard/TeamDashboardView.vue | **仅 ⌘K**（auxiliaryNavItems） | auxiliary | shell | 已实现 | 登录 | 弱入口（侧栏不可见） |
| /project/design | 设计分析 | auxiliary | views/project/design/analysis/DesignAnalysisView.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/tasks | 任务总览 | auxiliary | views/project/tasks/overview/TasksOverviewView.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/dashboard | 执行看板 | auxiliary | views/project/dashboard/ExecutionDashboardView.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/products | 项目产品 | auxiliary | views/project/products/ProductsView.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/analysis | 分析 | auxiliary | views/project/analysis/AnalysisHomeView.vue | 仅 ⌘K；仓库页跳转（SettingsProjectRepositoriesView L357-358） | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/product-cognition | 产品认知 | auxiliary | views/project/product-cognition/ProductCognitionView.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |
| /project/cognition | 项目认知 | auxiliary | views/project/cognition/CognitionPage.vue | 仅 ⌘K | auxiliary | shell | 已实现 | 登录 | 弱入口 |

## 2. 认证路由（meta.layout="auth"）

| route | name | component | status | 备注 |
|---|---|---|---|---|
| /auth/login | auth-login | views/auth/LoginView.vue | 已实现 | 已登录访问→/dashboard（守卫 L845-849） |
| /auth/setup | auth-setup | views/auth/SetupView.vue | 已实现 | 空库首账号强制注册（L32-38） |
| /auth/forgot-password | auth-forgot-password | views/auth/ForgotPasswordView.vue | 已实现 | |
| /auth/reset-password | auth-reset-password | views/auth/ResetPasswordView.vue | 已实现 | |
| /auth/invitation | auth-invitation | views/auth/InvitationView.vue | 已实现 | |
| /auth/signing-in | auth-signing-in | views/auth/AuthLoadingView.vue | 已实现 | 登录仲裁/落地分发；无团队→push /onboarding |
| /auth/session-expired | auth-session-expired | views/auth/SessionExpiredView.vue | 已实现 | |
| /auth/unauthorized | auth-unauthorized | views/auth/UnauthorizedView.vue | 已实现 | **无任何路由守卫自动送达此页**（见 02） |
| /auth/patterns | auth-patterns | views/auth/AuthPatternsView.vue | 参照页 | layout="bare"，整屏设计参照（有意无入口） |

## 3. 手工业务路由（buildRoutes 手工段）

### 3.1 动作/深链页

| route | page | component | entry | status | orphan |
|---|---|---|---|---|---|
| /project/baseline | 基线 | views/project/baseline/BaselinePage.vue | 总控台 Baseline 卡 | 已实现 | 否 |
| /project/create | 新建项目 | views/project/create/ProjectCreateView.vue | TopBar 新建按钮 | 已实现 | 否 |
| /project/assistant | AI 会话页 | views/project/assistant/AssistantView.vue | CommandBar 独立模式提交（CommandBar.vue L99-101）+ 深链 | 已实现 | 弱入口（顶栏「助手」仅 toggle 面板不导航，TopBar.vue L291-297） |

### 3.2 S05 执行子页（index.ts L143-179）

| route | component | entry |
|---|---|---|
| /project/execution/runs/:runId | views/project/execution/RunDetailView.vue | 执行中心列表 |
| /project/execution/collaboration/:taskId | views/project/execution/CollaborationView.vue | 执行中心 |
| /project/execution/intervention | views/project/execution/HumanInterventionView.vue | 执行页签 |
| /project/execution/authorization | views/project/execution/ExecutionAuthorizationView.vue | 执行页签 |
| /project/execution/review | views/project/execution/DeliveryReviewView.vue | 执行页签 |
| /project/execution/history | views/project/execution/ExecutionHistoryView.vue | 执行页签 |

### 3.3 S03 设计子页（L186-217）

| route | component | entry |
|---|---|---|
| /project/design/technical-designs | views/project/design/designs/TechnicalDesignsView.vue | 设计页签 |
| /project/design/technical-designs/:designId | views/project/design/designs/TechnicalDesignDetailView.vue | 列表进入；面包屑回列表 |
| /project/design/adrs | views/project/design/adrs/AdrView.vue | 设计页签 |
| /project/design/adrs/:adrId | views/project/design/adrs/AdrDetailView.vue | 列表进入 |
| /project/design/readiness | views/project/design/readiness/ImplementationReadinessView.vue | 设计页签 |

### 3.4 S04 任务子页（L225-312）

| route | component | entry |
|---|---|---|
| /project/tasks/planning | → redirect planning/graph | — |
| /project/tasks/list | views/project/tasks/list/TasksListView.vue | 任务页签 |
| /project/tasks/relationships | views/project/tasks/relationships/RelationshipsFocusView.vue | 任务页签 |
| /project/tasks/breakdown | views/project/tasks/breakdown/TaskBreakdownView.vue | 任务页签 |
| /project/tasks/planning/graph | views/project/tasks/planning/DependencyGraphView.vue | 页签 |
| /project/tasks/planning/timeline | views/project/tasks/planning/TimelineView.vue | 页签 |
| /project/tasks/readiness | views/project/tasks/readiness/ExecutionReadinessView.vue | 页签 |
| /project/tasks/backlog | views/project/tasks/backlog/TasksBacklogView.vue | 页签 |
| /project/tasks/:taskId | views/project/tasks/detail/TaskDetailView.vue | 列表/看板/feeds |
| /project/tasks/:taskId/dependencies | views/project/tasks/detail/dependencies/TaskDependenciesView.vue | 详情页签 |
| /project/tasks/:taskId/history | views/project/tasks/detail/history/TaskRevisionHistoryView.vue | 详情页签 |
| /project/tasks/:taskId/runs | views/project/tasks/detail/runs/TaskRunsView.vue | 详情页签 |

### 3.5 PA-06 协作子页（L318-365，CollaborationFrame 页签）

/project/collaboration/{execution,decisions,knowledge,plan,delivery,recovery,authorization,commits} → Collaboration{Execution,DecisionCenter,KnowledgeReview,Planning,Delivery,Recovery,Authorization,ExternalCommits}View.vue。commits=P0 外部 Commit 闭环。均有页签入口。

### 3.6 详情/深链页

| route | component | entry | 备注 |
|---|---|---|---|
| /project/products/:productId | views/project/products/ProductDetailView.vue | 产品列表 | |
| /project/analysis/reports/:reportId | views/project/analysis/AnalysisReportDetailView.vue | 分析列表 | |
| /project/knowledge/objects/:domain/:objectId | views/project/knowledge/KnowledgeObjectTraceabilityView.vue | KB 溯源链 | domain∈kb\|pc\|projc |
| /feeds/work-items/:itemId | views/feeds/WorkItemDetailView.vue | **回链 /feeds 为死链**（路由未注册） | IA 断裂 |
| /feeds/activities/:activityId | views/feeds/ActivityDetailView.vue | 同上 | IA 断裂 |
| /settings/team/members/owner-succession | views/settings/team/TeamOwnerSuccessionView.vue | 成员页 | |
| /project/requirements/review | views/project/requirement-review/RequirementReviewView.vue | 需求页 | |
| /project/requirements/baselines | views/project/requirement-baseline/RequirementBaselineView.vue | 需求页 | |
| /project/requirements/:requirementId/history | views/project/requirement-history/RequirementHistoryView.vue | 详情 | |
| /project/requirements/:requirementId/impact | views/project/requirement-impact/RequirementImpactView.vue | 详情 | |
| /project/requirements/:requirementId | views/project/requirement-detail/RequirementDetailView.vue | 需求列表 | 静态 import |
| /project/visualizations | views/project/visualizations/VisualizationsView.vue | **零入口**（仅深层 URL；ContextPanel 内嵌 VizGraphTab 不导航，ContextPanel.vue:508） | **孤立页** |

### 3.7 项目设置域（L399-471）

| route | component | entry |
|---|---|---|
| /project/settings | → redirect general | 总控台页头「项目设置」 |
| /project/settings/general | SettingsProjectGeneralView.vue | 设置侧栏 |
| /project/settings/members | SettingsProjectMembersView.vue | 设置侧栏 |
| /project/settings/ssh-keys | SettingsProjectSshKeysView.vue | 设置侧栏 |
| /project/settings/runners | SettingsProjectRunnersView.vue | 侧栏 devenv 子项 Runners |
| /project/settings/runners/:deviceId | SettingsProjectRunnerDetailView.vue | Runner 列表 |
| /project/settings/ai | → redirect ai/roles | 设置侧栏 |
| /project/settings/ai/{roles,overview,model-policies,monitor,execution-policies} | SettingsProjectAi*View.vue | AiTeamFrame 页签 |

### 3.8 开发环境域（L479-495）

| route | component | status |
|---|---|---|
| /project/settings/devenv | → redirect devices | — |
| /project/settings/devenv/devices | views/project/devenv/BootstrapView.vue | 已实现 |
| /project/settings/devenv/executors | PlaceholderView | PLANNED 占位 |

### 3.9 团队产品域（L564-609）

/settings/team/products/{create,:productId,:productId/members,:productId/members/add,:productId/lifecycle,:projectId/projects,:projectId/projects/:linkId} → ProductCreateView/ProductOverviewView/ProductMembersView/ProductMemberAddView/ProductLifecycleView/ProductProjectsView/ProductAssociationDetailView.vue。注意 `:productId/projects/:linkId` 注册于 `:productId/projects` **之前**（L596-608，依赖 vue-router specificity）。

### 3.10 个人设置域（L677-708）

/settings → redirect personal；/settings/personal、/settings/personal/profile、/settings/personal/security、/settings/personal/preferences、/settings/personal/notifications → SettingsLandingView/SettingsProfileView/SettingsSecurityView/SettingsPreferencesView/SettingsNotificationsView.vue（全静态 import）。

### 3.11 Onboarding / 邀请（L724-752）

| route | component | 备注 |
|---|---|---|
| /onboarding | OnboardingWelcomeView.vue | layout="bare" 但**不在 PUBLIC_LAYOUTS**（登录守卫仍强制） |
| /onboarding/create | OnboardingCreateTeamView.vue | |
| /onboarding/invite | OnboardingInviteMembersView.vue | |
| /onboarding/link | OnboardingInvitationLinkView.vue | |
| /invitation/accept | views/team/TeamInvitationAcceptView.vue | layout="auth"，外部邮件直达 |

### 3.12 兼容重定向（L498-534、L612-615）

/project/repository(+/overview,/branches)→/project/settings/repositories；/project/environments(+:deviceId)→/project/settings/runners；/project/devenv→函数重定向保留 query；/admin/members→/settings/team/members；/inbox→/notifications（PersonalHomeView.vue L389 仍在 push /inbox，功能正常但属遗留字面量）；/:pathMatch(.*)*→PlaceholderView（name=not-found）。

### 3.13 设计目录路由（router/design.ts，DEV only）

48 条 /design/** 路由，meta.layout="design"，发布构建被 release-guard 静态剔除（designRoutesReady，index.ts L802-816）。不计入发布审计范围。

## 4. 导航体系结构（navigation.ts）

| 导出 | 位置 | 内容 |
|---|---|---|
| mainNavGroups | L367-374 | 6 组：global → projectOverview(projectScoped) → development(projectScoped) → knowledge(projectScoped) → environment(projectScoped) → administration(defaultCollapsed) |
| auxiliaryNavItems | L381-462 | 8 条：/dashboard、/project/design、/project/tasks、/project/dashboard、/project/products、/project/analysis、/project/product-cognition、/project/cognition —— **不进侧栏，仅 ⌘K 命令面板可达**（WorkspaceShell.vue L161-199） |
| flatNavItems | L465-468 | 两组扁平（⌘K/设计套件用） |
| ASSISTANT_HIDDEN_RULES | L499-511 | /admin/settings、/admin/announcements、/project/settings(前缀)、/settings/team/members、/settings/team/ai-providers；明示禁止裸 /settings/team 前缀 |
| isAssistantHiddenPath | L527-529 | = isManagementPath（「UX 可见性判定，不是权限控制」L515-516） |

侧栏唯一过滤：projectScoped 组按 `shell.currentProjectId`（SideNav.vue L100-102）；**菜单不按权限过滤**（详见 02 §权限）。

## 5. 面包屑实现

- 组件：`components/ui/breadcrumb/Breadcrumb.vue`（items:{label,to?}[]；末项 aria-current="page"；分隔 chevron-right）。
- 挂载点：① shell `PageHeader.vue`（PageFrame 透传）；② 设置域 `SettingsAppFrame.vue` L34-39（breadcrumb 必填 prop）。
- 数据来源：**全部页面手工传 i18n 数组**；项目设置域有动态派生 `useProjectSettingsFrame().breadcrumb(label)`（project/settings/shared.ts L60-76+）。
- 无全局面包屑派生器，route.meta 不参与；首层标签各页不一致（有的 `[Projects→/projects]`，有的 `[taskManagement]` 无链接，有的 `[s05.execution.module]` 无链接）——不一致性详见 03。
- 无面包屑页面：NotificationsView、PersonalHomeView、CommandCenterView（自绘 CommandCenterHeader）、PlaceholderView。

## 6. 守卫与权限现状

- 唯一路由守卫 `router.beforeEach`（index.ts L842-867）：**只查 token 存在性**；PUBLIC_LAYOUTS={auth,bare,design} 放行；已登录访问 /auth/login→/dashboard；未登录→/auth/login?redirect=fullPath。
- 会话失效：session-guard.ts（401 且刷新不可用→清会话跳登录）。
- **无路由级 permission guard**；auth store 保存 roles/permissions（stores/auth.ts L101-103）但**全仓无消费**（死数据）。
- 唯一角色门控在页面内部：`teamStore.teamRole==="owner"`（team 成员/通用设置/继任页禁用控件）；403 页 /auth/unauthorized 存在但无守卫送达。

## 7. 孤立/弱入口路由汇总（重点）

| 等级 | 路由 | 问题 |
|---|---|---|
| **P0** | /feeds | **路由未注册**；FeedsView.vue 完整实现却成孤儿组件；两个 feeds 详情页面包屑/返回按钮 push /feeds → **404**（WorkItemDetailView.vue:81、ActivityDetailView.vue:65,76） |
| **P1** | /project/visualizations | 零入口、无面包屑、无返回路径，只能深层 URL 直达 |
| P1 | auxiliaryNavItems 全部 8 条 | 侧栏不可见，仅 ⌘K 可达；/project/products、/project/product-cognition、/project/cognition、/project/dashboard 四个业务页面无任何常驻入口 |
| P2 | /project/assistant | 唯一导航路径是 AI 指令栏提交；顶栏「助手」按钮只 toggle 不导航 |
| P2 | /auth/unauthorized | 无守卫送达（后端 403 后前端行为未定义） |
| by-design | /auth/patterns、/design/** | 设计参照页，有意无入口 |

## 8. 孤儿组件（views 下零非测试引用）

1. `views/feeds/FeedsView.vue` —— 完整实现（PA-05 UI 01/02/03，接真 API），路由未注册。
2. `views/project/requirements/components/AiAssistBar.vue` —— 无引用。
3. `views/project/requirements/components/ConflictSheet.vue` —— 无引用。
