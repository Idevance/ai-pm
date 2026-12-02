# UIUX-01 · Cognivance 前端 UI/UX 独立全面审计 · 总体报告

> **R1 修订（2026-11-30，独立复审收敛）**：五项产品裁决已落定（详见 `11-independent-review-r1.md`）；问题唯一口径移至 `10-issue-register-r1.md`（原"34 项"头条数字有误）；品牌"缺陷"经对码证伪、改立 RUNTIME-05（部署镜像陈旧）；整改计划以 `12-remediation-plan-r1.md` 为准。本文保留原始结论框架，冲突处以 R1 三文档为准。
> **R1-0 复测（2026-11-30）**：STALE-IMAGE 全集已在独立审计环境（`7fc02cc7` 源码构建镜像，隔离 compose 栈，RUN_ID `uixr10-1796018050497-jrtery`）复测完成——LAY-11 四页 CONFIRMED（数值逐位一致）、LAY-12 四页 CONFIRMED + 三页受测条件 NOT_REPRODUCED（原数据体量不可复得，历史记录保留）、LAY-01 壳层观测与缩放观测 CONFIRMED、RUNTIME-02 PARTIALLY（2×401→1×401）、RUNTIME-03/04 CONFIRMED、RUNTIME-05 审计环境部分解除（产品部署 NOT VERIFIED 维持）；另录得新观测 2 项（NEW-R1-0-1/2）。详见 `r1-0/WP-UIUX-01-R1-0-RETEST-REPORT.md`。

| 项 | 内容 |
|---|---|
| 审计对象 | **静态代码审计**：`luqizheng/ai-pm` master HEAD `7fc02cc7`（前端工作树与 HEAD 零差异）。**浏览器实测**：full-dev 8092 运行镜像——构建于 2026-11-24 17:43+08（≈`f083f971`），**落后代码基线 5 个提交，两者不一致**；原「git diff 核验与 HEAD 一致」的表述有误（该核验只证明提交区间干净，不能证明镜像与源码一致，见 11 §三）。镜像与代码的差距项须在 **R1-0 更新审计环境后重新实测** |
| 审计日期 | 2026-11-30 |
| 方法 | 代码级全量扫描（4 路并行盘点：路由/布局/设计系统/交互可访问性，共 ~215 view 文件、94 UI 组件、13,093 处 token 消费）+ 真实后端浏览器实测（full-dev 栈 127.0.0.1:8092 —— **2026-11-24 构建的旧镜像，非代码基线 HEAD 构建**，mock 关闭；**74 页 131 个页面-视口组合**——13 页×4 视口 + 9 页×3 视口 + 52 页×1 视口，0 失败；另有缩放 7 页×2、交互态 11 场景、双账号权限视角 4、登录流程 3；截图共 163 张） |
| 审计账号 | uixaudit（tenant_admin/团队 Owner/项目 Owner，审计专用附加账号）+ uixmember（member/无项目成员）——均为本地 full-dev 库可逆附加账号，未触碰 leo 账号。**R1-FIX1：两账号口令已于 2026-11-30 本地轮换（旧口令失效），脚本经 `UIUX_*_PASSWORD` 环境变量注入，明文凭据不入仓** |
| 配套文档 | 01 清单 · 02 信息架构 · 03 布局 · 04 交互 · 05 设计系统 · 06 可访问性 · 07 响应式 · 08 视觉证据 · 09 整改任务包 |
| 问题总账 | 唯一口径见 `10-issue-register-r1.md`：**66 个唯一问题**（P0=1、P1=12、P2=28、P3=23，另 2 项已证伪撤销）+ 6 项确认合理（AFF）；必须整改 25 · 建议优化 34 · 产品裁决 5（均已裁决/待落地） · 无需修改 8；NEEDS EVIDENCE 5（RUNTIME-02 经 R1-0 复测取得部分实测证据后移出清单 → PARTIALLY_REPRODUCED，仍开放）；**产品 Release Gate=是 12 项**（RUNTIME-05 已拆分为审计环境验收门槛，不计产品 Gate） |

