# UIUX-01-R1 · 12 最终整改计划（Remediation Plan R1）

> 问题口径唯一来源：`10-issue-register-r1.md`（ID/Sev/Class/Gate 以主表为准）。
> 裁决依据：`11-independent-review-r1.md`。
> 本计划取代 09 §批次结构；09 保留作原始登记上下文。
> **明示约束：R1 完成不等于所有 P1 解除**——IA-02、LAY-00（P1）属 R2；DS-07 等 P2 属 R3。

## R0 · 通用门禁（每阶段验收均须）

- `pnpm check:i18n`、`scripts/check-prism-tokens.js`、`ai-frontend/build/release-guard.ts` 全绿；
- 契约测试随改同步更新（layout.test.ts / tokens.test.ts）；
- 涉及实测数值的项，修复后按 `evidence/scripts/` 重跑对应探针刷新 evidence.json；
- 不引入 mock（AGENTS.md 规则 4）；不改后端 API/权限/审批语义（后端配合项单独列）。

---

## R1 · 发布阻断缺陷修复（Gate=是 共 12 项；另含 1 项审计环境验收门槛 R1-0）

**进入条件**：本计划获批；分支自最新 master。
**任务依赖与并行**：R1-0 为其余项的**验收前置**（复测基线）；R1-1~R1-11 相互无文件域冲突，可全并行。

| # | 任务 | 主表 ID | 要点 | 验收（摘要） |
|---|---|---|---|---|
| R1-0 | **审计环境镜像更新 + 证据复测**（Audit Environment Gate，非产品发布门禁） | RUNTIME-05 + STALE-IMAGE 全集 | 按 7fc02cc7 固化引用重建/更新 full-dev 8092；核对构建对应 SHA；重跑 evidence/scripts 全套；**附带核对正式产品部署版本**（Harbor 批次对应 0764df37 为间接线索，须核验镜像内容——若产品部署同样陈旧，则另立产品 Gate 项）→ **2026-11-30 执行记录（WP-UIUX-01-R1-0）**：改以**独立隔离审计栈**（compose project `ai-pm-uiux-r1-0`，不动用户现役 full-dev）从 `7fc02cc7` detached worktree 构建镜像（SHA 入镜像 label）；evidence/scripts 的 shots+zoom 全套与聚焦复测 runner（30 组合）均已重跑；溢出/401/探针数值复核完成（LAY-11 CONFIRMED、LAY-12 4/7 CONFIRMED+3 NOT_REPRODUCED、RUNTIME-02 1×401、RUNTIME-03/04 CONFIRMED）；**产品部署（Harbor 1.0.0 内容）核验仍开放=NOT VERIFIED 维持** | 审计环境部署 ≥7fc02cc7 构建且 SHA 在案 ✅（r1-0/ENV-BUILD §5）；evidence.json 刷新 ✅（r1-0/evidence/refreshed-evidence.json + retest-evidence.json）；溢出/401/探针数值复核 ✅（RETEST-REPORT §3）；产品部署核对结论归档 ⏳（NOT VERIFIED 维持） |
| R1-1 | 未保存变更保护 | IC-01（P0） | useDirtyGuard + beforeEach + 全局三选一对话框；范围=真实 dirty 页（SettingsProjectGeneral/AiModelPolicies/PersonalProfile/PersonalSecurity/需求 EditSheet） | dirty 离开出三选一；刷新出原生提醒；非 dirty 页不受影响 |
| R1-2 | /feeds 路由注册 | IA-01 | 注册 /feeds→FeedsView；global 组或 /personal 挂入口 | 详情返回不 404；≥1 非面板入口 |
| R1-3 | 壳层响应式断点 | LAY-01 | ≤1360 收窄 Context；≤1180 Chat 可展开；1024 Context 默认折叠（DR-C5 条款） | 1280 主区≥480；1024 主区≥640；无横向溢出 |
| R1-4 | 1440 页面溢出适配 | LAY-11 + LAY-12 | 容器查询窄档（看板横向滚动带/单列化；settings 四页单栏化） | 1440 四栏下 8 页 mainOverflowX=false（R1-0 复测确认） |
| R1-5 | 浮层焦点管理 | IC-02 + A11Y-02 | ConfirmationDialog→reka AlertDialog（勾选框接状态）；SearchPalette 补 trap+还焦 | Tab 循环/Escape/还焦；requireCheck 生效 |
| R1-6 | AI 停止能力（前端停止轮询层） | IC-04 | **FIX6 三层语义**：①前端=停止按钮（语义与实际行为一致，服务端取消可用前标「停止获取/停止追问」）+轮询中止+pending 清理；②服务端取消生成、③Runner 终止=独立 NEE 需求单，不在本任务范围 | 前端：停止后无悬挂 pending 且可继续会话（**不检查服务端/Runner 状态——它们属②③**）；禁止以清 pending 伪造取消 |
| R1-7 | 权限过滤实现 | IA-03（R1 半） | meta.permission + 守卫消费 auth store permissions + 菜单过滤 + 403→/auth/unauthorized；**矩阵终态与菜单 IA 归属留 R2**，但过滤机制必须进本门禁 | member 不见管理组；直 URL 落 403 页 |
| R1-8 | 管理页错误归一 | RUNTIME-04 | 原始异常映射 i18n 文案 | UI 无英文异常/原始 message |
| R1-9 | 无权访问语义 | RUNTIME-03（+IA-12） | 403/404→「无权访问」+切换出口；currentProjectId 写入前校验 | member 两场景文案正确 |
| R1-10 | viewport 解禁缩放 | A11Y-01 | index.html:8-9 一行修复 | 触屏可缩放 |
| R1-11 | 时间戳对比度 | A11Y-11 | 5 处 --text-disabled→--text-secondary | 实测 ≥4.5:1 |

