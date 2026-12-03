# PDO-03C 实施报告 — Conversation Sharing & Secret Exclusion

| 项目 | 内容 |
|---|---|
| 日期 | 2026-12-03 |
| 分支 | `feat/pdo-03c-conversation-secret-gate`（自 `feat/pdo-03b-product-planner-read-scope` @ `9d550dbd` 切出；审计基点提交 `cec7abb9`） |
| 任务书 | 会话任务书（PDO-03C：Conversation Sharing & Secret Exclusion） |
| 上位设计 | PDO-03 §4（Product 范围与敏感信息边界）、§18 实施顺序修订、§19（PDO-03B resolver）、审计 `PDO-03C-INITIAL-CODE-AUDIT.md`（C3C-A01~A05） |
| 状态 | 实施完成 + 定向/全量回归绿，**PR 保持 Draft 等待独立安全审查** |
| 性质 | 应用层读取放宽（同 Product 一跳）+ Secret Gate（拒绝/遮蔽）；**零 Migration、零写授权变化、零契约 crate（kb-pc-contracts）变更**；不触碰 PDO-03B FIX1–FIX6 |

---

## 1. 交付物总览

### 1.1 Secret Gate（新增 `crates/pm-application/src/secret_gate.rs`）

统一、可复用、确定性、零 IO 的应用层敏感信息检测与过滤服务。三类互斥处置：

| 处置 | API | 语义 |
|---|---|---|
| 拒绝 | `reject(content)` | ingress 用户内容命中 → 调用方不得持久化、不得调用意图分类器/模型 |
| 遮蔽 | `redact(content)` | egress/prompt 命中片段 → `[REDACTED:<classification>]`，其余安全文本原样 |
| 安全文本 | scan 空 | 原样通过 |

**信息边界（结构性保证）**：`SecretFinding` 只含 `kind` + 字节偏移区间（合法 UTF-8 边界），永不持有命中原文；`SecretGateError` 的 `Display` 只输出分类码列表、命中数与首个偏移。全链（错误、REST 响应、日志、prompt、模型调用记录）不存在携带原文的通道（测试钉住 canary 零出现）。

**检测规则（高置信度优先；13 类，`SecretKind` 分类码稳定）**：

| 分类码 | 形态 |
|---|---|
| `private_key` | PEM 私钥块（`-----BEGIN … PRIVATE KEY-----` 起；无 END 截断容错：整段算秘密） |
| `jwt` | JWT/JWE 三段以上 base64url，header+payload 皆 `eyJ` 开头 + 签名段 ≥10 |
| `bearer_token` | `Bearer <token>`（token ≥16 连续字符） |
| `aws_access_key_id` | `AKIA/ASIA/ABIA/ACCA` + 16 位大写数字 |
| `github_token` | `ghp_/gho_/ghu_/ghs_/ghr_` 与 `github_pat_`（fine-grained） |
| `slack_token` | `xox?-` |
| `google_api_key` | `AIza` + 35 位 |
| `openai_api_key` | `…T3BlbkFJ…` 结构特征 / `sk-proj-` |
| `anthropic_api_key` | `sk-ant-` |
| `stripe_api_key` | `sk_live_/rk_live_` |
| `password_assignment` | 键名白名单（password/passwd/pwd/secret(_key)/client_secret/api[_-]key/api[_-]secret/access[_-]token/auth[_-]token/refresh[_-]token/private[_-]key）+ 可选闭合引号（JSON `"key":` 形态）+ `[:=]` + 值（引号串 / 裸词 ≥8） |
| `connection_string_credentials` | `scheme://user:pass@`（已知数据存储协议 + 任意 scheme 泛化 + `redis://:pass@` 空用户形态） |
| `query_token` | URL query `?token=/api_key=…`（≥16 且非纯数字） |

**误报防线**（占位符/代码引用过滤 `is_placeholder_value` + 分支级豁免）：
- 纯 UUID 一律放行（任务书明确对象；query 分支同样豁免）；
- 模板/环境引用：`${…}`、`{{…}}`、`$ <% @ <` 开头；
- 代码引用前缀：`process.env`、`os.environ`、`os.getenv`、`getenv`、`env[`、`config.`、`settings.`、`variables.`、`secrets.`、`dotenv`、`self.`、`import`、`require`、`await`、`function`；
- 占位词：`changeme/placeholder/example/sample/dummy/fake/todo/fixme/none/null/nil/true/false/undefined/password/secret/apikey/api_key/access_token/test/dev/local` 等；
- 裸词形态（无引号）须含数字或 ≥16 字符（否则更像代码标识符）；
- query 值纯数字（分页游标）豁免；
- 明确不做通用熵检测 / 无上下文随机串检测（宁可漏报不误报）。

**重叠去重**：同起点取最长（PEM 大块优先吞并内部小命中）；起点排序稳定。

### 1.2 强制执行位置（任务书 B 逐项）

| # | 位置 | 时机 / 语义 |
|---|---|---|
| ① | `conversation_router::send_message` | `validate_content` 之后、`read_link`/`decide`/**意图分类器**/任何落库之前 `reject`；拒绝时不建 discovery 会话、不写任何行 |
| ② | `ai_conversations::append_message` | 底层持久化入口（防内部调用绕过）：`user` role 命中即拒绝；`assistant/system` role **遮蔽后落库**（回复 worker 等内部链路的纵深防御——模型复述凭据不得入库） |
| ③ | `discovery::message::append_message_in_tx` | discovery 消息**唯一写点**（池版 `append_message`、`send_message` interview 落点、编排轮共用）：`speaker=user` 命中即拒绝；`speaker=ai` 遮蔽后落库 |
| ④ | `ai_conversations::load_messages`（读路径） | REST/共享读取返回前**逐条遮蔽**——覆盖 ingress 门禁上线前的**存量污染行**；会话标题在 `conversation_from_row` 同样遮蔽 |
| ⑤ | `pm_ai::conversation_reply`（prompt 组装） | `redact_history` 挂点（`build_messages` 内逐轮遮蔽）：污染历史不进模型 Prompt |
| ⑥ | `ai_conversations::create_conversation` | 标题 ingress `reject`（标题随会话视图与交接摘要外发） |

