# PR48-REVIEW — PR #48（MCP trusted-human 与显式工具权限）独立复核报告

- **观察时间**：2026-12-07
- **审查对象**：[PR #48](https://github.com/luqizheng/ai-pm/pull/48) `fix/mcp-trusted-human-and-tool-permissions` @ `b135f3d6651544f4851211970860e3d7305298a3`（顶 commit `docs(auth): enumerate caller authentication modes`），base `master` @ `c966f7ca421691e0676ccd965f38b81b46a35fa5`，merge-base=base（无分叉）。
- **PR 状态（核验时）**：OPEN / Draft / MERGEABLE；diff 恰 9 文件，+723/−86。
- **复核方式**：GitHub API 全量 CI 取证 + 临时 detached worktree（`b135f3d6` 精确检出）只读审查 + `--offline` 本地单测补偿验证。复核过程零源码/文档修改、零 commit/push（本报告文件为人类授权后的唯一交付）。
- **最终结论**：**CHANGES REQUIRED**（P1 测试编译破坏 + CI 环境断裂零测试证据；安全门禁逻辑本身经静态审查与本地单测验证为 sound）。

---

## A. GitHub / CI 状态

**Run `47822591138`（PA-08 Registry Portability，pull_request）已终态：failure，4 job 全红 + full tests 跳过。**

| Job | 结论 | 失败步骤 / 根因 |
|---|---|---|
| public-registry-build (146640786643) | failure | 步骤 6 `Verify all Digua crates resolve from crates.io`：digua_common_jwt/consul/file_sdk/http_client 四 crate 在 Cargo.lock 中找不到 `registry+https://github.com/rust-lang/crates.io-index` 行 → grep exit 1 |
| windows-mirror-lock (146640786590) | failure | 步骤 5 `Verify Windows OS-backed mirror lock semantics`：cargo 解析 `cognivance-artifact-client` 失败——**连接 `192.168.2.12:16444` 超时**（21s×多次重试） |
| linux-test-archive (146640786200) | failure | `Build and archive the complete workspace test suite`：同因 cargo metadata 失败（exit 102），**测试从未编译** |
| Linux workspace doctests (146640786839) | failure | `Run all workspace doctests`：同因（exit 101） |
| Linux full tests (shard) | skipped | 依赖 archive job 产物 |

**基线对照**：master 最近一次 run `47744988823`（@`cfb75f64`，2026-12-07 03:49）失败集合与上述**逐 job 完全一致**（4 failure + shard skip），其 windows-mirror-lock 日志同为 `192.168.2.12:16444` 连接超时；该 workflow 近 5 次 master run 全 failure。

**根因（人类负责人确认 + 仓库证据）**：内网 Kellnr 已永久迁移至 `crates.kudi.repos`；`.cargo/config.toml:7-12` 仍钉 `sparse+http://192.168.2.12:16444/api/v1/crates/`。该文件**不在 PR #48 diff 内**（9 文件清单可证）——CI 全红为存量环境断裂，非本 PR 引入；**但 CI 无法为本 PR 提供任何测试证据**。

**本地补偿验证**（HEAD 精确检出、`CARGO_NET_OFFLINE=true`、`CARGO_BUILD_RUSTC_WRAPPER=""`）：

| 测试目标 | 结果 |
|---|---|
| `pm-mcp --lib` | **1/1 绿**（`kb_confirmation_requires_interactive_human_authentication`：interactive 通过；client_credential/api_key/unknown/off 全 Forbidden） |
| `pm-api --lib auth::` | **11/11 绿**（registry==matrix 运行时等值、无重复分类、read/write 分类映射、batch/malformed/缺 method/name fail-closed、purpose 词表与回落推断 fail-closed 含非字符串 purpose） |
| `pm-application --test policy_engine` | **编译失败**（E0308，见 F-1——PR 引入） |

## B. SEC-01 结论（KB red-line confirm/veto 安全边界）

| 检查项 | 结论 | 证据（文件:行） |
|---|---|---|
| `pm_confirm_document_proposal` 仅 `provider=lmms ∧ auth_mode=interactive` | **PASS** | middleware `apps/pm-api/src/auth.rs:682`（非 lmms 或非 interactive → 403 IAM_PERM_3001）；工具层 `crates/pm-mcp/src/tools.rs:523-530` |
| `pm_veto_document_revision` 同限制 | **PASS** | 矩阵 `HumanInteractiveOnly`（auth.rs MCP_TOOL_PERMISSIONS）+ `tools.rs:566` |
| MCP middleware 执行认证通道检查 | **PASS** | `auth.rs:680-687`；层级=require_bearer(外)→resolve_principal→require_active→require_mcp_permission→attach_device_claim(内)（`routes.rs:277-285,465,636-647`） |
| 工具层复查 `CallerContext.human.auth_mode` | **PASS** | `tools.rs:523`；`crates/pm-mcp/src/caller.rs:31-55` 缺 HumanActor 即 Forbidden；HumanActor 唯一生产点=鉴权层（`auth.rs:197-207`） |
| `client_credential` fail-closed | **PASS** | cpk 通道 principal.auth_mode=`client_credential`（auth.rs:248-261）、provider=client-registry → middleware 403；集成测试在（未执行，见 F-6） |
| `api_key` / `service` / `unknown` fail-closed | **PASS** | `auth.rs:136-151` purpose 词表（api_key/auth_code→api_key；service/resource→service；未知值→unknown；缺失→旧推断）；pm-api lib 8 个 purpose 单测**本地全绿**；service 令牌另被 `resolve_principal` 全局拒（IAM_PERM_3003，auth.rs:330-336），到不了 /mcp 与 REST handler |
| `off` fail-closed | **PASS** | dev-off principal（auth.rs:440-453）；off 模式不挂 require_mcp_permission（routes.rs:277-285 guard_mcp=false），工具层 `require_interactive_human` 拒 `off`（本地单测绿）；REST handler 同拒 |
| `confirmed_by`/`vetoed_by` 仅 wire 兼容、不作审计 Actor | **PASS** | REST `documents.rs` 两 handler `let _ = body.confirmed_by/vetoed_by` 丢弃、实参 `principal.principal_id`；MCP `tools.rs:538-541/561-564` 同构、实参 `caller.human.principal_id`；DB 落 `redline_confirmed_by`（`submit.rs:371-375`）+ 审计事件（`veto.rs:132` `AuditActor::principal`）；服务层兜底 `require_human(principal.kind='human')`（`knowledge_proposal/support.rs:8-24`） |
| REST confirm handler 检查 `AuthedPrincipal.auth_mode` | **PASS** | `documents.rs:349-352`，先于 `project_in_tenant` |
| REST veto handler 同 | **PASS** | `documents.rs:387-390` |
| REST 统一认证主体为审计 Actor | **PASS** | 全仓 grep：`confirm_redline_proposal`/`veto_revision` 调用点仅 `documents.rs` 两 handler + `pm-mcp/tools.rs` 两函数 + application 测试 |
| 无其他 REST 路由绕过 | **PASS** | `routes.rs:437/441` 唯二注册；`/api/v1/supervision/veto`（routes.rs:740）为监督域另一 service，不触达 `knowledge_proposal`；`knowledge_write_coordinator` 仅服务内部写锁非入口 |
| 身份模型：能否区分 Agent 复用 interactive JWT | **PARTIAL（设计限制）** | 不能，见 F-3 |

## C. SEC-02 结论（权限矩阵独立复审）

| 检查项 | 结论 | 证据 |
|---|---|---|
| 注册工具数=矩阵数 | **PASS** | `server.rs` 26 个 `#[tool(name=…)]`（行 74-576）与 `MCP_TOOL_PERMISSIONS` 26 项静态逐一同名；运行时等值测试 `mcp_tool_registry_matches_the_permission_matrix_exactly`（经 `registered_tool_names()` 取真实 rmcp 路由）**本地绿** |
| 每工具恰一分类 / 无重复 | **PASS** | `every_registered_tool_has_an_explicit_permission_class` 本地绿 + 静态比对无重复名 |
| 未知工具 fail-closed | **PASS** | `required_tool_permission` `unwrap_or(Unknown)`；Unknown 臂对**两个 provider** 无条件 403；单测绿 |
| malformed JSON fail-closed | **PASS** | 解析失败→Unknown；单测 `not-json` 绿 |
| 缺 method / 缺 name fail-closed | **PASS** | 两类均→Unknown；单测绿 |
| JSON-RPC batch 不绕过 | **PASS** | `value.is_array()`→Unknown→403；单测绿。HTTP 级无集成测试（记入 E） |
| 非工具 JSON-RPC 帧 | **PASS（含行为变化，见 F-5）** | 返回 None→cpk 需任一 `PM_MCP_*`（`has_any_mcp_permission`），lmms 放行 |
| ReadCapability→`PM_MCP_READ` | **PASS** | middleware 匹配臂核对；单测绿 |
| ReadAndRequires(DOCUMENT_WRITE)=READ+DOCUMENT_WRITE | **PASS** | `auth.rs` 两段顺序检查；集成测试在（未执行） |
| Requires(AGENT_REPORT) / Requires(COMMAND) 仅各自专用码 | **PASS** | 同上；`cpk_agent_report/command_capability_does_not_require_mcp_read` 测试锁定语义 |
| HumanInteractiveOnly 仅 interactive human | **PASS** | provider+auth_mode 双条件 |
| Runner/ACP 五工具保持 READ 契约（`pm_submit_evidence`/`pm_claim_task`/`pm_get_run_context`/`pm_report_progress`/`pm_submit_result`） | **PASS** | 均 ReadCapability；`read_and_write_tools_have_explicit_classes` 显式断言，本地绿 |
| Discovery 写四工具全要求 DOCUMENT_WRITE | **PASS** | `pm_discovery_submit_findings/answers/proposal/complete` 均 ReadAndRequires；比 base（不在矩阵→仅外层 READ）**收紧**；`cpk_discovery_write_tools_require_document_write` 锁定 |

身份解析逻辑已核：cpk 路径 bearer 层四项验证链直查库构造 identity（权限真源=granted_permissions）；lmms 路径 JWT→`AuthenticatedIdentity::parse`→`resolve_or_provision`；两路 `auth_mode` 来源闭环；GET/SSE 对 cpk 保留 READ 门。

## D. POL-02 结论

- `approve_requirement_revision` 加入 red_lines：**PASS（仅测试副本）**——生产两份 YAML（`crates/pm-application/src/policy_engine.rs:45` DEFAULT_POLICY_YAML 与 `policies/ai-pm-ai-lead-v2.yaml:18`）在 **base 即已有**该条目；PR 实际修复陈旧的测试内嵌 YAML（base 无、HEAD 有）并重写断言。**非生产行为变更**。
- `required_role: project_owner`：**PASS**（生产 base 即如此；测试断言语义正确——但该行编译失败，见 F-1）。
- 未知命令 blacklist default：**PASS**（`defaults.effect=auto_apply` 保持；`rollback_command`→AutoApply 断言保留）。
- 测试区分正式确认命令与未知命令：**语义 PASS / 构建 FAIL**（`RequirePreConfirmation{project_owner}` vs `AutoApply` 双断言并存，但见 F-1）。
- S02 Requirement Confirmation 与 KB red-line confirm/veto 两概念：**PASS**——S03-00 勘误段 + 测试注释均显式区分，未混淆。

## E. 测试覆盖缺口

**疑点证实**：REST confirm/veto 测试只证明「非 interactive 拒绝 + interactive 通过认证门（止步 404 项目隐藏）」，**没有端到端断言验证审计 Actor=认证主体而非 body 伪造值**。application 层 `knowledge_v2.rs:326-332` 断言 `redline_confirmed_by`，但 actor 是测试直传参数，不绑定适配器。缺口三处：

1. REST 端到端审计 Actor 断言缺失；
2. MCP 侧等价断言缺失；
3. Unknown/batch 中间件路径无 HTTP 级测试（仅映射级单测）。

**最小补充建议**（不在本次执行）：扩展 `interactive_human_jwt_can_reach_rest_kb_confirmation_or_veto`——种真实 project+proposal，POST confirm 且 `confirmed_by`=随机第三者 UUID，断言 200 且 `SELECT redline_confirmed_by`==认证主体 id（复用 knowledge_v2.rs:326 查询模式）；veto 同构断言审计事件 actor；MCP 侧加同构用例。

## F. 残余风险

**已确认问题**

1. **P1（PR 引入，阻塞合并）**：`crates/pm-application/tests/policy_engine.rs:320` **E0308 编译失败**——`required_role()` 返回 `Option<String>`（`src/policy_engine.rs:325` `.cloned()`），断言写 `Some("project_owner")`（`Option<&str>`）。本地离线复现：`cargo test -p pm-application --test policy_engine` 构建失败。修复=一行 `Some("project_owner".to_string())`。registry 修复后 linux-test-archive 亦必红。
2. **CI 环境断裂（存量，非 PR 引入）**：`.cargo/config.toml:7-12` 钉死已退役的 `192.168.2.12:16444`（应迁 `crates.kudi.repos`）→ 本 PR 在 CI 上零测试证据，测试类 job 全部无法佐证。

**设计限制**

3. **interactive JWT 可被 Agent 复用**：`purpose=user_login`（或旧令牌 aud 推断，auth.rs:142-149）只证明**令牌认证类别**，无每请求人类在场证明（无 amr/会话绑定/step-up）。KB confirm/veto 的「人类在场」是 auth_mode 类别级承诺，不是操作级人类参与证明——不得声称已实现真正人类在场证明。
4. 旧令牌缺 purpose 时按 `aud` 推断 interactive——扩大 interactive 集合（签发侧过渡契约，消费方不可控）。
5. 非 tools/call 的 POST 帧对 cpk 从「必须 READ」放宽为「任一 MCP 能力」——REPORT/COMMAND-only 凭据可 initialize/tools/list（工具模式枚举可及性），属有意放宽但无 HTTP 级测试锁定。

**尚未验证事项**

6. 全部 sqlx::test 集成测试（mcp_permission.rs 12 用例、policy_engine 全量等）——CI 不可用且需 DB，未执行；其中 policy_engine 编译已证失败。
7. fmt/clippy 及其余 CI 检查在 HEAD 的状态（编译被 registry 阻断）。

## G. 最终建议

## **CHANGES REQUIRED**

理由：PR 自身引入测试编译破坏（F-1）——即使 CI 环境正常也会红；叠加 CI 环境断裂（F-2），当前无任何集成测试证据。安全核心本身（SEC-01 三层门禁、SEC-02 fail-closed、POL-02 测试对齐）经静态审查 + 本地离线单测验证为 sound。修复 F-1（一行）并迁移 registry 地址后，需 CI 全绿一轮再进入 READY 评审。

---

## 附：证据清单

- PR 元数据与 run/job 结论：GitHub API（`gh pr view 48` / `gh run view 47822591138` / check-runs @ `b135f3d6`），2026-12-07 12:41–13:0x 区间多次采样，终态已确认。
- 失败日志：jobs logs API 抓取 public-registry-build / windows-mirror-lock / linux-test-archive / doctests 四份原始日志（`192.168.2.12:16444` 超时与 digua crates.io 校验失败原文在案）。
- 基线 run：`47744988823`（master @ cfb75f64，2026-12-07 03:49）四 job 失败集合逐 job 对照。
- 本地单测输出：`pm-mcp --lib` 1 passed；`pm-api --lib auth::` 11 passed / 19 filtered；`pm-application --test policy_engine` E0308（error 输出原文见 F-1 描述，行号 320:49）。
- 静态证据：`git show`/`git diff c966f7ca..b135f3d6` 于 detached worktree（复核后已清理，未留任何生成文件于工作区）。
