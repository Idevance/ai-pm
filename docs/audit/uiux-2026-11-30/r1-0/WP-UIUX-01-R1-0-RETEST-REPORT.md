# WP-UIUX-01-R1-0 · 复测报告（STALE-IMAGE 历史问题在基线镜像上的重测）

- RUN_ID：`uixr10-1796018050497-jrtery`
- 复测时间：2026-11-30（独立审计环境 `ai-pm-uiux-r1-0`）
- 环境/构建证明：`WP-UIUX-01-R1-0-ENV-INVENTORY.md` + `WP-UIUX-01-R1-0-ENV-BUILD.md`（版本五项证明全部成立后方可进入本复测）
- 原始证据（2026-11-30 原审计，2026-11-24 旧镜像）：`../evidence/evidence.json` 等——**未做任何改写**

## 1. 执行摘要

1. **LAY-11 全部 CONFIRMED**：个人设置四页 @1440 主区溢出在基线构建上逐字复现（四页 mainScrollW 559/496/501/501 与旧观测完全一致）。
2. **LAY-12 部分确认、部分不复现**：7 页中 4 页 CONFIRMED（backlog 736、readiness 637、relationships 596、planning-graph 487，均 >474），3 页 NOT_REPRODUCED（command-center/visualizations/discovery 受测条件下无溢出；旧观测的数据体量不可复得，标 `ORIGINAL-CONDITION-UNAVAILABLE`）。
3. **LAY-01 壳层观测 CONFIRMED**：1280 主区 314px、1024 主区 58px 为壳 grid 纯几何结果，新旧完全一致；1920/1440 四栏列宽与旧观测一致（232/954、232/474）。
4. **缩放观测 CONFIRMED**：125%/150% 仿真模式与旧观测全同；150% 时四栏主区被压缩至 0px 全线破版（dashboard 160/0 等）。
5. **RUNTIME-02 PARTIALLY**：登录落地 401 噪音由旧镜像的 2×401 降为 **1×401**（`/api/v1/pm/projects?size=100`，token 就绪前首查），仍存在。
6. **RUNTIME-03 / RUNTIME-04 CONFIRMED**：member 视角文案与旧观测逐字一致（「还没有项目」「该数据源暂时不可用，请稍后重试」「加载失败：HttpError: embedding config requires a system administrator」）。
7. **RUNTIME-05（审计环境部分）已解除**：审计环境现运行 `7fc02cc7` 源码构建镜像（SHA 入镜像 label + 本报告证据链）；旧镜像品牌产物（"AI R&D Workspace"）不再出现，served title=Cognivance。**产品部署侧仍 NOT VERIFIED**（维持 12 计划口径）。
8. **新观测 2 项**（非历史问题重编号，仅登记）：① `/personal` @1440 主区出现 +2px 微溢出（`SPAN.ui-badge` 右缘 708 > 706，badge 文本为未翻译枚举 "requirement"）；② 基线缺失 i18n key 被原文渲染（`s04.tasks.readiness.colChecks`、`s04.tasks.planning.aiUnavailable(+Hint)`，locales 无此 key，已对码证实）。
9. 本复测**未修改任何业务代码**；原始 163 张截图与原始 evidence JSON 零改动。

## 2. 复测条件

| 项 | 值 |
|---|---|
| Git SHA | `7fc02cc795ba1be1f4ba6cee9e7f1f956e709a44`（detached worktree 构建，0 脏文件） |
| 镜像 | pm-api `sha256:fed5dc5e9271…` / ai-frontend-web `sha256:6fb05f25e090…`（容器 inspect 与镜像 ID 相等；label `org.opencontainers.image.revision=7fc02cc7…`） |
| Compose | project `ai-pm-uiux-r1-0`，网络 `ai-pm-uiux-r1-0_net`，卷 `uixr10_*` 全新 |
| 数据库 | 独立 `aipm` 库（审计栈自有 postgres，随机口令，与 full-dev/开发库零交集） |
| 浏览器 | Microsoft Edge **158.0.4370.45**（Playwright `channel=msedge`，headless） |
| playwright-core | **1.65.0**（7fc02cc7 worktree 的 ai-frontend/node_modules） |
| Node | v24.16.0；测量脚本复用原审计 `evidence/scripts/lib.mjs`（`pageDiagnostics`/`ctxOptions` 同源） |
| 主区/壳测量定义 | `.workspace-main-scroll` scrollWidth/clientWidth（+1px 容差）、`.workspace-shell` computed gridTemplateColumns（与原审计同口径） |
| 缩放仿真 | viewport=物理/zoom、DSF=zoom（等效 Chrome Ctrl+缩放，原 zoom.mjs 口径）；与 CSS zoom、纯 DSF 缩放不混淆 |
| 角色/账号 | Owner=`uixr10admin`（产品路径注册）；member=`uixr10member`（SQL 附加，与原审计同款可逆方法）；凭据本地注入不入仓 |
| 种子数据 | 项目 `R10AUD`（`e66bea60-ca25-4a15-b16d-1b6e1b4b2d2c`）+ 需求 5 + 任务 8（backlog）——**数据体量与原观测环境（TASKFLOW e2e 种子）不同 → 相关项标 `ORIGINAL-CONDITION-UNAVAILABLE`** |
| 跨环境隔离实测 | 采样页 `requestHosts` 仅 `127.0.0.1:8093`（无任何 8092/3000/8090/原 full-dev 主机）✓ |
| 控制台/网络错误采集 | 每页 console error + pageerror + ≥400 响应捕获 |