错误通道：`ConversationError::SecretRejected` / `RouterError::SecretRejected` / `DiscoveryError::SecretRejected`（REST 映射 400，`pm-mcp` 映射 InvalidRequest；文本=分类码+偏移，无原文）。

### 1.3 同 Product Conversation 共享读取（任务书 C）

新增 `crates/pm-application/src/conversation_sharing.rs`，**复用 PDO-03B 可信 resolver**
（`planner_scope::resolve_planner_project_read_scope`，不建第二套范围模型）：

- 范围 = anchor（恒在，含无 Link 的独立项目）∪ anchor 有效 Product Link 一跳直连 sibling；
  单层非传递（sibling 的其他 Product 不扩张）；tenant-bound（三端租户核对）；
  `deleted` 排除；Link 撤回下一次解析立即生效（无缓存）。
- 入口授权：`planner_scope::anchor_entry_visible`（= FIX1-03/FIX2-01 单源谓词，
  与 `require_project_visible` 同判定），非成员 NotFound（不泄露存在性）；
  REST handler 的 `require_project_visible` 原样保留（严格禁止事项）。
- 读面放宽：`GET /conversations` 与 `GET /conversations/{id}/messages` 按 scope 返回
  （跨 Project、**跨属主**）；scope 外（其他 Product / 非传递 / 撤回后 sibling / 跨租户）
  一律 404 防探测。
- 溯源（任务书逐字段）：`MessageView` 新增 `source_project_id` + `author_principal_id`
  （写入路径单点 `insert_message_in` 填充），加上既有 conversation_id / message id /
  role / created_at = 六项齐备；`ConversationView` 既有 `project_id` + `principal_id`
  即列表级溯源。
- **共享读取 ≠ 共享写入**：`append_message` / `send_message` / `undo_handoff` /
  `submit_interaction` / handoff / discovery 写链的属主边界**零改动**（REST 边界测试
  钉住 sibling 写 404）。

契约变更（按 AGENTS 规则 1 直接改契约，无兼容层）：读端点从属主私有改为 scope 共享
（审计 C3C-A01 判定旧行为"比产品规则更严"）；`MessageView` 增加两个序列化字段
（附加式变更）；旧 `ai_conversations::list_messages` / `list_conversations`（属主版）
移除，统一走 scope 入口。

### 1.4 Discussion Memory（任务书 D）

`discussion_memory::resolve_refs` 的 `conversation_message` evidence 分支：

- 资格判定从「提案人私有会话」改为**同 Product 一跳 scope**（同 §1.3 的 resolver，
  tenant-bound / 非传递 / 撤回即失效）；
- 来源保留：`source_project_id` / `author_principal_id` / `evidence_role` 写入
  `kb.memory_ref.locator`（JSONB，**零迁移**持久化）；message ID = `target_id`、
  evidence role = `ref_role` 列（既有）；
- 调用方 locator 为对象时合并（系统溯源键覆盖同名键）；非对象时原样收进
  `caller_locator`（不丢调用方语义）；
- **只读引用资格**：解析零 KB 写入（测试断言 `kb.memory` / `kb.memory_revision` /
  `kb.memory_ref` 全零行）；不授予跨 Project 写权；不自动发布 KB / PC-P / PC-J / ProjC。
- `_proposer_principal_id` 形参保留（调用方契约稳定）；REST 层认证上下文仍用于
  提案人自身的授权。

### 1.5 敏感配置页面核查（任务书 E，源码核实）

| 事实 | 结论 |
|---|---|
| `/settings/team/ai-providers`（`SettingsTeamAiView.vue`） | **真实页面**；后端 `apps/pm-api/src/team_llm.rs` 每请求 `team_llm_guard::guard_team`（Team Owner/Admin，逐请求查库）；Provider API key 静态 AES-256-GCM 加密（`encrypt_api_key`） |
| 助手就绪横幅（`AssistantReadinessBanner.vue`） | 已以**纯导航 URL**（`RouterLink to="/settings/team/ai-providers"`，无 query/无 token）指向该页——符合「Chat 只提供页面导航 URL」 |
| `/settings/team/credentials` | **导航占位**（`navigation.ts` `proposed: true`，无实装视图/服务）——如实记录缺口，不虚构 URL、不新建凭证管理子系统 |
| JWT 不进 Chat/Prompt/日志 | Gate 位置 ①~⑥ 覆盖（JWT 检测 + 拒绝/遮蔽）；现有 Chat/Planner 无任何把 JWT/秘密放进 URL 的机制 |

### 1.6 修改文件清单