## 〇、最终结论（一句话）

**当前 UI 达到「高于平均水平的工程化 UI 基线」，但未达到成熟企业级 SaaS 的发布标准**——组件纪律、token 门禁、语义化与 IME 防护是同规模项目中的上游水平；但**信息架构存在 /feeds 死链、核心页面在 1440 设计基准下主区横向溢出（【STALE-IMAGE】2026-11-24 旧镜像观测 → R1-0 已复测：LAY-11 四页 CONFIRMED、LAY-12 四页 CONFIRMED + 三页受测条件 NOT_REPRODUCED〔ORIGINAL-CONDITION-UNAVAILABLE，原数据体量不可复得，历史记录保留，非已修复〕；LAY-01 壳层几何观测与 125%/150% 仿真缩放复测亦 CONFIRMED）、未保存保护完全缺位、权限过滤为零、以及四栏实现与正式 DR 基线（188/518，已裁决）的偏差**。按 `12-remediation-plan-r1.md` 顺序整改可达正式产品发布标准（R1 发布阻断 12 项产品 Gate（另含 R1-0 审计环境门槛）→ R2 裁决落地 → R3/R4）。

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
6. **四栏壳的 DR-C8 已落地部分**（03）：AI Chat 446 常驻、Context 288 四 Tab + History Drawer、52px TopBar、专注模式快照恢复、会话页三列特例——实测与裁决一致（grid 列宽为 token 契约，代码级；实测于旧镜像）。

### 3. 哪些方面存在严重问题？

> 本表为**摘要**；所有问题的唯一权威等级/分类以 `10-issue-register-r1.md` 为准，本文不再维护独立分级。

| # | 问题 | 级别（=主表） | 证据 |
|---|---|---|---|
| 1 | **/feeds 路由未注册**：信息流域整体断裂，详情页返回键落 404，完整实现的 FeedsView 成孤儿 | P1（主表 IA-01；若 V1 验收将信息流列核心流程则升 P0） | 02/IA-01 |
| 2 | **未保存保护全缺位**：全仓 0 处路由离开守卫；三选一对话框组件已建但只在设计原型页接线 | P0 | 04/IC-01 |
| 3 | **1440 设计基准下 8 个核心页主区横向溢出**（看板 785/474、就绪 661/474、总控台 610/474 等）——**【STALE-IMAGE】2026-11-24 旧镜像观测，待 R1-0 复测**（→ R1-0 已复测：LAY-11 CONFIRMED；LAY-12 4/7 CONFIRMED、3 页受测条件 NOT_REPRODUCED）；1280 主区 314px、1024 主区 **58px**（同上，→ R1-0 复测 CONFIRMED，列宽逐位一致）；壳层零断点（代码级结论，不受镜像影响），DR-C5 的 1280/1024 条款未实现 | P1 | 03/LAY-12、07 |
| 4 | **权限过滤完全缺位**：菜单/路由零过滤，member 可见管理组；auth store permissions 死数据；403 页无守卫送达；不可见项目呈现误导（「还没有项目」/「稍后重试」）；原始异常文案直达用户 | P1 | 02/IA-03、RUNTIME-03/04 |
| 5 | **浮层焦点管理三套并存且自研套件无焦点管理**：ConfirmationDialog（勾选框摆设+无 trap）、SearchPalette（aria-modal 无 trap）、ReviewDetailDrawer（手动 Escape） | P1 | 04/IC-02、06/A11Y-02/03 |
| 6 | **AI 面板无停止能力**（前端停止轮询可先行；服务端取消/Runner 终止未核证=NEE，UI 语义须与实际行为一致）；时间线无自动滚底 | P1（IC-04）/ P2（IC-05） | 04/IC-04/05 |
| 7 | **viewport 禁用缩放**（maximum-scale=1.0, user-scalable=0）+ 需求页时间戳用禁用色（3.12~3.61:1 < 4.5） | P1/P2 | 06/A11Y-01/11 |
| 8 | **审计环境镜像陈旧**：full-dev 8092 运行 11-24 构建（早于 rebrand 等 5 提交），品牌/标题"缺陷"经对码证伪（代码已 Cognivance）；**属审计环境验收门槛（R1-0），不计产品 Release Gate**——产品部署是否陈旧 NOT VERIFIED；实测证据基线因此落后代码 | P1（审计环境门槛） | RUNTIME-05（R1 新立；RUNTIME-01A/B 撤销） |
| 9 | Table/Select 无 loading/empty/error 状态位（P2，DS-07）；Pagination 组件零使用（P3 待规模验证，IC-06） | P2 / P3（=主表） | 04/IC-06/07、05/DS-07 |
| 10 | 个人设置四页 1440 下主区溢出（P1，LAY-11，STALE-IMAGE 待复测 → R1-0 复测 CONFIRMED）；设置域两套页框混用（P2，LAY-05） | P1 / P2（=主表） | 03 |

