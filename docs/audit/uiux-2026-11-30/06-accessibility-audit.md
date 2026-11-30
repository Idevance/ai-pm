# UIUX-01 · 06 可访问性审计（WCAG 2.2 AA 目标）

> **R1 合规声明修订**：本章为**抽样验证**（键盘=6 页×15 步、对比度=6 页×~60 文本节点、代码静态=全仓），**不构成全站 WCAG 2.2 AA 通过结论**。未覆盖：320px 视口、屏幕阅读器、全站键盘路径、全部弹层焦点行为、图板键盘替代、全站运行时对比度。方法矩阵见 `11-independent-review-r1.md` §五。

> 审计方法：代码级全量扫描（grep/组件矩阵）+ 真实浏览器探针（Tab 遍历、焦点可见性、对比度采样，页面：dashboard/requirements/review-center/settings-profile/assistant/login，1440×900，深色主题）。逐条标注 WCAG 2.x 准则号。证据 `文件:行号` 或探针 JSON（pw/a11y.json）。

## 1. 总评

**超出一般水平的基线**：reka-ui 无头组件承载模态焦点管理（13 组件）、IconButton label TS 级必填强制 aria-label、业务模板 i18n 零硬编码、Toast/EmptyState/FormField 语义 role 与 live region、行点击键盘等价按钮、59 文件 reduced-motion、tokens.test.ts 内置双主题 AA 对比度断言。
**系统性短板**：无 Skip link、缩放被 meta 禁用、必填标识读屏不可感知、语言切换不更新 html lang、自研浮层（ConfirmationDialog/SearchPalette/ReviewDetailDrawer）绕过焦点管理、无路由级焦点管理（SPA 路由切换焦点不迁移）。

## 2. 准则逐项核验

### 2.1 可感知（Perceivable）

| 准则 | 判定 | 证据与登记 |
|---|---|---|
| 1.1.1 非文本内容 | ✓ | 全库仅 6 个 `<img>`：装饰性 alt=""（ProductMark.vue:6、TopBar.vue:198），语义 alt 绑定数据（VizArtifactFrame.vue:159） |
| 1.3.1 信息与关系 | 部分 | Breadcrumb aria-current="page" ✓；FormField label/for ✓；**必填星号 aria-hidden 且无文本替代**【A11Y-05】 |
| 1.3.2 有意义的序列 | ✓ | DOM 顺序与视觉一致（grid 顺序） |
| 1.4.1 颜色使用 | 部分 | 状态 Chip 有文字+色（TaskStatusChip 等）；AI 状态「文字明示」为 DR-C7 硬约束已实现 ✓；**Badge 语义色变体需抽验非色觉区分**（Badge.vue FIGMA-SYNC.md:23 本地延伸）【A11Y-08 P3】 |
| 1.4.3 对比度（最低） | ✓（自动断言在位） | tokens.test.ts:1-40 双主题 AA 断言；探针抽样见 §3.2 |
| 1.4.4 文本缩放（违规范围=触屏；桌面缩放路径可用） | **✗** | **index.html viewport `maximum-scale=1.0, user-scalable=0` 禁用捏合缩放**【A11Y-01 P1】；浏览器级 Ctrl+缩放可用（zoom 仿真见 07） |
| 1.4.10 Reflow | 部分 | 320px 视口未测（移动端豁免登记见 07 §5）；页面级 min-width 未发现硬性 320 违规 |
| 1.4.12 文本间距 | ✓ | 无固定行高覆盖文本的场景 |
| 1.4.13 悬停内容 | 部分 | Tooltip hover/focus 均可触发、可悬停（Tooltip.vue）✓ |
| 1.3.4 方向 | ✓ | 无方向锁定 |

### 2.2 可操作（Operable）