| 文件 | 变更 |
|---|---|
| `Cargo.toml` / `crates/pm-application/Cargo.toml` | 新增 `regex = "1"` workspace 依赖（Cargo.lock 中既有传递版本 1.13.1，无新增下游） |
| `crates/pm-application/src/secret_gate.rs` | **新增**（~460 行含模块单测 11） |
| `crates/pm-application/src/conversation_sharing.rs` | **新增**（scope 读取两入口 + 单源谓词透出） |
| `crates/pm-application/src/ai_conversations.rs` | `MessageView` 溯源字段；`append_message`/`create_conversation` 门禁；`list_messages`→内部 `fetch_conversation_by_tenant`+`load_messages`（egress 遮蔽）；属主版 list 移除 |
| `crates/pm-application/src/conversation_router.rs` | 发送门禁（先于 decide/分类器）；`RouterError::SecretRejected`；`insert_message_in` 三调用点溯源 |
| `crates/pm-application/src/discovery/mod.rs` + `message.rs` | `DiscoveryError::SecretRejected`；唯一写点门禁 |
| `crates/pm-application/src/discussion_memory.rs` | scope 化引用 + locator 溯源 |
| `crates/pm-application/src/lib.rs` | 模块注册 / 导出更新 |
| `crates/pm-ai/src/conversation_reply.rs` | `redact_history` 挂点（prompt egress） |
| `crates/pm-mcp/src/tools.rs` | `DiscoveryError::SecretRejected` → InvalidRequest 映射 |
| `apps/pm-api/src/ai_conversations.rs` | 读 handler 切 scope 入口；两个 400 错误映射 |
| `apps/pm-api/src/pm_discovery.rs` | discovery 400 映射 |
| `crates/pm-ai/tests/conversation_prompt_secret_gate.rs` | **新增**（2 用例） |
| `crates/pm-application/tests/conversation_secret_gate.rs` | **新增**（6 用例） |
| `crates/pm-application/tests/conversation_product_sharing.rs` | **新增**（8 用例） |
| `crates/pm-application/tests/discussion_memory_product_scope.rs` | **新增**（6 用例） |
| `crates/pm-application/tests/ai_conversations.rs` | 更新：游标套件走 scope 读取入口（+成员种子） |
| `apps/pm-api/tests/ai_conversations.rs` | 更新：`cross_owner_same_project_is_404` → `cross_owner_same_project_read_shared_write_private`（新契约：读 200+溯源、写 404、列表跨属主） |
| `apps/pm-api/tests/conversation_sharing_boundary.rs` | **新增**（3 用例 REST 边界） |
| `docs/architecture/PDO-03-PLANNER-CONTEXT-EVIDENCE-ARCHITECTURE.md` | 更新：落入文档分支最新版并新增 §20（PDO-03C 实施记录） |
| `docs/audit/pdo-2026-12-03/PDO-03C-IMPLEMENTATION-REPORT.md` | **新增**：本报告 |

统计：新增源码 2 文件 + 测试 4 文件 + 文档 2 文件；修改源码 10 文件、既有测试 2 文件。
**Migration：无**；**契约 crate：零改动**。

## 2. 历史数据处理方式（任务书交付 4）

ingress 门禁只保护新增数据；**存量污染行按 egress 遮蔽处理，不做数据清洗、不加迁移**：

1. 消息读取（属主与共享路径共用 `load_messages`）逐条 `redact`；
2. 会话标题在 `conversation_from_row` 统一 `redact`；
3. Prompt 组装（`redact_history`）逐轮 `redact`——污染历史行永不进模型；
4. 测试以「直插 SQL 模拟存量污染行」钉住 2/3（`legacy_contaminated_rows_are_redacted_on_read`、
   `secret_gate_rejects_and_masks_over_rest`、`contaminated_history_never_reaches_prompt`）。

不做后扫清洗的理由：AGENTS 规则 1（无存量数据迁移政策）+ 任务书「不进行无必要数据库
迁移」；egress 遮蔽已使污染行不可达（读取、共享读取、prompt 三面）。

## 3. 测试结果

环境：本机开发库 `postgres://aipm:aipm@127.0.0.1:16433/aipm`（127.0.0.1 直连，AGENTS
规则 3）；`cargo test`（CARGO_BUILD_RUSTC_WRAPPER=""）。

### 3.1 新增测试（26 用例全绿）

**模块单测（`secret_gate` 11/11）**：13 类检测逐一命中；显式赋值六种语法
（shell/JSON/YAML/Python 单双引号/裸词）；误报矩阵（普通 UUID、中文业务文本、
英文散文、正常代码六形态、无凭据 URL 含端口冒号、纯数字 query 游标、UUID query）；占位符赋值六形态不触发；PEM 无 END 截断容错；redact 去 canary + 安全文本保留 +
redact 产物二次 scan 干净；clean 文本逐字节不变；错误通道零原文；重叠去重；多命中齐报。

**`conversation_secret_gate.rs`（6/6）**：
- `secret_ingress_is_rejected_before_db_and_classifier`：PEM/Bearer/JWT/API Key/
  password 赋值/DSN + 「业务文本+PEM」组合（RouterMode::On）全部 `SecretRejected`；
  Spy 分类器计数 = 0；消息表行数零增量；canary 零落库；错误文本零 canary；
- `explicit_interview_upgrade_is_gated_too`：`mode=interview` 显式升级同样先过 Gate，
  拒绝时 discovery 会话零创建；
- `low_level_append_message_cannot_bypass_the_gate`：底层 `append_message` user 拒绝 /
  assistant 遮蔽后落库（含溯源字段断言）；
- `legacy_contaminated_rows_are_redacted_on_read`：直插存量污染行 → 读取遮蔽；
- `conversation_title_is_gated`：标题携带 Bearer → 拒绝且会话零创建；
- `ordinary_content_is_not_false_positived`：四种普通内容（含 UUID/代码/无凭据 URL/
  变更意图英文）正常落库且读取逐字节一致。

