# UIUX-01 实测证据与复现说明（R1-FIX1 修订）

> 本目录为 2026-11-30 原审计浏览器实测的原始数据与驱动脚本。
> **R1-FIX1 变更**：① 脚本凭据全部改为环境变量注入（`UIUX_AUDIT_PASSWORD` / `UIUX_MEMBER_PASSWORD` 等），不再含任何明文凭据；② 路径可移植化（`import.meta.url` 自定位仓库根，服务/目录可配）；③ 启动前 preflight 检查依赖与服务健康；④ 审计账号密码已在本地环境轮换（详见 `../13-review-fix1-change-log.md`）。
> **证据基线声明**：实测运行于 full-dev 前端容器（镜像构建于 **2026-11-24 17:43 +0800**，≈`f083f971`），早于 79cdfc2b（11-25 字体/本地化）与 4 个品牌提交。代码静态结论基线 = `7fc02cc7`。溢出/文本度量数值标 `STALE-IMAGE`，须在**审计环境镜像更新（主表 RUNTIME-05，R1-0）**后复测。
> **门禁拆分（R1-FIX1）**：RUNTIME-05 是**审计环境验收门槛**，不是产品发布门禁——现有证据仅证明 full-dev 审计环境陈旧；正式产品部署是否陈旧 = NOT VERIFIED（间接线索：Harbor 1.0.0 批次对应 `0764df37`，未核验镜像内容）。

## 环境变量

| 变量 | 必填 | 默认 | 说明 |
|---|---|---|---|
| `UIUX_AUDIT_USERNAME` | 否 | `uixaudit` | Owner 视角账号 |
| `UIUX_AUDIT_PASSWORD` | **是** | — | Owner 账号口令（已轮换；从本地密管注入，禁止入仓） |
| `UIUX_MEMBER_USERNAME` | 否 | `uixmember` | member 视角账号 |
| `UIUX_MEMBER_PASSWORD` | **是**（member-probe） | — | member 账号口令（同上） |
| `UIUX_BASE_URL` | 否 | `http://127.0.0.1:8092` | 前端服务地址 |
| `UIUX_SHOTS_DIR` | 否 | `<系统临时目录>/uiux-audit-shots/<RUN_ID>`（R1-FIX2-03：**每次运行独立子目录，绝不默认写入仓内原始证据目录**） | 截图输出目录；需固定位置时显式设置；`UIUX_RUN_ID` 可固定运行实例 id 便于复现 |
| `UIUX_STATE_DIR` | 否 | `<系统临时目录>/uiux-audit-state`（preflight 自动创建） | storage state 与新采证据 JSON 的输出目录 |
| `UIUX_REPO_ROOT` | 否 | 由脚本位置自动推导（上溯 5 级） | 仓库根（脚本移出仓内时需显式指定） |
| `UIUX_PROJECT_ID` | 否 | TASKFLOW 项目 id | 数据采样项目 |

凭据获取：向审计管理者索取（本地 `.env.audit`，不入 Git）。密码缺失时 `requireEnv` 直接退出并提示。

## 覆盖率（真实统计，R1-FIX3 修正）

`shots.mjs` PAGES=74 页，VIEWPORTS 按 `all/resp/one` 三档：

| 档 | 页数 | 视口/页 | 组合 |
|---|---|---|---|
| all | 13 | 4 | 52 |
| resp | 9 | 3 | 27 |
| one | 52 | 1 | 52 |
| **合计** | **74** | — | **131** |

- **实采组合：131/131 成功，失败/跳过 0**（`evidence/evidence.json` 无 error 条目）。
- ⚠️ **不得表述为「74 页 × 4 视口」**——仅 13 页经过四视口，52 页仅单视口（1440×900）。
- 磁盘 163 张截图 = shots 131 + 交互态 11 + member 视角 4 + 登录流程 3 + 缩放 14（7 页 × 125%/150%）。

## 文件

