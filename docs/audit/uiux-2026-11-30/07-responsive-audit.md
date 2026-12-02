# UIUX-01 · 07 分辨率与响应式验收报告

> **R1 修订（STALE-IMAGE）**：本章全部实测基于 2026-11-24 构建的 8092 旧镜像（落后代码 5 提交：79cdfc2b 字体/本地化 + 品牌 4 提交）。布局结构性结论（grid 列宽/断点缺失）不受影响；**溢出数值须按 R1-0（RUNTIME-05）重建部署后以 `evidence/scripts/` 复测刷新**。问题口径 = `10-issue-register-r1.md`。

> 方法：真实后端（127.0.0.1:8092，master HEAD 发布构建，mock 关闭）+ Playwright(msedge) 实测。
> 视口：1920×1080 / 1440×900 / 1280×800 / 1024×768；缩放仿真 125%/150%（布局视口=1440/zoom，DPR=zoom，等效 Chrome Ctrl+ 缩放）。
> 判定指标：`docOverflowX`（文档级横向溢出）、`mainOverflowX`（主区内容横向溢出）、`shellCols`（壳 grid 实际列宽）。数据源：`evidence/evidence.json`（**74 页 131 组合**：13 页×4 视口 + 9 页×3 视口 + 52 页×1 视口）+ `evidence/zoom-evidence.json`（7 页 × 125%/150%）。单视口页仅 1440×900 采样，跨视口结论仅适用于四视口页。
> 账号：uixaudit（Owner，TASKFLOW 项目真实数据）。

## 1. 壳四栏实测列宽

| 视口 | 实测 gridTemplateColumns | 主区宽 | 判定 |
|---|---|---|---|
| 1920×1080 | `232px 954px 446px 288px`（管理页 `232px 1688px`） | 954px | ✓ 四栏成立，主区充裕 |
| 1440×900 | `232px 474px 446px 288px`（管理页 `232px 1208px`；会话页 `232px 920px 288px`） | 474px | ✓ 与 token 一致；但主区最小宽不足（§3） |
| 1280×800 | `232px 314px 446px 288px` | **314px** | ✗ 违反 DR-C5「1280 保持四区、压缩留白」的可用性——主区仅 ~10 汉字宽，11 页内部横向溢出 |
| 1024×768 | `232px 58px 446px 288px`（管理页 `232px 792px`） | **58px** | ✗✗ 主区近不可用，22 页内部横向溢出；DR-C5 要求 1024「Context 默认可折叠、AI Chat 可扩展」**未实现**（壳零断点，LAY-01） |

**文档级横向溢出（docOverflowX）：全部视口全部页面 = false**（固定列 + `minmax(0,1fr)` 保证外层不溢出）——问题全部发生在**主区内部**（`.workspace-main-scroll` 内部横向滚动条）。

## 2. 主区内部横向溢出清单（mainOverflowX，44 组）

### 2.1 1440×900（设计基准视口）—— 8 组【P1·LAY-12】

| 页面 | mainScrollW / clientW | 内容类型 |
|---|---|---|
| /project/tasks/backlog | **785 / 474** | 5 列看板 `repeat(5,minmax(0,1fr))`（TasksBacklogView.vue:1070）|
| /project/tasks/readiness | **661 / 474** | 4 列就绪卡（:426）|
| /project/command-center | **610 / 474** | `1fr 264px` 双栏（:361）|
| /project/visualizations | **570 / 474** | 左 slots aside + 画布（:274）|
| /settings/personal/profile | **559 / 474** | SettingsAppFrame 双栏【LAY-11】|
| /settings/personal/preferences · notifications | **501 / 474** | 同上 |
| /project/discovery | **502 / 474** | `minmax(220px,300px)+1fr`（:493）|
| /project/tasks/relationships | **518 / 474** | `1fr auto 1fr auto 1fr` 五段（:365）|
| /project/tasks/planning/graph | **491 / 474** | 图 + 28% 侧栏（:675）|
| /settings/personal/security | **496 / 474** | 同 LAY-11 |

