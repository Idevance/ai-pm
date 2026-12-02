# UIUX-01-R1 · 10 唯一问题主表（Issue Register）

> 本文件是 UIUX-01 全部问题的**唯一权威登记**。其他章节引用问题一律指向本表主 ID。
> 代码基线：`7fc02cc7`（审计对象）；文档基线：`3e5e56d3`；本表为独立复审 R1 修订产物（2026-11-30）。
> Severity（P0~P3）与 Classification（必须整改/建议优化/产品裁决/无需修改）是**两个独立维度**；Release Gate 与 Phase 亦独立。
> `NEE` = NEEDS EVIDENCE（证据不足项，禁止当已验证结论引用）。`STALE-IMAGE` = 实测数值来自 2026-11-24 构建的旧镜像（见 evidence/README.md），需复测。
> **R1-0 复测（2026-11-30，RUN_ID `uixr10-1796018050497-jrtery`）已完成**：STALE-IMAGE 项已在 `7fc02cc7` 独立审计环境复测（隔离 compose 栈 + 基线源码构建镜像，证据链见 `r1-0/WP-UIUX-01-R1-0-ENV-BUILD.md`）。复测为**追加式登记**，不改历史数值/等级：LAY-11 **CONFIRMED**（四页数值逐位一致）；LAY-12 **4 页 CONFIRMED（backlog 736/readiness 637/relationships 596/planning-graph 487）+ 3 页受测条件 NOT_REPRODUCED（command-center/visualizations/discovery，原数据体量不可复得，历史记录保留）**；RUNTIME-02 **PARTIALLY**（2×401→1×401，仍存在）；RUNTIME-03/04 **CONFIRMED**（文案逐字一致）；RUNTIME-05 **审计环境部分解除**（部署 ≥7fc02cc7 且 SHA 在案；产品部署维持 NOT VERIFIED）。详见 `r1-0/WP-UIUX-01-R1-0-RETEST-REPORT.md`（含新观测 NEW-R1-0-1/2）。

## §1 统计总览（可复算）

| 维度 | 值 |
|---|---|
| 原始"34 项"头条数字 | **错误数字**（无口径支撑，见 §4 对账） |
| 去重后真实问题数 | **66**（含 2 项已证伪撤销；有效问题 64） |
| 确认合理无需改动（AFF） | **6**（单独记录，不计入问题） |
| 登记总记录数 | 72 = 66 问题 + 6 AFF（历史口径保留；**R1-0 起新增 §2.8 新观测 2 条**，独立编号 NEW-R1-0-1/2，不计入上述历史口径） |
| P0 / P1 / P2 / P3 | **1 / 12 / 28 / 23**（另：已证伪撤销 2） |
| 必须整改 / 建议优化 / 产品裁决 / 无需修改 | **25 / 34 / 5 / 8**（按 72 记录计；无需修改 8 = AFF 6 + 已证伪 2） |
| NEEDS EVIDENCE | **5**（IC-04、IA-06、DS-01、A11Y-08、A11Y-10）——RUNTIME-02 经 R1-0 复测取得部分实测证据（1×401 复现），移出 NEE 清单 → PARTIALLY_REPRODUCED（仍开放，P3/R4，见 §2.6） |
| Release Gate = 是 | **12**（全部属 R1）：IA-01、IA-03、LAY-01、LAY-11、LAY-12、IC-01、IC-02、IC-04、A11Y-01、A11Y-02、A11Y-11、RUNTIME-04。**RUNTIME-05 为审计环境验收门槛（R1-FIX1 拆分），不计入产品 Release Gate**——产品侧是否陈旧 NOT VERIFIED |
| Phase 分布（66 问题） | R1=15 · R2=7 · R3=20 · R4=22 · 无 phase（已证伪）=2 |

## §2 主表（按类）

### 2.1 信息架构 IA（11）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| IA-01 | /feeds 路由未注册，信息流域断裂+详情页死链 | P1 | 必须整改 | R1 | 是 | — |
| IA-02 | auxiliary 八页仅 ⌘K 可达（入口裁决落地） | P1 | 产品裁决（已裁决） | R2 | 否 | — |
| IA-03 | 权限过滤缺位：菜单/路由零过滤 | P1 | 必须整改 | R1+R2 | 是 | — |
| IA-04 | 面包屑无全局派生、同层口径漂移 | P2 | 建议优化 | R4 | 否 | — |
| IA-05 | /notifications 侧栏入口指向占位页 | P2 | 产品裁决（已裁决） | R2 | 否 | — |
| IA-06 | KB/PC/项目认知/产品认知/Analysis 边界混乱 | P2 | 产品裁决（部分裁决） | R2 | 否 | NEE |
| IA-07 | /project/visualizations 孤立页（零入口） | P2 | 产品裁决 | R2 | 否 | — |
| IA-08 | TeamDomainTabs/ProductTabs 与侧栏双轨 | P3 | 建议优化 | R4 | 否 | — |
| IA-09 | /inbox 遗留路径字面量 | P3 | 建议优化 | R4 | 否 | — |
| IA-10 | 项目上下文不进 URL 路径（?project_id 深链脆弱） | P2 | 产品裁决 | R2 | 否 | — |
| IA-12 | 不可访问项目仍渲染项目导航分组 | P3 | 建议优化 | R1 | 否 | — |

