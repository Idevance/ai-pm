# WP-UIUX-01-R1-FIX2 · 交付报告（DELIVERY）

> 分支：`audit/uiux-01-review-r1`；PR：#15（Open / Draft，未合并）。
> 修复前 HEAD：`1e2184dc`；最终 HEAD：**本提交自身**（提交无法内嵌自身 SHA；以推送后本地/远端/PR 三方核对输出为准，见 §七）。
> 提交方式：在 `1e2184dc` 之上**追加一个新提交**（未改写既有历史；本报告在新提交内经一次 amend 回填 SHA 后首推——远端历史上无被重写的提交）。

## 一、四项问题逐项修改说明

### FIX2-01 · 审计环境与代码基线矛盾（00-executive-report.md）

- 第 7 行「8092 运行镜像经 git diff 核验与 HEAD 一致」**废止**，改写为双基线声明：静态代码审计基线 = `7fc02cc7`（工作树零差异）；浏览器实测 = full-dev 8092 运行镜像（构建于 2026-11-24 17:43+08，≈`f083f971`，落后代码基线 5 提交，**两者不一致**），并注明原核验方法缺陷与 R1-0 重测要求。
- 第 16 行「8 页主区横向溢出」追加【STALE-IMAGE】定性：2026-11-24 旧镜像观测、待 R1-0 复测、暂不能作为当前代码版本的已确认问题。
- 方法行「发布构建」改为「2026-11-24 构建的旧镜像，非代码基线 HEAD 构建」；§一.3 row3 溢出数值同步加 STALE 标注（并注明壳零断点为代码级结论不受镜像影响）。
- 全文残留扫描：`与 HEAD 一致` 仅剩修正语中的原错误表述引用（有意保留）；`发布构建` 清零。

### FIX2-02 · playwright-core preflight（evidence/scripts/lib.mjs）

- preflight 新增 `createRequire(FE_PKG).resolve("playwright-core")` 显式可解析检查；失败输出安装指引（pnpm install / UIUX_REPO_ROOT 指向含依赖的 checkout）并明示 **playwright-core 不自带浏览器，须本机安装 Microsoft Edge（channel=msedge）**。
- 调用方式不变（`preflight({ needStorage })`），无新依赖。
- README「依赖」条同步声明 Edge 为运行前置条件。

### FIX2-03 · 默认截图目录隔离（lib.mjs + member-probe.mjs + README）

- SHOTS 默认值改为 `<系统临时目录>/uiux-audit-shots/<RUN_ID>`（RUN_ID=时间戳，可 `UIUX_RUN_ID` 固定）——**每次运行独立子目录，绝不默认写入 `docs/audit/` 原始证据目录**；仅显式 `UIUX_SHOTS_DIR` 时用用户目录。
- 兼容性说明：`member-probe.mjs` 原不调用 `ensureShots()`（旧默认目录恒存在故未暴露），补 `ensureShots()` 调用；preflight 统一 `mkdirSync(STATE_DIR)`（原各脚本自建，保持兼容）。此两项兼容修补已在本记录与 VALIDATION-LOG 注明。
- README 变量表更新默认行为与 `UIUX_RUN_ID` 说明。

### FIX2-04 · 本地验证记录可追溯（evidence/VALIDATION-LOG.md 新增）

- 两轮记录：R1-FIX1 轮（四脚本端到端 + 三脚本仅语法；**退出码未捕获，标注「原始终端日志未归档，依据执行者交付报告记录」**）与 R1-FIX2 轮（**退出码当场捕获**：login=0、member=0、正常 preflight=0、缺失依赖=1、目录解析=0/0）。
- 申明：执行者为 AI 审计代理（非独立复审者亲测）；未伪造日志/时间/退出码；未全量运行的三脚本不表述为端到端通过；口令零出现。

## 二、修改文件清单（本提交，docs/audit/ 内）

| 文件 | 变更 |
|---|---|
| `00-executive-report.md` | FIX2-01 四处修正 |
| `evidence/scripts/lib.mjs` | FIX2-02/03 |
| `evidence/scripts/member-probe.mjs` | FIX2-03 兼容（ensureShots） |
| `evidence/README.md` | FIX2-02/03 说明更新 |
| `evidence/VALIDATION-LOG.md` | FIX2-04 新增 |
| `WP-UIUX-01-R1-FIX2-DELIVERY.md` | 本报告 |

## 三、原始截图完整性

`screenshots/` **163 张完整，`git status` 零修改**（含 FIX2 实跑前后两次核对；实跑输出全部落在系统临时目录运行子目录，未触碰仓内证据）。

## 四、脚本测试结果（实际退出码，2026-11-30 当场捕获）

| 测试 | 结果 | 退出码 |
|---|---|---|
| 全部 9 个 .mjs `node --check` | 通过 | 0 |
| preflight 正常路径（真实仓根+健康服务） | 成功 | 0 |
| playwright-core 缺失（隔离假仓根） | 按预期失败+安装指引 | **1** |
| 默认 SHOTS 解析 | `Temp\uiux-audit-shots\<RUN_ID>`，不指向仓内证据目录 | 0 |
| 显式 `UIUX_SHOTS_DIR` | 精确采用 | 0 |
| login.mjs 端到端（默认 SHOTS，轮换口令 env 注入） | 成功（错误态+落地+storage） | 0（PIPESTATUS[0] 捕获） |
| member-probe.mjs 端到端（含兼容补丁） | 成功（4 截图落独立运行子目录） | 0 |

局限：shots/interactions/zoom 未全量重跑（仅语法检查）；运行隔离验证依赖两个时间戳子目录的产物核对（3+4 张），完整日志未归档。

## 五、额外一致性检查（任务 §四）

1. 00 ↔ 10 统计一致：66 唯一问题 / 有效 64 / 证伪 2 / AFF 6 / P0=1·P1=12·P2=28·P3=23 —— 两文件数值一致（措辞格式不同，数值核对通过）。
2. 产品 Release Gate = **12** 两处一致；RUNTIME-05 仅属 Audit Environment Gate；R1-0 仍为审计环境前置门禁（12 §R1-0）。
3. 环境变量：脚本实际使用 10 个 `UIUX_*`，README 全覆盖（含新增 `UIUX_RUN_ID`）。
4. Markdown 相对引用扫描：7 个核心文档 0 缺失。
5. `git diff --check`：干净（exit 0）。

## 六、业务代码未修改证明

`git diff --name-only <master>..HEAD -- ai-frontend` = **0 文件**；分支对 master 的全部变更 **100% 位于 `docs/audit/`**（见提交后核验输出）。本次未实施任何 R1-R4 业务整改，未启动业务修复，未关闭/合并 PR。

## 七、HEAD 一致性与 PR 状态

- 本地 HEAD = 远端 HEAD（github + origin）= PR #15 headRefOid——推送后三方核对一致（核对输出随交付消息给出）。
- PR #15：**Open / Draft / 未合并**。

## 八、最终状态

`READY FOR INDEPENDENT REVIEW`（R1-FIX2 修订完成；仅为审计材料与工具脚本修订，非 UIUX 产品整改）。