**发布阻断解除条件**：上表 13 个 Gate 项全部验收通过（含 R1-0 复测）。
**明示**：此时 IA-02/LAY-00（P1/R2）与全部 R3/R4 项仍未解除。

---

## R2 · 产品与信息架构收敛（裁决落地）

**进入条件**：R1 完成（或并行推进但验收在 R1 后）；R2 决策问题 D1~D3 裁决完成。
**依赖**：IA-02 依赖 IA-06 归属结论；LAY-00 与 R2-E1 结论联动（窄屏策略影响回归参数）。

| # | 任务 | 主表 ID | 要点 | 验收 |
|---|---|---|---|---|
| R2-1 | 四栏正式基线回归 | LAY-00 + LAY-00B + DS-04 | tokens/grid/layout.test/注释回归 188/518；188px 中文导航文案不折行验证；**518=基准非内容强制最大宽** | grid 实测 188/518/446/288；回归绿 |
| R2-2 | auxiliary 入口落地 | IA-02 | 按 11 §R2-2 矩阵：侧栏+3（看板/任务/设计），其余父级卡片/页签 | 每页 ≥1 非面板入口 |
| R2-3 | notifications 入口移除 | IA-05 | 移除侧栏项；TopBar 保留 | 侧栏无死入口 |
| R2-4 | 知识/认知/分析边界 | IA-06 | 依赖 D1~D3 裁决；双视图归一；数据投影核证（消 NEE） | 矩阵逐行落地；唯一权威视图 |
| R2-5 | 权限矩阵终态 | IA-03（R2 半） | 按 11 §R2-5 矩阵核对过滤面；「待核」项与后端确认 | 矩阵逐列验收 |
| R2-6 | 项目上下文短期修复 | IA-10（短期） | 项目切换同步 replace query（长期 /project/:code 结构另裁决） | 深链不丢上下文 |
| R2-7 | visualizations 去留 | IA-07 | 裁决保留+补入口 or 删除路由 | 无孤立路由 |
| R2-E1 | 窄屏 Drawer/Overlay 策略评估 | （LAY-01 衍生） | 评估 AI Chat/Context 窄屏转 Drawer/Overlay；产出实现任务包（实现归 R3） | 评估报告+任务包 |