### 4. 哪些设计决策与实际代码不一致？

1. **DR-C5/DR-C8 四栏宽度**：【R1 已裁决】188/518/446/288 为唯一正式基线；代码/契约测试的 232/474/446/288（layout.test.ts:53-56 固化）登记为**实现偏差**（主表 LAY-00，P1/必须整改/R2 回归）。注意：即便回归 518px 主区，现有溢出页面（785/661/610/570，【STALE-IMAGE】旧镜像观测值）仍装不下——页面窄容器适配（LAY-11/12）独立于基线回归，两者都要做。
2. index.html title 品牌「漏改」——**【已证伪撤销，RUNTIME-01A/B】**：代码早已统一 Cognivance（index.html:11、locales auth/shell、TopBar 品牌图均已是 Cognivance）；「AI R&D Workspace」观测来自 **2026-11-24 陈旧运行镜像**，属部署陈旧（RUNTIME-05，审计环境验收门槛），**不是当前代码缺陷**，不列入任何问题等级。
3. FIGMA-SYNC.md:83-88 色值段仍是换色前的紫色系 accent 记录——文档漂移。
4. 路由注释声称 /project/visualizations 入口=右栏 Graph 页签，实现是内嵌不导航——注释与实现不符。
5. index.css:31-32 注释的列宽算术自相矛盾（966/518 vs 474）——文档注释未随基线更新。

### 5. 是否需要重新设计全局导航？

**不需要推倒重来，需要一次收敛。** 六组侧栏骨架正确；要做的三件事：① 补 /feeds 入口（P1，主表 IA-01）；② auxiliary 八页入口——【已裁决】按 11 §R2-2 矩阵落地：侧栏仅提升团队看板/任务/设计三项，其余挂父级卡片/页签；③ 权限过滤接入（R1 门禁）。详见 02 §4 建议导航树（纯入口补全，非重设计）。

### 6. 是否需要重新设计应用壳？

