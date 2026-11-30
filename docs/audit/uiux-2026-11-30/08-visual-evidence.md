# UIUX-01 · 08 视觉证据与截图索引

> 生成时间：2026-11-30 08:28
> 环境：full-dev 真实后端栈（前端 127.0.0.1:8092，mock 关闭）。**R1-FIX1 更正：该镜像构建于 2026-11-24（≠ master HEAD 构建，早于 rebrand 5 提交）**——原「= master HEAD 发布构建」表述有误，见 11 §证据纠正。
> 账号：uixaudit（tenant_admin/团队 Owner，审计专用附加账号）与 uixmember（member 视角）。
> 视口：1920×1080 / 1440×900 / 1280×800 / 1024×768 + 缩放 125%/150% 仿真。
> 诊断数据：evidence.json（**74 页 131 组合**：13 页×4 + 9 页×3 + 52 页×1 视口）、zoom-evidence.json、a11y.json（探针）。

## 使用说明

- 文件名格式：`<页面>-<视口>.png`；`zoomNN-<页面>-1440x900.png` = 缩放仿真。
- 本审计为代码+实测双通道；截图是给人工评审的视觉证据，布局/溢出结论以 evidence.json 数值为准。
- 部分页面在真实环境中为空态（产品/分析报告等无种子数据），如实记录，未注入虚构数据。

## 一、关键证据（按问题索引）

![auth-login-default](screenshots/auth-login-default-1440x900.png)  
*登录页默认态（品牌标题「AI R&D Workspace」可见——RUNTIME-01 证据）*

![auth-login-error](screenshots/auth-login-error-1440x900.png)  
*登录错误态：面板顶部 Alert「无法登录…请检查后重试」*

![landing-after-login](screenshots/landing-after-login-1440x900.png)  
*登录后落地页 /personal（非文档声称的 /dashboard）*

![member-projects-empty](screenshots/member-projects-empty-1440x900.png)  
*member 视角 /projects：有团队无项目成员时显示「还没有项目」空态（RUNTIME-03 证据）*

![member-project-inaccessible](screenshots/member-project-inaccessible-1440x900.png)  
*member 视角项目深链：「总控台加载失败/该数据源暂时不可用，请稍后重试」（RUNTIME-03）*

![member-admin-settings](screenshots/member-admin-settings-1440x900.png)  
*member 视角 /admin/settings：原始异常文案直达用户（RUNTIME-04/IA-03）*

![member-team-members](screenshots/member-team-members-1440x900.png)  
*member 视角团队设置：页面可达，Owner 控件状态待核*

## 二、全页面截图（按视口）

