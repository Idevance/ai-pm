# WP-UIUX-01-R1-FIX3 · 交付报告（DELIVERY）

> 分支：`audit/uiux-01-review-r1`；PR：#15（Open / Draft，未合并）。
> 修复前 HEAD：`3a59b865`；最终 HEAD：**本提交自身**（提交无法内嵌自身 SHA，以推送后本地/远端/PR 三方核对输出为准）。追加式提交，未重写历史、未 force push。

## 一、两项修复说明

### FIX3-01 · 清理 00 报告中的品牌错误结论（00-executive-report.md）

- §一.4 第 2 项「index.html title『AI R&D Workspace』…——漏改」改写为：**【已证伪撤销，RUNTIME-01A/B】**代码早已统一 Cognivance（index.html:11、locales auth/shell、TopBar 品牌图）；「AI R&D Workspace」观测来自 **2026-11-24 陈旧运行镜像**，属部署陈旧（RUNTIME-05，审计环境验收门槛），**不是当前代码缺陷，不列入任何问题等级**。
- 连带修正 §一.10 第 1 步任务块（唯一引用已撤销 RUNTIME-01 之处）：按 12 计划对齐为「R1-0 镜像更新+复测（RUNTIME-05，解除 STALE-IMAGE）」与主表 R1 任务清单，并注明 DS-07、IC-12/13/15/16/20/21 归 R3。
- 全文扫描：`AI R&D Workspace` 仅存在于 §一.4 第 2 项对已证伪断言的引述（带撤销标记）；无其他与 RUNTIME-05 / STALE-IMAGE 状态矛盾的旧结论。问题主表与严重度未做任何调整。

### FIX3-02 · RUN_ID 唯一性（evidence/scripts/lib.mjs）

- RUN_ID 默认值升级：秒级时间戳 → **毫秒 ISO 时间戳（`[:]`/`.` 归一为 `-`）+ `crypto.randomBytes(3)` 十六进制随机后缀**；保留时间戳可读性。
- 显式 `UIUX_RUN_ID` 优先行为不变；SHOTS 默认仍在系统临时目录；`UIUX_SHOTS_DIR` 显式配置的优先级与行为不变。

## 二、RUN_ID 测试结果（2026-11-30 当场执行，退出码实测）

| # | 测试 | 结果 | 退出码 |
|---|---|---|---|
| 1 | 两次独立进程（同秒窗口）默认 RUN_ID | `…04-55-40-938Z-059d24` ≠ `…04-55-41-048Z-57dd82` | 0 |
| 2 | 两个默认 SHOTS（同进程双模块实例，均在同一秒 `04-55-31` 内） | `…-861Z-006a08` ≠ `…-863Z-f6072d` | 0 |
| 3 | 显式 `UIUX_RUN_ID=run-fixed-001` | 两次运行均稳定 = `run-fixed-001`，SHOTS 目录后缀一致 | 0 |
| 4 | 显式 `UIUX_SHOTS_DIR=D:/tmp/explicit-shots` | 精确采用用户目录 | 0 |
| 5 | 默认 SHOTS 不指向仓内原始 screenshots | 临时目录运行子目录 | 0 |

注：单进程内重复 `import` 同一模块实例返回同一 RUN_ID 属设计行为（一次运行一个 id）；首次 TEST1 用同进程双 import 得到相同值即为该假象，已用双进程法重测。

## 三、验证结果（任务「验证」全项）

1. 全部 9 个 .mjs `node --check` 通过。
2. RUN_ID 唯一性：上表 1/2/3 ✅。
3. 默认与显式截图目录：上表 4/5 ✅。
4. 00 品牌问题结论：已改写为证伪撤销（FIX3-01），全文扫描通过。
5. Markdown 链接：6 个核心文档相对引用 0 缺失。
6. `git diff --check`：干净。
7. 原始 163 张截图：`git status` 零修改、计数 163 ✅。
8. 本次变更仅 `docs/audit/`：`ai-frontend` 触及 = 0。

## 四、文件变更清单（本提交）

| 文件 | 变更 |
|---|---|
| `00-executive-report.md` | FIX3-01 两处 |
| `evidence/scripts/lib.mjs` | FIX3-02 RUN_ID |
| `WP-UIUX-01-R1-FIX3-DELIVERY.md` | 本报告（新增） |

## 五、PR 状态

PR #15：**Open / Draft / 未合并**；推送后 local / origin / GitHub PR HEAD 三方一致（核对输出随交付消息给出）。

## 六、最终状态

`READY FOR INDEPENDENT REVIEW`（R1-FIX3 完成；仅为审计文档与脚本修订，非 UIUX 产品整改）。