## 3. 复测问题清单与结果总表

> 状态口径：CONFIRMED=当前基线仍复现；NOT_REPRODUCED=受测条件下不能复现；PARTIALLY_REPRODUCED=部分条件复现；ENVIRONMENT_DEPENDENT=受环境因素影响；NOT_TESTED=未完成。
> 「旧」= 2026-11-24 旧镜像观测（`evidence/evidence.json`）；「新」= 本复测（`retest-evidence.json`）。

### 3.1 LAY-11 · 个人设置四页 @1440×900（Owner）

| 问题编号 | 页面路径 | 原始状态 | 新状态 | 测试视口 | 测量结果（新，mainScrollW/mainClientW） | 截图 |
|---|---|---|---|---|---|---|
| LAY-11 | /settings/personal/profile | STALE-IMAGE 559/474 overflow | **CONFIRMED** | 1440×900 | 559/474 overflow=true（与旧值完全一致） | uixr10-…-lay11-settings-profile-1440x900.png |
| LAY-11 | /settings/personal/security | STALE-IMAGE 496/474 | **CONFIRMED** | 1440×900 | 496/474 overflow=true（一致） | …-lay11-settings-security-….png |
| LAY-11 | /settings/personal/preferences | STALE-IMAGE 501/474 | **CONFIRMED** | 1440×900 | 501/474 overflow=true（一致） | …-lay11-settings-preferences-….png |
| LAY-11 | /settings/personal/notifications | STALE-IMAGE 501/474 | **CONFIRMED** | 1440×900 | 501/474 overflow=true（一致） | …-lay11-settings-notifications-….png |

offender（profile 页）：`BUTTON.ui-button 更换头像`（右缘 791，超出主区右界 706 达 85px）→ 与登记的根因一致（SettingsAppFrame 双栏 + aside 最小宽 > 四栏主区）。

### 3.2 LAY-12 · 业务页 @1440×900（Owner，含种子数据）

| 问题编号 | 页面路径 | 原始状态 | 新状态 | 测量结果（新） | 溢出元素（offender top1） | 截图 |
|---|---|---|---|---|---|---|
| LAY-12 | /project/tasks/backlog?project_id=… | STALE-IMAGE 785/474 | **CONFIRMED** | 736/474 overflow=true | `TABLE.bl-table` 704px（7 数据列+固定操作列 179px） | …-lay12-tasks-backlog-….png |
| LAY-12 | /project/tasks/readiness?project_id=… | STALE-IMAGE 661/474 | **CONFIRMED** | 637/474 overflow=true | `TABLE.rd-table` 584px（缺失信息列 TH 239px） | …-lay12-tasks-readiness-….png |
| LAY-12 | /project/command-center?project_id=… | STALE-IMAGE 610/474 | **NOT_REPRODUCED**（ORIGINAL-CONDITION-UNAVAILABLE：旧观测数据体量不可复得；受测稀疏种子下卡墙未触最小宽） | 474/474 overflow=false | — | …-lay12-command-center-….png |
| LAY-12 | /project/visualizations?project_id=… | STALE-IMAGE 570/474 | **NOT_REPRODUCED**（受测环境无图/分析数据；ORIGINAL-CONDITION-UNAVAILABLE） | 474/474 overflow=false | — | …-lay12-visualizations-….png |
| LAY-12 | /project/discovery?project_id=… | STALE-IMAGE 502/474 | **NOT_REPRODUCED**（同上） | 474/474 overflow=false | — | …-lay12-discovery-….png |
| LAY-12 | /project/tasks/relationships?project_id=… | STALE-IMAGE 518/474 | **CONFIRMED**（幅度更大） | 596/474 overflow=true | `SELECT.rf-focus__select` 366px / `LABEL.rf-focus` 415px（依赖表单控件行） | …-lay12-tasks-relationships-….png |
| LAY-12 | /project/tasks/planning/graph?project_id=… | STALE-IMAGE 491/474 | **CONFIRMED** | 487/474 overflow=true | `DIV.pg-canvas__layer` 456px（空态画布层） | …-lay12-tasks-planning-graph-….png |

