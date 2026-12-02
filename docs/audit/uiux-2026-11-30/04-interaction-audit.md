# UIUX-01 · 04 交互规范审计

> **R1 修订**：问题唯一口径 = `10-issue-register-r1.md`（IC-03/07/14 已并入主 ID；IC-06→P3 待规模验证、IC-07→DS-07 P2、DS-06→P2）；IC-01 范围限定真实 dirty 页。

> 审计对象：`ai-frontend/src/` 全部业务 views 与交互组件（247 业务 view 文件）。证据 `文件:行号`。⌨️ = 真实后端浏览器实测（127.0.0.1:8092，uixaudit）。

## 1. 结论速览

交互基线高于平均水平：组件状态覆盖（Button 8 态、Input error 态 aria 关联）、IME 组字防护（主链路 isComposing）、危险操作确认（25+ 文件 ConfirmationDialog）、Toast 语义 role、行点击键盘等价按钮均有实现。**四类系统性缺口**：未保存保护完全缺位、自研浮层绕过焦点管理、AI 面板无中断、状态持久化（分页/筛选/深链）缺失。

## 2. 组件逐类检查

| 组件类 | Default/Hover/Focus/Active/Disabled/Loading/Empty/Error 覆盖 | 缺陷 |
|---|---|---|
| Button | 全（Button.vue:46-110，loading spinner :26,55） | — |
| IconButton | 全（:48-109） | — |
| Input | 全（hover :123/focus :128/disabled :143/error :133-138 + 内嵌 loading :68） | — |
| Select | hover/focus/disabled/invalid | **无 loading 无空态**【IC-07】 |
| Combobox | 全含空态（:163,351 ui-combobox__empty） | — |
| Checkbox/Radio/Switch | hover(约定与 Figma 无差异)/focus/disabled | — |
| Tabs | hover/focus/disabled，底部 accent 指示 | — |
| DropdownMenu | hover/focus/disabled/danger 项 | loading 待扩展（FIGMA-SYNC.md:52） |
| Dialog | reka 承载，Escape/焦点陷阱/焦点恢复 | ConfirmationDialog/SearchPalette 绕开【IC-02】 |
| Sheet/Drawer | reka 模态 | ReviewDetailDrawer 自研非模态手动 Escape【IC-02】 |
| Tooltip | hover/focus/disabled | — |
| Toast | role=alert/status、hover 暂停、4s、reduced-motion | 同屏仅 1 条新替旧（useToast.ts:17，多则丢消息）【IC-08】 |
| Table | — | **无任何状态位**（纯薄封装）【IC-07】 |
| Pagination | 组件完备 | **业务 0 使用**【IC-06】 |
| Search | SearchInput 快捷键 chip + loading | — |
| EmptyState | role=status、双动作 | 使用率高（218 处）✓ |
| Skeleton | shimmer + reduced-motion | **仅 5 个 view 使用**，其余 27 处 loading 为纯文本【IC-09】 |
| Alert | 4 变体 + dismissible | — |

## 3. 表单与校验

- 校验：全部自研 validate() + 错误 ref；无 zod/yup/vee-validate。机制可用但各页重复造轮子【IC-10 建议优化】。
- label 关联：FormField `:for` + useId + FORM_FIELD_ERROR_ID 注入 → Input 自动 aria-invalid/aria-describedby（FormField.vue:32-36、Input.vue:36-39）——**机制完备**；弹窗/抽屉内表单用 label 包裹式隐式关联（RequirementCreateDialog.vue:96-101），与主模式不一致【P3】。
- 错误呈现：字段级 `<p role="alert">`；提交后聚焦首错**仅登录页有**（LoginView.vue:89-104）【IC-11】。
- 必填标识：星号 aria-hidden（FormField.vue:46）→ 读屏不可感知；原生 required 属性仅个别（RequirementCreateDialog.vue:117）【IC-12】。
- 防重复提交：标准 submitting+loading 模式落实于 Login/Setup/ProjectCreate/Onboarding/ProductCreate/ResetPassword；**RequirementCreateDialog.vue:141-148 无 loading，快速双击可重复 emit**【IC-13】。
- 保存反馈：Toast（19 文件 71 处）+ SaveBar 内联 saved 闪烁；覆盖不均：AdminAnnouncementsView publish/revoke 无任何 toast【IC-14】。

## 4. 未保存变更保护【IC-01 · P0】