**不需要。** 壳的 grid 契约、data-* 属性同步、可见性单源（use-shell-chrome）、专注模式、会话页特例均正确且有测试锁定。需要的不是重设计而是：壳层断点（1024/1280 行为，DR-C5 本来就有条款）+ LAY-00 宽度基线回归（R1 已裁决 188/518）。四栏结构在 1440/1920 成立（grid 列宽为 token 契约=代码级结论；旧镜像实测数值一致，STALE-IMAGE 以 R1-0 复测为准 → R1-0 已复测：1920=232/954/446/288、1440=232/474/446/288 逐位一致 CONFIRMED；另 1440 /personal 主区录得 +2px 新增微溢出，见 r1-0 报告 §5 NEW-R1-0-1）。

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
- 主区溢出 8 页（tasks-backlog/readiness/command-center/visualizations/discovery/relationships/planning-graph/settings 四页）——【STALE-IMAGE】**2026-11-24 旧运行镜像的历史观测结果**，待 R1-0 更新审计环境后复测（→ R1-0 已复测：settings 四页+backlog/readiness/relationships/planning-graph 八页 CONFIRMED 维持；command-center/visualizations/discovery 受测条件 NOT_REPRODUCED，历史记录保留）——整改方向为窄容器适配；
- 需求域组件元数据色修正（A11Y-11，5 处 CSS）；
- AdminAnnouncementsView（确认+toast 补齐）；
- /notifications 与 /project/visualizations 的去留裁决（IA-05/07）；
- member 视角错误态文案（RUNTIME-03/04）。

### 10. 按什么顺序整改，才能以最小代价达到正式产品发布标准？

```text
第 1 步（~3-5 人日）  R1 批次：12 项产品 Gate + R1-0 审计环境镜像更新（共 13 任务，均无需再裁决）
                      → R1-0 镜像更新+复测（RUNTIME-05，解除 STALE-IMAGE）、
                        IA-01 feeds 路由、IC-01 未保存守卫、IC-02/A11Y-02 浮层焦点、
                        IC-04 停止轮询（语义一致）、LAY-01 壳断点、LAY-11/12 溢出适配、
                        IA-03 权限过滤、RUNTIME-03/04、A11Y-01 缩放解禁、A11Y-11 对比度
                      （DS-07、IC-12/13/15/16/20/21 等按主表归 R3，见 12 计划）
第 2 步（已完成）     裁决：R2-1 四栏基线=188/518、R2-2 auxiliary 矩阵、R2-3 notifications、R2-4 边界（残留 D1~D3）、R2-5 权限矩阵（见 11 §二）
                      R2-4 通知占位、R2-5 四域边界、R2-3 权限可见范围
第 3 步（~5-8 人日）  R2 裁决落地 ∥ R3 组件收敛（DS-01/03/06/07/08、LAY-05/10、IC-08/18/19）
第 4 步（发布后）     R4 打磨（面包屑派生、Skeleton 推广、分页、选中持久化等 21 项建议优化）
```

总投入估算 **12~19 人日**。裁决会已完成（R1 五项裁决落定，见 11 §二）；最终任务清单、依赖与门禁以 `12-remediation-plan-r1.md` 为准：R1 = 12 项产品发布阻断 Gate + R1-0 审计环境门槛（前置），**R1 完成 ≠ 所有 P1 解除**（IA-02/LAY-00 属 R2）。

---

## 二、审计边界与诚实声明

1. **本报告不宣布产品 UI 验收通过、WCAG 2.2 AA 全站通过或 R1 已通过验收。** 终态为：
   ## `READY FOR INDEPENDENT REVIEW`
2. 本机可看渲染产物的复核人应对照 08 截图索引人工复核视觉细节；本审计的布局/溢出/对比度结论均以程序化实测数值为据（原始 JSON 与复现脚本已入库 `evidence/`）；**实测数值基线为 2026-11-24 构建的部署镜像（落后代码 5 提交）**，标 STALE-IMAGE 项以 R1-0 复测为准；WCAG 结论为抽样验证而非全站判定（11 §五）。
3. 空态如实记录：产品、分析报告、团队产品等页面在本环境无种子数据，截图为真实空态，未注入虚构数据。
4. 环境说明：审计期间为使真实数据可见，在本地 full-dev 库为 uixaudit 补了 team_member/project_member 行（对齐 leo 既有行），并新建 uixmember member 视角账号；两者均可逆（DELETE 即回收），未修改任何业务表数据、未触碰 leo 账号。pm-api/.env 等均未改动。
5. 本阶段未修改任何业务代码（任务书 §二.8）；所有发现均在 09 任务包中，等待裁决与排期。
