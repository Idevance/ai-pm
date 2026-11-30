# UIUX-01 · Cognivance 前端 UI/UX 独立全面审计 · 总体报告

| 项 | 内容 |
|---|---|
| 审计对象 | `luqizheng/ai-pm` master（HEAD `7fc02cc7`；前端工作树与 HEAD 零差异，8092 运行镜像经 git diff 核验与 HEAD 一致） |
| 审计日期 | 2026-11-30 |
| 方法 | 代码级全量扫描（4 路并行盘点：路由/布局/设计系统/交互可访问性，共 ~215 view 文件、94 UI 组件、13,093 处 token 消费）+ 真实后端浏览器实测（full-dev 栈 127.0.0.1:8092 发布构建、mock 关闭；74 页 × 4 视口 + 125%/150% 缩放 + 交互态 + 双账号权限视角 + 可访问性探针；163 张截图） |
| 审计账号 | uixaudit（tenant_admin/团队 Owner/项目 Owner，审计专用附加账号）+ uixmember（member/无项目成员）——均为本地 full-dev 库可逆附加账号，未触碰 leo 账号 |
| 配套文档 | 01 清单 · 02 信息架构 · 03 布局 · 04 交互 · 05 设计系统 · 06 可访问性 · 07 响应式 · 08 视觉证据 · 09 整改任务包 |
| 问题总账 | **34 项**：必须整改 26（P0×2、P1×11、P2×13）· 建议优化 21 · 设计基线冲突 3 · 产品决策待确认 4 · 判定合理无需改动 6 |

## 〇、最终结论（一句话）

**当前 UI 达到「高于平均水平的工程化 UI 基线」，但未达到成熟企业级 SaaS 的发布标准**——组件纪律、token 门禁、语义化与 IME 防护是同规模项目中的上游水平；但**信息架构存在 1 处 P0 断裂、核心页面在 1440 设计基准下就有 8 页主区横向溢出、未保存保护完全缺位、权限过滤为零、以及一处与已确认 DR 直接冲突的布局基线**。按 09 任务包顺序整改（约 12~19 人日 + 一次裁决会）可达正式产品发布标准。

---

## 一、十个最终问题的回答

### 1. 当前 UI 是否达到成熟企业级 SaaS 的通用规范？

**未整体达到；骨架达标、细节与系统性缺口未达标。** 达标面：页面骨架纪律（PageFrame 69 处统一页头/操作区）、深浅双主题 + WCAG AA token 断言、图标与字体全本地统一、i18n 零硬编码（CI 门禁）、URL 状态持久化已成体系、危险操作确认覆盖 25+ 场景。未达标面见问题 3。

### 2. 哪些方面已经达标？

1. **设计系统纪律**（05）：裸色值 0、token 门禁 CI 化、313 token 双主题、Figma 同步台账 41 组件组全绿。
2. **组件状态覆盖**（04/05）：Button/IconButton/Input/Tabs/Toast/EmptyState/Skeleton 等九态主体齐备；EmptyState 使用 218 处。
3. **可访问性基础**（06）：reka-ui 承载模态焦点管理、图标按钮 aria-label TS 级强制、焦点环实测 14/15 步可见、对比度 token 级自动断言、59 文件 reduced-motion、AI 时间线 aria-live。
4. **交互安全**（04）：IME 组字防护（主链路）、提交防重复标准模式、两段式危险操作、失败不丢字（AI 重发）。
5. **信息架构骨架**（02）：六组侧栏 + projectScoped 过滤 + 项目切换守卫（DR-C6 合规）+ ⌘K。
6. **四栏壳的 DR-C8 已落地部分**（03）：AI Chat 446 常驻、Context 288 四 Tab + History Drawer、52px TopBar、专注模式快照恢复、会话页三列特例——实测与裁决一致。

### 3. 哪些方面存在严重问题？