- **全仓库 0 处 onBeforeRouteLeave、0 处 beforeunload**（grep 全量确认）。
- SettingsUnsavedChangesDialog（三选一组件）**已实现但只接在 design 原型页**（views/design/settings/*），真实页面零接线。
- 有 dirty 追踪却无守卫的页面：SettingsProjectGeneralView.vue:50、SettingsProjectAiModelPoliciesView.vue:65、PersonalProfileSection.vue:41、需求 EditSheet、SSH Keys 等——点侧栏即静默丢失。
- 项目切换守卫 ProjectSwitchGuardDialog 只拦会话不感知表单 dirty。
- 违反规范：成熟 SaaS 交互通则（离开未保存需提醒）；WCAG 不直接涉及但属严重数据丢失风险。
- 建议：全局路由守卫消费统一 dirty 注册表（composable），复用已实现的 SettingsUnsavedChangesDialog。
- 验收：任一设置/编辑页有未保存变更时，路由离开/刷新出现三选一对话框。
- 裁决：不需要。

## 5. 危险操作确认

- 已确认清单（25+ 文件）：删项目、关/重开项目、移除成员、所有权转移、仓库解绑两段式、SSH 吊销两段式、撤销咨询理由必填等——覆盖面良好。
- **IC-15【P2】撤回/发布公告一键直发无确认无 toast**（AdminAnnouncementsView.vue:105-121,233-246）。
- **IC-02【P1】ConfirmationDialog 组件本体缺陷**：
  1. 77 行确认勾选框**无 v-model 状态绑定**——纯视觉摆设，勾不勾不影响按钮；
  2. 自研 Teleport 无 focus trap/Escape/初始焦点/焦点恢复（对照 reka 系均有）。
- 「全部标记已读」无确认：风险低，可接受（登记不改）。

## 6. 键盘与焦点

- 焦点陷阱完全依赖 reka-ui（13 组件内置）✓；⌘K/⌘J 全局快捷键含 preventDefault 与卸载清理（WorkspaceShell.vue:215-228）✓；快捷键帮助面板诚实标注 proposed/unassigned ✓。
- **IC-03【P1】SearchPalette（⌘K）**：role="dialog" aria-modal="true"（:268-270）但 Tab 可移出面板、关闭后焦点不回到触发钮（无 trap/restore，:194,232）。
- **IC-16【P2】无 Skip to content**（App.vue/WorkspaceShell grep 0；main landmark 在 WorkspaceShell.vue:243）→ 键盘用户需逐 Tab 穿过整条侧栏。
- 手动 tabindex 仅 4 处（无反模式）✓。

## 7. 列表与表格

- 分页：**IC-06【P2】Pagination 0 使用**，所有列表全量渲染（当前数据量小可接受，发布前需决策服务端分页面）。
- 空态：EmptyState 覆盖高 ✓；骨架：IC-09【P3】仅 5 页用 Skeleton，其余纯文本 loading。
- 行可访问性：行点击+键盘等价按钮双通道（ProjectRows.vue:12-41 注释明示设计意图）✓——**标杆实践**。
- 选中保持：IC-17【P3】无任何列表选中/筛选跨刷新持久化（localStorage 仅 4 项：当前项目/侧栏折叠/记住账号/语言）。

## 8. 状态反馈与错误处理

- Toast 体系健康（语义 role、暂停、reduced-motion）；同屏 1 条策略在批量操作场景丢消息【IC-08】。
- **IC-18【P2】133 处 `catch {}` 静默**（views 内无 console 诊断）；部分有意静默有注释声明（AI 轮询 useAssistantConversation.ts:379-380 等）。可诊断性缺口。
- 错误呈现面存在：AI 列 loadError/sendError、Settings 域 toast danger、需求详情 actionError 行内。

## 9. 深链与状态恢复

- 正向：ReviewCenterPage（project_id+kind+item 全量）、KnowledgeView（report/doc/object/tab）、ProductDetailView（tab）、TasksBacklogView（create 弹层）、ProductCognitionView（多参数）——**URL 持久化已成体系** ✓。
- 缺口：IC-19【P2】ProjectListView 搜索/lifecycle/sort/viewMode 不进 URL（:61-64）；Requirements/Tasks 列表筛选刷新即丢；AI 会话 selectedId 不进 URL（刷新回落首个）。

## 10. AI 面板（AI Chat 列）

- 架构：常驻列 AssistantColumn + 会话页 AssistantView 共用 useAssistantConversation（DR-C8 合规）。
- **IC-04【P1】无「停止生成」/AbortController**（grep 0）；仅可随会话切换停止。
- **IC-05【P2】时间线无新消息自动滚底**（AiConversationPanel.vue:67-76 无 scrollIntoView）；读屏侧 role="log" aria-live="polite" 有补偿。
- 无流式输出：4s 增量轮询（POLL_INTERVAL_MS=4000，:58）——产品形态登记，非缺陷定级【设计基线冲突·待确认：交互规范通常要求流式或至少进度指示；当前 4s 空窗期用户无感知反馈，仅 AiSubmissionStatus 局部状态】。
- IME：Enter 发送 + isComposing 防护（CommandBar.vue:104-109、AiConversationComposer.vue:55-59，含测试）✓；**Ctrl+Enter 路径无防护**（InlineEditor.vue:100、TextFeedbackControl.vue:59）【IC-20】。
- 失败不丢字：pendingText + 重发按钮（AssistantColumn.vue:157-167）✓。

## 11. 国际化

- i18n 覆盖优秀：业务模板硬编码中文 0 处（CI check-i18n-hardcode 门禁）；zh-CN/en 双语；309 文件 useI18n。
- **IC-21【P2】setLocale 不更新 document.documentElement.lang**（lib/i18n.ts:88-95；index.html 固定 zh-CN）→ 英文界面读屏按中文引擎朗读。
- design 原型页 55 文件硬编码（非发布范围，豁免）。

## 12. 动效

- prefers-reduced-motion：59 文件覆盖所有动画基件 ✓；无全局兜底 media query（styles/index.css 无）依赖组件自觉【IC-22 P3】。

## 13. 实测验证 ⌨️（真实后端，第二轮终版）

| 项 | 结果 | 截图 |
|---|---|---|
| 登录错误态 | 面板顶部 Alert「无法登录…请检查后重试」✓ | auth-login-error-1440x900.png |
| 登录成功 | 落 /personal（非 /dashboard）；首轮 2×401 控制台噪音（token 就绪前首查），修复项目可见性后第二轮无此噪音 | landing-after-login-1440x900.png |
| 评审中心非模态抽屉 | 点击 .review-item → drawer visible=true ✓；Escape 关闭（自研手动监听） | drawer-review-detail-1440x900.png |
| 看板新建弹层 | ?create=1 深链打开 ✓（URL 持久化正向清单兑现） | dialog-backlog-create-1440x900.png |
| ⌘K 搜索面板 | 打开正常，auxiliary 八页可达 | palette-search-1440x900.png |
| 浅色主题 | data-theme=light 生效（防闪烁脚本验证） | theme-light-dashboard-1440x900.png |
| 侧栏折叠 | 232→60 实测（折叠后 `60px 646px 446px 288px`） | sidebar-collapsed-1440x900.png |
| 专注模式 | data-focus=on ✓（两列布局） | focus-mode-1440x900.png |
| 项目切换器菜单 | ps-trigger 展开正常 | switcher-project-menu-1440x900.png |
| 空态/错误态 | 产品页空态、无效需求 ID 错误态均正常渲染 | empty-products / error-invalid-requirement |
| member 权限场景 | 管理组可见（IA-03）；/admin/settings 原始异常文案直达（RUNTIME-04） | member-*-1440x900.png |
| 壳四栏 | "232px 474px 446px 288px"（1440） | 全页面集 |
| Skip link | skipLink=false 实证（IC-16） | — |
| 页面标题 | 【R1 证伪】代码已 Cognivance（index.html:11，locales/TopBar 均已更名）；实测值来自 11-24 旧镜像 → RUNTIME-05 部署更新 | — |

## 14. 缺陷汇总（编号供 09 引用）

| ID | 级别 | 问题 | 分类 |
|---|---|---|---|
| IC-01 | P0 | 未保存保护全缺位（守卫 0 处，组件已建未接线） | 必须整改 |
| IC-02 | P1 | ConfirmationDialog 勾选框摆设 + 无焦点管理；SearchPalette 无 trap/restore | 必须整改 |
| IC-03 | P1 | （并入 IC-02） | — |
| IC-04 | P1 | AI 面板无停止生成 | 必须整改 |
| IC-05 | P2 | AI 时间线无自动滚底 | 建议优化 |
| IC-06 | P2 | 分页 0 使用 | 设计基线冲突（数据量小 vs 发布标准） |
| IC-07 | P1 | Table/Select 无 loading/empty/error 状态位 | 必须整改 |
| IC-08 | P2 | Toast 同屏 1 条丢消息 | 建议优化 |
| IC-09 | P3 | Skeleton 覆盖 5 页 | 建议优化 |
| IC-10 | P3 | 校验轮子重复 | 建议优化 |
| IC-11 | P2 | 提交聚焦首错仅登录页 | 建议优化 |
| IC-12 | P2 | 必填标识读屏不可感知 | 必须整改（WCAG 3.3.2 相关） |
| IC-13 | P2 | RequirementCreateDialog 防重复缺失 | 必须整改 |
| IC-14 | P2 | 公告 publish/revoke 无反馈 | 必须整改（并入 IC-15） |
| IC-15 | P2 | 公告撤回/发布无确认 | 必须整改 |
| IC-16 | P2 | 无 Skip to content | 必须整改（WCAG 2.4.1） |
| IC-17 | P3 | 选中/筛选不持久化 | 建议优化 |
| IC-18 | P2 | 133 处静默 catch | 建议优化 |
| IC-19 | P2 | 列表筛选不进 URL | 建议优化 |
| IC-20 | P2 | Ctrl+Enter 无 IME 防护 | 必须整改 |
| IC-21 | P2 | html lang 不随语言切换 | 必须整改（WCAG 3.1.1/3.1.2） |
| IC-22 | P3 | 无全局 reduced-motion 兜底 | 建议优化 |