**`conversation_product_sharing.rs`（8/8，真实 Link CRUD / 直种矩阵）**：
同 Product sibling 读共享（列表+消息+六项溯源）且写 404（append/send 双断言+零落库）；
其他 Product 不可读；非传递（A→P、B→P+Q、C→Q）不可读；`end_product_link` 撤回
**立即**失效（列表+读取双断言）；跨租户伪造 Link（他租户 project + 本租户 Link 行）
不可读；anchor 非成员不可借道（对照：成员可读）；deleted sibling 零泄漏；跨租户
会话 id NotFound。

**`discussion_memory_product_scope.rs`（6/6）**：sibling 消息引用成功且 locator 四项
溯源齐备；anchor 自身引用成功；其他 Product 拒绝；非传递拒绝；Link 撤回后资格立即
消失；解析零 KB 写入（三表全零）。

**`conversation_prompt_secret_gate.rs`（pm-ai 集成，2/2）**：污染历史（PEM/Bearer/
DSN）零 canary 进 prompt + 分类码占位 + 角色保持；干净历史逐字节不变。
（说明：pm-ai lib-test 目标存在**基线存量断裂** `discovery_writeback` E0063——
`RawTask` 初始化缺 `deliverables/goal` 字段，基点 `9d550dbd` 即如此（`git show`
核实）；prompt 遮蔽挂点因此抽为 `pub fn redact_history` 以集成测试独立验证，
不触碰存量断裂。）

**`conversation_sharing_boundary.rs`（REST，3/3）**：sibling 读 200+溯源 / 无共同
Product 404 / append·undo·交互提交三写 404+零落库；真实撤回后立即 404+列表清空；
Secret Gate REST 400（分类文本、零 canary）+ 存量污染行 REST 读取遮蔽。

### 3.2 既有测试更新

- `apps/pm-api/tests/ai_conversations.rs`：用例 3 改为
  `cross_owner_same_project_read_shared_write_private`（读 200 + 溯源 + 写 404 +
  列表跨属主）；其余用例适配 `MessageView` 新字段（附加式）。
- `crates/pm-application/tests/ai_conversations.rs`：游标/latest 套件走
  `conversation_sharing::list_messages_in_scope`（anchor=项目、viewer=属主成员），
  断言不变。

### 3.3 定向回归（全绿）

| 套件 | 结果 |
|---|---|
| `apps/pm-api/tests/ai_conversations.rs`（更新后） | 10/10 |
| `apps/pm-api/tests/conversation_router.rs` | 15/15 |
| `pm-application --lib`（含 secret_gate 11 + conversation_sharing 1） | 216/216（含既有 204） |

### 3.4 全量回归（四包逐包串行，`-- --skip q10`，AGENTS 规则 6）

终版源码复核（终提交前最后一轮，完整日志留档 `/tmp/pdo03c-*.log`）：

| 包 | 目标数 | 用例 | 失败 |
|---|---|---|---|
| `pm-api` | 78 | **536 passed / 0 failed** | 0（含首轮 flaky 的 `team_onboarding_qa` 本轮通过） |
| `pm-application` | 97 | **970 passed / 0 failed** | 0（含 doctests 4/4） |
| `pm-infrastructure` + `pm-mcp` | 36 | **166 passed / 0 failed**（`EXIT_INFRA_MCP=0`） | 0 |

四包合计 **1672 用例全绿、零失败、零重跑**（536+970+166，含 q10 串行执行 18 例与
doctests 4 例）。

如实记录两点：
1. **首轮**四包全量（fmt 整理前源码）pm-api 仅 `team_onboarding_qa` 1 例失败——
   与 PDO-03B FIX1 附录记录的同一目标、同一现象（多包 DB 资源竞争 flaky）；
   终版复核轮该目标在包内通过，且**单独复跑 34/34 全绿**（`EXIT_TOQ=0`）——
   定性 flake，与既有记录一致。
2. **`-- --skip q10` 对无前缀测试名不生效**（PA-07 核查已记录的坑）：q10 三个
   目标的用例名不含 `q10_` 前缀，本轮串行全量中 q10 目标实际执行（18 例）并
   全绿——串行无 DB 竞争，未触发规则 6 描述的挂死；尽管如此仍按规则 6 单独
   复跑（见 §3.5），两轮独立证据一致。

### 3.5 Q10 系列（单独跑，AGENTS 规则 6）

`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check
--test q10_classify_matrix`：**18/18 全绿**（2+2+14，`EXIT_Q10=0`）。

### 3.6 fmt / clippy / 基线存量

- `rustfmt`：全部改动文件已格式化；两份既有对话测试文件 check 零漂移。
  `crates/pm-ai/src/lib.rs` 存量漂移维持不修（PDO-03B 既定口径）。
- clippy：改动文件 0 告警（本机 `cargo clippy -p pm-application -p pm-api
  -p pm-ai -p pm-mcp --all-targets` 实测，命中改动路径告警 6 条已全部修复并
  复测；存量告警全在未触碰文件，与 FIX5「32 个存量错误全部在未触碰文件」
  口径一致）。
- 基线存量断裂（非本分支）：pm-ai lib-test 目标 E0063
  （`discovery_writeback` 测试 `RawTask` 缺 `deliverables/goal`）在基点
  `9d550dbd` 即存在——已用 `git show 9d550dbd:...` 核实。该目标无法编译，
  因此本轮 pm-ai 证据以集成测试（只编译 lib 本体）交付。

## 4. 权限与安全检查结论

1. **写授权零变化**：append/send/undo/interaction/handoff/discovery 写链属主边界原样
   （REST 边界 + 应用层矩阵双面钉住）；`require_project_visible` 未动。
2. **读取放宽严格限定在普通 Conversation**：scope 解析复用 PDO-03B resolver 本体
   （不复制 SQL）；discovery 访谈消息、ProjC、KB 读取面未触碰。