| # | 问题 | 级别 | 证据 |
|---|---|---|---|
| 1 | **/feeds 路由未注册**：信息流域整体断裂，详情页返回键落 404，完整实现的 FeedsView 成孤儿 | P0 | 02/IA-01 |
| 2 | **未保存保护全缺位**：全仓 0 处路由离开守卫；三选一对话框组件已建但只在设计原型页接线 | P0 | 04/IC-01 |
| 3 | **1440 设计基准下 8 个核心页主区横向溢出**（看板 785/474、就绪 661/474、总控台 610/474 等）；1280 主区 314px、1024 主区 **58px**；壳层零断点，DR-C5 的 1280/1024 条款未实现 | P1 | 03/LAY-12、07 |
| 4 | **权限过滤完全缺位**：菜单/路由零过滤，member 可见管理组；auth store permissions 死数据；403 页无守卫送达；不可见项目呈现误导（「还没有项目」/「稍后重试」）；原始异常文案直达用户 | P1 | 02/IA-03、RUNTIME-03/04 |
| 5 | **浮层焦点管理三套并存且自研套件无焦点管理**：ConfirmationDialog（勾选框摆设+无 trap）、SearchPalette（aria-modal 无 trap）、ReviewDetailDrawer（手动 Escape） | P1 | 04/IC-02、06/A11Y-02/03 |
| 6 | **AI 面板无停止生成**；时间线无自动滚底 | P1/P2 | 04/IC-04/05 |
| 7 | **viewport 禁用缩放**（maximum-scale=1.0, user-scalable=0）+ 需求页时间戳用禁用色（3.12~3.61:1 < 4.5） | P1/P2 | 06/A11Y-01/11 |
| 8 | **品牌标题未随 rebrand 更新**（"AI R&D Workspace" ≠ Cognivance）且 SPA 不更新 document.title | P1 | RUNTIME-01 |
| 9 | Table/Select 无 loading/empty/error 状态位；Pagination 组件零使用 | P1/P2 | 04/IC-06/07 |
| 10 | 个人设置四页 1440 下主区溢出（LAY-11）；设置域两套页框混用（LAY-05） | P1/P2 | 03 |

### 4. 哪些设计决策与实际代码不一致？

1. **DR-C5/DR-C8 四栏宽度**：文档 188/518/446/288 vs 代码/契约测试 232/474/446/288（layout.test.ts:53-56 锁定了漂移值）——迁移项「232→188、1fr→518」未执行，且测试把现状固化。**这是本审计发现的唯一「已确认裁决 vs 代码」冲突**，需产品负责人拍板（09/R2-1）。注意：即便回归 518px 主区，现有 8 个页面（785/661/610/570）仍装不下——两案都必须先做页面窄容器适配。
2. index.html title「AI R&D Workspace」vs WP-COGNIVANCE-REBRAND-01 品牌统一（已完成三仓）——漏改。
3. FIGMA-SYNC.md:83-88 色值段仍是换色前的紫色系 accent 记录——文档漂移。
4. 路由注释声称 /project/visualizations 入口=右栏 Graph 页签，实现是内嵌不导航——注释与实现不符。
5. index.css:31-32 注释的列宽算术自相矛盾（966/518 vs 474）——文档注释未随基线更新。

### 5. 是否需要重新设计全局导航？

**不需要推倒重来，需要一次收敛。** 六组侧栏骨架正确；要做的三件事：① 补 /feeds 入口（P0）；② 裁决 auxiliary 八页（/dashboard、/project/products、认知域两页、/project/analysis 等 ⌘K-only）的可见入口——建议至少把团队看板与认知域提升或挂总控台卡片；③ 权限过滤接入。详见 02 §4 建议导航树（纯入口补全，非重设计）。

### 6. 是否需要重新设计应用壳？

**不需要。** 壳的 grid 契约、data-* 属性同步、可见性单源（use-shell-chrome）、专注模式、会话页特例均正确且有测试锁定。需要的不是重设计而是：壳层断点（1024/1280 行为，DR-C5 本来就有条款）+ LAY-00 宽度基线拍板。四栏结构本身经实测在 1440/1920 成立。

### 7. 是否需要建立七种页面模板？