| 截图 | 页面/状态 | 说明 |
|---|---|---|
| ![i](screenshots/admin-announcements-1440x900.png) | admin-announcements @ 1440x900 | 公告管理 |
| ![i](screenshots/admin-settings-1440x900.png) | admin-settings @ 1440x900 | 平台管理·系统设置 |
| ![i](screenshots/analysis-1024x768.png) | analysis @ 1024x768 | 分析首页（860px 表单卡） |
| ![i](screenshots/analysis-1280x800.png) | analysis @ 1280x800 | 分析首页（860px 表单卡） |
| ![i](screenshots/analysis-1440x900.png) | analysis @ 1440x900 | 分析首页（860px 表单卡） |
| ![i](screenshots/analysis-1920x1080.png) | analysis @ 1920x1080 | 分析首页（860px 表单卡） |
| ![i](screenshots/assistant-page-1440x900.png) | assistant-page @ 1440x900 | AI 会话页（三列特例 232/920/288） |
| ![i](screenshots/auth-login-default-1440x900.png) | auth-login-default @ 1440x900 | 登录页默认态（品牌标题「AI R&D Workspace」可见——RUNTIME-01 证据） |
| ![i](screenshots/auth-login-error-1440x900.png) | auth-login-error @ 1440x900 | 登录错误态：面板顶部 Alert「无法登录…请检查后重试」 |
| ![i](screenshots/baseline-1440x900.png) | baseline @ 1440x900 | 基线页 |
| ![i](screenshots/cognition-1440x900.png) | cognition @ 1440x900 | 项目认知（⌘K-only，IA-02） |
| ![i](screenshots/collaboration-authorization-1440x900.png) | collaboration-authorization @ 1440x900 | 协作·授权 |
| ![i](screenshots/collaboration-commits-1440x900.png) | collaboration-commits @ 1440x900 | 协作·外部 Commit |
| ![i](screenshots/collaboration-decisions-1440x900.png) | collaboration-decisions @ 1440x900 | 协作·决策中心 |
| ![i](screenshots/collaboration-delivery-1440x900.png) | collaboration-delivery @ 1440x900 | 协作·交付 |
| ![i](screenshots/collaboration-execution-1440x900.png) | collaboration-execution @ 1440x900 | 协作·执行 |
| ![i](screenshots/collaboration-knowledge-1440x900.png) | collaboration-knowledge @ 1440x900 | 协作·知识评审 |
| ![i](screenshots/collaboration-overview-1024x768.png) | collaboration-overview @ 1024x768 | 协作总览（CollabLayout 320px 右栏） |
| ![i](screenshots/collaboration-overview-1280x800.png) | collaboration-overview @ 1280x800 | 协作总览（CollabLayout 320px 右栏） |
| ![i](screenshots/collaboration-overview-1440x900.png) | collaboration-overview @ 1440x900 | 协作总览（CollabLayout 320px 右栏） |
| ![i](screenshots/collaboration-overview-1920x1080.png) | collaboration-overview @ 1920x1080 | 协作总览（CollabLayout 320px 右栏） |
| ![i](screenshots/collaboration-plan-1440x900.png) | collaboration-plan @ 1440x900 | 协作·规划 |
| ![i](screenshots/collaboration-recovery-1440x900.png) | collaboration-recovery @ 1440x900 | 协作·恢复 |
| ![i](screenshots/command-center-1024x768.png) | command-center @ 1024x768 | 项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![i](screenshots/command-center-1280x800.png) | command-center @ 1280x800 | 项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![i](screenshots/command-center-1440x900.png) | command-center @ 1440x900 | 项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![i](screenshots/command-center-1920x1080.png) | command-center @ 1920x1080 | 项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![i](screenshots/dashboard-1024x768.png) | dashboard @ 1024x768 | 团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![i](screenshots/dashboard-1280x800.png) | dashboard @ 1280x800 | 团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![i](screenshots/dashboard-1440x900.png) | dashboard @ 1440x900 | 团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![i](screenshots/dashboard-1920x1080.png) | dashboard @ 1920x1080 | 团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![i](screenshots/design-adrs-1440x900.png) | design-adrs @ 1440x900 | ADR 列表 |
| ![i](screenshots/design-analysis-1024x768.png) | design-analysis @ 1024x768 | 设计分析 |
| ![i](screenshots/design-analysis-1280x800.png) | design-analysis @ 1280x800 | 设计分析 |
| ![i](screenshots/design-analysis-1920x1080.png) | design-analysis @ 1920x1080 | 设计分析 |
| ![i](screenshots/design-designs-1440x900.png) | design-designs @ 1440x900 | 技术设计列表 |
| ![i](screenshots/design-readiness-1440x900.png) | design-readiness @ 1440x900 | 实施就绪 |
| ![i](screenshots/devenv-devices-1440x900.png) | devenv-devices @ 1440x900 | 开发环境·设备引导 |
| ![i](screenshots/devenv-executors-placeholder-1440x900.png) | devenv-executors-placeholder @ 1440x900 | 开发环境·执行器（PLANNED 占位） |
| ![i](screenshots/dialog-backlog-create-1440x900.png) | dialog-backlog-create @ 1440x900 | 看板 ?create=1 新建弹层 |
| ![i](screenshots/discovery-1440x900.png) | discovery @ 1440x900 | 代码发现 |
| ![i](screenshots/drawer-review-detail-1440x900.png) | drawer-review-detail @ 1440x900 | 评审中心非模态抽屉展开态 |
| ![i](screenshots/empty-products-1440x900.png) | empty-products @ 1440x900 | 产品页空态 |
| ![i](screenshots/error-invalid-requirement-1440x900.png) | error-invalid-requirement @ 1440x900 | 无效 ID 错误态 |
| ![i](screenshots/execution-1024x768.png) | execution @ 1024x768 | 执行中心 |
| ![i](screenshots/execution-1280x800.png) | execution @ 1280x800 | 执行中心 |
| ![i](screenshots/execution-1920x1080.png) | execution @ 1920x1080 | 执行中心 |
| ![i](screenshots/execution-dashboard-1440x900.png) | execution-dashboard @ 1440x900 | 执行看板 |
| ![i](screenshots/feeds-deadlink-1440x900.png) | feeds-deadlink @ 1440x900 | /feeds 直达 → 404 兜底（IA-01 P0 证据） |
| ![i](screenshots/focus-mode-1440x900.png) | focus-mode @ 1440x900 | 专注模式（data-focus=on，两列） |
| ![i](screenshots/invalid-requirement-1440x900.png) | invalid-requirement @ 1440x900 | 无效需求 ID 深链错误态 |
| ![i](screenshots/knowledge-kb-1024x768.png) | knowledge-kb @ 1024x768 | 知识·KB 页签 |
| ![i](screenshots/knowledge-kb-1280x800.png) | knowledge-kb @ 1280x800 | 知识·KB 页签 |
| ![i](screenshots/knowledge-kb-1440x900.png) | knowledge-kb @ 1440x900 | 知识·KB 页签 |
| ![i](screenshots/knowledge-kb-1920x1080.png) | knowledge-kb @ 1920x1080 | 知识·KB 页签 |
| ![i](screenshots/knowledge-pc-1440x900.png) | knowledge-pc @ 1440x900 | 知识·PC 页签 |
| ![i](screenshots/knowledge-reports-1440x900.png) | knowledge-reports @ 1440x900 | 知识·报告页签 |
| ![i](screenshots/landing-after-login-1440x900.png) | landing-after-login @ 1440x900 | 登录后落地页 /personal（非文档声称的 /dashboard） |
| ![i](screenshots/loading-command-center-1440x900.png) | loading-command-center @ 1440x900 | 总控台加载态（早期帧） |
| ![i](screenshots/loading-projects-1440x900.png) | loading-projects @ 1440x900 | 项目列表加载态 |
| ![i](screenshots/member-admin-settings-1440x900.png) | member-admin-settings @ 1440x900 | member 视角 /admin/settings：原始异常文案直达用户（RUNTIME-04/IA-03） |
| ![i](screenshots/member-project-inaccessible-1440x900.png) | member-project-inaccessible @ 1440x900 | member 视角项目深链：「总控台加载失败/该数据源暂时不可用，请稍后重试」（RUNTIME-03） |
| ![i](screenshots/member-projects-empty-1440x900.png) | member-projects-empty @ 1440x900 | member 视角 /projects：有团队无项目成员时显示「还没有项目」空态（RUNTIME-03 证据） |
| ![i](screenshots/member-team-members-1440x900.png) | member-team-members @ 1440x900 | member 视角团队设置：页面可达，Owner 控件状态待核 |
| ![i](screenshots/notfound-1440x900.png) | notfound @ 1440x900 | 未知路由 404 兜底 |
| ![i](screenshots/notifications-placeholder-1440x900.png) | notifications-placeholder @ 1440x900 | /notifications 占位页（IA-05） |
| ![i](screenshots/palette-search-1440x900.png) | palette-search @ 1440x900 | ⌘K 全局搜索面板（auxiliary 入口可见处） |
| ![i](screenshots/personal-1024x768.png) | personal @ 1024x768 | 个人工作台 |
| ![i](screenshots/personal-1280x800.png) | personal @ 1280x800 | 个人工作台 |
| ![i](screenshots/personal-1440x900.png) | personal @ 1440x900 | 个人工作台 |
| ![i](screenshots/personal-1920x1080.png) | personal @ 1920x1080 | 个人工作台 |
| ![i](screenshots/product-cognition-1440x900.png) | product-cognition @ 1440x900 | 产品认知（⌘K-only，IA-02） |
| ![i](screenshots/products-1024x768.png) | products @ 1024x768 | 项目产品（空态） |
| ![i](screenshots/products-1280x800.png) | products @ 1280x800 | 项目产品（空态） |
| ![i](screenshots/products-1920x1080.png) | products @ 1920x1080 | 项目产品（空态） |
| ![i](screenshots/project-create-1440x900.png) | project-create @ 1440x900 | 新建项目 |
| ![i](screenshots/projects-1024x768.png) | projects @ 1024x768 | 项目列表（uixaudit owner 视角两项目可见） |
| ![i](screenshots/projects-1280x800.png) | projects @ 1280x800 | 项目列表（uixaudit owner 视角两项目可见） |
| ![i](screenshots/projects-1440x900.png) | projects @ 1440x900 | 项目列表（uixaudit owner 视角两项目可见） |
| ![i](screenshots/projects-1920x1080.png) | projects @ 1920x1080 | 项目列表（uixaudit owner 视角两项目可见） |
| ![i](screenshots/requirement-detail-1024x768.png) | requirement-detail @ 1024x768 | 需求详情 |
| ![i](screenshots/requirement-detail-1280x800.png) | requirement-detail @ 1280x800 | 需求详情 |
| ![i](screenshots/requirement-detail-1920x1080.png) | requirement-detail @ 1920x1080 | 需求详情 |
| ![i](screenshots/requirements-1024x768.png) | requirements @ 1024x768 | 需求列表 + 右侧 32% 详情栏 |
| ![i](screenshots/requirements-1280x800.png) | requirements @ 1280x800 | 需求列表 + 右侧 32% 详情栏 |
| ![i](screenshots/requirements-1440x900.png) | requirements @ 1440x900 | 需求列表 + 右侧 32% 详情栏 |
| ![i](screenshots/requirements-1920x1080.png) | requirements @ 1920x1080 | 需求列表 + 右侧 32% 详情栏 |
| ![i](screenshots/requirements-baselines-1440x900.png) | requirements-baselines @ 1440x900 | 需求基线 |
| ![i](screenshots/requirements-review-1440x900.png) | requirements-review @ 1440x900 | 需求评审 |
| ![i](screenshots/review-center-1024x768.png) | review-center @ 1024x768 | 评审中心（队列 + 非模态抽屉承载页） |
| ![i](screenshots/review-center-1280x800.png) | review-center @ 1280x800 | 评审中心（队列 + 非模态抽屉承载页） |
| ![i](screenshots/review-center-1440x900.png) | review-center @ 1440x900 | 评审中心（队列 + 非模态抽屉承载页） |
| ![i](screenshots/review-center-1920x1080.png) | review-center @ 1920x1080 | 评审中心（队列 + 非模态抽屉承载页） |
| ![i](screenshots/settings-landing-1440x900.png) | settings-landing @ 1440x900 | 个人设置落地 |
| ![i](screenshots/settings-notifications-1440x900.png) | settings-notifications @ 1440x900 | 通知偏好（501>474 溢出） |
| ![i](screenshots/settings-preferences-1440x900.png) | settings-preferences @ 1440x900 | 偏好设置（501>474 溢出） |
| ![i](screenshots/settings-profile-1440x900.png) | settings-profile @ 1440x900 | 个人资料（1440 主区溢出 559>474——LAY-11 证据） |
| ![i](screenshots/settings-project-ai-execution-policies-1440x900.png) | settings-project-ai-execution-policies @ 1440x900 | 项目 AI 设置·执行策略 |
| ![i](screenshots/settings-project-ai-model-policies-1440x900.png) | settings-project-ai-model-policies @ 1440x900 | 项目 AI 设置·模型策略 |
| ![i](screenshots/settings-project-ai-monitor-1440x900.png) | settings-project-ai-monitor @ 1440x900 | 项目 AI 设置·监控 |
| ![i](screenshots/settings-project-ai-overview-1440x900.png) | settings-project-ai-overview @ 1440x900 | 项目 AI 设置·总览 |
| ![i](screenshots/settings-project-ai-roles-1440x900.png) | settings-project-ai-roles @ 1440x900 | 项目 AI 设置·角色 |
| ![i](screenshots/settings-project-general-1024x768.png) | settings-project-general @ 1024x768 | 项目设置·通用（助手隐藏，两列 232/1208） |
| ![i](screenshots/settings-project-general-1280x800.png) | settings-project-general @ 1280x800 | 项目设置·通用（助手隐藏，两列 232/1208） |
| ![i](screenshots/settings-project-general-1920x1080.png) | settings-project-general @ 1920x1080 | 项目设置·通用（助手隐藏，两列 232/1208） |
| ![i](screenshots/settings-project-members-1440x900.png) | settings-project-members @ 1440x900 | 项目设置·成员 |
| ![i](screenshots/settings-project-repositories-1440x900.png) | settings-project-repositories @ 1440x900 | 项目设置·仓库 |
| ![i](screenshots/settings-project-runners-1440x900.png) | settings-project-runners @ 1440x900 | 项目设置·Runner |
| ![i](screenshots/settings-project-sshkeys-1440x900.png) | settings-project-sshkeys @ 1440x900 | 项目设置·SSH 密钥 |
| ![i](screenshots/settings-security-1440x900.png) | settings-security @ 1440x900 | 安全设置（496>474 溢出） |
| ![i](screenshots/sidebar-collapsed-1440x900.png) | sidebar-collapsed @ 1440x900 | 侧栏折叠态（232→60） |
| ![i](screenshots/switcher-project-menu-1440x900.png) | switcher-project-menu @ 1440x900 | 项目切换器菜单展开 |
| ![i](screenshots/task-detail-1024x768.png) | task-detail @ 1024x768 | 任务详情 |
| ![i](screenshots/task-detail-1280x800.png) | task-detail @ 1280x800 | 任务详情 |
| ![i](screenshots/task-detail-1920x1080.png) | task-detail @ 1920x1080 | 任务详情 |
| ![i](screenshots/task-detail-runs-1440x900.png) | task-detail-runs @ 1440x900 | 任务 Run 列表 |
| ![i](screenshots/tasks-backlog-1024x768.png) | tasks-backlog @ 1024x768 | 任务看板（5 列） |
| ![i](screenshots/tasks-backlog-1280x800.png) | tasks-backlog @ 1280x800 | 任务看板（5 列） |
| ![i](screenshots/tasks-backlog-1440x900.png) | tasks-backlog @ 1440x900 | 任务看板（5 列） |
| ![i](screenshots/tasks-backlog-1920x1080.png) | tasks-backlog @ 1920x1080 | 任务看板（5 列） |
| ![i](screenshots/tasks-breakdown-1440x900.png) | tasks-breakdown @ 1440x900 | 任务分解（62/38 双栏） |
| ![i](screenshots/tasks-list-1024x768.png) | tasks-list @ 1024x768 | 任务列表 |
| ![i](screenshots/tasks-list-1280x800.png) | tasks-list @ 1280x800 | 任务列表 |
| ![i](screenshots/tasks-list-1920x1080.png) | tasks-list @ 1920x1080 | 任务列表 |
| ![i](screenshots/tasks-overview-1440x900.png) | tasks-overview @ 1440x900 | 任务总览（5 列指标） |
| ![i](screenshots/tasks-planning-graph-1024x768.png) | tasks-planning-graph @ 1024x768 | 依赖图（1280/1024 主区溢出证据） |
| ![i](screenshots/tasks-planning-graph-1280x800.png) | tasks-planning-graph @ 1280x800 | 依赖图（1280/1024 主区溢出证据） |
| ![i](screenshots/tasks-planning-graph-1440x900.png) | tasks-planning-graph @ 1440x900 | 依赖图（1280/1024 主区溢出证据） |
| ![i](screenshots/tasks-planning-graph-1920x1080.png) | tasks-planning-graph @ 1920x1080 | 依赖图（1280/1024 主区溢出证据） |
| ![i](screenshots/tasks-planning-timeline-1024x768.png) | tasks-planning-timeline @ 1024x768 | 时间线（1024 双滚动证据） |
| ![i](screenshots/tasks-planning-timeline-1280x800.png) | tasks-planning-timeline @ 1280x800 | 时间线（1024 双滚动证据） |
| ![i](screenshots/tasks-planning-timeline-1920x1080.png) | tasks-planning-timeline @ 1920x1080 | 时间线（1024 双滚动证据） |
| ![i](screenshots/tasks-readiness-1440x900.png) | tasks-readiness @ 1440x900 | 执行就绪（4 列卡） |
| ![i](screenshots/tasks-relationships-1440x900.png) | tasks-relationships @ 1440x900 | 关系聚焦 |
| ![i](screenshots/team-ai-providers-1440x900.png) | team-ai-providers @ 1440x900 | AI 供应商 |
| ![i](screenshots/team-credentials-placeholder-1440x900.png) | team-credentials-placeholder @ 1440x900 | Git 凭据（PLANNED 占位） |
| ![i](screenshots/team-general-1024x768.png) | team-general @ 1024x768 | 团队通用设置 |
| ![i](screenshots/team-general-1280x800.png) | team-general @ 1280x800 | 团队通用设置 |
| ![i](screenshots/team-general-1440x900.png) | team-general @ 1440x900 | 团队通用设置 |
| ![i](screenshots/team-general-1920x1080.png) | team-general @ 1920x1080 | 团队通用设置 |
| ![i](screenshots/team-members-1024x768.png) | team-members @ 1024x768 | 团队成员（助手隐藏清单在列） |
| ![i](screenshots/team-members-1280x800.png) | team-members @ 1280x800 | 团队成员（助手隐藏清单在列） |
| ![i](screenshots/team-members-1440x900.png) | team-members @ 1440x900 | 团队成员（助手隐藏清单在列） |
| ![i](screenshots/team-members-1920x1080.png) | team-members @ 1920x1080 | 团队成员（助手隐藏清单在列） |
| ![i](screenshots/team-products-1024x768.png) | team-products @ 1024x768 | 团队产品 |
| ![i](screenshots/team-products-1280x800.png) | team-products @ 1280x800 | 团队产品 |
| ![i](screenshots/team-products-1920x1080.png) | team-products @ 1920x1080 | 团队产品 |
| ![i](screenshots/theme-light-dashboard-1440x900.png) | theme-light-dashboard @ 1440x900 | 浅色主题·团队看板（data-theme=light 实测生效） |
| ![i](screenshots/visualizations-zeroentry-1440x900.png) | visualizations-zeroentry @ 1440x900 | 可视化页（零入口深链直达，IA-07） |
| ![z](screenshots/zoom125-command-center-1440x900.png) | zoom125-command-center-1440x900 | 缩放证据：项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![z](screenshots/zoom125-dashboard-1440x900.png) | zoom125-dashboard-1440x900 | 缩放证据：团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![z](screenshots/zoom125-projects-1440x900.png) | zoom125-projects-1440x900 | 缩放证据：项目列表（uixaudit owner 视角两项目可见） |
| ![z](screenshots/zoom125-requirements-1440x900.png) | zoom125-requirements-1440x900 | 缩放证据：需求列表 + 右侧 32% 详情栏 |
| ![z](screenshots/zoom125-review-center-1440x900.png) | zoom125-review-center-1440x900 | 缩放证据：评审中心（队列 + 非模态抽屉承载页） |
| ![z](screenshots/zoom125-tasks-backlog-1440x900.png) | zoom125-tasks-backlog-1440x900 | 缩放证据：任务看板（5 列） |
| ![z](screenshots/zoom125-team-members-1440x900.png) | zoom125-team-members-1440x900 | 缩放证据：团队成员（助手隐藏清单在列） |
| ![z](screenshots/zoom150-command-center-1440x900.png) | zoom150-command-center-1440x900 | 缩放证据：项目总控台（右 264px 侧栏；4×404 控制台错误为环境数据缺种子） |
| ![z](screenshots/zoom150-dashboard-1440x900.png) | zoom150-dashboard-1440x900 | 缩放证据：团队看板（侧栏不可见，仅 ⌘K——IA-02 证据） |
| ![z](screenshots/zoom150-projects-1440x900.png) | zoom150-projects-1440x900 | 缩放证据：项目列表（uixaudit owner 视角两项目可见） |
| ![z](screenshots/zoom150-requirements-1440x900.png) | zoom150-requirements-1440x900 | 缩放证据：需求列表 + 右侧 32% 详情栏 |
| ![z](screenshots/zoom150-review-center-1440x900.png) | zoom150-review-center-1440x900 | 缩放证据：评审中心（队列 + 非模态抽屉承载页） |
| ![z](screenshots/zoom150-tasks-backlog-1440x900.png) | zoom150-tasks-backlog-1440x900 | 缩放证据：任务看板（5 列） |
| ![z](screenshots/zoom150-team-members-1440x900.png) | zoom150-team-members-1440x900 | 缩放证据：团队成员（助手隐藏清单在列） |

## 三、原始实测证据与复现（R1 补录）

- `evidence/evidence.json`（74 页 131 组合诊断：13 页×4 + 9 页×3 + 52 页×1 视口）、`evidence/zoom-evidence.json`（7 页 × 125%/150%）、`evidence/a11y.json`（Tab 遍历 + 对比度采样）；
- `evidence/scripts/`（9 个 Playwright 驱动脚本）与 `evidence/README.md`（复现步骤 + 证据基线声明）；
- **STALE-IMAGE 提示**：以上实测基于 2026-11-24 构建镜像；R1-0 更新部署后须复测刷新。