3. **LLM/用户无法扩大范围**：scope 只由数据库事实解析（`PlannerProjectReadScope`
   私有字段 + FIX1-02 封装）；读取入口先 anchor 成员资格后 scope 成员资格，两级
   NotFound 同形。
4. **Secret Gate 不可绕过面**：REST 入口（send_message）→ 底层持久化
   （append_message）→ discovery 唯一写点（append_message_in_tx）三点强制；egress
   读取与 prompt 两面遮蔽；错误/REST/日志/prompt 通道零原文（canary 测试钉住）。
5. **租户硬约束**：共享读取 tenant 双层（会话行按租户定位 + resolver 三端核对）；
   跨租户会话 id / 伪造 Link 均 NotFound。
6. **Discussion Memory 只读**：解析零写入（三表零行断言）；不自动发布；locator
   溯源不构成写授权。

## 5. 实施期决策记录

1. **assistant/system 消息落库前遮蔽**（而非拒绝）：回复 worker 的模型输出不可控，
   拒绝会丢整条回复；遮蔽保证存储内无凭据原文（egress 双保险仍有）。user 消息
   严格拒绝（任务书口径）。
2. **拒绝错误码 400**（与 Validation 同层、独立 `SecretRejected` 变体）：语义区分
   拒绝与普通校验，HTTP 层沿用项目既有 400 惯例（不引入 422 新惯例）。
3. **同一 scope 入口服务属主读取**：不保留「属主私有 list」旧 API——直接改契约
   （AGENTS 规则 1），属主场景 = scope 含 anchor 的自然子集。
4. **Discussion Memory 溯源放 locator 而非扩 `ResolvedRef`**：`ResolvedRef` 参与
   content_hash 且有多处构造点，locator 是既有 JSONB 自由字段（零迁移、零 hash 面
   变化）。
5. **discovery 结构化产物（finding/question/answer/proposal）与交互 reason 本轮不
   接 Gate**：它们不是「用户消息」（无 conversation/interview 话语载体），且各自有
   治理链；如实列为剩余风险（§6），不顺手扩大改动面。
6. **pm-ai 存量 E0063 不修**：基线断裂（先于本分支），修复属独立任务；本分支仅把
   prompt 遮蔽挂点抽为可集成测试的 `pub` 助手。
7. **PDO-03 架构文档以文档分支最新版（`df814056`）为底落入本分支并追加 §20**：
   该文档从未合入 master/03B 分支；本 PR 需要交付「更新 PDO-03 架构文档」，
   取最新权威版本 + 03C 记录一并随 PR 评审（后续文档分支合并时按内容裁决）。

## 6. 剩余风险与未完成事项（如实披露）

- **低置信度秘密不可检出**：无强特征结构（如 `hunter2secret` 无键名赋值上下文）
  不检测——设计取舍（高置信度纪律），如实声明。
- **discovery 结构化产物 / 交互 reason 未接 Gate**（§5.5）：建议后续任务以同一
  `secret_gate` 服务扩展。
- **`conversation_message.metadata` 不扫描**：系统生成的观测面（model/latency/
  envelope），不含用户自由文本正文；boundary 消息 metadata 内嵌的交接摘要使用了
  已受 Gate 约束的标题。
- **Caller 身份可信性**：与 PDO-03B FIX2 声明一致（REST 认证层为信任锚），本轮
  未改变。
- **存量污染行的 metadata / 锚点字段**：egress 遮蔽只覆盖 content 与 title；存量行
  的 metadata JSON 若含历史污染不在遮蔽面（ingress 现已防新增）。
- **共享读取的列表截断**：`CONVERSATION_LIST_LIMIT=100` 作用于 scope 全集（跨项目），
  大范围团队可能需分页（现网无此规模，未做）。
- pm-ai lib-test E0063 基线断裂（非本分支引入，§3.4 说明）。

## 7. 完成定义核对（任务书交付要求）

| 要求 | 状态 |
|---|---|
| A 统一 Secret 服务（≥7 类检测/误报纪律/零原文/拒绝遮蔽区分） | ✅ §1.1（13 类） |
| B 六个强制执行位置 | ✅ §1.2（逐位测试） |
| C 同 Product 读取（复用 resolver/六项溯源/读=读 写不变/撤回即时） | ✅ §1.3 |
| D Discussion Memory（scope 引用/溯源/不发布） | ✅ §1.4 |
| E 敏感配置页核查（不虚构/不新建子系统） | ✅ §1.5 |
| Secret Gate 测试矩阵（含 spy 分类器/canary 零出现/存量污染/误报） | ✅ §3.1 |
| Product Sharing 测试矩阵（7 项） | ✅ §3.1 |
| Discussion Memory 测试（4 项） | ✅ §3.1 |
| 更新 PDO-03 架构文档 | ✅ §20（本分支落盘） |
| 实施报告（规则/位置/历史数据/剩余风险） | ✅ 本报告 |
| PR Draft + base=PDO-03B 分支 | ✅ PR #25（Draft） |

**结论：READY FOR INDEPENDENT SECURITY REVIEW（限本任务书范围）。**

---

## 8. 交付记录与 CI 结论