| 文件 | 内容 |
|---|---|
| `evidence.json` | 74 页 / 131 组合：shellCols、doc/main 溢出、title、lang、h1、skipLink、控制台错误 |
| `zoom-evidence.json` | 7 页 × 125%/150% 缩放仿真同上指标 |
| `a11y.json` | 6 页 Tab 15 步遍历（outline/shadow 逐步）+ 每页 ~60 文本节点对比度采样（含 alpha 合成） |
| `scripts/*.mjs` | 9 个 Playwright(msedge) 驱动：login / shots / interactions / zoom / a11y-probe / member-probe / probe404×2 |

## 复现步骤（与脚本真实参数一致）

```bash
cd <repo>/docs/audit/uiux-2026-11-30/evidence/scripts
# 注入凭据（本地密管；示例为文件方式，凭据值不得进入命令行历史与仓库）
set -a; . /path/to/your/.env.audit; set +a
# 可选覆盖
export UIUX_BASE_URL=http://127.0.0.1:8092
# UIUX_SHOTS_DIR 默认已在系统临时目录（每次运行独立子目录）；如需固定输出位置：
# export UIUX_SHOTS_DIR="$TMPDIR/uiux-shots"
export UIUX_STATE_DIR="$TMPDIR/uiux-state"

node login.mjs            # Owner 登录 + 登录页三态截图 + storage.json
node member-probe.mjs     # member 视角 4 场景（独立登录）
node shots.mjs            # 主矩阵 131 组合（约 20 分钟）
node interactions.mjs     # 交互态 11 场景
node zoom.mjs             # 缩放 7 页 × 2 档
node a11y-probe.mjs       # 键盘遍历 + 对比度探针 6 页
```

- 依赖：① `ai-frontend/node_modules` 的 playwright-core（preflight 现已显式检查可解析性，缺失时给出安装指引）；② **本机须已安装可用的 Microsoft Edge 浏览器**——`channel=msedge` 使用系统 Edge，playwright-core 不自带浏览器；③ 服务不健康或 storage 缺失会直接退出并提示。
- 证据 JSON 输出到 `UIUX_STATE_DIR`（不覆写本目录已入库的原始 evidence 副本）。
- ego-browser 对本应用 captureScreenshot 挂死（见 11 §证据纠正），故使用 playwright-core。

## Windows 实跑验证（R1-FIX1，2026-11-30）

`login.mjs` / `member-probe.mjs` / `probe404.mjs` / `a11y-probe.mjs` 四脚本在 Windows（full-dev 真实后端 8092）以轮换后凭据+临时 SHOTS/STATE 目录**端到端实跑通过**（preflight→登录→采集→落盘），原始证据未被覆写。`shots.mjs`/`interactions.mjs`/`zoom.mjs` 通过语法静态检查（`node --check`），未重跑全量（约 30 分钟，留待 R1-0 复测时执行）——**不声称全脚本重跑验证**。

> **R1-0 补记（2026-11-30）**：`shots.mjs` 与 `zoom.mjs` 全套已在 R1-0 独立审计环境（`http://127.0.0.1:8093`，`7fc02cc7` 基线构建，隔离 compose 栈）以本目录脚本原样重跑（`UIUX_REPO_ROOT` 指向基线 worktree、`UIUX_PROJECT_ID` 指向审计种子项目）；产物归档于 `r1-0/evidence/refreshed-evidence.json`、`r1-0/evidence/refreshed-zoom-evidence.json` 与 `r1-0/evidence/shots-full-uixr10-1796018050497-jrtery/`。本目录原始证据仍为旧镜像基线、未覆写。STALE-IMAGE 项的聚焦复测见 `r1-0/WP-UIUX-01-R1-0-RETEST-REPORT.md`。

## 已知证据缺口（NEEDS EVIDENCE）

- 未做 320px 视口、屏幕阅读器、全站键盘路径、全部弹层焦点行为验证。
- 52 页仅单视口采样；溢出数值 STALE-IMAGE 待 R1-0 复测。
- `interactions.mjs` 首轮（项目数据不可见期）曾录得 404 控制台噪音，第二轮已消除；`evidence.json` 为第二轮干净数据。