---

## R3 · 组件与设计系统收敛

**进入条件**：R1 完成；R2-E1 结论可用（LAY-10 断点体系参数）。
**可并行**：各任务独立文件域。

| # | 任务 | 主表 ID |
|---|---|---|
| R3-1 | 未定义 token 清零 + 逐项影响归档（消 NEE） | DS-01 |
| R3-2 | z-index token 化 + 冲突复核（vsb/Confirmation 案例） | DS-03 |
| R3-3 | 模态/抽屉归一线（ReviewDetailDrawer 定向整改：初始焦点/还焦/aria，保持非模态） | DS-06 |
| R3-4 | Table/Select 状态位 + 四组「待扩展」落地 + 高频 4 页迁回 | DS-07 |
| R3-5 | 6 组重复组件归一 | DS-08 |
| R3-6 | 断点体系 4 档 token 化（1600/1280/1100/900） | LAY-10（连 LAY-02/03） |
| R3-7 | 设置域页框归一 | LAY-05 |
| R3-8 | 滚动模型白名单 | LAY-07 |
| R3-9 | 交互小项批：Toast 队列/必填标识/弹窗防重/公告确认/Skip link/IME/lang/路由焦点 | IC-08/12/13/15/16/20/21 + A11Y-07 |
| R3-10 | 死 token 清理收尾 | DS-04（若 R2-1 未尽） |

---

## R4 · 持续体验优化（可发布后）

IA-04 面包屑派生 · IA-08 页签一致性 · IA-09 /inbox · LAY-04 大 CSS 分解 · LAY-06 双口径 · LAY-08 max-width · LAY-09 页头 actions · IC-05 滚底 · IC-06 分页（规模阈值触发） · IC-09 Skeleton · IC-10 校验层 · IC-11 聚焦首错 · IC-17 选中持久化 · IC-19 筛选进 URL · IC-22 reduced-motion 兜底 · DS-02 裸 px · DS-05 台账刷新 · DS-09 死组件 · A11Y-08 Badge 复核 · A11Y-09 图板键盘替代 · A11Y-10 2.5.8 判定（消 NEE） · RUNTIME-02 401 修复（NEE 已由 R1-0 复测消除：1×401 仍存在，验收=0×401 或时序修复）。

---

## 依赖图（摘要）

```text
R1-0(镜像+复测) ──► R1-4/LAY-11,12 验收、RUNTIME-02 复测
IC-02 ──► DS-06(R3-3)、IC-15
IA-03(R1-7) ──► IA-12/RUNTIME-03、R2-5
R2(D1~D3 裁决) ──► R2-4(IA-06) ──► R2-2(IA-02 部分)
LAY-00(R2-1) ──► DS-04、LAY-00B
R2-E1 ──► R3-6(LAY-10 参数)
```

## 发布门槛汇总

- **产品 Release Gate=是（12 项）全部属 R1**：IA-01、IA-03、LAY-01、LAY-11、LAY-12、IC-01、IC-02、IC-04、A11Y-01、A11Y-02、A11Y-11、RUNTIME-04。
- **审计环境验收门槛（非产品发布门禁）**：RUNTIME-05/R1-0 —— 更新 full-dev 镜像+核对构建 SHA+重采证据；产品侧仅在核对发现同样陈旧时另立 Gate。
- R2/R3/R4 项**不阻断发布**，但 R2-1（正式基线回归）为 DR 合规必办项，建议与发布同批或紧随。
- 本计划不宣称：整改完成、WCAG 全站 AA 通过、R1 已通过验收。终态以独立复审结论为准。