7 页 doc 级均 `1440/1440 docOverflowX=false` → 溢出全部为**主区滚动容器内部横向滚动**，非整页横向溢出（与登记口径一致，未误判）。

### 3.3 LAY-01 / 壳四栏几何（/personal，Owner）

| 视口 | 旧观测（cols / main） | 新观测（cols / main） | 状态 |
|---|---|---|---|
| 1920×1080 | 232px 954px 446px 288px / 954/954 无溢出 | 完全一致 | **CONFIRMED**（几何一致） |
| 1440×900 | 232px 474px 446px 288px / 474/474 无溢出 | cols 一致；main **476/474 overflow=true**（+2px 新增微溢出，见 §5 新观测①） | **PARTIALLY_REPRODUCED**（网格几何一致；个人页内容新现 2px 超出） |
| 1280×800 | 232px 314px 446px 288px / 323/314 overflow | 232px 314px 446px 288px / 356/314 overflow（列宽一致；scrollWidth 差异为内容度量） | **CONFIRMED**（LAY-01 观测成立） |
| 1024×768 | 232px 58px 446px 288px / 1603/58 overflow | 232px 58px 446px 288px / 476/58 overflow（58px 主区复现；scrollWidth 差异为内容度量） | **CONFIRMED**（LAY-01 观测成立） |

### 3.4 缩放观测（125%/150% 仿真，Owner）

| 页面 | 档 | 旧观测 main | 新观测 main | 状态 |
|---|---|---|---|---|
| /dashboard | 125% | 186/186 无溢出 | 186/186 无溢出 | CONFIRMED |
| /dashboard | 150% | 160/0 overflow+docOv | 160/0 overflow+docOv | CONFIRMED |
| command-center | 125% | 466/186 overflow | 312/186 overflow | CONFIRMED（模式一致，幅度=内容度量差） |
| command-center | 150% | 397/0 | 308/0 | CONFIRMED |
| requirements | 125%/150% | 394/186、394/0 | 394/186、394/0（逐位一致） | CONFIRMED |
| tasks-backlog | 125%/150% | 785/186、785/0 | 736/186、736/0 | CONFIRMED |
| review-center | 125%/150% | 252/186、252/0 | 252/186、252/0（一致） | CONFIRMED |
| projects | 125%/150% | 252/186、252/0 | 252/186、252/0（一致） | CONFIRMED |
| team-members | 125%/150% | 920/920、728/728 无溢出 | 逐位一致 | CONFIRMED |

150% 下四栏壳 `gridTemplateColumns` 显示 `232px 0px 446px 288px`（主列被压至 0）——「150% 四栏不可用」结论在基线上成立，属壳层固定列宽无断点的几何后果（LAY-01）。

### 3.5 RUNTIME 项（登录时序 + member 视角）

| 问题编号 | 场景 | 原始状态 | 新状态 | 新证据 | 截图 |
|---|---|---|---|---|---|
| RUNTIME-02 | 登录落地 401 噪音 | NEE（旧镜像 2×401） | **PARTIALLY_REPRODUCED**（1×401，仍存在） | admin 与 member 落地 /personal 各捕获 `401 /api/v1/pm/projects?size=100` 一次（token 就绪前首查时序）；served title=Cognivance | …-admin-landing-…、…-member-landing-….png |
| RUNTIME-03 | /projects 空态误导 | member 实测「还没有项目」 | **CONFIRMED** | member 全文含「还没有项目｜创建你的第一个项目…」（member 无项目成员身份，语义应为「无权访问」类出口） | …-member-projects-empty-….png |
| RUNTIME-03 | 不可见项目深链 | 「数据源暂时不可用请稍后重试」 | **CONFIRMED**（逐字一致） | 「总控台加载失败｜该数据源暂时不可用，请稍后重试」；同时复现 IA-12 侧栏照常渲染项目导航分组（项目总览/开发/仓库/代码发现/需求/AI 执行/AI 协作/知识/环境） | …-member-project-inaccessible-….png |
| RUNTIME-04 | /admin/settings 原始异常直达 | 「加载失败：HttpError: embedding config requires a system administrator」 | **CONFIRMED**（逐字一致） | 同文案在基线构建复现；member 侧栏「管理」组仍可见 | …-member-admin-settings-….png |
| RUNTIME-05 | 审计环境镜像陈旧 | 旧镜像 title "AI R&D Workspace" | **审计环境部分解除**（产品侧维持 NOT VERIFIED） | served `<title>Cognivance</title>`；镜像 revision label=7fc02cc7；旧品牌串不再出现 | （本报告 §2 证据链） |

