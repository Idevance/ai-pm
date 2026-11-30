# UIUX-01 · 05 设计系统与组件审计

> 审计对象：`ai-frontend/src/styles/tokens.css`（613 行）、`src/components/ui/`（94 个 .vue）、全局样式与第三方依赖。证据为 `文件:行号`。

## 1. Token 真源现状

### 1.1 结构

- 唯一真源文件：`src/styles/tokens.css`（613 行，注释声明 prism 层已于 2026-11-04 并入，:14-17）。`:root` 即深色（DR-C1 V2 Slate & Muted Teal：canvas #171C24 / accent #75A9A4，tokens.css:20-40）；浅色经 `[data-theme="light"]` 53 项覆盖（:514-613）。
- 313 个唯一 token；`--ws-*` 基础层 + PRISM 同名别名层 + 原语层（radius/space-1..24/duration/font/控件尺寸约 90+）。
- 消费统计：`var(--…)` 全仓 13,093 处 / 397 文件；`--ws-*` 直引 2,461 处，别名层 10,225 处（**别名双轨并存**）。

### 1.2 Token 是否唯一视觉真源 —— 判定：基本是，但有五处断链【登记为问题】

| # | 问题 | 证据 | 级别 |
|---|---|---|---|
| DS-01 | **48 处未定义变量引用**（如 `--font-size-section`、`--radius-card`（实际是 `--ws-radius-card`）、`--font-family-mono`（实际 `--font-mono`）、`--status-danger-border`、`--space-0`）——运行时回退为 invalid → 继承值，视觉漂移隐患 | `scripts/check-prism-tokens.js` 扫描输出；典型 `views/project/tasks/detail/dependencies/TaskDependenciesView.vue:559,600,611,659,713,727` | P2 |
| DS-02 | 裸 px 绕过 token 35 处、非白名单断点 12 处（如 AnalysisReportDetailView.vue:1837 1280px、AuthorizationView.vue:413 900px） | 同上门禁输出 | P3 |
| DS-03 | **z-index 无 token**：28 处裸值梯度 1→120（Dialog 50/51、Toast 60、ConfirmationDialog 100、虚拟滚动条 120），层级语义散落 | index.css:220 注释自认「现役最高是 100」但 vsb 层已是 120 | P2 |
| DS-04 | `--ws-main-width:474px`（tokens.css:90）**在 CSS 中无消费点**（仅测试断言）；`--ws-page-narrow-width` 未定义（PageFrame.vue:73 恒走 60rem 回退）；旧 ProjectSwitcher 的 330px token 残留 | tokens.css:88-95；PageFrame.vue:71-75 | P3 |
| DS-05 | FIGMA-SYNC.md 下半段色值记录未随 2026-11-06 V2 换色更新（仍写 accent #9B94FF 紫色系），存在文档漂移 | src/components/ui/FIGMA-SYNC.md:83-88 | P3 |

正面结论：**裸色值 0 条**（门禁 scripts/check-prism-tokens.js + tokens.test.ts 双主题对比度断言在跑）；组件内 hex 仅存于注释（如 Button.vue:96 注释 vs :103 实际 var(--accent-hover)）；唯一语义性覆盖是 MarkdownViewer.vue:186-190（压 vditor 第三方全局 reset，本体仍走 token）。

## 2. 组件库状态覆盖矩阵（94 组件 → DS 原语族）

完整矩阵见附录 A（本文末）。要点：

- **覆盖良好**：Button/IconButton（五变体+loading spinner+disabled+focus）、Input/PasswordInput/Textarea（hover/focus/disabled/error+aria-invalid）、Tabs（底部 2px accent 指示）、Tooltip、Toast（role=alert/status、hover 暂停、reduced-motion）、EmptyState（role=status）、Skeleton（reduced-motion 静止）、Alert（4 变体+dismissible）。
- **缺口**：
  - Select：**无 loading、无空态处理**（grep 0 命中）【P2】
  - Table 族 6 文件：纯 `<table>` 薄封装，**无 loading/empty/error 任何状态**【P1——约 10 个业务视图因此绕开组件手写原生表格】
  - DropdownMenu loading「待 API 扩展」、Popover Focus 态「待扩展」、Command Empty/Loading「待扩展」（FIGMA-SYNC.md:52-55 三处自我登记）
  - Label.vue / Separator.vue **全库无业务消费**（仅 design 页/未引用）【P3 死组件】
- 组合规范：**Pagination 组件完备但业务 0 使用**（所有列表一页全量）【见 04 交互审计】。

## 3. 重复组件排查（FIGMA-SYNC.md:70-79 自认「并存待归位收敛」）