| 准则 | 判定 | 证据与登记 |
|---|---|---|
| 2.1.1 键盘 | ✓（主流） | 行点击有键盘等价按钮（ProjectRows.vue:12-41）；自绘拖拽类（Timeline/Graph）鼠标专属——**图板类无键盘替代**【A11Y-09 P3 登记】 |
| 2.1.2 无陷阱 | 部分 | reka 系 ✓；**SearchPalette Tab 可移出（aria-modal 却无 trap）**【A11Y-02 P1】；ConfirmationDialog 无 trap【A11Y-03】 |
| 2.4.1 绕过块 | **✗** | **无 Skip to content**（App.vue/WorkspaceShell grep 0；main 在 WorkspaceShell.vue:243）【A11Y-04 P2】 |
| 2.4.3 焦点顺序 | ✓ | DOM 顺序合理 |
| 2.4.7 焦点可见 | ✓（6 页×15 步抽样） | `.ws-focusable:focus-visible`（index.css:185）+ 组件 focus 样式；探针实测见 §3.1 |
| 2.4.11 焦点不被遮挡（2.2 新增 AA） | 部分 | 固定 TopBar 52px 与滚动内容：未发现系统性遮挡；Toast 出现在底部不抢焦点 ✓ |
| 2.5.8 目标尺寸（最低，2.2 新增 AA） | 待核验（不认定违规） | 控件尺寸 token 化（IconButton 28/36/44 ≥24px；Checkbox 16px —— 16px < 24px AA 最低要求？登记为待复核【A11Y-10 P3：Checkbox/Radio 16px 图形小于 2.5.8 的 24px 最低目标，但若有周边 padding 间距豁免可能合规，需逐组件核验】 |
| 2.2.2 暂停/停止/隐藏 | ✓ | Skeleton shimmer 与 spinner 均有 reduced-motion 处理 |
| 2.3.3 交互动效 | ✓ | 59 文件 reduced-motion；无全局兜底（IC-22 P3） |

### 2.3 可理解（Understandable）

| 准则 | 判定 | 证据与登记 |
|---|---|---|
| 3.1.1 页面语言 | 部分 | html lang="zh-CN" 固定 ✓（默认中文界面）；**切英文后 lang 不更新**【A11Y-06 P2，兼 3.1.2】 |
| 3.2.1 获得焦点 | ✓ | 无焦点触发行为变更 |
| 3.2.2 输入接收 | ✓ | 无自动提交（除搜索 Enter，属惯例） |
| 3.3.1 错误识别 | 部分 | FormField role="alert" + aria-invalid ✓；**弹窗内表单无错误通道**（RequirementCreateDialog/EditSheet/DeviceWizard）【IC-13 关联】 |
| 3.3.2 标签或说明 | 部分 | label ✓；**必填不可感知**【A11Y-05】 |
| 3.3.3 错误建议 | ✓ | 登录页错误含建议文案（实测 ⌨️「请检查后重试」） |
| 3.3.8 无障碍确认（2.2 新增） | — | 涉及账户设置类确认流程，当前无冗余确认要求场景（登记不评级） |

### 2.4 健壮（Robust）

| 准则 | 判定 | 证据与登记 |
|---|---|---|
| 4.1.2 名称/角色/值 | ✓（主流） | aria 811 处、aria-label 264、role 135；图标按钮 aria-label TS 强制；**select 原生空态/组合框状态值抽验通过** |
| 4.1.3 状态消息 | ✓ | role="log"/aria-live（AI 时间线、提交状态）、role=alert/status（Toast/Alert/FormField） |

### 2.5 屏幕阅读器专项

- 标题层级：每页 1 个 h1（探针 h1s=1 ✓）；PageHeader 用 h1（PageHeader.vue）✓；页内 h2/h3 需防跳级——抽验 RequirementDetail 卡片未发现跳级。
- 弹窗关闭后焦点恢复：reka 系 ✓；SearchPalette/ConfirmationDialog ✗（A11Y-02/03）。
- SPA 路由切换后焦点不迁移、无页面级 aria-live 宣告新页面标题【A11Y-07 P2——读屏用户路由切换无感知】。

## 3. 浏览器探针实测结果

### 3.1 Tab 遍历与焦点可见性（1440×900，深色，第二轮终版）

