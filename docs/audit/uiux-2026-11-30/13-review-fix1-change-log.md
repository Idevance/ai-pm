# UIUX-01-R1-FIX1 · 复审问题修正变更记录

> 分支：`audit/uiux-01-review-r1`；PR：#15（Draft/Open，未合并）。
> 本提交为**分支重写**：FIX1 要求清除明文凭据，故将原 R1 提交 `30b82dff`（含 `login.mjs`/`member-probe.mjs` 硬编码口令）与本 FIX 修订**合并重写为单一提交**，分支历史中不再存在含凭据的提交对象引用。被替换的 `30b82dff` 中泄露的口令已通过 **DB 轮换作废**（见 FIX1-④），双保险。

## FIX1 · 删除明文测试凭据

1. `evidence/scripts/` 全部 9 个脚本已无硬编码账号/口令（`grep Uixaudit|Uixmember` 零命中）；口令经 `UIUX_AUDIT_PASSWORD` / `UIUX_MEMBER_PASSWORD` 注入，缺失时 `requireEnv` 直接退出（login.mjs/member-probe.mjs）。
2. 用户名可用 `UIUX_AUDIT_USERNAME` / `UIUX_MEMBER_USERNAME` 覆盖（默认 uixaudit/uixmember）。
3. `evidence/README.md` 增加环境变量表（含必填标注与注入方式）。
4. **Git 历史**：含凭据的 `30b82dff` 已被分支重写清除（本提交为唯一分支提交）；远端旧对象随 force-push 失去引用。
5. **凭据轮换**：uixaudit / uixmember 口令已于 2026-11-30 在本地 full-dev 库轮换（argon2id m=19456,t=2,p=1）；**验证**：新口令双账号登录成功、旧口令（字面量略，已作废不赘述）登录 401。新口令仅存本地密管文件（`C:\Users\Administrator\ego\uiux-audit-20261130\.env.audit`，0600），不入仓。
6. 日志/异常输出检查：脚本输出仅含 URL/错误文案/诊断指标，无凭据；错误态截图使用的 `WrongPassword!123` 为**故意无效口令**（非真实凭据），保留。

## FIX2 · 脚本路径可移植化

- `lib.mjs` 重写：`import.meta.url`+`fileURLToPath` 自定位仓库根（上溯 5 级，可 `UIUX_REPO_ROOT` 覆盖）；`createRequire` 锚定 `<repo>/ai-frontend/package.json`；服务 `UIUX_BASE_URL`、截图 `UIUX_SHOTS_DIR`、storage `UIUX_STATE_DIR` 全部可配（默认：BASE=8092、SHOTS=仓内 screenshots、STATE=系统临时目录）。
- 9 个脚本统一走 lib 常量；证据 JSON 输出改 `STATE_DIR`（不覆写仓内原始副本）；启动前 `preflight` 检查依赖/服务健康/storage 存在性。
- **Windows 实跑验证（2026-11-30）**：`login.mjs`、`member-probe.mjs`、`probe404.mjs`、`a11y-probe.mjs` 以轮换后凭据 + 临时 SHOTS/STATE 目录端到端通过（preflight→登录→采集→落盘，原始证据零覆写）；`shots/interactions/zoom` 通过 `node --check` 语法检查，未重跑全量（约 30 分钟，留待 R1-0 复测执行）——**不声称全脚本重跑验证**。

## FIX3 · 覆盖率声明修正（真实统计）

| 档 | 页数 | 视口/页 | 组合 | 实采 |
|---|---|---|---|---|
| all（4 视口） | 13 | 4 | 52 | 52 ✓ |
| resp（3 视口） | 9 | 3 | 27 | 27 ✓ |
| one（单视口） | 52 | 1（1440×900） | 52 | 52 ✓ |
| 合计 | **74** | — | **131** | **131（失败/跳过 0）** |

- 163 张截图 = shots 131 + 交互态 11 + member 视角 4 + 登录流程 3 + 缩放 14（7 页×2）。
- 已修正文案：`00`（方法行）、`07`（数据源行）、`08`（两处）、`evidence/README.md`；**「74 页 × 4 视口」表述全仓清零**，README 明确警告不得如此表述。未补造任何截图。

## FIX4 · 审计环境门禁与产品发布门禁拆分

- **RUNTIME-05** 重定性：证据仅证明 full-dev **审计环境**陈旧 → `P1 / 必须整改 / R1 / Gate=否（审计环境验收门槛）`；主表 §2.6/§3.6、11 §三、12 R1-0 同步改写。
- **产品 Release Gate = 12 项**（原 13，移除 RUNTIME-05）：IA-01、IA-03、LAY-01、LAY-11、LAY-12、IC-01、IC-02、IC-04、A11Y-01、A11Y-02、A11Y-11、RUNTIME-04。
- 产品侧核对：**NOT VERIFIED**；间接线索 = Harbor 1.0.0 批次对应 `0764df37`（晚于 rebrand），未核验镜像内容——列入 R1-0 附带核对，若同样陈旧则另立产品 Gate 项。
- LAY-11/12 等 STALE-IMAGE 数值维持「复测前待验证」标注，未声称已解除。

## FIX5 · 00 摘要与主表一致

- `00` §一.3 表头声明「本表为摘要，唯一权威等级以 10 主表为准」，不再维护独立分级。
- 修正项：/feeds P0→**P1**（IA-01，注明升 P0 条件）；AI 停止 P1（前端轮询 + NEE 语义）；Table/Select **P2**（DS-07）、Pagination **P3**（IC-06 待规模验证）；row8 改审计环境门槛定性；问题总账行 Gate 13→**12**；§一.5 残留 "（P0）" 清除；§一.10 步骤块改为「裁决已完成 + R1=12 Gate + R1-0」。全仓 `二选一/待拍板/待产品负责人` 残留清零。

## FIX6 · AI 停止生成语义澄清

- IC-04（10 主表 + 详情）与 12 R1-6、11 §四三处一致拆分：**①前端停止轮询（可先行）②服务端取消生成（端点未核证=NEE 独立需求单）③Runner 终止执行（未核证）**。
- 约束：服务端取消可用前，前端按钮语义须与实际行为一致（「停止获取/停止追问」而非「停止生成」）；**禁止以清除前端 pending 伪造任务已取消**；验收分前端/服务端/Runner 三层分别检查。

## 交付清单（本提交）

新增 `13-review-fix1-change-log.md`；重写 `evidence/scripts/lib.mjs`、`login.mjs`、`member-probe.mjs`；修订 `evidence/scripts/{shots,interactions,zoom,a11y-probe,probe404,probe404b}.mjs`、`evidence/README.md`、`00/07/08/09/10/11/12`。**未修改 `ai-frontend/` 与任何业务代码；未删除任何原始截图或证据。**

## 终态

`READY FOR INDEPENDENT REVIEW R1-FIX1`（Draft / Open / 未合并；不宣称前端业务整改完成）。