**需要「文档化」而非「新建」。** 七类模板（Dashboard/List+Detail/Board/Document/Settings/AI Collab/Review）在代码中已事实存在且主流一致；缺的是：① 模板规范文档（每类页面的页头/筛选/操作位/滚动模型约定）；② 两处违背者收敛——设置域两套页框混用（LAY-05）、协作域 320px 右栏与壳 288px 双口径（LAY-06）。不建议为统一而破坏合理的业务差异（如看板 5 列、时间线、依赖图的内部滚动是合理特例）。

### 8. 哪些组件需要合并或重建？

**必须合并/重建（P1/P2）**：
1. ConfirmationDialog → 基于 reka 重建（获得焦点管理），勾选框接状态；
2. 模态/抽屉三套归一（Dialog/ConfirmationDialog/SearchPalette 一条线；Sheet/ReviewDetailDrawer/History Drawer 一条线）；
3. Table 族补状态位后收编约 10 个手写原生表格；
4. Select 补空态/loading。

**清理级（P2/P3）**：SearchInput、NotificationItem、HumanApprovalIndicator、MenuItem、Command 五组 DS/全局重复对；Label/Separator 死组件；旧 ProjectSwitcher 残留 token。完整清单见 05 §3。

### 9. 哪些页面需要重新设计？

**整页重设计：0 个。** 需要定向整改的页面（非重设计）：
- 主区溢出 8 页（tasks-backlog/readiness/command-center/visualizations/discovery/relationships/planning-graph/settings 四页）——窄容器适配；
- 需求域组件元数据色修正（A11Y-11，5 处 CSS）；
- AdminAnnouncementsView（确认+toast 补齐）；
- /notifications 与 /project/visualizations 的去留裁决（IA-05/07）；
- member 视角错误态文案（RUNTIME-03/04）。

### 10. 按什么顺序整改，才能以最小代价达到正式产品发布标准？

```text
第 1 步（~3-5 人日）  R1 批次：12 组 P0/P1 缺陷修复，全部无需裁决
                      → IA-01 feeds 路由、IC-01 未保存守卫、R1-4 浮层焦点、
                        IC-04 AI 停止、IC-07 Table/Select 状态、A11Y-01/04/05/06/07/11、
                        LAY-01 壳断点、LAY-11/12 主区溢出适配、RUNTIME-01/02/03/04、IC-12/13/15/20/21
第 2 步（半天）       裁决会：R2-1 四栏基线（188/518 vs 232/474）、R2-2 auxiliary 入口、
                      R2-4 通知占位、R2-5 四域边界、R2-3 权限可见范围
第 3 步（~5-8 人日）  R2 裁决落地 ∥ R3 组件收敛（DS-01/03/06/07/08、LAY-05/10、IC-08/18/19）
第 4 步（发布后）     R4 打磨（面包屑派生、Skeleton 推广、分页、选中持久化等 21 项建议优化）
```

总投入估算 **12~19 人日 + 一次裁决会**。第 1 步完成后即可解除全部发布阻断项。

---

## 二、审计边界与诚实声明

1. **本报告不宣布产品 UI 验收通过。** 终态为：
   ## `READY FOR INDEPENDENT UI/UX REVIEW`
2. 本机可看渲染产物的复核人应对照 08 截图索引人工复核视觉细节；本审计的布局/溢出/对比度结论均以程序化实测数值为据（evidence.json / zoom-evidence.json / a11y.json）。
3. 空态如实记录：产品、分析报告、团队产品等页面在本环境无种子数据，截图为真实空态，未注入虚构数据。
4. 环境说明：审计期间为使真实数据可见，在本地 full-dev 库为 uixaudit 补了 team_member/project_member 行（对齐 leo 既有行），并新建 uixmember member 视角账号；两者均可逆（DELETE 即回收），未修改任何业务表数据、未触碰 leo 账号。pm-api/.env 等均未改动。
5. 本阶段未修改任何业务代码（任务书 §二.8）；所有发现均在 09 任务包中，等待裁决与排期。