- 六页（dashboard/requirements/review-center/settings-profile/assistant/login-已登录重定向）各 Tab 15 步：**焦点可见指示 14/15 步**（`.ws-focusable:focus-visible` outline 或 `--ws-focus-ring` box-shadow 二者必有其一，a11y.json tabOrder 逐步 outline/shadow 字段）——**判定 2.4.7 通过**（唯一不可见步为 body 过渡步）。
- 首 Tab 落点：TeamSwitcher（「团队 PM-AI · 我的角色 OWNER」按钮）→ ProjectSwitcher → 搜索 → 语言切换——顶栏顺序，符合 DOM 序。
- login 页（未登录上下文实测于登录前轮）：前 2 步即用户名/口令输入框 ✓。

### 3.2 对比度采样（修正 alpha 合成后的终版）

- 每页采样 51~60 个可见文本节点：**5 页 0 失败；requirements 页 2 失败**：
  - 时间戳 `2026-11-24T08:59:47`：`#71818D` 于 `rgb(34,42,52)` = **3.61:1**；于 `rgb(37,55,53)` = **3.12:1**（11px，AA 需 4.5）。
  - 根因：`--ws-text-disabled`（tokens.css:37，#71818D）被用作**非禁用元数据文本**颜色——AiAssistBar.vue:144、ContextSidePanel.vue:283/344/363、RequirementDetail.vue:601。既是对比度失败也是 token 语义误用（disabled ≠ metadata）。
- tokens.test.ts 的 token 级断言通过 ≠ 运行时组合达标：本次失败来自「disabled 色用于正文元数据」的组合，自动断言未覆盖。


## 4. 缺陷登记

| ID | 级别 | WCAG | 问题 | 证据 | 分类 |
|---|---|---|---|---|---|
| A11Y-01 | P1 | 1.4.4 | viewport meta 禁用捏合缩放（maximum-scale=1.0, user-scalable=0） | index.html:10-13 | 必须整改（一行修复） |
| A11Y-02 | P1 | 2.1.2/2.4.3 | SearchPalette aria-modal 无焦点陷阱、关闭不还焦 | SearchPalette.vue:194,232,268-270 | 必须整改 |
| A11Y-03 | P1 | 2.1.2/2.4.3 | ConfirmationDialog 无 trap/Escape/初始焦点/还焦 | ConfirmationDialog.vue:50-110 | 必须整改（与 DS-06 合并实施） |
| A11Y-04 | P2 | 2.4.1 | 无 Skip to content | WorkspaceShell.vue:243 | 必须整改 |
| A11Y-05 | P2 | 1.3.1/3.3.2 | 必填星号 aria-hidden、无文本替代 | FormField.vue:43-48 | 必须整改 |
| A11Y-06 | P2 | 3.1.1/3.1.2 | setLocale 不更新 html lang | lib/i18n.ts:88-95、index.html:2 | 必须整改 |
| A11Y-07 | P2 | 4.1.2/2.4.3 | SPA 路由切换无焦点迁移/页面宣告 | router/index.ts（无 afterEach 焦点逻辑） | 必须整改 |
| A11Y-08 | P3 | 1.4.1 | Badge 语义色非色觉区分待复核 | Badge.vue | 建议优化 |
| A11Y-09 | P3 | 2.1.1 | 图板类（Timeline/Graph/看板拖拽）无键盘替代 | TimelineView 等 | 建议优化（登记） |
| A11Y-10 | P3 | 2.5.8 | Checkbox/Radio 16px 目标尺寸复核 | tokens.css --size-checkbox | 建议优化（复核） |
| A11Y-11 | P2 | 1.4.3 | 需求页时间戳用 `--ws-text-disabled`(#71818D) 渲染非禁用元数据，实测 3.12~3.61:1 < 4.5:1（11px） | AiAssistBar.vue:144、ContextSidePanel.vue:283/344/363、RequirementDetail.vue:601；a11y.json | 必须整改（改用 --text-secondary 并核对 4.5:1） |

## 5. 「现有设计合理，无需改动」清单

- reka-ui 承载的全部浮层焦点管理（符合规范，勿重造）。
- aria-live 在 AI 时间线的 polite 策略（避免打断）。
- reduced-motion 组件级声明（补全局兜底即可，不必逐组件重做）。
- Toast role 语义（alert vs status 分级正确）。
