# WP-UIUX-01-R1-0-PUBLISH · 交付报告（复测材料受控提交与发布）

- 任务：WP-UIUX-01-R1-0-PUBLISH（复测材料受控提交与发布）
- 执行时间：2026-11-30 15:1x~15:2x +0800
- 本报告自身由后续追加提交纳入（不含自身 SHA，项目惯例）；**材料提交 SHA 见下文，唯一且已推送双远端**

## 1. Git 发布事实

| 项 | 值 |
|---|---|
| 提交前 HEAD（本地=github=origin） | `45616050f7635a9deb9409222185527639f77e93` |
| 材料 commit（提交 1，全部 R1-0 材料） | **`898c23e93a529333c652831be673d2dfda2dc4a6`**，message `docs(audit): add UIUX-01 R1-0 environment retest evidence`，parent=45616050 |
| 推送后远端 HEAD（github 与 origin） | `898c23e93a529333c652831be673d2dfda2dc4a6`（`git fetch` 后本地/github/origin 三方 rev-parse 相等） |
| 推送顺序 | github（权威）→ origin（192.168.2.16 同步副本），均 fast-forward `45616050..898c23e9`，无 force |
| PR #15 | **OPEN / Draft / head=898c23e9**（随分支推送自动更新；未合并、未重写历史） |
| 本报告（提交 2） | 追加式单独提交，仅含本文件；推送后远端 HEAD 以 git log/GitHub 为准 |

## 2. 文件变更清单及分类统计（提交 898c23e9）

| 分类 | 数量 | 明细 |
|---|---|---|
| R1-0 报告 | 3 | ENV-INVENTORY / ENV-BUILD / RETEST-REPORT（`r1-0/`） |
| R1-0 证据 JSON | 3 | retest-evidence.json（聚焦 30 组合）、refreshed-evidence.json（131 组合）、refreshed-zoom-evidence.json（14 组合） |
| R1-0 复测驱动脚本 | 1 | `r1-0/evidence/scripts/uixr10-retest.mjs`（复用原审计 lib.mjs 口径） |
| R1-0 新截图 | 179 | 聚焦 34（shots-uixr10-…/）+ 全套矩阵 145（shots-full-uixr10-…/），共 17.3MB |
| 主审计文档更新（追加式） | 4 | 00-executive-report / 10-issue-register（含新 §2.8 NEW-R1-0-1/2 行）/ 11-independent-review / 12-remediation-plan |
| 证据说明更新 | 1 | `evidence/README.md`（R1-0 补记段） |
| **合计** | **191 文件**，+5400 / −18 行 | 全部位于 `docs/audit/uiux-2026-11-30/`（`git show --name-only \| grep -cv 'docs/audit/uiux-2026-11-30'` = 0） |

## 3. 保护性核对（全部通过）

| 项 | 结果 |
|---|---|
| 业务代码变更数量 | **0**（提交不含任何 `apps/ crates/ ai-frontend/ infrastructure/` 等业务路径文件） |
| 用户既有 WIP | 197 项暂存删除 + 35 项未暂存修改 + 17 项 untracked **原样保留**（提交前后 `git status` 分类计数一致；提交采用 pathspec 限定审计目录，未用 `git add -A/.`） |
| 原始 163 张截图 | **0 改动**（`git status -- docs/audit/uiux-2026-11-30/screenshots/` 为空；目录计数 163 不变） |
| 原始 evidence JSON（evidence.json / zoom-evidence.json / a11y.json） | 0 改动 |
| 提交方式 | 追加式单 parent 提交，无 reset/clean/stash/amend/rebase/force push |

## 4. 提交前核验记录（任务 §三 12 项）

1. 审计代码基线=**`7fc02cc7`** ✓（构建 worktree HEAD 实测 + 镜像 OCI label `org.opencontainers.image.revision`）
2. 镜像 SHA/digest/label/容器 ID/Compose project 对应 ✓（4 容器 `.Image` = 4 镜像 ID：pm-api `fed5dc5e9271`、web `6fb05f25e090`、pm-worker `16ecc3c39ba6`、ai-pm-worker `22684a42ca93`；project=`ai-pm-uiux-r1-0` 18 容器）
3. requestHosts 仅独立审计环境 ✓（retest-evidence.json 全量归并 = `127.0.0.1:8093` 单一主机）
4. DB/网络/卷隔离 ✓（卷仅 `uixr10_*` 6 个；网络 `ai-pm-uiux-r1-0_net`；审计库 `aipm` 49 表，与现役 full-dev `postgres` 库/16433 开发库零交集）
5. 原始 163 张截图未覆盖 ✓（见 §3）
6. 131 组合统计与 refreshed-evidence.json 一致 ✓（74 页/131 组合/0 error 条目）
7. 179 张截图与索引一致 ✓（34+145；RETEST-REPORT §6 索引对应 retest-evidence.json 条目）
8. 状态分类未合并 ✓（CONFIRMED / NOT_REPRODUCED / PARTIALLY_REPRODUCED / NOT_TESTED 按 RETEST-REPORT §3 口径分别标注；LAY-12 内部 4+3 分列）
9. NEW-R1-0-1/2 已进入唯一问题主表 ✓（`10-issue-register-r1.md` §2.8，独立编号、不占历史 ID；§1 统计口径加注）
10. RUNTIME-05 两面分开表达 ✓（主表行：审计环境部分已达成 + **产品部署 NOT VERIFIED 维持**，Harbor 1.0.0 内容核验开放）
11. CSS zoom 未覆盖边界保留 ✓（RETEST-REPORT §7 新增行：缩放均为仿真口径，浏览器原生缩放/CSS zoom 不据此外推）
12. RUNTIME-02 未标记为已解决 ✓（主表+报告均记 PARTIALLY：1×401 仍存在，R4 仍开放）

## 5. 未提交文件及原因

| 范围 | 状态 |
|---|---|
| R1-0 审计材料 | **全部入库**（本任务 §二清单 9 类全部在提交 898c23e9 中；截图 18MB/179 张符合仓内既有 163 张先例策略，未被 ignore） |
| 用户其他 WIP（197 D / 35 M / 17 ??） | 有意不纳入（任务禁止纳入无关 WIP；其中包含用户在途业务变更，归属用户处置） |

## 6. 尚未解决的核验事项（开放项，不阻断本发布）

1. **产品部署镜像内容核验**（Harbor cognivance 1.0.0 ≙ `7fc02cc7`?）——维持 NOT VERIFIED（12 计划 R1-0 附带项，须产品侧核验）。
2. 浏览器原生缩放 / CSS zoom 真实档位、屏幕阅读器、全站键盘路径、320px 视口——维持原审计边界（11 §5.2、RETEST-REPORT §7）。
3. LAY-12 三页 NOT_REPRODUCED 项（command-center/visualizations/discovery）在数据体量充实后可用 `uixr10-retest.mjs` 同探针复核（UIUX_PROJECT_ID 换真实项目）。
4. NEW-R1-0-2 的 i18n 门禁漏拦原因（`pnpm check:i18n` 为何未拦截缺失 key）待 R3 批次核查。

## 7. 终态

**`READY FOR INDEPENDENT REVIEW`**

判定依据：材料 commit `898c23e9` 已推送 github（权威）与 origin，推送后两远端 HEAD 与本地一致（三方 rev-parse 相等）；RETEST-REPORT、三份证据 JSON、179 张截图、主表更新均经 GitHub Contents API 抽检可读（报告 18808 字节、截图二进制 93058 字节与本地一致、r1-0 与 evidence 目录清单完整）；PR #15 保持 OPEN / Draft / 未合并。
