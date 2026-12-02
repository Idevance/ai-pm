# UIUX-01 本地验证记录（VALIDATION LOG）

> 目的：为审计报告中「客户端本地执行」类声明提供可追溯记录。
> **证据来源与局限**：本记录由执行者（AI 审计代理）交付报告整理；**原始终端日志未归档**（仅 FIX2 轮次的退出码为当场捕获）。这些操作非独立复审者亲自执行。
> **凭据声明**：所有口令仅经环境变量注入，未写入本文件、日志或仓库。

## 轮次一 · R1-FIX1（2026-11-30）

- 验证环境：Windows 10.0.26300（win32 x64）/ Git Bash；Node v26.13.1；playwright-core 取自 `ai-frontend/node_modules`（1.65.0）；channel=msedge（本机已装 Microsoft Edge）；full-dev 真实后端 127.0.0.1:8092（网关 3000）健康。
- 验证分支/HEAD：`audit/uiux-01-review-r1`；执行时为**含未提交 FIX1 修改的工作树**（该修改随后提交为分支重写提交 `1e2184dc`）。

| 脚本 | 验证方式 | 结果 | 退出码 | 备注 |
|---|---|---|---|---|
| login.mjs | 端到端 | 成功（preflight→错误态→登录落地 /personal→storage 落盘） | 未捕获（原始终端日志未归档；依据执行者交付报告记录流程完成输出） | 凭据经 env 注入（轮换后新口令） |
| member-probe.mjs | 端到端 | 成功（member 登录 + 4 场景截图落盘） | 未捕获（同上） | 输出目录为审计者本地旧路径（FIX1 时期默认） |
| probe404.mjs | 端到端 | 成功（4 页采样，无 ≥400 响应） | 未捕获（同上） | — |
| a11y-probe.mjs | 端到端 | 成功（6 页 Tab 遍历 + 对比度采样，a11y.json 落盘） | 未捕获（同上） | — |
| shots/interactions/zoom.mjs | `node --check` 语法检查 | 通过 | 0 | **未全量运行**——不得表述为端到端通过 |

- 附加（API 层，非脚本）：轮换后新口令两账号登录 200；旧口令（已作废）登录 401（curl/urllib 实测）。
- 原始终端日志：未归档。

## 轮次二 · R1-FIX2（2026-11-30，本记录当场捕获退出码）

- 验证环境：同轮次一；验证分支 `audit/uiux-01-review-r1`，**执行时 HEAD=`1e2184dc` + 工作树含未提交 FIX2 修改**（随后提交）。
- 脚本改动：lib.mjs（preflight 增 playwright-core 可解析检查；SHOTS 默认改系统临时目录运行实例子目录；preflight 自动创建 STATE_DIR）、member-probe.mjs（补 ensureShots 兼容）。

| 验证项 | 方式 | 结果 | 退出码 | 备注 |
|---|---|---|---|---|
| 全部 9 个 .mjs 语法 | `node --check` | 通过 | 0 | — |
| preflight 正常路径（真实仓根+健康服务） | node -e 直调 preflight | 成功（打印 playwright-core 解析路径、BASE 健康、SHOTS/STATE_DIR） | 0 | — |
| playwright-core 缺失失败路径 | 隔离假仓根（临时目录假 package.json，无 node_modules）直调 preflight | 按预期失败，输出安装指引（含「playwright-core 不自带浏览器，需本机安装 Edge」） | **1** | 隔离环境，未破坏真实依赖 |
| 默认 SHOTS 解析 | node -e 读取 | `…\Temp\uiux-audit-shots\<RUN_ID>`，**不含 docs/audit/screenshots** | 0 | RUN_ID=时间戳，运行间隔离 |
| 显式 UIUX_SHOTS_DIR | node -e 设 `D:/tmp/uiux-explicit` | 精确采用显式值 | 0 | — |
| login.mjs 端到端（默认 SHOTS） | 实跑（轮换后口令 env 注入） | 成功（错误态+落地 /personal+storage 落盘） | **0**（PIPESTATUS[0] 当场捕获） | 截图入 `…uiux-audit-shots/2026-11-30T04-48-12/`（3 张） |
| member-probe.mjs 端到端（默认 SHOTS + ensureShots 兼容补丁） | 实跑 | 成功（4 场景截图落盘） | **0**（当场捕获） | 截图入 `…2026-11-30T04-48-22/`（4 张） |
| 原始截图完整性 | `git status` screenshots 目录 + 文件计数 | 零修改 | 0 | 163 张完整在仓 |

- shots.mjs / interactions.mjs / zoom.mjs 本轮仍仅语法检查（未全量运行）——不表述为端到端通过。
- 原始终端日志：本轮关键退出码为当场捕获；完整日志未归档。