### 2.2 布局 LAY（14）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| LAY-00 | 四栏实现偏差 232/474 vs 正式基线 188/518（已裁决回归） | P1 | 必须整改 | R2 | 否 | — |
| LAY-00B | index.css 列宽注释算术自相矛盾 | P3 | 建议优化 | R2 | 否 | — |
| LAY-01 | 壳层零断点：1280 主区 314px、1024 主区 58px；DR-C5 1024 条款未实现 | P1 | 必须整改 | R1 | 是 | — |
| LAY-02 | ProjectCreateView 独有 1700px 断点 | P3 | 建议优化 | R3 | 否 | — |
| LAY-03 | 页内多栏宽度全部硬编码（320/264/32%/5fr/7fr） | P2 | 建议优化 | R3 | 否 | — |
| LAY-04 | AnalysisReportDetailView 私有 CSS 470 行（全库最大） | P3 | 建议优化 | R4 | 否 | — |
| LAY-05 | 设置域两套页框混用（SettingsAppFrame vs PageFrame） | P2 | 建议优化 | R3 | 否 | — |
| LAY-06 | 页内右栏 320px 与壳 Context 288px 双口径 | P3 | 建议优化 | R4 | 否 | — |
| LAY-07 | 滚动模型双轨：壳级唯一滚动容器 vs 6 页内部滚动 | P2 | 建议优化 | R3 | 否 | — |
| LAY-08 | 壳页无内容最大宽度；narrow 变体死配置 | P3 | 建议优化 | R4 | 否 | — |
| LAY-09 | CollaborationFrame 九页签无页头 actions | P3 | 建议优化 | R4 | 否 | — |
| LAY-10 | 页面断点值散布（1700/1280/1100/900/880/640）不成体系 | P2 | 建议优化 | R3 | 否 | — |
| LAY-11 | 个人设置四页 1440 主区横向溢出（559/496/501/501 > 474） | P1 | 必须整改 | R1 | 是 | STALE-IMAGE → **R1-0 复测 CONFIRMED**（四页数值逐位一致，见 r1-0 报告 §3.1） |
| LAY-12 | 1440 下 7 个核心业务页主区横向溢出（看板 785/474 等） | P1 | 必须整改 | R1 | 是 | STALE-IMAGE → **R1-0 复测：4 页 CONFIRMED（736/637/596/487）+ 3 页受测条件 NOT_REPRODUCED**（command-center/visualizations/discovery，原数据体量不可复得，历史数值保留；见 r1-0 报告 §3.2） |

### 2.3 交互 INT（19）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| IC-01 | 未保存变更保护全缺位（守卫 0 处；组件已建仅原型页接线） | P0 | 必须整改 | R1 | 是 | — |
| IC-02 | ConfirmationDialog：勾选框无状态绑定 + 无 trap/Escape/初始焦点/还焦 | P1 | 必须整改 | R1 | 是 | — |
| IC-04 | AI 面板无停止能力（前端停止轮询可先行；服务端取消生成与 Runner 终止未核证=NEE） | P1 | 必须整改 | R1 | 是 | NEE |
| IC-05 | AI 时间线无新消息自动滚底 | P2 | 建议优化 | R4 | 否 | — |
| IC-06 | Pagination 组件业务零使用（列表全量渲染） | P3 | 建议优化 | R4 | 否 | — |
| IC-08 | Toast 同屏仅 1 条新替旧（批量操作丢消息） | P2 | 建议优化 | R3 | 否 | — |
| IC-09 | Skeleton 仅 5 页使用，其余 27 处纯文本 loading | P3 | 建议优化 | R4 | 否 | — |
| IC-10 | 表单校验自研轮子重复（无统一校验层） | P3 | 建议优化 | R4 | 否 | — |
| IC-11 | 提交后聚焦首错仅登录页实现 | P2 | 建议优化 | R4 | 否 | — |
| IC-12 | 必填星号 aria-hidden，读屏不可感知（≡A11Y-05） | P2 | 必须整改 | R3 | 否 | — |
| IC-13 | RequirementCreateDialog 提交无 loading 防重复 | P2 | 必须整改 | R3 | 否 | — |
| IC-15 | 公告 publish/revoke 无确认且无反馈（≡IC-14） | P2 | 必须整改 | R3 | 否 | — |
| IC-16 | 无 Skip to content（≡A11Y-04） | P2 | 必须整改 | R3 | 否 | — |
| IC-17 | 列表选中/筛选跨刷新不持久化 | P3 | 建议优化 | R4 | 否 | — |
| IC-18 | 133 处 `catch {}` 静默（可诊断性缺口） | P2 | 建议优化 | R3 | 否 | — |
| IC-19 | 高频列表筛选/排序不进 URL | P2 | 建议优化 | R4 | 否 | — |
| IC-20 | Ctrl+Enter 提交路径无 IME isComposing 防护 | P2 | 必须整改 | R3 | 否 | — |
| IC-21 | setLocale 不更新 html lang（≡A11Y-06） | P2 | 必须整改 | R3 | 否 | — |
| IC-22 | 无全局 reduced-motion 兜底规则 | P3 | 建议优化 | R4 | 否 | — |

### 2.4 设计系统 DS（9）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| DS-01 | 48 处未定义 token 变量引用 | P2 | 必须整改 | R3 | 否 | NEE |
| DS-02 | 裸 px 35 处 + 非白名单断点 12 处 | P3 | 建议优化 | R4 | 否 | — |
| DS-03 | z-index 无 token（28 处裸值；仅 1 处潜在层叠冲突） | P3 | 建议优化 | R3 | 否 | — |
| DS-04 | 死 token（--ws-main-width 无消费、narrow 宽未定义、330px 残留） | P3 | 建议优化 | R2 | 否 | — |
| DS-05 | FIGMA-SYNC.md 色值段未随 V2 换色更新 | P3 | 建议优化 | R4 | 否 | — |
| DS-06 | 模态三套/抽屉两套并存（架构收敛；含 ReviewDetailDrawer 定向整改） | P2 | 必须整改 | R3 | 否 | — |
| DS-07 | Table/Select 无 loading/empty/error 状态位（≡IC-07） | P2 | 必须整改 | R3 | 否 | — |
| DS-08 | 6 组 DS/全局重复组件并存 | P2 | 建议优化 | R3 | 否 | — |
| DS-09 | Label/Separator 死组件 | P3 | 建议优化 | R4 | 否 | — |