| 重复组 | DS 口径 | 并行实现 | 实际消费方 | 处置建议 |
|---|---|---|---|---|
| SearchInput | ui/search-input | global/search/SearchInput | 后者仅 SearchPalette 自用 | 收敛：SearchPalette 改用 ui 版【P2】 |
| NotificationItem | ui/notification-item（**仅 design 页消费**） | global/notification/NotificationItem | NotificationRecord.vue | 删 ui 版或迁移【P2】 |
| HumanApprovalIndicator | ui 版（仅 DesignAiView） | global 版 | NotificationDetail.vue | 同上【P2】 |
| MenuItem | ui/menu-item（仅 DesignDataView） | global/usermenu/UserMenuItem | — | 同上【P3】 |
| CommandPalette | ui/command/Command（design 页 + DesignShellFrame） | global/search/SearchPalette（TopBar 接线） | — | 明确两者定位后归一【P2】 |
| ProjectSwitcher | global/project-switcher（Figma 06，480px） | 旧 shell/ProjectSwitcher **已删除** | TopBar 唯一接线（TopBar.vue:217） | 清理残留 330px token 与 FIGMA-SYNC.md:79「待清理」记录【P3】 |
| 模态 | ui/dialog/Dialog（reka） | 自研 ConfirmationDialog（Teleport，无焦点管理）+ 自研 SearchPalette（fixed） | 业务 25+ 文件 | 三套并存，遮罩/z/动画各自维护【P1，详见 04/06】 |
| 抽屉 | ui/sheet/Sheet（reka 模态） | ReviewDetailDrawer（自研非模态 720px）+ ContextPanel History（栏内覆盖） | review-center | 明确「模态 vs 非模态」两种语义后抽公共件【P2】 |
| Tooltip | ui/tooltip/Tooltip | shell/IconTooltip（asChild 触发器） | 壳内 | 合并为单组件+trigger 形态 prop【P3】 |
| Popover | ui/popover 封装 | NotificationDropdown/ProjectSwitcher/TeamSwitcher/UserMenu 直接 import reka PopoverRoot 自组 | — | 统一走封装【P3】 |
| EmptyState | ui/empty-state | components/viz/VizEmptyState | viz | 域内特例可保留，需登记【P3】 |

**判定：需要合并重建的是「模态与抽屉两条线」；其余重复组属清理级。**

## 4. 图标与字体

- 图标：lucide-vue-next ^1.0.0，201 处 import；iconify 0；例外为 4 个表单控件自绘 SVG（Select/Checkbox/Combobox/DropdownMenu 精确复刻 Figma）。**判定：统一**。
- 字体：全本地 woff2（fonts.css，无外部请求）；Inter latin 400/500 + IBM Plex Mono + MiSans 中文 56 段分片；字重收敛 400/500（避免假粗）；`--font-family-mono` 误用 4 处见 DS-01。**判定：达标**。

## 5. 主题机制

- data-theme 驱动；index.html:14-18 首帧防闪烁脚本；`aipm.theme` 持久化；ThemeToggle（顶栏）+ 设置页三态（dark/light/system，matchMedia 跟随 PersonalPreferencesSection.vue:51-71）。**判定：达标**。
- 深浅色对比度：tokens.test.ts:1-40 有 WCAG AA 自动断言；抽验未见红灯（详见 06）。

## 6. 第三方库依赖（package.json:35-56）

| 依赖 | 版本 | 用途 | 评价 |
|---|---|---|---|
| reka-ui | ^2.11.0 | 40 文件，全部浮层/选择类原语 | 唯一无头库，健康 |
| lucide-vue-next | ^1.0.0 | 图标 | 健康 |
| vditor | ^4.0.1 | Markdown 编辑/查看 | 全局样式侵入需覆盖（MarkdownViewer.vue:186-190），登记 |
| @antv/g6 | ^5.1.1 | viz 图可视化 | 健康 |
| tailwind-merge + clsx | — | 仅 cn() 工具 | 未引入 Tailwind 运行时 |
| element-plus/naive-ui 等 | 未安装 | — | 无平行 UI 库 |

## 7. Figma 同步

- FIGMA-SYNC.md 台账：41 组件组全部 ✅ 同步、6 组重同步登记、3 处 Figma 源异常处理记录；548 处 figma 痕迹；tokens.css 注释逐值对齐 Figma。
- 判定：**同步纪律优秀**，唯一漂移是 DS-05（台账下半段过时色值）。

## 8. 私有 CSS 规模（与 03 衔接）

- 业务 views（185 文件）私有 CSS 总 19,328 行；中位 80 行、P90 201 行、42 文件 >150 行、最大 470 行（AnalysisReportDetailView）。
- 100% scoped（仅 Combobox.vue:245 非 scoped，为 portal `:deep` 所需）。
- 判定：无工具类体系兜底下，>150 行的 42 个页面属**组件抽取欠账**，不阻塞发布但列入整改包（R-DS-03）。

## 9. 整改项汇总（并入 09 任务包）

| ID | 级别 | 项 | 分类 |
|---|---|---|---|
| DS-01 | P2 | 48 处未定义变量引用清零 | 必须整改 |
| DS-02 | P3 | 裸 px/断点收编 | 建议优化 |
| DS-03 | P2 | z-index token 化（--z-*) | 必须整改 |
| DS-04 | P3 | 死 token 清理（--ws-main-width 决定去留、narrow 宽度定义、330px 残留） | 建议优化 |
| DS-05 | P3 | FIGMA-SYNC.md 色值段刷新 | 建议优化 |
| DS-06 | P1 | 模态三套/抽屉两套归一 | 必须整改 |
| DS-07 | P2 | Select 空态/loading；Table 族状态位；四组「待扩展」落地 | 必须整改 |
| DS-08 | P2 | 6 组 DS/全局重复组件收敛 | 建议优化 |
| DS-09 | P3 | Label/Separator 死组件处置 | 建议优化 |