> 注：按 DR-C5 主区 518px 基线复核——785/661/610/570 仍超限；518/502/491/496/501/559 临界或超。**即回归 DR 基线也不解决本问题，必须做页面级窄容器适配。**

### 2.2 1280×800 —— 11 组

requirements 394/314 · requirement-detail 661/314 · execution 428/314 · collaboration-overview 340/314 · knowledge-kb 322/314 · design-analysis 377/314 · tasks-list 443/314 · tasks-backlog 785/314 · planning-graph 443/314 · planning-timeline 443/314 · task-detail 480/314 · command-center 530/314 · personal 323/314。

### 2.3 1024×768 —— 22 组

全部业务主区页（含 products 80/58、analysis 71/58、dashboard 160/58 等空态页；personal 达 1603/58）。管理类两列页不受影响（`232px 792px`，主区 792px 正常）。

## 3. 浏览器缩放 125% / 150%（zoom-evidence.json）

| 页面 | 125%（布局 1152×720） | 150%（布局 960×600） |
|---|---|---|
| dashboard | cols `232px 372px 446px 288px`，**无溢出** | cols `232px 182px 446px 288px`，**主区 182px，7 页内容溢出**（主区内容 232~785px） |
| command-center | 溢出 530/372 | 溢出 530/182 |
| requirements | 无溢出 | 394/182 |
| tasks-backlog | 785/372 | 785/182 |
| review-center | 无溢出 | 252/182 |
| projects | 无溢出 | 252/182 |
| team-members | 无溢出（两列布局 232/688） | 无溢出（232/560） |

结论：**125% 缩放可用（仅 backlog/总控台溢出）；150% 缩放下四栏不可用**（主区 182px）。管理类两列页在缩放下始终正常——再次证明「助手隐藏页更抗缩放」，与 LAY-11/R1-12 的选项 b 呼应。

## 4. 菜单/弹窗/表格行为核验

- 弹窗（Dialog sm/md/lg=352/448/496）：1440/1280/1024 均未超出视口（max-width 收缩生效）⌨️ palette-search/dialog-backlog-create 截图佐证。
- 表格：tasks-list 等表格页在 1280/1024 出现主区横向滚动（§2），表格可横向滚动操作（非裁切丢失）——判定「可操作但体验差」。
- 侧栏折叠能力（232→60）实测可用（sidebar-collapsed-1440x900.png，折叠后两列 `60px 1384px`）——折叠是窄视口下唯一手动逃生门。
- AI 面板遮挡业务内容：不遮挡（grid 并列非浮层）✓；但 1024 下主区 58px 等效于「被 AI 列+Context 挤没」（LAY-01）。

## 5. 移动端登记（任务书 §D 要求）

| 页面群 | 移动端判定 | 原因 |
|---|---|---|
| 全部壳内页面 | **不可用** | 无移动断点；四栏固定 1440 设计；index.html 禁缩放（A11Y-01） |
| 认证页（auth） | 部分可用 | bare 布局居中卡片，自然收缩 |
| 移动适配 | 本阶段不要求完整适配（任务书豁免） | 登记为发布后里程碑；建议先解 A11Y-01 + 壳断点 |

## 6. 结论

1. **1920/1440 两档**：布局成立；1440 主区最小宽不足是主要矛盾（LAY-12 八页溢出）。
2. **1280 档**：违反 DR-C5「压缩留白保持四区」——实际是「压没主区」；需壳断点收 Context。
3. **1024 档**：DR-C5 明确要求的「Context 默认折叠、AI Chat 可扩展」未实现；主区 58px 不可用。
4. **缩放**：125% 可用、150% 四栏崩坏（用户群含 150% 缩放使用者时不可接受）。
5. 修复优先级：R1-8（壳断点，DR-C5 已有条款）→ R1-12（页面窄容器适配）→ A11Y-01（解禁缩放）。