member 会话控制台伴随 4×404 + 1×403（深链与管理页探测时的业务端点拒绝），与旧口径的「直 URL 落拒绝」行为一致。

## 4. DOM 测量数据（完整原始值）

见 `r1-0/evidence/retest-evidence.json`（30 组合：每项含 url/docScrollW/docClientW/docOverflowX/mainScrollW/mainClientW/mainOverflowX/shellCols/title/lang/h1s/skipLink/console errors/offenders/requestHosts/viewport/zoom/role/gitSha/镜像 digest/RUN_ID）。本报告表格仅摘要。

## 5. 新观测（已正式登记入唯一问题主表 §2.8，不占用历史编号）

| 编号 | 观察 | 测量/对码证据 | 建议 |
|---|---|---|---|
| NEW-R1-0-1 | `/personal` @1440 主区 +2px 微溢出（旧镜像无） | `SPAN.ui-badge`（文本 "requirement"，右缘 708 > 706）；badge 文本疑似未翻译枚举 | 并入 R1-4 页面适配批次顺带处理；同时核对枚举 label i18n |
| NEW-R1-0-2 | 缺失 i18n key 以原文渲染并参与撑宽 | `s04.tasks.readiness.colChecks`（readiness 表头 TH 239px）、`s04.tasks.planning.aiUnavailable(+Hint)`；locales/ 无此 key（对码证实，仅 s01.initialization.aiUnavailable 存在） | 独立小修（补 key）；且为 readiness 页溢出贡献因子之一 |

## 6. 截图索引（聚焦复测 34 张 + 全套矩阵 145 张，均含 RUN_ID 前缀）

目录：`r1-0/evidence/shots-uixr10-1796018050497-jrtery/`（34 张，下表）与 `shots-full-uixr10-1796018050497-jrtery/`（145 张 = shots 131 + zoom 14，原始脚本产物命名）。（原始 163 张零触碰）。

- 登录/落地（2）：uixr10-…-admin-landing-1440x900.png、…-member-landing-1440x900.png
- 壳矩阵（4）：…-shell-personal-{1920x1080,1440x900,1280x800,1024x768}.png
- LAY-11（4）：…-lay11-settings-{profile,security,preferences,notifications}-1440x900.png
- LAY-12（7）：…-lay12-{tasks-backlog,tasks-readiness,command-center,visualizations,discovery,tasks-relationships,tasks-planning-graph}-1440x900.png
- 缩放（14）：…-zoom-{dashboard,command-center,requirements,tasks-backlog,review-center,projects,team-members}-{1.25,1.5}.png
- member（3）：…-member-{projects-empty,project-inaccessible,admin-settings}-1440x900.png

每张截图与 `retest-evidence.json` 对应条目一一关联（JSON 内含 shot 文件名、gitSha、镜像 digest、viewport、zoom、role、RUN_ID）。

## 7. 未完成项目及原因

| 项 | 状态 | 原因 |
|---|---|---|
| command-center/visualizations/discovery 的「旧数值精确复现」 | NOT_TESTED（不可测） | 旧观测依赖 TASKFLOW 项目的 e2e 数据体量与关联产物，全新隔离库无法也不应复刻 → ORIGINAL-CONDITION-UNAVAILABLE；已按受测条件给出 NOT_REPRODUCED + 条件声明 |
| 产品部署（Harbor 1.0.0）镜像内容核验 | NOT_TESTED | 环境外核验（12 计划 R1-0 附带项）；本机仅存本地 pull 副本、无 label，时间线证据（构建时间与 7fc02cc7 同分钟）不足以断言内容 → 维持 NOT VERIFIED，留产品侧核验 |
| 屏幕阅读器/全站键盘路径/320px 视口 | NOT_TESTED | 维持原审计边界（11 §5.2），不属于 R1-0 范围 |
| 浏览器原生缩放（Ctrl+/触屏捏合）与 CSS zoom 真实档位 | NOT_TESTED | 本复测缩放均为**仿真口径**（viewport/zoom+DSF，原 zoom.mjs 同款）；浏览器原生缩放与 CSS zoom 行为未覆盖，维持原审计边界（11 §5.3 的 125%/150% 仿真口径），不据此外推 |

## 8. 新旧证据对比声明