### 2.5 可访问性 A11Y（7）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| A11Y-01 | viewport meta 禁用捏合缩放（index.html:8-9） | P1 | 必须整改 | R1 | 是 | — |
| A11Y-02 | SearchPalette aria-modal 无焦点陷阱、关闭不还焦 | P1 | 必须整改 | R1 | 是 | — |
| A11Y-07 | SPA 路由切换无焦点迁移/页面宣告 | P2 | 必须整改 | R3 | 否 | — |
| A11Y-08 | Badge 语义色非色觉区分待复核 | P3 | 建议优化 | R4 | 否 | NEE |
| A11Y-09 | 图板类（Timeline/Graph/看板）无键盘替代 | P3 | 建议优化 | R4 | 否 | — |
| A11Y-10 | Checkbox/Radio 16px 目标尺寸（2.5.8 待核验，不认定违规） | P3 | 建议优化 | R4 | 否 | NEE |
| A11Y-11 | 需求页时间戳用 --ws-text-disabled(#71818D)，实测 3.12~3.61:1 < 4.5:1 | P2 | 必须整改 | R1 | 是 | — |

### 2.6 运行态 RUNTIME（6）

| ID | Title | Sev | Class | Phase | Gate | NEE |
|---|---|---|---|---|---|---|
| RUNTIME-01A | document.title 非 Cognivance —— **已证伪撤销**（代码 index.html:11 已是 Cognivance） | — | 无需修改（已证伪） | — | 否 | — |
| RUNTIME-01B | 可见品牌 "AI R&D Workspace" —— **已证伪撤销**（locales auth.yaml:3/shell.yaml:180 已是 Cognivance） | — | 无需修改（已证伪） | — | 否 | — |
| RUNTIME-02 | 落地页控制台 2×401 噪音（旧镜像观测） | P3 | 建议优化 | R4 | 否 | — → **R1-0 复测 PARTIALLY_REPRODUCED**（基线构建 1×401 `/api/v1/pm/projects?size=100`，噪音减半仍存在；现象已取得部分实测证据，移出 NEE 清单；根因「token 就绪前首查时序」为初步定位、未经修复验证确认，与现象证据分开表达；**未解决**，验收=0×401 或时序修复；见 r1-0 报告 §3.5） |
| RUNTIME-03 | 不可见项目呈现误导（「还没有项目」/「稍后重试」） | P2 | 必须整改 | R1 | 否 | — → **R1-0 复测 CONFIRMED**（两场景文案逐字一致；另 IA-12 侧栏分组照常渲染复现） |
| RUNTIME-04 | /admin/settings 原始异常文案直达用户 | P2 | 必须整改 | R1 | 是 | — → **R1-0 复测 CONFIRMED**（原文案逐字一致） |
| RUNTIME-05 | **审计环境镜像陈旧**（full-dev 8092 构建于 11-24，早于 rebrand 等 5 提交）——R1 新立；**审计环境验收门槛，非产品 Release Gate**（产品部署是否陈旧 NOT VERIFIED） | P1 | 必须整改 | R1 | 否（产品 Gate 待核） | — → **R1-0 审计环境部分已达成**（独立审计栈部署 `7fc02cc7` 构建且 SHA 入镜像 label 与证据链；STALE-IMAGE 全集已复测；**产品部署 NOT VERIFIED 维持**，Harbor 1.0.0 内容核验仍开放） |

### 2.7 确认合理无需改动 AFF（6）

| ID | 项 | 判定依据 |
|---|---|---|
| AFF-01 | reka-ui 承载 13 组件模态焦点管理 | 机制完备，禁止重造 |
| AFF-02 | AI 时间线 role=log aria-live=polite 策略 | 避免打断，符合 4.1.3 |
| AFF-03 | reduced-motion 组件级声明（59 文件） | 策略正确，仅缺全局兜底（IC-22） |
| AFF-04 | Toast role 分级（alert/status） | 语义正确 |
| AFF-05 | 行点击+键盘等价按钮双通道（ProjectRows 等） | 标杆实践 |
| AFF-06 | 主题防闪烁首帧脚本（index.html:13-22） | 实现正确 |

### 2.8 R1-0 复测新观测（NEW-R1-0，2026-11-30 新立；不占用历史 ID，不改变既有编号）

| ID | Title | Sev | Class | Phase | Gate | 证据 |
|---|---|---|---|---|---|---|
| NEW-R1-0-1 | /personal @1440 主区 +2px 微溢出（旧镜像无此观测；`SPAN.ui-badge` 右缘 708 > 706，badge 文本为未翻译枚举 "requirement"） | P3 | 建议优化 | R1（随 R1-4 验收顺带） | 否 | r1-0 retest-evidence.json shellMatrix.1440x900（main 476/474）+ RETEST-REPORT §5 |
| NEW-R1-0-2 | 缺失 i18n key 以原文渲染并参与撑宽（`s04.tasks.readiness.colChecks` / `s04.tasks.planning.aiUnavailable(+Hint)`；locales 无此 key，readiness 表头 TH 实测 239px） | P3 | 建议优化 | R3（连 i18n 门禁核查：check:i18n 未拦截原因） | 否 | r1-0 retest-evidence.json lay12.tasks-readiness offenders + locales 对码 + RETEST-REPORT §5 |

## §3 问题详情（按类；补充主表未含字段）

### 3.1 IA 详情

| ID | Evidence | Affected Routes | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| IA-01 | router/index.ts 无 /feeds 注册；WorkItemDetailView.vue:81、ActivityDetailView.vue:65,76 回链 /feeds；FeedsView.vue 零引用；截图 feeds-deadlink-1440x900.png | /feeds(缺)、/feeds/work-items/:id、/feeds/activities/:id | 路由表漏注册（PA-05 UI 交付与路由接线脱节） | — | 注册 /feeds→FeedsView；global 组或 /personal 挂常驻入口 | 详情页返回不 404；≥1 个非命令面板入口可达列表 |
| IA-02 | navigation.ts L381-462 auxiliaryNavItems 仅进 ⌘K（WorkspaceShell.vue L161-199）；SideNav.vue L98-102 只渲染 mainNavGroups | /dashboard、/project/tasks、/project/design、/project/dashboard、/project/products、/project/analysis、/project/cognition、/project/product-cognition | auxiliary 机制将聚合页从侧栏整体移除，无父级补偿入口 | IA-06（认知/分析归属）；11 §R2-2 矩阵 | 按 11 §R2-2 逐页矩阵落地：侧栏仅提升「团队看板/任务/设计」，其余挂父级卡片/页签 | 每页 ≥1 非命令面板入口；矩阵逐行验收 |
| IA-03 | router/index.ts L842-867 守卫仅查 token；stores/auth.ts L101-103 permissions 死数据（全仓零消费）；member 实测管理组全可见（member-admin-settings 截图）；/auth/unauthorized 无守卫送达 | /admin/*、/settings/team/*、/project/settings/*、全部菜单 | 权限模型未接入前端（UX 层） | 后端权限面确认；R2 矩阵终态 | meta.permission + 守卫消费 + 菜单过滤 + 403 统一跳 /auth/unauthorized | member 不见管理组；直 URL 落 403 页；矩阵逐列验收 |
| IA-04 | ~60 文件手工面包屑数组；同层口径漂移（Projects→/projects vs taskManagement 无链接）；仅 settings 域动态派生（project/settings/shared.ts L60-76） | 全部 shell 页 | 无全局面包屑派生器 | — | PageFrame 默认推导 + 页面补差分层 | 非末项可点；同层标签一致（抽测 10 页） |
| IA-05 | navigation.ts L128-132 → PlaceholderView；TopBar 已有 NotificationDropdown；截图 notifications-placeholder-1440x900.png | /notifications | 占位页挂正式入口且无 planned 徽标 | — | 【已裁决】移除侧栏入口；保留 TopBar 下拉；全页中心另立需求 | 侧栏无死入口；TopBar 通知能力不回退 |
| IA-06 | KnowledgeView ?tab=kb|pc|reports 三合一（L257-274）；/project/cognition 与 tab=pc 同源（pc.cognition_object）；/project/analysis/reports/:id 与知识页 reports 双归属；**数据投影统一性未验证** | /project/knowledge、/project/cognition、/project/product-cognition、/project/analysis | 认知/知识/分析三域 IA 归属未收敛 | 后端数据投影核证；11 §R2-4 矩阵+决策问题 | 按 11 §R2-4 基线落地；3 个残留决策问题单独裁决 | 领域矩阵逐行落地；同一对象唯一权威视图 |
| IA-07 | 路由注册（index.ts L659-664）零入口零面包屑；ContextPanel 内嵌 VizGraphTab 不导航（ContextPanel.vue:508） | /project/visualizations | 注释声称入口与实现不符 | — | 裁决：保留并补入口/面包屑，或删除路由 | 页面可达或路由移除；无孤立路由残留 |
| IA-08 | TeamDomainTabs/ProductTabs 页签目标与侧栏高亮并存 | /dashboard、/settings/team/members、/settings/team/products/* | 团队域入口双轨 | — | 页签保留+与侧栏 active 一致性测试 | 抽测 6 页无高亮冲突 |
| IA-09 | PersonalHomeView.vue L389 push "/inbox" 依赖 L612-615 重定向 | /inbox(重定向) | 遗留字面量 | — | 改直跳 /notifications 或常量 | grep 无 /inbox 业务字面量 |
| IA-10 | 业务 URL 无项目段（?project_id= 携带）；query 丢失回落默认项目 | 全部 /project/* | 路由结构未编码项目上下文 | IA-03 | 长期：/project/:code/... 结构升级（裁决）；短期：项目切换同步 replace query | 深链分享不丢上下文（短期验收） |
| IA-12 | member 深链不可访问项目时侧栏照常渲染项目分组（member-project-inaccessible 截图）；currentProjectId 写入不校验可见性 | 全部 /project/*（member 视角） | 项目上下文写入无可见性闸 | RUNTIME-03 | currentProjectId 写入前校验；失败清上下文 | member 深链不再渲染不可访问项目分组 |

### 3.2 LAY 详情

| ID | Evidence | Affected Routes | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| LAY-00 | tokens.css:88-90（232/474）、index.css:38-53、layout.test.ts:12-13,53-56（断言 232+474）、WorkspaceShell.vue:24-25、stores/shell.ts:9-10、stores/reviewCenter.ts:80 vs DR-C5/DR-C8 188/518 | 全部壳页 | DR-C8 §3 迁移项（232→188、1fr→518）未执行，且契约测试固化偏差值 | 11 §R2-1 裁决（已裁决回归）；R2-E1 评估 | tokens/grid/测试/注释回归 188/518；188px 下中文导航文案不折行验证；518 仅为基准非内容强制最大宽（LAY-11/12 独立处理） | 1440 实测 grid=188/518/446/288；折叠/展开回归绿；layout.test 更新 |
| LAY-00B | index.css:31-32「232+446+288=966，1440-922=518」算术矛盾 | index.css | 注释未随基线更新 | LAY-00 | 随 LAY-00 重写注释 | 注释算术与 token 一致 |
| LAY-01 | 壳相关 @media 仅 prefers-reduced-motion（SideNav.vue:475、TopBar.vue:494）；⌨️ 实测 1280 主区 314px、1024 主区 58px（evidence.json 全集） | 全部壳页 | 壳 grid 固定宽无视口断点；DR-C5 1280/1024 条款未实现 | R2-E1（Drawer/Overlay 策略评估） | @media ≤1360 收窄 Context、≤1180 Chat 收起为可展开、1024 Context 默认折叠（对齐 DR-C5） | 1280 主区≥480px；1024 Context 默认收起主区≥640px；无横向溢出 |
| LAY-02 | ProjectCreateView.vue:427 @media 1700 | /project/create | 断点孤例 | LAY-10 | 收编统一断点 | 断点清单唯一 |
| LAY-03 | CollabLayout.vue:29（320px）、AnalysisReportDetailView.vue:1646（200/1fr/320）、CommandCenterView.vue:361（264px）、RequirementsView.vue:518（32%）、ExternalCommitsView.vue:713（5fr/7fr） | 各对应页 | 页内多栏未 token 化 | LAY-10 | 抽 --col-aside-* 变量族 | grep 硬编码列宽 0 |
| LAY-04 | AnalysisReportDetailView 私有 CSS 470 行、独有 1280/860 断点（:1837-1855） | /project/analysis/reports/:id | 组件抽取欠账 | LAY-03 | 分解子组件 | 私有 CSS <200 行 |
| LAY-05 | 个人设置 5+项目设置 6+AI 设置 5+团队 General 用 SettingsAppFrame（含自拷贝 padding :55-59）；SettingsTeamAi/Members/Succession/产品 8 页用 PageFrame | settings 域全部 | 第二页框体系与 PageFrame 并存且同域混用 | — | 同域归一（建议向 SettingsAppFrame 收敛或反向），写明约定 | 同域单一页框 |
| LAY-06 | CollabLayout.vue:29 注释自认 320px 与壳 288 无关 | 协作九页签 | 页内右栏与壳栏双口径 | — | 对齐 288 或注释保留并登记 | 视觉相邻无宽度跳变 |
| LAY-07 | index.css:125-129 壳级唯一滚动容器；6 页内部滚动（AssistantView/ExternalCommits/Timeline/DependencyGraph/ContextPanel/AiMonitor）；⌨️ 1024 双滚动实测 | 六页 | 滚动模型未统一约定 | LAY-01 | 模板规范明确内部滚动白名单 | 白名单外无页内 overflow-y |
| LAY-08 | PageFrame.vue:71-75 narrow 回退 60rem 且业务零使用；⌨️ 1920 卡墙超宽行 | 全部壳页 | 内容最大宽度策略缺失 | — | 定义 max-width 策略（Dashboard 类限宽）或移除死配置 | 1920 无超宽行或 narrow 移除 |
| LAY-09 | CollaborationFrame.vue:125-182 无 #actions | 协作九页签 | 页签帧无页头约定 | — | 补页头 actions 或登记特例 | 主操作位置一致 |
| LAY-10 | 断点值 1700/1280/1100/900/880/640 散布 15+ 文件；容器查询仅 5 处 | 业务页全集 | 无断点 token 体系 | LAY-01 | 4 档 token 断点（1600/1280/1100/900） | 断点清单唯一 |
| LAY-11 | ⌨️ settings 四页 mainScrollW=559/496/501/501 > 474（settings-profile 等截图；evidence.json）【STALE-IMAGE】→ **R1-0 复测（7fc02cc7 独立审计环境）：四页 559/496/501/501 逐位复现，offender=更换头像按钮行（右缘 791 > 706）** | /settings/personal/*（4 页） | SettingsAppFrame 双栏+aside 最小宽 > 四栏主区 | LAY-01 | 窄主区（容器查询 <640px）收侧栏为单栏；或裁决该域退出四栏（收 AI 列） | 1440 四栏下四页 mainOverflowX=false |
| LAY-12 | ⌨️ backlog 785/474、readiness 661/474、command-center 610/474、visualizations 570/474、discovery 502/474、relationships 518/474、planning-graph 491/474【STALE-IMAGE】→ **R1-0 复测：backlog 736/readiness 637/relationships 596/planning-graph 487 仍溢出（CONFIRMED）；command-center/visualizations/discovery 受测（稀疏种子）474/474 无溢出（NOT_REPRODUCED，原数据体量不可复得）** | 七页 | 页面内容最小宽按宽主区设计 | LAY-01；R1-0 复测 | 逐页容器查询窄档适配（单列化/横向滚动带） | 1440 四栏下七页 mainOverflowX=false |

### 3.3 INT 详情

| ID | Evidence | Affected Routes | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| IC-01 | grep 全仓 0 处 onBeforeRouteLeave/beforeunload；SettingsUnsavedChangesDialog.vue 仅 views/design/settings/* 引用；dirty 已追踪页：SettingsProjectGeneralView.vue:50、SettingsProjectAiModelPoliciesView.vue:65、PersonalProfileSection.vue:41、需求 EditSheet | 设置/编辑页全集 | 守卫未实现；组件未接线 | — | useDirtyGuard composable + router.beforeEach 消费 + 全局挂载三选一对话框 + beforeunload 兜底；**范围限定真实 dirty 页**（上列 5~7 页；SSH 两段式确认页不需 dirty 守卫） | 任一接线页 dirty 时路由离开出三选一；刷新出原生提醒；非 dirty 页不受影响 |
| IC-02 | ConfirmationDialog.vue:77 勾选框无 v-model；:50-110 自研 Teleport 无 trap/Escape/初始焦点/还焦；业务 25+ 文件使用 | 全部确认弹窗使用页 | 自研浮层绕过 reka 焦点管理 | DS-06 | 重构为 reka AlertDialog 封装；勾选框接 confirmChecked 语义 | Tab 循环于弹层；Escape 关闭；还焦触发钮；requireCheck 时勾选才可确认 |
| IC-04 | useAssistantConversation.ts 无 AbortController（grep 0）；4s 轮询 :58 | AI 列/会话页 | 三层语义未拆分：①前端停止轮询（可先行）②服务端取消生成（后端取消端点未核证=NEE）③底层 Agent/Runner 终止执行（未核证） | 后端取消端点确认（NEE，独立需求单） | ①前端：停止按钮（**UI 语义须与实际行为一致**：服务端取消可用前标示「停止获取/停止追问」而非「停止生成」）+ 轮询中止 + pending 清理；②③另立后端需求 | **分层验收**：前端=无悬挂 pending 且可继续会话；服务端=任务/消息状态出现取消态（待后端能力）；Runner=执行进程终止（待后端能力）。**禁止以清除前端 pending 伪造已取消** |
| IC-05 | AiConversationPanel.vue:67-76 无 scrollIntoView | AI 列/会话页 | 未实现自动滚底 | — | 新消息 nextTick 滚底（用户上滚时暂停） | 新消息可见；用户上滚不被强拉 |
| IC-06 | Pagination.vue 完备但 grep 业务 0 使用 | 全部列表页 | 数据量小未接分页 | — | 待规模验证后接服务端分页；先登记阈值 | 达阈值前列表可用；达阈值时接分页 |
| IC-08 | useToast.ts:17 同屏 1 条新替旧 | 全局 | 单例策略 | — | 改队列（≤3 堆叠） | 批量操作不丢消息 |
| IC-09 | Skeleton 使用仅 5 页（ProjectListView.vue:220-229 等）；27 处 v-if loading 纯文本 | 各列表页 | 骨架未推广 | — | 高频列表接 Skeleton | 抽测 6 高频页有骨架 |
| IC-10 | 无 zod/yup/vee-validate；各页自研 validate() | 表单页全集 | 无统一校验层 | — | 评估引入轻量校验层或抽 composable | 校验逻辑复用率提升（≥3 页共用） |
| IC-11 | LoginView.vue:89-104 唯一实现 focusField | 登录页外全部表单 | 模式未推广 | — | 抽 composable 推广 | 提交失败聚焦首错（抽测 3 表单） |
| IC-12 | FormField.vue:43-48 星号 aria-hidden；原生 required 仅个别（RequirementCreateDialog.vue:117） | 全部表单 | 必填无可访问表达 | — | label 补 sr-only「（必填）」或 aria-required | 读屏可感知必填 |
| IC-13 | RequirementCreateDialog.vue:141-148 直通 emit 无 loading | 需求新建弹窗/看板 ?create=1 | 防重复未接 | — | submitting + Button loading | 双击仅一次提交 |
| IC-15 | AdminAnnouncementsView.vue:105-121 直调 revoke/publish 无确认无 toast；按钮 :233-246 | /admin/announcements | 危险操作未接确认组件 | IC-02 | ConfirmationDialog + toast | 撤回/发布有确认与反馈 |
| IC-16 | App.vue/WorkspaceShell grep skip 0；main 在 WorkspaceShell.vue:243 | 全局 | Skip link 未实现 | — | skip-link 首链跳 main + :focus-visible 显示 | 首 Tab 即 Skip；激活后焦点入主区 |
| IC-17 | localStorage 仅 4 项（项目/侧栏/记住账号/语言）；列表选中零持久化 | 列表页全集 | 未实现 | IC-19 | 随 IC-19 一并处理 | 刷新后选中保持（抽测 3 页） |
| IC-18 | grep `catch {` 133 处；views 内 console 0 处 | 全局 | 静默策略无诊断层 | — | logger 薄层；逐处分类（诊断/注释豁免） | 静默处必有豁免注释或接 logger |
| IC-19 | ProjectListView.vue:61-64 search/lifecycle/sort/viewMode 本地 ref；Requirements/Tasks 仅同步 project_id | 高频列表页 | 筛选未进 URL | — | router.replace 同步 query（对齐 ReviewCenterPage 模式 :154-190） | 刷新保持筛选（3 页抽测） |
| IC-20 | InlineEditor.vue:100、TextFeedbackControl.vue:59 无 isComposing（对照 CommandBar.vue:104-109 口径正确） | 卡内编辑/反馈控件 | Ctrl+Enter 路径漏防 | — | 补 event.isComposing 判断 | 中文组字中 Ctrl+Enter 不误提交（IME 实测） |
| IC-21 | lib/i18n.ts:88-95 setLocale 仅改实例与 localStorage；index.html:2 固定 zh-CN | 全局 | 未同步 document lang | — | setLocale 同步 documentElement.lang | 切英文后 lang="en" |
| IC-22 | styles/index.css 无 media query 兜底；59 文件组件级处理 | 全局 | 依赖组件自觉 | — | 全局 reduced-motion 兜底规则 | reduce 下全局动效静止 |

### 3.4 DS 详情

| ID | Evidence | Affected | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| DS-01 | check-prism-tokens.js 输出 48 处未定义变量；典型 TaskDependenciesView.vue:559,600,611,659,713,727（--font-family-mono 等） | 24 文件 | 改名未同步消费端 | — | 门禁清零（多为改名）；**逐项确认视觉影响**（NEE：invalid→inherit 的实际表现抽样） | 门禁违规 0 + 影响清单归档 |
| DS-02 | 门禁输出裸 px 35、非白名单断点 12（AnalysisReportDetailView.vue:1837 等） | 24 文件 | 纪律漂移 | LAY-10 | 白名单外收编 | 违规 0 |
| DS-03 | 28 处裸 z-index（Dialog 50/51、Toast 60、Confirmation 100、vsb 120）；仅 vsb>Confirmation 一处潜在冲突（无实际冲突案例证据） | 全局浮层 | 层级语义未 token 化 | IC-02 | 定义 --z-* 并收编；冲突案例复核 | 裸 z-index 0；弹层压滚动条层 |
| DS-04 | tokens.css:90 --ws-main-width 无 CSS 消费；PageFrame.vue:73 narrow 宽未定义；330px 旧 token 残留 | tokens.css | 死 token 未清 | LAY-00 | 随基线回归处置 | token 清单无死项 |
| DS-05 | FIGMA-SYNC.md:83-88 仍记 accent #9B94FF 紫系（V2 已换 #75A9A4） | 文档 | 台账低段未随换色更新 | — | 刷新该段 | 文档与 token 一致 |
| DS-06 | Dialog(reka)/ConfirmationDialog(自研)/SearchPalette(自研) 三模态；Sheet(reka)/ReviewDetailDrawer(自研 :44-60)/HistoryDrawer(栏内) 三抽屉；z 层各自维护 | 全局 | 浮层三轨并行（FIGMA-SYNC.md:70-79 自认） | IC-02、A11Y-02 | 模态/抽屉各归一线；**ReviewDetailDrawer 定向整改**（补初始焦点/还焦/aria 状态，保持非模态语义，不强制模态 trap） | 单一实现线；抽屉定向项验收通过 |
| DS-07 | Table.vue:12-18 纯薄封装无状态；Select.vue grep empty 0；FIGMA-SYNC.md:52-55 三组「待扩展」 | ~10 手写表格页 + Select 使用方 | 基件状态位缺失 | — | Table 增 loading/empty 能力；Select 补空态/loading；四组待扩展落地 | 九态矩阵可勾选；高频 4 页迁回组件 |
| DS-08 | FIGMA-SYNC.md:70-79 六组重复（SearchInput/NotificationItem/HumanApprovalIndicator/MenuItem/Command/ProjectSwitcher 残留） | ui/ 与 global/ | 双轨未归位 | — | 逐组归一至 ui 口径 | grep 双实现 0 |
| DS-09 | Label.vue/Separator.vue 仅 design 页或零引用 | ui/ | 死组件 | — | 删除或启用并登记 | 无死组件 |

### 3.5 A11Y 详情

| ID | Evidence | Affected | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| A11Y-01 | index.html:8-9 `maximum-scale=1.0, user-scalable=0`（行号对码修正；原 :10-13 系旧镜像产物行号） | 全局触屏 | viewport 显式禁缩放 | — | 移除 maximum-scale/user-scalable | 触屏可捏合缩放 |
| A11Y-02 | SearchPalette.vue:194,232,268-270 aria-modal=true 无 trap/restore | ⌘K 面板 | 自研浮层 | IC-02 | 补 trap + 关闭还焦 | 同 IC-02 验收 |
| A11Y-07 | router/index.ts 无 afterEach 焦点逻辑 | 全局 SPA | 路由焦点未管理 | — | afterEach 聚焦 main（tabindex=-1）+ live region 宣告 title | 路由切换焦点入主区；读屏播报页名 |
| A11Y-08 | Badge.vue 语义色变体（FIGMA-SYNC.md:23 本地延伸） | Badge 使用处 | 非色觉区分未核 | — | 抽验全部变体是否带文字/图标差异 | 全变体非颜色可区分或整改 |
| A11Y-09 | TimelineView/DependencyGraphView/TasksBacklog 拖拽无键盘路径 | 图板页 | 复杂交互无替代 | — | 登记为增强需求（不阻断） | 每图板有键盘替代方案文档 |
| A11Y-10 | tokens.css --size-checkbox 16px；2.5.8 的 24px 最低目标 + spacing exception 是否适用**未核验** | Checkbox/Radio | — | — | 逐组件量测相邻 spacing 后判定 | 判定记录归档（合规或整改） |
| A11Y-11 | tokens.css:37 --ws-text-disabled #71818D；消费：AiAssistBar.vue:144、ContextSidePanel.vue:283/344/363、RequirementDetail.vue:601；a11y.json 实测 3.12~3.61:1（11px < 4.5） | 需求页元数据 | disabled 色误用作元数据文本 | — | 改 --text-secondary 并复测比值 ≥4.5 | 实测 ≥4.5:1 |

### 3.6 RUNTIME 详情

| ID | Evidence | Affected | Root Cause | Deps | Proposed Resolution | Acceptance Criteria |
|---|---|---|---|---|---|---|
| RUNTIME-01A | **已证伪**：当前代码 index.html:11 `<title>Cognivance</title>`（3f997f1d）；原审计观测来自旧镜像 | — | 原审计将 8092 旧构建产物误认为 HEAD 代码（核验方法缺陷，见 11 §证据纠正） | — | 撤销该问题；并入 RUNTIME-05 | — |
| RUNTIME-01B | **已证伪**：locales zh-CN auth.yaml:3 `product: Cognivance`、shell.yaml:180、version「Cognivance · v1.0」；TopBar.vue:197 渲染 cognivance-symbol.svg | — | 同上 | — | 撤销；并入 RUNTIME-05 | — |
| RUNTIME-02 | 登录落地 2×401 控制台记录（login.mjs DIAG；旧镜像观测）→ **R1-0 复测：1×401 `/api/v1/pm/projects?size=100`（admin 与 member 均复现，retest-evidence.json）** | /personal | token 就绪前首查时序（初步定位，未经修复验证确认） | RUNTIME-05 | 重建镜像后复测；仍存在则修时序 | 复测后无 401 噪音或已修（当前 1×401 → 仍开放） |
| RUNTIME-03 | member 实测：/projects 显示「还没有项目」（member-projects-empty 截图）；深链显示「数据源暂时不可用请稍后重试」（member-project-inaccessible 截图）→ **R1-0 复测：两文案逐字一致复现（uixr10member，隔离审计环境）** | /projects、/project/*（无权视角） | 403/404 未映射「无权访问」语义 | IA-12、IA-03 | 错误语义映射 + 出口 | member 两场景见「无权访问」+ 切换出口 |
| RUNTIME-04 | member-admin-settings-1440x900.png：渲染「加载失败：HttpError: embedding config requires a system administrator」→ **R1-0 复测：原文案逐字复现** | /admin/settings | 错误归一层缺失，原始 message 直达 UI | IA-03 | 错误映射 i18n 文案；原始仅进控制台 | UI 无英文异常类名/原始 message |
| RUNTIME-05 | docker inspect：镜像 created=2026-11-24T09:43Z（≈f083f971）；rebrand 686f5a69=11-29；8092 仍在跑旧构建；index.html/locales 对码已含 Cognivance。**证据仅覆盖 full-dev 审计环境** | 审计环境（full-dev 8092） | 审计环境前端容器未随 0764df37/7fc02cc7 镜像引用更新重建 | R1-0 | **Audit Environment Gate**：更新 full-dev 镜像、核对构建对应 SHA ≥7fc02cc7、按 evidence/scripts 重采证据（消 STALE-IMAGE）。**Product Release Gate 另立**：仅在正式产品部署同样陈旧时成立——当前 NOT VERIFIED（间接线索：Harbor 1.0.0 批次对应 0764df37，未核验镜像内容，列入 R1-0 附带核对项） | 审计环境部署 ≥7fc02cc7 构建且构建 SHA 记录在案；STALE-IMAGE 项数值刷新；产品部署核对结论（NOT VERIFIED→VERIFIED）归档 |

## §4 原始"34 项"对账

1. **"34" 无口径**：原始 00 头条称"34 项"，同段 breakdown 26+21+3+4+6=60，自相矛盾；34 系早期草稿残留头条数字。
2. **§0 表重叠计数**：A11Y-03/04/05/06 与 IC-02/16/12/21 为同问题双记；IC-03/IC-14 原文已注明并入；IC-07 与 DS-07 同问题两章各记；RUNTIME-01 在 03/04/09 三章重复出现。
3. **分类横跳**：同一问题在"必须整改 26"与"建议优化 21"两清单出现（如 IC-19、A11Y-08/09/10 同时见于两处清单文本）。
4. **去重后**：唯一问题 66（含 2 项 R1 证伪撤销 → 有效 64）+ AFF 6。
5. **本表为唯一口径**；其余章节 ID 引用一律以本表为准。

## §5 原 ID → 主 ID 映射

| 原 ID | 主 ID | 说明 |
|---|---|---|
| IA-01~IA-10, IA-12 | 同名 | IA-12 前无 IA-11（原编号跳号，保留） |
| LAY-00 | LAY-00 | 语义变更：待裁决 → 已裁决的实现偏差（必须整改） |
| LAY-00b | LAY-00B | 编号规范化 |
| LAY-01~LAY-10, LAY-12 | 同名 | — |
| LAY-11 | LAY-11 | 叠加 STALE-IMAGE 标注 |
| IC-01, IC-02 | 同名 | — |
| IC-03 | IC-02 | 并入 |
| IC-04~IC-05 | 同名 | — |
| IC-06 | IC-06 | P2→P3（复审调整） |
| IC-07 | DS-07 | 归类至设计系统（P1→P2） |
| IC-08~IC-13 | 同名 | — |
| IC-14 | IC-15 | 并入（确认+反馈一并） |
| IC-15~IC-22 | 同名 | IC-16 ≡ A11Y-04；IC-12 ≡ A11Y-05；IC-21 ≡ A11Y-06 |
| DS-01~DS-09 | 同名 | DS-03 P2→P3；DS-06 P1→P2（缺陷本体在 IC-02/A11Y-02）；DS-07 吸收 IC-07 |
| A11Y-01 | A11Y-01 | 证据行号修正（index.html:8-9） |
| A11Y-02 | A11Y-02 | — |
| A11Y-03 | IC-02 | 并入 |
| A11Y-04 | IC-16 | 并入 |
| A11Y-05 | IC-12 | 并入 |
| A11Y-06 | IC-21 | 并入 |
| A11Y-07~A11Y-11 | 同名 | A11Y-11 行号/证据不变，裁定 P2+Gate |
| RUNTIME-01 | RUNTIME-01A + RUNTIME-01B | 拆分后**均证伪撤销** |
| RUNTIME-02~RUNTIME-04 | 同名 | RUNTIME-02 加 NEE（旧镜像观测；R1-0 复测取得部分实测证据后移出 NEE 清单 → PARTIALLY_REPRODUCED，见 §2.6） |
| —（新立） | RUNTIME-05 | 部署镜像陈旧（R1 新立，P1/Gate） |
| —（新立） | AFF-01~AFF-06 | 原"合理无需改动 6"正式立卡 |