| 项 | 值 |
|---|---|
| 实现提交 | `ebb8150845c2f0531e2b469477e2fd05652d5a6c`（feat；测试 canary 为运行期拼接假值） |
| 审计基点 | `cec7abb9`（初始审计）← 基分支 `feat/pdo-03b-product-planner-read-scope` @ `9d550dbd` |
| 分支 HEAD | 以 `git log --oneline docs(pdo-03c)` 最新为准（github=origin=本地三端一致；本报告的文档修订不触碰代码） |
| PR | [#25](https://github.com/luqizheng/ai-pm/pull/25)（**Draft**，base=`feat/pdo-03b-product-planner-read-scope`） |
| PR #24（PDO-03B 冻结） | 保持 Open + Draft，零变更（push 前后状态核对一致） |

### CI 说明（如实）

本仓库两条工作流（`pa08-registry-portability.yml` / `frontend-ci.yml`）的触发
条件均为 `pull_request: branches: [master]`（+ 部分主分支 push）。本 PR 是
**stacked PR（base = PDO-03B 分支）**，按配置**不产生 CI runs**
（`gh pr checks` = "no checks reported"）；仓库亦未配置 `workflow_dispatch`。

CI 证据以两层替代呈现：

1. **基线对照**：base 分支（PR #24）最近一轮 CI——PA-08
   run `47109585689` failure = 内网 kellnr `192.168.2.12:16444` 对 GitHub
   runner 不可达（日志 59 处 `Failed to connect` / `spurious network error`，
   与 master 基线 run `47022787699` 同签名）；Frontend CI run `47109585705`
   failure = 唯一失败步骤 `ESLint and Prettier`（存量 prettier 漂移，22 文件
   全在 `ai-frontend/**`，与本 PR 的前端改动面——**零文件**——无交集）。
   两者均为既有记录在案的基线环境问题，与本分支代码无关。
2. **本地全量门禁**：§3.4~3.6（四包 1672 用例全绿 + Q10 单独 18/18 + fmt/
   clippy 改动面干净）。

本分支随 PR #24 合并链进入 master 后（或任何 master-基 PR 复用这些提交时），
CI 将按既有配置触发；届时上述两条基线签名预期复现（与本分支改动无关）。

---

## 9. FIX1 — 第一轮独立安全审查 P1 缺口修复（2026-12-04）

> 审计轨迹声明：上文 §1–§8 完整保留 PDO-03C 首轮实施与首轮审查前基线记录，未删除任何首轮记录；本节记录针对第一轮独立安全审查两个 P1 发现的定向安全修复（**不扩面新功能、不改迁移、不改写授权/Product Scope/Discussion Memory 语义**）。

### 9.1 问题根因

| 编号 | 问题 | 根因 |
|---|---|---|
| **P1-1** | Chat 动态 injected context 未经 Secret Gate，历史凭据可能直接进入模型 Prompt | `crates/pm-ai/src/conversation_reply.rs` 的 `build_messages()` 仅对 `history` 调用了 `redact_history()`，而 `injected`（由 `chat_context::build_chat_context_with_objects` 汇总 S1 `project_profile`、S2 `project_records`、S3 `repository_facts`、S3+ `ai_context_items` 挂载对象标题/元数据/正文生成）未经过 `secret_gate::redact()` 即作为第二个 `system` message 拼入最终模型输入。此外，对象正文 `clip` 与分节预算 `clip_chars` 位于遮蔽前，截断边界可能把凭据切碎；`LlmIntentClassifier::classify` 也缺少直接调用时的最终输入兜底。 |
| **P1-2** | Discovery 历史消息读取与编排器 Prompt 未执行 Secret Gate 遮蔽 | ① `crates/pm-application/src/discovery/message.rs` 的共享行投影 `to_message()` 直接透出原始 `content`，导致 `list_messages()`、`get_session_detail()`、REST `GET /v1/pm/projects/{project_id}/discovery/sessions/{session_id}` 与 MCP `pm_discovery_get*` 均会原样返回 Gate 上线前的历史污染消息；② `crates/pm-ai/src/discovery_orchestrator.rs` 的 `load_recent_messages()` 直接查询 `discovery.discovery_message.content` 并经 `build_prompt()` / `assemble_prompt()` 送入 `conversation_model::complete()`，且 `assemble_prompt()` 未对动态 sections（S1–S6 + supplemental）与 turns 执行统一遮蔽。 |

### 9.2 修复位置与统一遮蔽边界

全部修复**严格复用既有 `pm_application::secret_gate::redact()` 单一实现**（零新规则、零双套检测），命中片段替换为 `[REDACTED:<classification>]`，保留正常业务文本、分节结构与全部消息元数据：

| 问题 | 文件 | 统一遮蔽边界与实现方式 |
|---|---|---|
| **P1-1** | `crates/pm-ai/src/conversation_reply.rs` | 新增 `pub fn redact_injected_context()` 委托 `pm_application::secret_gate::redact`；公开 `ConversationReplyWorker::build_messages()`，在最终模型输入边界对 `injected` 执行 `redact_injected_context()` 并保持 `redact_history()`，确保进入 `conversation_model::complete()` 的全部动态内容均已遮蔽。 |
| **P1-1** | `crates/pm-ai/src/discovery_context.rs` | `assemble_chat()`（及访谈 `assemble()`）在按预算删除与 `clip_chars` 截断前对每个 `SectionDraft` 的 `title`/`body` 执行 `secret_gate::redact()`，避免截断边界切碎凭据并使预算记账反映真实发送长度。 |
| **P1-1** | `crates/pm-ai/src/chat_context.rs` | `build_chat_context_with_objects()` 在 `take(room)` 截断前对对象 `title`/`meta`/`body` 执行 `secret_gate::redact()`（位于 D1 SQL 静态扫描区间之后）。 |
| **P1-1** | `crates/pm-application/src/ai_context_items.rs` | `clip()` 先执行 `secret_gate::redact()` 再按 `INJECTION_BODY_CAP_CHARS`（1,400）截断，覆盖 requirement/design/adr/knowledge/task 附件正文。 |
| **P1-1** | `crates/pm-ai/src/conversation_router_model.rs` | 纵深防御：`LlmIntentClassifier::classify()` 在按 `MAX_CLASSIFIER_INPUT_CHARS` 截断前执行 `secret_gate::redact()`（`send_message` 原有前置 `reject` 与零调用语义保持不变）。 |
| **P1-2** | `crates/pm-application/src/discovery/message.rs` | 在共享读取投影 `to_message()` 对 `row.4`（`content`）执行 `crate::secret_gate::redact()`，一次性覆盖 `list_messages()`、`get_session_detail()`、REST `pm_discovery::get_handler` 与 MCP `pm_discovery_get` / `pm_discovery_get_context`；完整保留 `id`、`session_id`、`speaker`、`source`、`seq`、`created_at`。 |
| **P1-2** | `crates/pm-ai/src/discovery_orchestrator.rs` | ① `load_recent_messages()` 读取 `discovery.discovery_message` 后立即对 `content` 执行 `secret_gate::redact()`（覆盖 Prompt、`validate_output` quote 匹配与 `answer_text`）；② `build_prompt()` 对历史轮次先遮蔽再按 `MAX_TURN_CHARS` 截断；③ `assemble_prompt()` 在最终模型 Prompt 组装边界对全部动态小节（S1–S6 + supplemental）与全部 `turns` 执行幂等 `secret_gate::redact()`。 |
| 格式修正 | `crates/pm-application/src/lib.rs` | 修复 PDO-03C（`ebb81508`）引入的 `pub use` 排序漂移，使 `cargo fmt --check -p pm-application -p pm-api -p pm-mcp` 通过。 |

### 9.3 历史数据边界明确声明

**重要声明：历史数据的读取遮蔽与 Prompt 遮蔽不等于历史数据已被清除。**
- 数据库中在 Secret Gate 上线前已落库的 `ai.conversation_message`、`discovery.discovery_message`、项目画像/记录/对象正文等存量行仍保留原始存储内容（本修复零数据库迁移、不做原地数据改写/清洗）。
- 本次修复保证的是**运行时出口防泄漏**：存量污染数据在经由共享读取投影（`list_messages` / `get_session_detail` / REST / MCP）或最终模型调用 Prompt（Chat 回复、Discovery 编排、意图分类器）输出前被统一遮蔽。
- 若后续存在合规/审计要求需彻底擦除数据库底层历史明文，应另立专项数据清理任务评估与审批，不在本次范围。

### 9.4 全链路安全检查结论

| 检查项 | 核查结论 |
|---|---|
| Secret Gate 拒绝写入时不持久化原文 | ✅ `send_message`、`append_message`、`create_conversation`、`discovery::append_message_in_tx` 均先于任何 SQL 写操作执行 `reject`。 |
| Secret Gate 拒绝时不调用意图分类器 | ✅ `conversation_router::send_message` 在 `read_link`/`decide`/`classifier.classify` 之前执行 `reject`（Spy 分类器 0 调用）。 |
| Prompt 组装前无未遮蔽动态入口（Chat + Discovery） | ✅ Chat（`project_profile` / `project_records` / `repository_facts` / `ai_context_items` / `history`）、Intent Classifier、Discovery Orchestrator（S1–S6 / supplemental / `discovery_message` recent turns）均在截断前与最终模型输入边界统一遮蔽。 |
| REST 历史读取不暴露旧敏感数据 | ✅ `GET /conversations`（title）、`GET /conversations/{id}/messages`（content）、`GET /discovery/sessions/{id}`（messages.content）均通过共享读投影遮蔽；MCP `pm_discovery_get*` 同步受惠。 |
| 错误信息 / 日志 / 模型调用记录不含原始 canary | ✅ `SecretGateError` 仅含分类码与偏移；`ai.llm_call_record` 与 assistant `metadata` 仅记统计与节键；`tracing::warn!` 不输出消息正文或 Prompt 内容；wiremock 集成测试断言 `llm_call_record` 与 `metadata` 零 canary。 |
| 权限 / Product Scope / Discussion Memory 不变性 | ✅ 未改动 `ai_conversations` 写链、`conversation_router`、`ai_interactions`、`planner_scope`、`conversation_sharing`、`discussion_memory` 及 REST 授权校验。 |

### 9.5 新增测试与验证结果

**新增测试（6 项，覆盖最终 HTTP 模型调用 payload 与 REST 响应）**：

| 文件 | 测试用例 | 覆盖路径 |
|---|---|---|
| `crates/pm-ai/tests/conversation_prompt_secret_gate.rs` | `build_messages_redacts_all_canary_classes_in_injected_context_and_keeps_business_text` | `ConversationReplyWorker::build_messages` 对 Bearer/JWT/API Key/password & secret 赋值/DSN 五类 canary 遮蔽并保留业务文本 |
| `crates/pm-ai/tests/conversation_prompt_secret_gate.rs` | `reply_round_final_model_payload_redacts_injected_context_across_all_sources` | **真实端到端最终模型调用**：`ConversationReplyWorker::reply_round()` + `wiremock` 拦截 `POST /chat/completions` 完整 HTTP JSON，覆盖 `core.project`（S1）+ `delivery.requirement`（S2）+ `integration.project_repository`（S3）+ `ai.conversation_context_item` & approved revision body（S3+）五类 canary + `llm_call_record`/assistant metadata 零 canary |
| `crates/pm-ai/tests/conversation_prompt_secret_gate.rs` | `discovery_orchestrator_final_model_payload_redacts_historical_messages_and_context` | **真实端到端最终模型调用**：`DiscoveryOrchestratorWorker::orchestrate_round()`（挂 `PgInterviewContextBuilder`）+ `wiremock` 拦截 `POST /chat/completions`，覆盖直插历史污染 `discovery.discovery_message`（ai + user）与污染项目上下文，断言 HTTP 请求体及 `llm_call_record` 零 canary 且普通文本保留 |
| `crates/pm-ai/tests/conversation_prompt_secret_gate.rs` | `intent_classifier_final_model_payload_redacts_direct_input` | **真实端到端最终模型调用**：直调 `LlmIntentClassifier::classify()` + `wiremock` 拦截 `POST /chat/completions`，验证纵深防御下 HTTP 请求体零 canary |
| `crates/pm-application/tests/conversation_secret_gate.rs` | `legacy_discovery_messages_are_redacted_on_list_and_session_detail` | 直插历史污染 `discovery.discovery_message`（user + ai + 干净消息），验证 `discovery::list_messages()` 与 `discovery::get_session_detail()` 零 canary、保留业务文本与全部元数据（`id`/`session_id`/`speaker`/`source`/`seq`/`created_at`） |
| `apps/pm-api/tests/conversation_sharing_boundary.rs` | `discovery_session_detail_rest_masks_legacy_contaminated_messages` | 直插历史污染 `discovery.discovery_message`，验证真实 REST `GET /v1/pm/projects/{project}/discovery/sessions/{session_id}` 返回 200、原始 HTTP JSON 零 canary、五类占位符齐备、业务文本与元数据完整保留 |

**实测验证汇总（2026-12-04，干净独立 worktree，`127.0.0.1:16433`）**：

| 检查项 | 结果 |
|---|---|
| `cargo check -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp -p pm-ai -p ai-pm-worker` | ✅ 0 error / 0 warning |
| `cargo fmt --check -p pm-application -p pm-api -p pm-mcp` & 修改文件 `rustfmt --edition 2021 --check` | ✅ 全绿（全仓仅 `crates/pm-ai/src/lib.rs` 保留既有基线漂移） |
| `cargo clippy`（受影响包） | ✅ 本次改动路径 0 告警 |
| `pm-ai` 全量 9 个集成测试目标（含 `conversation_prompt_secret_gate` 6/6、`chat_context` 10/10、`project_records` 6/6） | ✅ **62 passed / 0 failed**（`pm-ai --lib` 存量 E0063 基线断裂不变） |
| `pm-api` 全量（`-- --skip q10`，78 targets） | ✅ **537 passed / 0 failed**（含 `conversation_sharing_boundary` 4/4、`discovery` 7/7、`ai_conversations` 10/10、`conversation_router` 15/15） |
| `pm-application` 全量（`-- --skip q10`，97 targets） | 首轮 970 passed / 1 failed：`knowledge_index_v2::k28_stale_base_revision_is_refused` 遇 Windows Docker 端口转发瞬态断连（`Os { code: 10054, kind: ConnectionReset }`）；复跑整个 `knowledge_index_v2` 目标 **29/29 passed / 0 failed**（合计有效 **971/971 全绿**） |
| `pm-infrastructure` + `pm-mcp` 全量（`-- --skip q10`，36 targets） | ✅ **166 passed / 0 failed**（含 `pm-mcp::discovery` 6/6） |
| `pm-application` Q10 独立回归（`q10_race_closure` / `q10_r3_snapshot_check` / `q10_classify_matrix`） | ✅ **18/18 passed / 0 failed** |

### 9.6 更新后的剩余风险（超出本次修复范围，独立登记）

保留 §6 全部既有剩余风险，并补充本次全链路审计新识别的两项独立风险（按纪律不顺手扩大本次修复范围）：

1. **`ai_context_items::list_interactions` 的 `message_excerpt` 未遮蔽**：`crates/pm-application/src/ai_context_items.rs:1293` 使用 SQL `LEFT(m.content, 160)` 直接截取 `ai.conversation_message.content` 返回给交互记录列表接口；若历史带交互信封的消息正文含凭据，可能经 `message_excerpt` 暴露（且 SQL 先截断 160 字可能切碎凭据）。建议后续改为读取完整 `m.content` 后在应用层先 `secret_gate::redact` 再截断，并与交互 `reason`/`answer` 门禁一并收口。
2. **非 Chat / 非 Discovery 域的其他 LLM Prompt 链尚未统一接入 `secret_gate`**：`writeback_model`（需求起草/任务分解，消费已确认 findings）、`retrieval_planner`、`identity_synthesis`、`repo_model`、`snapshot_model`、`commit_model`、`openai_adapter` 当前未统一接入 `secret_gate::redact`。建议后续结合各业务域的凭据边界评估统一接入。

### 9.7 FIX1 交付记录

| 项 | 值 |
|---|---|
| 原始 HEAD | `22e23dc8e11e9e14901352224f974d761b660d8e` |
| FIX1 代码与测试提交 | `9338c6845fda589b4f6b26d5d134612894078a71` |
| 分支 HEAD | 以 `git log --oneline -n 2` 最新文档提交为准（`github` = `origin` = 本地三端一致） |
| PR #25 状态 | Open + Draft（base 仍为 `feat/pdo-03b-product-planner-read-scope`） |
| PR #24 状态 | Open + Draft，零修改（HEAD 仍为 `9d550dbd`） |
| CI 说明 | 本 PR 仍为 stacked PR（base ≠ `master`），按仓库工作流触发规则不产生 GitHub Actions runs；以本地全量回归与静态检查作为实测证据（同 §8 说明）。 |

**结论：PDO-03C-FIX1 完成，等待第二轮独立安全审查。**