- 原始证据（`evidence/evidence.json`、`zoom-evidence.json`、163 张截图、9 脚本）**未做任何修改**；本复测全部新产物在 `r1-0/` 下。
- 复测驱动：`r1-0/evidence/scripts/uixr10-retest.mjs`（复用原审计 `lib.mjs` 测量函数，保证口径可比）。
- 两轮环境差异（OS 基镜像 bookworm vs trixie、数据体量、observability 缺席）已在 ENV-BUILD §4 声明；其中 OS 差异不影响浏览器所见的静态前端产物与 API JSON。

## 9. 对 R1 问题主表的影响（结论）

1. **LAY-11**：STALE-IMAGE 解除 → **维持 P1/必须整改/R1/Gate=是**（复现被证实，适配整改需求成立）。
2. **LAY-12**：STALE-IMAGE 解除 → 拆分为「4 页 CONFIRMED（维持 P1/Gate）+ 3 页受测条件 NOT_REPRODUCED（original 数据不可复得；**不因复测未复现而删除历史记录**，保留原数值并标注）」。整改计划 R1-4 仍按「复测确认页必改 + 未复现页在数据充实后按同探针复核」执行。
3. **LAY-01**：观测数值全部复核成立（代码级根因一致）→ 维持原等级/Gate。
4. **RUNTIME-02**：NEE 消除 → PARTIALLY（1×401），维持 P3/R4；修复验收口径=0×401 或时序修复。
5. **RUNTIME-03/04**：CONFIRMED → 维持 P2（RUNTIME-04 Gate=是）。
6. **RUNTIME-05**：审计环境门槛达成（部署 ≥7fc02cc7 且 SHA 在案）→ STALE-IMAGE 全集复测完成；**产品部署 NOT VERIFIED 维持不变**。
7. 新增 NEW-R1-0-1/2 两条新观测，供 R1/R3 批次认领（不占用历史 ID）。

## 11. 全套矩阵重跑（12 计划 R1-0 验收项补充）

按 `12-remediation-plan-r1.md` R1-0 行「重跑 evidence/scripts 全套」要求，原审计 `shots.mjs`（74 页 / 131 组合）与 `zoom.mjs`（7 页 × 125%/150%）已在本审计环境**原样重跑**（脚本未改，`UIUX_BASE_URL=http://127.0.0.1:8093`、`UIUX_REPO_ROOT` 指向 7fc02cc7 worktree、`UIUX_PROJECT_ID` 指向种子项目）：

| 项 | 结果 |
|---|---|
| shots 矩阵 | **131/131 组合成功、0 error 条目**（与原审计覆盖率一致）；产物 `r1-0/evidence/refreshed-evidence.json`（145 张截图在 `shots-full-uixr10-1796018050497-jrtery/`） |
| zoom 矩阵 | 7 页 × 2 档全采；产物 `refreshed-zoom-evidence.json` |
| 溢出组合总数 | 41 个页面-视口组合 mainOverflowX=true（含全部 LAY-11/12 确认页 + 1280/1024 窄视口系列，如 command-center@1280 341/314——与 LAY-01 几何结论互证） |
| served 品牌 | refreshed-evidence.json 全量 `title=Cognivance`（旧镜像时代 "AI R&D Workspace" 不再出现，RUNTIME-05 审计环境解除的矩阵级佐证） |

与聚焦复测（§3）的关系：§3 用的是 `uixr10-retest.mjs`（复用原 lib.mjs 测量口径 + 新增 offender 定位）；本节为原脚本全矩阵刷新，两者数值一致（如 personal@1440=476/474、backlog@1440=736/474）。原始 `evidence/` 目录证据未覆写。

## 12. 后续建议

1. R1-4（LAY-11/12 适配）可直接开工：复测确认页=必改；未复现 3 页在数据充实后以本 runner 同探针复核（UIUX_PROJECT_ID 换真实项目即可）。
2. readiness/planning 的缺失 i18n key（NEW-R1-0-2）建议与 `pnpm check:i18n` 门禁一起核查（为何 CI 门禁未拦截），并入 R3-9 或 R1-4 顺带修复。
3. `/personal` +2px（NEW-R1-0-1）为低风险顺带项，随 R1-4 验收（mainOverflowX=false）一并覆盖。
4. RUNTIME-02 的 1×401：落地首查前等待 token 就绪（或延迟首查），修复后以本 runner 的 login 步骤复测（期望 0×401）。
5. 产品部署核验（Harbor 1.0.0 内容 ≙ 7fc02cc7?）仍为开放项：建议以 Harbor digest 对照本报告重建镜像层摘要，或直接在产品环境执行同款 build-provenance 流程。
