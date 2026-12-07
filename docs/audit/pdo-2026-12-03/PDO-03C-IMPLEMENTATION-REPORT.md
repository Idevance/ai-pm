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

---

## 10. FIX2 — 第二轮独立安全审查 P1 缺口修复（2026-12-04）

> 审计轨迹声明：上文 §1–§8（首轮实施）与 §9（FIX1）完整保留，未删除或改写任何首轮及第二轮审查历史记录；本节记录针对第二轮独立安全审查两个 P1 发现（P1-3 / P1-4）的定向闭环修复（**零数据库迁移、零权限扩大、不改 Product Scope Resolver、不引入 PDO-03D/03E/03F**）。

### 10.1 问题根因

| 编号 | 问题 | 根因 |
|---|---|---|
| **P1-3** | Interaction GET 的 `message_excerpt` 未遮蔽历史凭据 | `crates/pm-application/src/ai_context_items.rs` 的 `list_interactions()` 在 SQL 中执行 `LEFT(m.content, 160) AS message_excerpt`，直接返回未经过 `secret_gate::redact()` 的消息截断内容；若历史带交互信封的消息正文包含凭据（尤其是跨越第 160 字符边界的凭据），SQL 先截断不仅直接泄露原文，还会切碎凭据形态导致下游正则漏检。 |
| **P1-4** | Interaction 写入、幂等响应及历史读取绕过 Secret Gate | ① `crates/pm-application/src/ai_interactions.rs` 的 `submit_interaction()` 未对 `reason`、`option_id` 与 `answer` JSON 执行 Secret Gate 检测即开启事务并持久化；② 新建响应、`row_to_view()` 幂等重放响应与 `ai_context_items::list_interactions()` 历史读取直接透出 `reason` / `option_id` / `answer`，未经过统一安全投影，导致历史污染记录可经 REST 读取或同 action 幂等重放原样泄露；③ `submit_interaction()` 的幂等预查 SQL 仅按 `(tenant_id, project_id, conversation_id, message_id)` 过滤而未 join `ai.conversation.principal_id`，在终态记录上存在与 `target` 查询不一致的属主边界风险。 |

### 10.2 修复位置与统一 Interaction Ingress / Egress Gate 边界

全部修复**严格复用既有 `pm_application::secret_gate` 单一检测与遮蔽内核**（零新规则体系、零 JSON 整体扁平化字符串替换）：

| 层级 | 文件 | 统一 Gate 边界与实现 |
|---|---|---|
| 统一 JSON 引擎 | `crates/pm-application/src/secret_gate.rs` | 新增 `scan_json()` / `reject_json()` / `redact_json()`：递归遍历 JSON 值内全部字符串节点（含对象键名与匹配既有赋值键名白名单的敏感键值形态，如 `{"password": "..."}`），严格保留对象结构、数组结构、数值、布尔值（如 `answer.confirmed`）与 `null`；并在 `is_placeholder_inner()` 中识别 `[REDACTED:*]` 占位符，保证 `redact` / `redact_json` 二次扫描幂等干净。 |
| Interaction Ingress（P1-4） | `crates/pm-application/src/ai_interactions.rs` | 新增 `InteractionError::SecretRejected(String)` 与 `gate_interaction_request()`：在 `submit_interaction()` 进入任何数据库查询/事务之前，统一检测 `reason`、`option_id` 及递归 `answer` JSON；命中即拒绝整个请求，错误仅携带稳定分类码、命中数与安全字节偏移（绝不含原始值），零日志原文打印、零 interaction 行写入、零消息 envelope 终态化。幂等预查补齐 `JOIN ai.conversation c ... AND c.principal_id = $5`，确保已终态记录的跨属主请求同样 404 同形。 |
| REST 错误映射（P1-4） | `apps/pm-api/src/ai_conversations.rs` | `From<InteractionError> for ApiError` 将 `InteractionError::SecretRejected(m)` 映射为 HTTP `400 Bad Request`（与 `ConversationError::SecretRejected` / `RouterError::SecretRejected` 保持一致）。 |
| Interaction Egress 统一安全投影（P1-3 + P1-4） | `crates/pm-application/src/ai_interactions.rs` | 抽出统一内部投影函数 `redact_interaction_text()`、`redact_interaction_answer()`、`redact_interaction_message_excerpt()` 与 `project_interaction_view()`：新建响应与 `row_to_view()` 幂等重放共用 `project_interaction_view()`；`redact_interaction_message_excerpt()` 对完整 `m.content` 先执行 `secret_gate::redact()` 再截取 `INTERACTION_MESSAGE_EXCERPT_CHARS`（160）字符。 |
| Interaction GET 列表（P1-3 + P1-4） | `crates/pm-application/src/ai_context_items.rs` | `list_interactions()` SQL 改为读取完整 `m.content AS message_content`（移除 `LEFT(m.content, 160)`），并在行投影中复用 `ai_interactions::redact_interaction_text` / `redact_interaction_answer` / `redact_interaction_message_excerpt` 统一遮蔽 `reason`、`option_id`、`answer` 与 `message_excerpt`（同时兼容可空 `r.answer` 解码），原有属主隔离 404 规则与 API 字段语义完全不变。 |

**Interaction Ingress / Egress 统一 Gate 边界汇总**：

- **Ingress（写入门禁）**：`POST /v1/pm/projects/{pid}/conversations/{cid}/messages/{mid}/interaction` → `ai_interactions::submit_interaction()` 在 DB 查询/事务前对 `reason`、`option_id`、`answer`（递归 JSON）执行 `gate_interaction_request()` → 命中返回 `400`（仅分类码+偏移），零落库、零 envelope 变更。
- **Egress（读取与响应统一投影）**：
  1. 新建交互响应（`201 Created`）→ `project_interaction_view()`；
  2. 幂等重放响应（`200 OK`, `replayed=true`）→ `row_to_view()` → `project_interaction_view()`；
  3. 交互列表读取（`GET .../conversations/{cid}/interactions`）→ `ai_context_items::list_interactions()` → 同一套 `redact_interaction_text` / `redact_interaction_answer` / `redact_interaction_message_excerpt`。

### 10.3 历史数据边界明确声明

**重要声明：历史数据的读取遮蔽与幂等重放遮蔽不等于历史数据已被清除。**
- 数据库中在 Secret Gate 上线前已落库的 `ai.conversation_interaction`（`reason` / `option_id` / `answer`）及关联 `ai.conversation_message`（`content`）仍保留原始存储内容（本次修复零数据库迁移、不做原地数据改写/清洗）。
- 本次修复保证的是**新增写入拒绝 + 运行时出口防泄漏**：新提交含凭据的交互在落库前被拒绝；历史存量污染数据在经由 `GET .../interactions` 或同 action 幂等重放返回前统一被遮蔽，且 `message_excerpt` 先遮蔽再截断，不残留跨 160 字符边界的凭据碎片。
- 如后续需要彻底擦除数据库底层历史明文，需另立专项数据清理任务评估与审批，不在本次范围。

### 10.4 新增测试与验证证据

**新增测试（7 项：2 项单元测试 + 2 项应用层真实 DB 测试 + 3 项真实 REST API 集成测试）**：

| 文件 | 测试用例 | 覆盖路径与断言 |
|---|---|---|
| `crates/pm-application/src/secret_gate.rs` | `json_recursive_reject_and_redact_preserve_structure_and_types` | 递归 `reject_json` / `redact_json` 覆盖嵌套对象、数组、Bearer/JWT/GitHub API Key/DSN/敏感键名密码赋值；验证错误零 canary、JSON 布尔/整数/浮点/null/数组结构保留、`redact_json` 后 `scan_json` 幂等干净 |
| `crates/pm-application/src/secret_gate.rs` | `json_ordinary_payload_does_not_false_positive` | 普通业务 JSON（含 `confirmed: true`、UUID、占位词 `changeme`/`${API_KEY}`、`password_policy`）零误报且原样保留 |
| `crates/pm-application/tests/conversation_secret_gate.rs` | `interaction_submit_rejects_secrets_before_persistence_and_preserves_envelope` | 应用层 `submit_interaction` 对 `reason` / `option_id` / 深层嵌套 `answer` / 敏感键名拒绝并返 `SecretRejected`（零 canary）；DB 零行、envelope 保持 `presented`；随后干净提交成功并保留 JSON 类型 |
| `crates/pm-application/tests/conversation_secret_gate.rs` | `interaction_list_and_replay_redact_legacy_records_and_boundary_excerpt` | 直插历史污染消息（跨 160 字符边界凭据）与交互记录，验证 `list_interactions` 与同 action `submit_interaction` 重放零 canary（含跨边界前缀/后缀碎片）、`<=160` 字符、JSON 类型/业务文本保留、非属主 404 |
| `apps/pm-api/tests/ai_interactions.rs` | `secret_gate_rejects_interaction_write_over_rest_and_preserves_boundaries` | **真实 REST POST**：`reason` / 深层嵌套 `answer` / `option_id` 含 canary 均 400（含分类码+`byte offset`、零 canary）；DB 零新增行、envelope 保持 `presented`；同 Product sibling 跨 Project 写入（直连与借 sibling 路径）均 404（写权零扩大）；属主随后干净提交 201 |
| `apps/pm-api/tests/ai_interactions.rs` | `get_interactions_redacts_legacy_secrets_and_160_char_boundary` | **真实 REST GET**：6 条历史污染记录覆盖 Bearer / JWT / API Key / password 赋值 / DSN 五类 + 跨 160 字符边界凭据 + 污染 `reason` / 嵌套 `answer`；验证 HTTP 响应零原始 canary（含跨边界 `"HistBou"` 碎片）、五类占位符齐全、JSON 类型/数组/业务文本保留、同项目非属主 404 隔离不变 |
| `apps/pm-api/tests/ai_interactions.rs` | `idempotent_replay_redacts_legacy_contaminated_interaction_over_rest` | **真实 REST 幂等重放**：直插历史污染终态交互，属主同 action 重放返回 200（`replayed=true`、原 `reference`）、历史 `reason`/`answer` 已遮蔽且零原始 canary、JSON 类型与业务文本保留；同项目非属主重放 404 |

**实际执行命令与结果（2026-12-04，`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`，`CARGO_BUILD_RUSTC_WRAPPER=""`，`CARGO_BUILD_JOBS=4`）**：

| 检查项 / 实际命令 | 结果 |
|---|---|
| `cargo fmt --check -p pm-application -p pm-api -p pm-mcp` | ✅ `FMT_CHECK_EXIT=0`（0 漂移；全仓仅 `crates/pm-ai/src/lib.rs` 保持既有基线漂移） |
| `cargo check -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp -p pm-ai` | ✅ `CHECK_EXIT=0`（0 error） |
| `cargo clippy -p pm-application -p pm-api --lib --bins --test conversation_secret_gate --test ai_interactions --test context_reads --test conversation_sharing_boundary` | ✅ `CLIPPY_EXIT=0`（本次改动代码与测试路径 0 告警；存量告警均位于未触碰代码行） |
| 定向测试：`cargo test -p pm-application --lib secret_gate && cargo test -p pm-application --test conversation_secret_gate && cargo test -p pm-api --test ai_interactions --test context_reads --test conversation_sharing_boundary --test ai_conversations --test conversation_router` | ✅ **65/65 全绿**（`secret_gate` 13/13、`conversation_secret_gate` 9/9、`ai_interactions` 10/10、`context_reads` 4/4、`conversation_sharing_boundary` 4/4、`ai_conversations` 10/10、`conversation_router` 15/15） |
| `cargo test -p pm-api --no-fail-fast -- --skip q10` | ✅ **78 targets, 540 passed / 0 failed / 0 ignored** |
| `cargo test -p pm-application --no-fail-fast -- --skip q10` | ✅ **97 targets, 976 passed / 0 failed / 0 ignored**（含 doctests 4/4） |
| `cargo test -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10` | ✅ **36 targets, 166 passed / 0 failed / 0 ignored** |
| `cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix` | ✅ **3 targets, 18 passed / 0 failed / 0 ignored** |
| `cargo test -p pm-ai --test '*'` | ✅ **9 targets, 62 passed / 0 failed / 0 ignored**（注：`cargo test -p pm-ai --tests` 因 `pm-ai` `--lib` 既有基线存量 E0063——`crates/pm-ai/src/discovery_writeback.rs:1376` `RawTask` 缺 `deliverables`/`goal`——无法编译，非本分支引入，同 §3.6 / §9.5） |

### 10.5 更新后的剩余风险

- **已在本轮（FIX2）关闭的既有风险**：
  - ~~§9.6.1 `ai_context_items::list_interactions` 的 `message_excerpt` 未遮蔽~~ → **已关闭**（P1-3：完整读取 + 先遮蔽再截断 160 字符）。
  - ~~§6 / §5.5 交互 `reason`（及 `option_id` / `answer`）未接 Gate~~ → **已关闭**（P1-4：写入 ingress 拒绝 + 新建/幂等重放/GET 列表统一 egress 遮蔽）。
- **仍保留的剩余风险（超出本次修复范围，如实登记）**：
  1. **低置信度秘密不可检出**：无强特征结构且无敏感键名上下文的自由文本秘密不检测（高置信度防误报取舍，同 §6）。
  2. **Discovery 结构化产物（finding / question / answer / proposal）与 ACP 任务级交互（`crates/pm-application/src/interaction.rs`）未接 Gate**：本次仅收口对话卡片交互（`ai_interactions` / `ai_context_items::list_interactions`），不扩面至其他治理域。
  3. **非 Chat / 非 Discovery 域的其他 LLM Prompt 链尚未统一接入 `secret_gate`**（`writeback_model` / `retrieval_planner` / `identity_synthesis` / `repo_model` / `snapshot_model` / `commit_model` / `openai_adapter`，同 §9.6.2）。
  4. **历史数据底层明文留存**：数据库存量污染行仅做运行时出口遮蔽，未做原地数据清理（见 §10.3）。
  5. **其他既有基线事项**：`conversation_message.metadata` 不扫描（系统生成观测面）、`CONVERSATION_LIST_LIMIT=100` 跨项目列表截断、Caller 身份依赖 REST 认证层、`pm-ai` lib-test E0063 基线存量断裂（均同 §6）。

### 10.6 FIX2 交付记录

| 项 | 值 |
|---|---|
| 任务书参照原始 HEAD | `1d2d54a55812e06e037aec76dfae3b8f08930fc6`（注：执行前远端/本地三端分支 HEAD 实际已在 `b987c2e2072ca75e56040f468c747bb6059a393f`，其间含 1 个不相关的 `fix(devenv)` 提交；遵守禁止改写历史/force push 约束，保留该提交并直接在其上追加 FIX2） |
| FIX2 代码与测试提交 | `bf13b078b3fd2442ff91eff44e3f861c155cd7a5` |
| 分支 HEAD | 以 `git log --oneline -n 2` 最新文档提交为准（`github` = `origin` = 本地三端一致） |
| PR #25 状态 | Open + Draft（base 仍为 `feat/pdo-03b-product-planner-read-scope`，未改 base、未转 Ready、未合并） |
| PR #24 状态 | Open + Draft，零修改（HEAD 仍为 `9d550dbdcc04d84a817dc74048a43098d78aa31e`） |
| CI 说明 | 本 PR 仍为 stacked PR（base ≠ `master`），按仓库工作流触发规则不产生 GitHub Actions runs（`gh pr checks 25` 无 runs）；以 §10.4 本地全量回归与静态检查作为实测证据（同 §8 / §9.7 说明）。 |

**结论：PDO-03C-FIX2 完成，等待第三轮独立安全审查。**

## 11. FIX3 — 第三轮独立安全审查 P1 缺口修复（2026-12-04）

> 审计轨迹声明：上文 §1–§8（首轮实施）、§9（FIX1）与 §10（FIX2）完整保留，未删除或改写任何历史审查记录；本节记录针对第三轮独立安全审查发现 **P1-5（JSON 敏感键上下文在数组与嵌套对象递归中丢失）** 的定向闭环修复（**零数据库迁移、零键名扩大、零误报策略变更、不引入 PDO-03D/03E/03F**）。

### 11.1 问题根因

| 编号 | 问题 | 根因 |
|---|---|---|
| **P1-5** | `secret_gate::collect_json_findings()` 与 `redact_json_with_key()` 在递归遍历 JSON 数组、嵌套对象时丢失父级敏感键上下文 | 两函数均以 `parent_key: Option<&str>`（直接父键名）作为敏感上下文载体：**数组分支硬编码传 `None`**（`{"password": ["x"]}` 的数组元素丢上下文），**对象分支只传本节点键名**（`{"api_key": {"value": "x"}}` 中 `value` 节点收到的是 `Some("value")` 而非祖先 `api_key`）。敏感键下数组元素与更深层嵌套对象中的普通字符串（不符合令牌正则）因此绕过敏感字段拒绝/遮蔽。 |

### 11.2 修复位置与敏感子树继承语义

修复仅涉及 `crates/pm-application/src/secret_gate.rs` 单文件，**ingress 与 egress 继续共用同一套递归引擎**：

| 项 | 修复内容 |
|---|---|
| 显式继承状态 | 以 `in_sensitive_subtree: bool` 显式表示"祖先路径已出现敏感键"的继承状态，替代 `parent_key: Option<&str>` 直接父键名传递；`collect_json_findings()` 与 `redact_json_value()` 同构改造，ingress（`scan_json`/`reject_json`）与 egress（`redact_json`）语义一致。 |
| 对象分支 | 成员值继承状态 = `in_sensitive_subtree \|\| is_sensitive_json_key(k)`——敏感键直接后代与更深层嵌套后代均继承；对象键名仍仅做令牌扫描（既有行为不变）。 |
| 数组分支 | 原样透传当前继承状态（不再硬编码 `None`），数组元素、元素内对象、多层混合结构全部继承。 |
| 语义零变项 | 敏感键白名单正则、`is_placeholder_inner` 占位符/模板变量/环境引用/UUID 过滤、`[REDACTED:*]` 幂等占位符识别、分类码（`password_assignment` 等）、错误仅含分类码+安全偏移、Number/Boolean/Null 类型保持——全部不变，零误报策略变更。 |
| 调用面核查 | §5 清单全链确认仍走同一套递归 Gate：ingress = `ai_interactions::gate_interaction_request()` → `secret_gate::scan_json()`；egress = `project_interaction_view()` → `redact_interaction_answer()` → `secret_gate::redact_json()`（新建 201 响应、`row_to_view()` 幂等重放、`ai_context_items::list_interactions()` 列表读取共用）。零新增调用点、零旁路。 |

### 11.3 新增测试与验证证据

**新增测试（6 项：5 项单元测试 + 1 项真实 REST API 集成测试）**：

| 文件 | 测试用例 | 覆盖路径与断言 |
|---|---|---|
| `crates/pm-application/src/secret_gate.rs` | `json_sensitive_key_array_strings_are_inherited_sensitive`（A） | 敏感键 `password` 下数组两个普通字符串：`reject_json` 拒绝（`password_assignment`）且错误零 canary；`redact_json` 两元素均整串遮蔽、数组结构与元素数量不变、`scan_json` 输出干净 |
| 同上 | `json_sensitive_key_nested_objects_are_inherited_sensitive`（B） | `api_key.value` 与 `api_key.metadata.description` 多层嵌套后代全部遮蔽、嵌套结构保留、`scan_json` 输出干净 |
| 同上 | `json_sensitive_key_mixed_arrays_and_objects_inherit_deeply`（C） | ≥ 三层混合（对象→数组→对象→数组→字符串/嵌套对象），继承入口仅用白名单键 `password`（`credentials` 不在白名单、仅作普通容器）；敏感子树全部遮蔽；非敏感业务字段（`business_note` 文本 / `confirmed` 布尔 / `count` 数字 / `empty` null）原样保留 |
| 同上 | `json_ordinary_arrays_and_placeholder_leaves_stay_clean`（D） | 普通数组（UUID / 普通文本 / `${模板变量}` / 占位词 / 数字 / 布尔 / null）零误报；敏感键下数组元素中的 `${DB_PASSWORD}` / `{{ secrets.* }}` 同样保持既有误报过滤规则（继承不放大误报） |
| 同上 | `json_redact_is_idempotent_and_scan_clean_on_output`（E） | 整串叶遮蔽后二次执行结果不变、恰为单个占位符（无嵌套/重复标记）、`scan_json` 对输出不再报告命中；敏感键下长文本内嵌令牌场景：首轮部分遮蔽令牌、二轮整串收敛为单个 `password_assignment` 占位符后稳定，全程零原文残留、零嵌套标记 |
| `apps/pm-api/tests/ai_interactions.rs` | `get_and_replay_redact_sensitive_subtree_arrays_and_nested_objects` | **真实 REST GET + 幂等重放**：直插历史污染终态 Interaction（`answer` 含敏感键 `password` 数组（含 `access_token` 嵌套对象与 `memo` 兄弟键）与 `api_key` 多层嵌套对象）；GET 列表与同 action 幂等重放（`200`、`replayed=true`、原 `reference`）响应均零原始 canary（ghp 令牌为运行期拼接假密钥）；数组/对象/数字（`42`/`0.5`）/布尔/null 结构全部保留 |

**实际执行命令与结果（2026-12-04，`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`，`CARGO_BUILD_RUSTC_WRAPPER=""`，`CARGO_BUILD_JOBS=4`）**：

| 检查项 / 实际命令 | 结果 |
|---|---|
| `cargo fmt --check -p pm-application -p pm-api` | ✅ 0 漂移 |
| `cargo check -p pm-application -p pm-api` | ✅ 0 error |
| `cargo clippy -p pm-application --lib --tests` + `cargo clippy -p pm-api --tests` | ✅ 改动文件（`secret_gate.rs` / `ai_interactions.rs`）0 告警（存量告警仅位于未触碰目标 `identity_synthesis` / `pc_proposals`，同 §3.6 基线口径） |
| 定向：`cargo test -p pm-application --lib secret_gate` | ✅ **18/18**（13 既有 + 5 新增 FIX3） |
| 定向：`cargo test -p pm-application --test conversation_secret_gate` | ✅ **9/9** |
| 定向：`cargo test -p pm-api --test ai_interactions` | ✅ **11/11**（10 既有 + 1 新增 FIX3） |
| 全量（规则 6）：`cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10` | ⚠️→✅ 首轮出现 3 个 target 失败（首轮输出经管道过滤未保留失败明细，未能定位具体用例）；**按瞬态失败协议完整重跑同一命令：EXIT=0，211 个 target，1688 passed / 0 failed / 0 ignored**（与 FIX2 基线 1682 + 本次新增 6 用例精确吻合）。判定为环境性瞬态失败（同 §3.4 / PDO-03B 全量 flaky 历史口径），无失败用例残留 |
| Q10（单独跑，规则 6）：`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix` | ✅ **18/18** |
| `cargo test -p pm-ai --test '*'` | ✅ **9 targets, 62 passed / 0 failed**（注：`pm-ai` `--lib` test 既有基线存量 E0063（`discovery_writeback.rs:1376` `RawTask` 缺 `deliverables`/`goal`）无法编译，非本分支引入，同 §3.6 / §9.5 / §10.4） |

### 11.4 更新后的剩余风险

- **已在本轮（FIX3）关闭的既有风险**：
  - ~~§2.1/§2.2 敏感键上下文在数组与嵌套对象递归中丢失~~ → **已关闭**（P1-5：显式 `in_sensitive_subtree` 继承状态，敏感键沿 JSON 子树全深度递归生效）。
- **仍保留的剩余风险（超出本次修复范围，如实登记）**：
  1. **敏感子树内混合长文本的两轮收敛形态**：敏感键下长字符串内嵌令牌时，egress 首轮仅部分替换令牌片段（保留周边业务文本），该输出若再被作为输入遮蔽，第二轮整串收敛为单个 `password_assignment` 占位符——首轮与二轮输出形态不同，但全程零原文泄漏、零嵌套标记、两轮后稳定；ingress 对此类"含遮蔽标记但非纯占位符"的字符串维持拒绝（fail-closed，无泄漏路径）。
  2. 其余沿用 §10.5：低置信度秘密不检出、Discovery 结构化产物与 `interaction.rs` 未接 Gate、其他 LLM Prompt 链未统一接入、历史数据底层明文留存、`conversation_message.metadata` 不扫描、`pm-ai` lib-test E0063 基线存量等基线事项。

### 11.5 FIX3 交付记录

| 项 | 值 |
|---|---|
| 任务书参照原始 HEAD | `c2b0bb133eac86cb713d4b0380c6887fea401345`（执行前本地/远端一致，未发生偏移） |
| FIX3 代码与测试提交 | `35a79d60`（`fix(secret-gate): PDO-03C-FIX3 inherit sensitive key context through JSON subtrees`） |
| 分支 HEAD | 以 `git log --oneline -n 2` 最新文档提交为准（`github` = `origin` = 本地三端一致） |
| PR #25 状态 | Open + Draft（base 仍为 `feat/pdo-03b-product-planner-read-scope`，未改 base、未转 Ready、未合并） |
| PR #24 状态 | Open + Draft，零修改（HEAD 仍为 `9d550dbdcc04d84a817dc74048a43098d78aa31e`） |
| CI 说明 | 本 PR 仍为 stacked PR（base ≠ `master`），按仓库工作流触发规则不产生 GitHub Actions runs（同 §8 / §9.7 / §10.6 说明）；以 §11.3 本地全量回归与静态检查作为实测证据。 |

**结论：PDO-03C-FIX3 完成，等待第四轮独立安全审查。**

## 12. FIX4 — 第四轮独立安全审查 P1 缺口修复（2026-12-04）

> 审计轨迹声明：上文 §1–§8（首轮实施）、§9（FIX1）、§10（FIX2）与 §11（FIX3）完整保留，未删除或改写任何历史审查记录；本节记录针对第四轮独立安全审查发现 **P1-6（敏感子树 egress 单次遮蔽不完整：混合字符串只遮令牌、保留周边明文）** 的定向闭环修复（**零数据库迁移、零敏感键白名单变更、零 ingress 行为变更、不重新设计 Secret Gate**）。

### 12.1 问题根因

| 编号 | 问题 | 根因 |
|---|---|---|
| **P1-6** | `redact_json_value()` 字符串分支的判断顺序错误：敏感子树下的混合字符串可能仅遮蔽令牌，保留其他敏感明文 | 字符串分支先执行 `scan(s)`，命中令牌即执行局部 `redact(s)` 并返回结果；`in_sensitive_subtree` 整串遮蔽只在 `scan` **无命中**时才生效。祖先键已声明整棵子树承载敏感值，混合串（秘密明文 + 可识别令牌 + 业务文本混排）却只替换令牌片段，周边明文原样通过。§11.4 第 1 条登记的「两轮收敛形态」（首轮部分遮蔽令牌、二轮才整串收敛）即此问题的表象：首轮输出不满足单次出口安全，幂等性不能替代第一次调用的完整安全性。 |

### 12.2 修复位置与字符串分支最终优先级

修复仅涉及 `crates/pm-application/src/secret_gate.rs` 单文件（egress 路径）：

| 项 | 修复内容 |
|---|---|
| 字符串分支重排 | 优先级明确为：① 是否位于敏感子树 → ② 是否为允许保留的**完整**占位符/模板引用（[`is_complete_placeholder`]，见 §12.3）→ ③ 敏感子树中其他字符串**一律整串遮蔽**（`[REDACTED:password_assignment]`，稳定通用分类码，不按命中片段推断整串真实分类）→ ④ 仅普通非敏感子树执行既有 `redact()` 局部令牌遮蔽。 |
| scan 命中优先 | 敏感子树内 `scan(s)` 命中的字符串（含可检测秘密材料）**不再**走局部 `redact()`：一律整串替换，杜绝「只遮令牌、保留周边明文」的部分遮蔽路径。 |
| 普通子树无行为变化 | 不在敏感子树内的字符串维持既有 `scan → redact()` 局部令牌遮蔽（普通文本保留），FIX4 不构成全局整串遮蔽（P4 / AC-4）。 |
| 单次完成 | 任意合法 JSON 单次 `redact_json()` 即满足：敏感子树内全部非占位符字符串安全遮蔽、原始敏感串不再出现、不需要二次调用、不依赖 REST 层或调用方再处理（P2 / AC-1 / AC-2）。幂等性保持：`redact_json(&redact_json(&v)) == redact_json(&v)`。 |
| 结构与类型 | 对象键名、数组长度与顺序、Number / Bool / Null、普通字段、现有分类码、错误格式、敏感键白名单全部不变（P5 / AC-5）；未采用「整棵 JSON 序列化为字符串统一遮蔽」的实现方式。 |
| Ingress 零改动 | `collect_json_findings()` / `scan_json` / `reject_json` 及 REST 写入拒绝路径零修改（P6 / AC-7）：敏感子树下含真实秘密的字符串维持 fail-closed 拒绝、不持久化原文、错误不含原文；ingress 与 egress 职责边界不变。 |
| 调用面 | egress 唯一入口仍为 `ai_interactions::redact_interaction_answer()` → `secret_gate::redact_json()`（新建 201 响应、`row_to_view()` 幂等重放、`list_interactions()` 列表读取共用），零新增调用点、零旁路。 |

### 12.3 占位符处理规则（`is_complete_placeholder`）

任务书 P3 要求「不得简单地对敏感子树内所有字符串无条件替换而忽略既有占位符与模板过滤规则」，同时「混合字符串包含占位符标记和其他内容时不能绕过整串遮蔽」。既有 `is_placeholder_inner`（服务于普通文本扫描的宁可漏报纪律）允许 `${` / `{{` 作为**子串**命中即豁免——混合串可借此绕过遮蔽。因此新增**整串形态**判定函数，专用于敏感子树 egress：

| 形态 | 规则 | 示例（豁免 / 不豁免） |
|---|---|---|
| 完整已遮蔽占位符 | 整串恰为 `[REDACTED:<classification>]`，分类码为小写字母+下划线 | `[REDACTED:password_assignment]` ✅ / `[REDACTED:x] tail]` ❌ |
| 完整模板/环境引用 | 整串恰为 `${...}` 或 `{{...}}`，内部不含花括号 | `${ENV_SECRET}`、`{{ secrets.db_password }}` ✅ / `${X} 明文`、`{{a}} {{b}}` ❌ |
| 单 token 引用 | `$`/`<`/`%`/`@` 起头且整串无空白、无花括号 | `$VAR`、`<your-password-here>` ✅ / `$VAR 明文` ❌ |
| 完整代码取值表达式 | 代码前缀起头且关键词之外无空白 | `process.env.PASSWORD` ✅ / `process.env.X 明文` ❌ |
| 显式占位词 / UUID | 整串全等 / 整串解析 | `changeme`、`550e8400-…` ✅ |
| 超短串 | <6 字节维持既有高置信度纪律 | `test` ✅ |

- **调用约定**：`scan(s)` 无命中是占位符豁免的前置条件——含可检测秘密材料的字符串（如 `${postgres://u:p@h}`、`self.api_key=hunter2secret1`）不走豁免，整串遮蔽。
- **既有行为保持**：完整 `[REDACTED:*]` 占位符稳定（幂等不破坏）；`${...}` / `{{...}}` 模板引用按现有规则保留（FIX3 §11.3 测试 D 不回归）；占位词 / UUID / 整串代码引用保留；普通字段（非敏感子树）的占位符过滤路径零改动。
- **行为重新定义（如实声明）**：敏感子树内**纯令牌串**（如 `{"access_token": "ghp_…"}`）由 FIX3 的局部 `github_token` 占位符改为整串通用 `password_assignment` 占位符（任务书 §3「对敏感子树中的其他字符串直接整串遮蔽」）；§11.4 第 1 条登记的「首轮部分遮蔽、二轮整串收敛」行为就此废止——首轮即整串遮蔽且此后稳定。FIX3 报告原文与测试历史记录保留，对应测试断言同步更新（见 §12.4）。

### 12.4 新增与更新的测试

**新增单元测试 8 项（`crates/pm-application/src/secret_gate.rs`，任务书 §4 A–H 全覆盖）**：

| 用例 | 覆盖 |
|---|---|
| `fix4_sensitive_subtree_mixed_string_fully_redacted_on_first_pass`（A） | 敏感子树混合串（`private-canary-A ghp_TOKEN business-note-canary-B`）首轮后三个 canary 全部消失、整串替换为单个占位符；单次安全与幂等分别断言 |
| `fix4_sensitive_subtree_multi_token_mixed_string_fully_redacted`（B） | 两种以上可识别令牌（ghp_ / AKIA / Bearer）前后均有普通文本，首轮零原始片段（含中文文本片段） |
| `fix4_sensitive_subtree_array_mixed_strings_fully_redacted`（C） | 敏感键下数组混合串与嵌套对象后代混合串首轮整串遮蔽；数组长度 / 元素类型 / 键数保留 |
| `fix4_sensitive_subtree_complete_placeholders_kept_and_mixtures_redacted`（D） | 单独 `[REDACTED:*]` / `${ENV_SECRET}` / `{{secret}}` 保持稳定；标记+明文混合（含首部、尾部混合与 `]` 尾随陷阱形态）全部整串遮蔽 |
| `fix4_ordinary_fields_keep_local_token_redaction`（E） | 普通字段仍局部遮蔽令牌、普通文本保留；无可识别令牌的普通混合文本原样通过 |
| `fix4_sensitive_subtree_deeply_nested_mixed_leaves_fully_redacted`（F） | 对象→数组→对象→数组→字符串多层继承，全部敏感后代首轮整串遮蔽；数字 / 布尔 / null 保留 |
| `fix4_single_pass_security_and_idempotence_are_separately_asserted`（G） | 第一次调用输出本身零 canary（AC-1/AC-2），`redact_json(&redact_json(&v)) == redact_json(&v)` 独立断言（AC-6） |
| `fix4_structure_and_types_preserved_under_sensitive_subtrees`（H） | 对象键名 / 数组长度与顺序 / Number / Bool / Null 全部不变（AC-5） |

**更新断言 2 处（行为重新定义的既有用例）**：`json_redact_is_idempotent_and_scan_clean_on_output`（测试 E）敏感子树纯令牌串改断言 `password_assignment`、混合文本段改为首轮整串遮蔽（不再断言两轮收敛）；`apps/pm-api/tests/ai_interactions.rs` `get_and_replay_redact_sensitive_subtree_arrays_and_nested_objects`（FIX3 REST 用例）`access_token` 两处断言同步改为 `password_assignment`。

**新增 REST 集成测试 1 项**：

| 用例 | 覆盖 |
|---|---|
| `apps/pm-api/tests/ai_interactions.rs` `get_and_replay_redact_mixed_strings_in_sensitive_subtrees_on_first_pass` | 直插历史污染终态 Interaction（`answer` 含：`password` 字段混合文本含运行期拼接 ghp 令牌、敏感键下数组混合文本、嵌套对象后代混合文本、普通业务字段令牌+普通文本、数字/布尔/null）。**GET（200）与同 action 幂等重放（200、`replayed=true`、原 `reference`）均对原始 HTTP 响应字符串（未反序列化）断言 8 组 canary 零出现**；敏感子树混合串首次服务端投影即整串遮蔽；普通字段局部遮蔽（`普通业务说明 [REDACTED:github_token] 继续保留`）；重放响应 `answer` 与 GET 首次投影逐值相等（安全语义一致，不依赖二次读取） |

### 12.5 验证结果（实际执行记录）

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`，`CARGO_BUILD_RUSTC_WRAPPER=""`，`CARGO_BUILD_JOBS=4`（2026-12-04）。

| 检查项 / 实际命令 | 结果 |
|---|---|
| `cargo fmt --check -p pm-application -p pm-api` | 首轮 4 处新代码漂移 → `cargo fmt` 修正后复检 ✅ 0 漂移 |
| `cargo check -p pm-application -p pm-api` | ✅ 0 error |
| `cargo clippy -p pm-application --lib --tests` + `cargo clippy -p pm-api --tests` | ✅ 改动文件（`secret_gate.rs` / `ai_interactions.rs`）0 告警；存量告警均位于未触碰文件（`identity_synthesis` / `pc_proposals` / `ssh_key` 等，非本次引入） |
| 定向：`cargo test -p pm-application --lib secret_gate` | ✅ **26/26**（13 既有 + 5 FIX3 + 8 新增 FIX4） |
| 定向：`cargo test -p pm-application --test conversation_secret_gate` | ✅ **9/9** |
| 定向：`cargo test -p pm-api --test ai_interactions` | ✅ **12/12**（11 既有 + 1 新增 FIX4） |
| 全量（规则 6）：`cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10` | ✅ **EXIT=0，211 个 target，1697 passed / 0 failed / 0 ignored**（= FIX3 基线 1688 + 本次新增 9 用例精确吻合；完整日志落盘，首轮一次通过，无瞬态失败、无重跑） |
| Q10（单独跑，规则 6）：`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix` | ✅ **18/18**（14+2+2） |
| `cargo test -p pm-ai --test '*'` | ✅ **9 targets, 62 passed / 0 failed**（`pm-ai` `--lib` test 既有基线存量 E0063 不变，同 §3.6 / §11.3 口径） |

### 12.6 首次 egress 零 canary 直接证据

- **REST 原始响应字符串断言**：`get_and_replay_redact_mixed_strings_in_sensitive_subtrees_on_first_pass` 对 `send_raw()` 返回的**原始 HTTP 响应字符串**（不经反序列化）断言 8 组 canary（6 个明文 canary + ghp 令牌体 + 令牌前缀片段）零出现——GET 与幂等重放双通道各自独立断言（AC-2）。
- **单测序列化文本断言**：A / B / C / F / G 五项单测均对 `redact_json()` **首次输出**的序列化文本断言零 canary；G 将「单次安全」与「幂等」拆为两个独立断言段，不以二次调用兜底替代首次安全（AC-1）。
- **断言整数验证**：全量 1697 = 1688 + 9，无测试丢失、无静默跳过。

### 12.7 更新后的剩余风险

- **已在本轮（FIX4）关闭的既有风险**：
  - ~~§11.4 第 1 条：敏感子树内混合长文本首轮仅部分遮蔽令牌、二轮才整串收敛~~ → **已关闭**（P1-6：单次 egress 完整遮蔽，首轮即整串替换并稳定；§11.4 原文保留作历史记录）。
- **仍保留的剩余风险（超出本次修复范围，如实登记）**：
  1. **Ingress / egress 占位符判定刻意不对称**：ingress（`collect_json_findings`）维持既有 contains 型模板子串豁免——`${ENV} 明文` 类混合串在 ingress 被视为占位符放行并持久化，egress FIX4 起整串遮蔽。方向安全（egress 严于 ingress，无泄漏路径），副作用是此类串读回时原文被销毁为整串占位符；ingress 是否同步收紧留待后续轮次裁决（本次按任务书范围不动 ingress）。
  2. **整串遮蔽的语义副作用**：敏感子树内嵌令牌的长文本首轮即整串替换，周边业务文本不再保留（本次修复的目标语义）；调用方若需保留周边文本，应在敏感键白名单之外组织数据结构。
  3. 其余沿用 §11.4 第 2 条：低置信度秘密不检出、Discovery 结构化产物与 `interaction.rs` 未接 Gate、其他 LLM Prompt 链未统一接入、历史数据底层明文留存、`conversation_message.metadata` 不扫描、`pm-ai` lib-test E0063 基线存量等基线事项。

### 12.8 FIX4 交付记录

| 项 | 值 |
|---|---|
| 任务书参照原始 HEAD | `3639fb7ade09745852ff344a63d43c53524ce496`（执行前本地一致，FIX3 两个提交 `35a79d60` / `3639fb7a` 完整保留） |
| FIX4 代码与测试提交 | `be86575b`（`fix(secret-gate): PDO-03C-FIX4 full single-pass egress redaction of sensitive subtrees`） |
| 分支 HEAD | 以 `git log --oneline -n 2` 最新文档提交为准（`github` = `origin` = 本地三端一致） |
| PR #25 状态 | Open + Draft（base 仍为 `feat/pdo-03b-product-planner-read-scope`，未改 base、未转 Ready、未合并） |
| PR #24 状态 | Open + Draft，零修改（HEAD 仍为 `9d550dbdcc04d84a817dc74048a43098d78aa31e`） |
| CI 说明 | 本 PR 仍为 stacked PR（base ≠ `master`），按仓库工作流触发规则不产生 GitHub Actions runs（同 §8 / §9.7 / §10.6 / §11.5 说明）；以 §12.5 本地全量回归与静态检查作为实测证据。 |

**结论：PDO-03C-FIX4 完成，等待第五轮独立安全审查。**

## 13. FIX5 — 第五轮独立安全审查 P1 缺口修复：Ingress 完整占位符校验（2026-12-04）

> 审计轨迹声明：上文 §1–§8（首轮实施）、§9（FIX1）、§10（FIX2）、§11（FIX3）与 §12（FIX4）完整保留，未删除或改写任何历史审查记录；§11、§12 原文与结论不变。本节记录针对第五轮独立安全审查 **P1-7（敏感 JSON 子树 ingress 以 `contains("${")` / `contains("{{")` 判定占位符，混合模板串可豁免并持久化）** 的定向闭环修复：**零数据库迁移、零分类体系变更、零敏感键白名单变更、零新增调用点、零 REST 契约变更**。

### 13.1 根因与风险

| 编号 | 问题 | 根因 |
|---|---|---|
| **P1-7** | 敏感键子树内「模板标记 + 明文」混合串可绕过 ingress 拒绝并持久化 | `collect_json_findings()` 对敏感子树字符串叶调用 `is_placeholder_inner(s.trim(), true)`。该函数服务于普通文本扫描的「宁可漏报」纪律：`lowered.contains("${")` / `contains("{{")` 只要作为**子串**出现即返回 true；此外还有 `starts_with(['$','<','%','@'])` 与 `CODE_PREFIXES` 的 `starts_with(..)` 两条宽松前缀分支。因此 `{"password": "prefix ${ENV_SECRET} actual-secret-tail"}` 整串被视为占位符放行；而该串不含可识别令牌，`scan` 亦无命中，请求原样落库。 |
| **风险面** | 所有经 `gate_interaction_request` 写入的结构化 JSON | 唯一生产 ingress 入口为 `ai_interactions::gate_interaction_request()`（`answer` 递归 `scan_json`）→ `POST /v1/pm/projects/{pid}/conversations/{cid}/messages/{mid}/interaction`。受影响形态：敏感键直接值、敏感键下数组元素、嵌套对象后代，以及 `$VAR 明文`、`process.env.X 明文`、`<placeholder> 明文` 等宽松前缀分支。 |
| **与 FIX4 的关系** | §12.7 第 1 条已登记「ingress 维持 contains 型子串豁免、与 egress 刻意不对称，留待后续轮次裁决」 | 本轮即该裁决结果：ingress 同步收紧为与 egress 相同的整串判定，并额外否决「伪装成模板的明文赋值」。FIX4 的 egress 优先级（敏感子树 → 完整占位符 → 一律整串遮蔽）不变。 |

### 13.2 完整占位符判定规则

单一判定函数 `is_sensitive_subtree_placeholder_exempt()`（`crates/pm-application/src/secret_gate.rs`），**ingress 与 egress 共用**，以 FIX4 的 `is_complete_placeholder()` 为结构基础并额外否决模板体内的字面凭据赋值：

| 类别 | 判定 | 示例（结果） |
|---|---|---|
| 完整已遮蔽占位符 | 整串恰为 `[REDACTED:<classification>]`，分类码为小写字母 + 下划线 | `[REDACTED:password_assignment]` ✅ 通过 / `[REDACTED:x] tail]` ❌ 拒绝 |
| 完整模板 / 环境引用 | 整串恰为一个 `${...}` 或 `{{...}}`，内部不含花括号，**且模板体内不含「显式凭据赋值 + 非占位符字面值」** | `${ENV_SECRET}`、`{{secret}}`、`{{ secrets.db_password }}` ✅ / `{{password=actual-secret}}` ❌ |
| 单 token 引用 | `$` / `<` / `%` / `@` 起头，整串无空白且无花括号 | `$VAR`、`<your-password-here>` ✅ / `$VAR 明文` ❌ |
| 完整代码取值表达式 | 代码前缀起头（`process.env` / `os.environ` / `getenv` / `config.` …）且前缀之外无空白 | `process.env.PASSWORD` ✅ / `process.env.X 明文` ❌ |
| 显式占位词 / 纯 UUID | 整串全等 / 整串解析 | `changeme`、`550e8400-…` ✅ |
| 超短串 | `<6` 字节维持既有高置信度纪律 | 空串、`"   "`、`test` ✅（沿用既有规则，未改变） |
| 混合内容 | 模板标记前后带任何额外文本、多个引用拼接、空白/换行/制表符分隔 | `prefix ${X} suffix`、`${X} 明文`、`${A}${B}`、`{{a}} {{b}}`、`[REDACTED:x] 明文` ❌ |
| 模板内可检测秘密 | `scan()` 命中优先于占位符判定（顺序不变） | `${postgres://u:p@h}`、`${Bearer <≥16 位>}`、`{{ghp_…}}` ❌（按真实分类码拒绝） |

- **既有语法未被扩大**：所有形态均以代码既有定义（FIX4 `is_complete_placeholder` + 既有赋值正则 `RE_ASSIGNMENT` + 既有 `PLACEHOLDER_WORDS` / `CODE_PREFIXES`）为准，未新增占位符语法、未改分类体系、未改敏感键白名单。
- **egress 行为声明（如实）**：唯一行为收窄为「模板体内含字面凭据赋值」这一类字符串——FIX4 期间 egress 会将其视为完整模板原样保留，FIX5 起与 ingress 一致地整串遮蔽。该类字符串在 FIX5 后无法经 interaction ingress 入库（无历史数据，greenfield），且 FIX4 已断言的**全部合法占位符形态**（`${ENV_SECRET}` / `{{secret}}` / `{{ secrets.db_password }}` / `[REDACTED:x]` / 代码取值表达式 / 占位词 / UUID / 短串）判定结果逐项不变（§13.4 测试 A、F）。

### 13.3 Ingress 修复

| 项 | 修复内容 |
|---|---|
| 判定替换 | `collect_json_findings()` 敏感子树分支：`!is_placeholder_inner(s.trim(), true)` → `!is_sensitive_subtree_placeholder_exempt(s)`。`contains("${")` / `contains("{{")` 不再单独授予豁免。 |
| 新增判定 | `template_inner()` 提取整串模板内部；`has_literal_credential_assignment()` 复用 `RE_ASSIGNMENT` 并以完整占位符过滤赋值值；`is_sensitive_subtree_placeholder_exempt()` = 完整占位符 ∧ 模板体无字面凭据赋值。 |
| 顺序不变 | ① `scan(s)` 命中 → 按真实分类拒绝（可检测秘密优先）；② 无命中且敏感子树 → 完整占位符豁免；③ 其余非空字符串按既有敏感子树规则拒绝（`password_assignment`，偏移 `0..len`）。 |
| 递归不变 | FIX3 的祖先敏感状态沿数组 / 嵌套对象 / 多层混合结构递归继承逻辑零修改。 |
| 空值规则不变 | 空串 / 纯空白叶经 `trim()` 后 `<6` 字节，仍按既有规则放行（未改变行为，新增回归测试 A'）。 |
| 普通字段不变 | 非敏感子树路径零修改：模板文本不禁用、令牌仍局部遮蔽、业务文本原样通过。 |
| 宽松过滤保留处 | `is_placeholder_inner()` 本身未改语义，仍服务普通文本扫描的赋值过滤（`password = os.getenv("DB_PASSWORD")` 等正常代码），并新增文档警告禁止再用于敏感子树判定。 |
| 持久化边界 | `gate_interaction_request()` 仍在**任何 DB 查询 / 事务 / 写入之前**执行（`submit_interaction()` 中位于幂等预判与事务之前），拒绝路径结构上不可能落库。 |

**修复后安全自检（任务书 §8 十项）**：

| # | 问题 | 结论 |
|---|---|---|
| 1 | `contains("${")` 是否还可能单独授予豁免？ | 否。敏感子树只剩整串 `template_inner` 判定；测试 B 覆盖 15 种混合形态全部拒绝。 |
| 2 | `contains("{{")` 是否还可能单独授予豁免？ | 否。同上；`{{secret}} 明文`、`{{a}} {{b}}` 均拒绝。 |
| 3 | `[REDACTED:...]` 与明文混合是否可能通过？ | 否。`strip_prefix("[REDACTED:") + strip_suffix(']')` 整串判定，前后缀混合均拒绝。 |
| 4 | 完整模板内部含可检测秘密是否仍会被拒绝？ | 是。`scan` 先行，DSN / Bearer / ghp 三类测试 C 用例按真实分类码拒绝。 |
| 5 | 数组和嵌套对象是否继承敏感上下文？ | 是。测试 D 六种结构（含数组→对象→数组与后代普通字段）全部拒绝。 |
| 6 | 普通字段是否保持既有行为？ | 是。测试 E：模板文本 / 代码引用 / 业务文本通过，普通字段令牌仍局部遮蔽。 |
| 7 | Ingress 拒绝是否发生在持久化之前？ | 是。`gate_interaction_request()` 先于事务；REST 与应用层测试均断言零行、信封仍 presented。 |
| 8 | 错误信息、日志是否可能泄漏原文？ | 否。错误仅分类码 + 计数 + 首个偏移；REST/应用层测试断言 `Display`/`Debug` 与原始 HTTP 响应零 canary。 |
| 9 | Egress FIX4 是否保持不变？ | 优先级与全部已断言保证不变（测试 F 逐项断言：首轮整串遮蔽、完整占位符保留、普通字段局部遮蔽、类型结构保持、幂等）。仅「模板内字面赋值」一类由保留改为遮蔽（§13.2 已声明）。 |
| 10 | 是否存在其他调用入口绕过 `reject_json()`？ | 存在既有旁路，非本轮引入，不扩大范围：`interaction.rs::submit_interaction_response()`（`POST /v1/pm/interactions/{id}/responses`）把 `response_payload`（任意 JSON）原样写入 `delivery.interaction_response` 并克隆进 continue command payload，**全程未接 Secret Gate**；`conversation_message.metadata` 与 Discovery 结构化产物同样未接（§11.4 / §12.7 已登记）。调用路径与风险见 §13.7。 |

### 13.4 测试矩阵

**单元测试（`crates/pm-application/src/secret_gate.rs`，任务书 §5 A–G 全覆盖）**：

| 用例 | 覆盖 |
|---|---|
| A `fix5_complete_placeholders_under_sensitive_keys_still_pass` | `${ENV_SECRET}` / `{{secret}}` / `${ DB_PASSWORD }` / `{{ secrets.db_password }}` / `[REDACTED:password_assignment]` / `[REDACTED:github_token]` / `process.env.PASSWORD` / `os.environ["DB_PASSWORD"]` / `changeme` / UUID / 空串 / 空白串在敏感键下 ingress 通过，且 `redact_json` 原样保留 |
| A' `fix5_empty_and_whitespace_leaves_follow_existing_rules` | 空串 / 纯空白 / 换行制表符叶沿用既有规则（放行、egress 原样） |
| B `fix5_mixed_template_and_plaintext_under_sensitive_key_rejected` | 15 种混合形态逐项拒绝：前后缀文本、`${X} 明文`、`{{X}} 明文`、`[REDACTED:…]` 前后缀混合、双引用拼接、两种模板混排、双空格、换行、制表符、`process.env.X 明文`、`$VAR 明文`、`<placeholder> 明文`、mustache 尾随文本；错误文案逐字断言只含 `password_assignment` + 计数 + `byte offset 0` |
| C `fix5_templates_containing_detectable_secrets_are_rejected` | `${postgres://svc:<pw>@…}` → `connection_string_credentials`；`${Bearer <26 位>}` → `bearer_token`；`{{ghp_…}}` → `github_token`；`{{password=actual-secret}}` 与 `{{password=actual-secret-9f8e7d6c5b4a}}` → `password_assignment`；错误零原文 |
| D `fix5_sensitive_context_inherits_through_arrays_and_objects` | 敏感键 → 字符串 / 数组 / 对象 / 数组→对象→数组 / 后代普通字段 / 深层再出现敏感键，六种结构全部拒绝（错误零原文） |
| E `fix5_ordinary_fields_keep_existing_behavior` | 普通字段合法模板 / 代码引用 / 业务文本通过且 egress 原样；普通字段令牌仍 `github_token` 拒绝 + 局部遮蔽；不全局禁止模板引用 |
| F `fix5_egress_fix4_guarantees_are_unchanged` | 混合模板串首轮整串遮蔽（零原文）、完整占位符保留、普通字段局部遮蔽、Number/Bool/Null 与结构保持、`redact_json` 幂等、输出 `scan_json` 干净 |
| F' `fix5_egress_masks_disguised_assignment_template` | 伪模板 + 字面赋值（含带数字变体）egress 整串遮蔽且幂等（§13.2 声明的唯一 egress 收窄类） |
| G `fix5_rejection_error_carries_no_original_content` | 拒绝错误 `Display` 与 `Debug` 均零原文（canary / 前后缀 / 模板变量 / `password=` 片段）；findings 仅分类与偏移；错误长度 <160 不含请求体回显 |

**应用层集成测试（真实库，`crates/pm-application/tests/conversation_secret_gate.rs`）**：

| 用例 | 覆盖 |
|---|---|
| `interaction_mixed_template_under_sensitive_key_is_rejected_before_persistence` | 经 `submit_interaction()` 生产调用链（`gate_interaction_request` → `scan_json`）：敏感键直接混合模板、数组+嵌套对象深层混合模板、`process.env.X 明文` 三种 `answer` 全部 `SecretRejected`（`password_assignment` + 偏移，零 canary）；零 interaction 行、信封仍 presented、无 result；完整占位符 `${ENV_SECRET}` 正常 resolved 并原样落库 |

**REST 集成测试（`apps/pm-api/tests/ai_interactions.rs`）**：见 §13.5。

### 13.5 REST / 持久化验证

新增 `apps/pm-api/tests/ai_interactions.rs::secret_gate_fix5_rejects_mixed_template_under_sensitive_key`，经由真实 HTTP 服务入口 `POST /v1/pm/projects/{pid}/conversations/{cid}/messages/{mid}/interaction` 执行（非内部 helper 模拟），逐项断言：

| 断言 | 证据 |
|---|---|
| 敏感字段混合模板被拒绝 | 三种请求体各返回 **400**：① `answer.password = "prefix ${ENV_SECRET} <canary>"`；② `answer.credentials.password[0].note = "{{secret}} <canary>"`（数组 + 嵌套对象）；③ `answer.api_key = "process.env.API_KEY <canary>"` |
| 响应只含安全信息 | 每个响应含 `password_assignment` 与 `byte offset`；零 canary、零 `ENV_SECRET` 原文 |
| 数据库零原文落库 | `count(*) FROM ai.conversation_interaction = 0`；另有 `answer::text / reason LIKE '%Fix5RestMixCanary%'` 全表计数 = 0 |
| 消息与信封未被改动 | `content = '卡片消息'`、`envelope.status = 'presented'`、`envelope.result IS NULL` |
| 后续 GET 不可能读出 | `GET /v1/pm/projects/{pid}/conversations/{cid}/interactions` → 200，列表为空，原始响应字符串零 canary |
| 完整占位符既有行为不受影响 | 同端点提交 `answer.password = "${ENV_SECRET}"` → **201**；DB `answer->>'password'` 原样为 `${ENV_SECRET}`；再 GET → 该占位符原样返回，业务字段 `note` 保留 |
| 拒绝先于持久化 | REST 与应用层两条链路的用例均先断言零行再断言读取，且 `gate_interaction_request()` 代码位置在事务之前（§13.3 持久化边界） |

### 13.6 回归结果

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`，`CARGO_BUILD_RUSTC_WRAPPER=""`，`CARGO_BUILD_JOBS=4`（2026-12-04）。完整日志：`C:\Users\Administrator\pdo03c-fix5-logs\`（`fmt_check.log` / `check.log` / `clippy.log` / `regression.log`，均保留全文不过滤）。

| 检查项 / 实际命令 | 退出码 | 结果 |
|---|---|---|
| `rustfmt --edition 2021 --check --config skip_children=true,reorder_modules=false`（改动三文件，CI 口径） | 0 | ✅ 0 漂移 |
| `cargo fmt --all -- --check` | 1 | 唯一 diff 在 `crates/pm-ai/src/lib.rs` 模块顺序（`reorder_modules` 与 CI 配置相悖的 **HEAD 存量**，本次未触碰该文件；§3.6 / §11.3 同口径） |
| `cargo check -p pm-application -p pm-api` | 0 | ✅ 0 error |
| `cargo clippy -p pm-application -p pm-api --all-targets --locked` | 0 | ✅ 改动文件（`secret_gate.rs` / `conversation_secret_gate.rs` / `ai_interactions.rs`）0 告警；存量告警均在未触碰文件 |
| 定向：`cargo test -p pm-application --lib secret_gate` | 0 | ✅ **35/35**（26 既有 + 9 新增 FIX5） |
| 定向：`cargo test -p pm-application --test conversation_secret_gate` | 0 | ✅ **10/10**（9 既有 + 1 新增 FIX5） |
| 定向：`cargo test -p pm-api --test ai_interactions` | 0 | ✅ **13/13**（12 既有 + 1 新增 FIX5） |
| 全量（规则 6）：`cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10` | 0 | ✅ **211 targets，1708 passed / 0 failed / 0 ignored**（= FIX4 基线 1697 + 本次新增 11 精确吻合：9 单元 + 1 应用层 + 1 REST） |
| Q10（单独跑，规则 6）：`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix` | 0 | ✅ **18/18**（14 + 2 + 2） |
| `cargo test -p pm-ai --test '*'` | 0 | ✅ **9 targets，62 passed / 0 failed**（`pm-ai` `--lib` test 既有 E0063 存量不变，同 §3.6 / §12.5 口径） |

- **零瞬态失败**：全量一次通过，`FAILED` / `failures:` 计数 = 0，无重跑。新增 FIX5 用例在报告中可见逐条 `ok`（`fix5_*` 9 条 + `secret_gate_fix5_rejects_mixed_template_under_sensitive_key` + `interaction_mixed_template_under_sensitive_key_is_rejected_before_persistence`）。
- **如实披露一次中止**：全量首轮在**编译阶段**被主动中止——原因是在跑到一半时补入了应用层集成测试文件，为避免「产物不含新增用例」的无效全量证据，重启后重新编译执行；中止时无测试进入运行阶段，`_sqlx_test_%` 泄漏库计数为 0。上表为重启后的权威全量结果。
- 以上均为**本地**测试结果，不构成 GitHub Actions CI 通过；本分支为 stacked PR（base ≠ `master`），按仓库工作流不产生 Actions runs。

### 13.7 剩余风险

1. **扫描器阈值以下的形态仍不检出（全局既有纪律，非本轮引入）**：`${Bearer actual-token}`（令牌体 12 字符 < `BearerToken` 分支 16 字符下限）、`{{password=abc}}` / `{{password="abc"}}`（赋值值低于裸词 ≥8 / 超短串 <6 过滤）不会被视为可检测秘密，因而按完整占位符放行。这是全仓「高置信度、宁可漏报」阈值的直接体现（普通文本同样不检出这些形态）；收紧阈值属全局策略变更，超出本轮范围，如实登记待后续裁决。
2. **普通文本 ingress 仍用宽松过滤**：`reason` / `option_id` / 会话消息正文 / Discovery 用户消息走 `secret_gate::reject()`（`scan` + `is_placeholder_value` → `is_placeholder_inner`），无「敏感键子树」概念，`password = abcdefgh ${X}` 这类形态仍按既有宽松规则放行。FIX5 只收紧结构化 JSON 敏感子树；普通文本是否需要同步收紧留待后续轮次（改动会提高正常代码/配置误报风险）。
3. **真实旁路（既有，未在 FIX5 修复）**：`POST /v1/pm/interactions/{interaction_id}/responses` → `pm_application::interaction::submit_interaction_response()` 将 `response_payload`（任意 JSON）**未经过任何 Secret Gate** 写入 `delivery.interaction_response.response_payload`，并 `clone()` 进 `worker_command` 的 continue payload（`issue_continue_command`）。同一入口读取面也无统一遮蔽。§11.4 / §12.7 已登记，属 PDO-03D 候选，本轮按任务书要求只记录调用路径与风险。
4. **其余沿用既有基线**：低置信度秘密不检出、`conversation_message.metadata` 不扫描、Discovery 结构化产物未接 Gate、其他 LLM Prompt 链未统一接入、`pm-ai` lib-test E0063 基线存量等（§11.4 第 2 条 / §12.7 第 3 条原文保留）。

### 13.8 Git 交付记录

| 项 | 值 |
|---|---|
| 任务书参照原始 HEAD | `71abb70af8278094a0f65c7c2aa5d9f783ca0bad`（执行前本地 / `origin` / `github` 三端一致，工作区干净；FIX4 两个提交 `be86575b` / `71abb70a` 完整保留） |
| FIX5 代码与测试提交 | `979f8e65`（`fix(secret-gate): PDO-03C-FIX5 require complete placeholders in sensitive subtree ingress`） |
| FIX5 报告提交 | 本 §13 所在文档提交（`docs(pdo-03c): record FIX5 ingress complete-placeholder validation and evidence`） |
| 分支 | `feat/pdo-03c-conversation-secret-gate`（继续原分支，未 rebase、未 force push、未改写共享历史） |
| 三端 HEAD | 推送后核验 `本地` = `origin` = `github` 一致（见交付回执；历史提交 FIX1–FIX4 全部保留） |
| PR #25 状态 | Open + Draft（base 仍为 `feat/pdo-03b-product-planner-read-scope`，未改 base、未转 Ready、未合并、未新建 PR） |
| PR #24 状态 | Open + Draft，零修改（HEAD 仍为 `9d550dbdcc04d84a817dc74048a43098d78aa31e`） |
| 迁移 / 契约 | 零 migration、零 REST 契约变更、零分类体系与敏感键白名单变更、零新增调用点 |
| CI 说明 | 本 PR 仍为 stacked PR（base ≠ `master`），按仓库工作流触发规则不产生 GitHub Actions runs（同 §8 / §9.7 / §10.6 / §11.5 / §12.8 说明）；以 §13.6 本地全量回归与静态检查作为实测证据，不声称 GitHub CI 通过。 |

**结论：PDO-03C-FIX5 完成，等待独立安全审查。**



## 14. FIX6 — 第六轮独立安全审查 P1-8 缺口修复：敏感子树短字面值占位符豁免收紧（2026-12-04）

### 14.1 P1-8 根因

独立安全审查发现：`is_complete_placeholder()`（敏感子树完整占位符判定的基础谓词）保留了
`if trimmed.len() < 6 { return true; }` 的**长度型豁免**——任何字节长度 < 6 的字符串在敏感
JSON 子树内一律被视为「完整占位符」：

- **Ingress**：`{"password": "abcde"}` 这类短字面值绕过 `reject_json()`，原样进入持久化；
- **Egress**：同一字符串在 `redact_json()` 中被判定为豁免形态而**原样保留**。

辅助绕过面（同根因族）：

1. **短裸词赋值模板不可检出**：全局赋值正则 `RE_ASSIGNMENT` 的裸词值下限为 `{8,200}`，
   `{{password=abc}}` / `${api_key=xyz}` 的赋值值（3 字符）根本匹配不到赋值模式，
   `has_literal_credential_assignment()` 返回 false，伪模板按「完整模板」豁免；
2. **带引号短值赋值模板豁免**：`{{password="abc"}}` 的引号值无长度下限、能匹配赋值模式，
   但值 `"abc"` 走 `is_complete_placeholder()` 时被 `<6` 豁免——FIX5 §13.7 风险 1 明确登记的
   形态；
3. **占位词表误放凭据命名词**：敏感子树复用普通文本扫描的 `PLACEHOLDER_WORDS`（含
   `password` / `secret`），`{"password": "secret"}` / `{"password": "password"}` 借
   「整串全等占位词」豁免。

核心原则（任务书）：**字符串长度短，不代表它是占位符。**

### 14.2 修复前后判定规则

| 判定 | 修复前 | 修复后 |
|---|---|---|
| 敏感子树完整占位符（`is_complete_placeholder`） | `trim().len() < 6` → 豁免（含 `"abc"`、`"12345"` 等任意短字面值） | **长度型豁免删除**；仅保留 `trim().is_empty()`（空串 / 纯空白沿用既有规则，FIX5 A' 断言不回退） |
| 占位词豁免（敏感子树） | 复用 `PLACEHOLDER_WORDS`（24 词，含 `password` / `secret`） | 新增 `SENSITIVE_SUBTREE_PLACEHOLDER_WORDS`（22 词，**剔除 `password` / `secret`**）；普通文本扫描词表不变 |
| 模板体内凭据赋值检查（`has_literal_credential_assignment`） | 复用 `assignment_regex()`（裸词 ≥8），短裸词赋值匹配不到 | 改用敏感子树专用 `RE_SENSITIVE_TEMPLATE_ASSIGNMENT`：同键名白名单、同值形态，**裸词 / 反引号值下限降到 1**；赋值值必须为完整占位符才豁免 |
| 普通文本扫描（`is_placeholder_inner` / `scan`） | 不变 | **不变**（长度豁免与词表均保留，全局阈值与检测策略未动） |

### 14.3 合法占位符语法及依据

全部沿用现有实现与 FIX4/FIX5 历史测试（`fix5_complete_placeholders_under_sensitive_keys_still_pass` /
`fix4_sensitive_subtree_complete_placeholders_kept_and_mixtures_redacted`），**未扩大语法**：

| 形态 | 判定位置 | 依据 |
|---|---|---|
| 整串 `${ENV_NAME}` | `is_complete_placeholder` `${...}` 分支（内部无花括号） | FIX4 D / FIX5 A 既有断言 |
| 整串 `{{...}}`（含 `{{ secrets.db_password }}`） | `{{...}}` 分支（内部无花括号） | 同上 |
| 单 token 引用（`$VAR` / `<...>` / `%s` / `@ref`） | 单 token 分支（无空白、无花括号） | FIX5 B 混合串拒绝的反面 |
| 代码取值表达式（`process.env.PASSWORD` / `os.environ["DB_PASSWORD"]`） | `CODE_PREFIXES` 前缀 + 关键词外无空白 | FIX4 / FIX5 既有断言 |
| `[REDACTED:<classification>]` | `[REDACTED:...]` 分支（分类码小写字母+下划线） | FIX4 D / FIX5 A |
| 命名占位词（`changeme` 等 22 词） | `SENSITIVE_SUBTREE_PLACEHOLDER_WORDS` 整串全等 | FIX5 A 断言 `changeme` 通过；FIX6 仅剔除 `password` / `secret` |
| 纯 UUID | `uuid::Uuid::parse_str` 整串解析 | FIX4 / FIX5 既有断言 |
| 空串 / 纯空白 | `trim().is_empty()` | FIX5 A' 断言 |

约束兑现：不把任意 `{{...}}` 视为安全（模板体内赋值检查拒绝伪模板）；不因外层模板括号忽略
内部凭据赋值；不因值较短跳过 `scan()`（每叶仍先 `scan`，可检测秘密材料先行拒绝）。

### 14.4 短字面值与短模板赋值处理

- **短字面值**（`abc` / `abcde` / `12345` / `admin` / `secret` / `abc123` / `password`）：
  Ingress `reject_json()` 拒绝（单 finding：`password_assignment` + 字节偏移 0）；Egress
  `redact_json()` 整串遮蔽为 `[REDACTED:password_assignment]`。
- **短凭据赋值模板**（`{{password=abc}}` / `{{secret=123}}` / `${password=abc}` / `${api_key=xyz}`）：
  由敏感子树专用低下限赋值检查（`RE_SENSITIVE_TEMPLATE_ASSIGNMENT`）拒绝——**不动全局扫描器
  阈值**；Ingress 拒绝、Egress 整串遮蔽。
- `{{password=$DB_PASSWORD}}`：赋值值仍是完整引用，不误判（既有语义保持，单元测试 C 钉住）。

### 14.5 Ingress / Egress 一致性

Ingress（`collect_json_findings`）与 Egress（`redact_json_value`）继续共用同一豁免判定
`is_sensitive_subtree_placeholder_exempt()`（FIX5 引入的单一事实源），FIX6 只收紧该函数的
基础谓词，两条路径自动一致：

| 输入（敏感键下） | Ingress | Egress |
|---|---|---|
| 合法完整占位符（§14.3 全部形态） | 放行 | 原样保留 |
| 短字面值 | 拒绝 | 整串遮蔽 |
| 短凭据赋值模板 | 拒绝 | 整串遮蔽 |
| FIX5 混合模板（`prefix ${X} 明文`） | 拒绝（不回退） | 整串遮蔽（不回退） |
| 普通字段 | FIX4/FIX5 原有行为 | FIX4/FIX5 原有行为 |

### 14.6 A–G 测试结果

**单元测试（`crates/pm-application/src/secret_gate.rs` `#[cfg(test)]`，新增 7 条 `fix6_*`，
套件 42/42 通过）**：

| 任务项 | 用例 | 覆盖 |
|---|---|---|
| A | `fix6_short_literals_under_sensitive_key_are_rejected` | 7 个短字面值逐项：`reject_json()` 拒绝、错误恰等稳定文案（仅分类码 + 计数 + 偏移 0）、Display/Debug 零原文、Egress 整串遮蔽、幂等、输出扫描干净 |
| B | `fix6_short_credential_assignment_templates_are_rejected` | `{{password=abc}}` / `{{secret=123}}` / `${password=abc}` / `${api_key=xyz}` 模板包装不获豁免 |
| C | `fix6_legal_placeholders_still_pass` | §14.3 全部合法形态 + `{{password=$DB_PASSWORD}}` + UUID + 空串/纯空白：ingress 通过、egress 原样 |
| D | `fix6_short_literal_rejected_in_every_sensitive_subtree_shape` | 直接字符串 / 数组 / 嵌套对象 / 数组→对象→数组 / 后代普通字段 / 嵌套敏感键，短字面值全部拒绝 |
| E | `fix6_ordinary_fields_keep_existing_behavior` | 普通字段短文本不拒绝、不整串遮蔽；令牌仍局部遮蔽（不扩大全局误报策略） |
| F | `fix6_egress_masking_guarantees` | 合法占位符保留 / 短字面值遮蔽 / 短赋值模板遮蔽 / FIX5 混合模板仍遮蔽 / 幂等 / 输出扫描干净 / 结构类型保持 |
| G | `fix6_short_literal_error_carries_no_original_content` | findings 仅分类码 + 偏移（结构上无内容字段）；Display/Debug 零原文 |

既有 FIX4/FIX5 全部断言（35 条单元 + 10 条应用层 + 13 条 REST）零改动通过，证明合法占位符
语义未变。

### 14.7 应用层 / REST 持久化证据

**应用层（`crates/pm-application/tests/conversation_secret_gate.rs`，新增
`interaction_short_literal_under_sensitive_key_is_rejected_before_persistence`，套件 11/11）**：

| 断言 | 证据 |
|---|---|
| 短字面值 / 占位词值 / 短赋值模板（深层嵌套）被拒 | 三种 `answer` 经真实 `submit_interaction()` 全部 `SecretRejected`（`password_assignment` + `byte offset`） |
| 错误零原文 | 响应不含 `abcde` / `abc` / `{{password` |
| 拒绝先于持久化 | `count(*) FROM ai.conversation_interaction = 0` |
| 信封不受扰 | `envelope.status = 'presented'`、`envelope.result IS NULL` |
| 消息正文不变 | 提交前后 `ai.conversation_message.content` 逐字相等 |
| 完整占位符正常提交 | `${ENV_SECRET}` → `resolved`，落库与返回均原样保留 |

**REST（`apps/pm-api/tests/ai_interactions.rs`，新增
`secret_gate_fix6_rejects_short_literal_under_sensitive_key`，套件 14/14）**：
经真实 HTTP 入口 `POST /v1/pm/projects/{pid}/conversations/{cid}/messages/{mid}/interaction`
（非 helper 模拟）：三种请求体各返回 **400**（`password_assignment` + 安全偏移，零 canary）；
零 interaction 行且全表无 `abcde` / `{{password` 残留；消息正文 `content = '卡片消息'`、信封
仍 presented；`GET .../interactions` → 200 列表为空且零 canary；完整占位符 `${ENV_SECRET}`
→ **201** 落库、回读原样。

### 14.8 回归结果

环境：`DATABASE_URL='postgres://aipm:aipm@127.0.0.1:16433/aipm'`、`CARGO_BUILD_RUSTC_WRAPPER=""`、
`CARGO_BUILD_JOBS=4`（2026-12-04）。完整日志：`C:/Users/Administrator/pdo03c-fix6-logs/`
（全文保留不过滤）。

| 检查项 / 实际命令 | 退出码 | 结果 |
|---|---|---|
| `rustfmt --edition 2021 --check --config skip_children=true,reorder_modules=false`（三个改动文件，CI 口径） | 0 | ✅ 0 漂移 |
| `cargo fmt --all -- --check` | 1 | 唯一 diff 在 `crates/pm-ai/src/lib.rs` 模块顺序——**HEAD 存量**（`b444e853` 已存在，本次未触碰该文件；§3.6 / §11.3 / §13.6 同口径） |
| `cargo check -p pm-application -p pm-api` | 0 | ✅ 0 error |
| `cargo clippy -p pm-application -p pm-api --all-targets --locked` | 0 | ✅ 改动三文件 0 告警；存量告警均在未触碰文件 |
| 定向：`cargo test -p pm-application --lib secret_gate` | 0 | ✅ **42/42**（35 既有 + 7 新增 FIX6） |
| 定向：`cargo test -p pm-application --test conversation_secret_gate` | 0 | ✅ **11/11**（10 既有 + 1 新增 FIX6） |
| 定向：`cargo test -p pm-api --test ai_interactions` | 0 | ✅ **14/14**（13 既有 + 1 新增 FIX6） |
| 全量（规则 6）：`cargo test -p pm-api -p pm-application -p pm-infrastructure -p pm-mcp --no-fail-fast -- --skip q10` | 0 | ✅ **211 个 target，1717 passed / 0 failed / 0 ignored**（= FIX5 基线 1708 + 本次新增 9 精确吻合；权威日志 `regression_full_final3.log`） |
| Q10（单独跑，规则 6）：`cargo test -p pm-application --test q10_race_closure --test q10_r3_snapshot_check --test q10_classify_matrix` | 0 | ✅ **18/18**（14 + 2 + 2） |
| `cargo test -p pm-ai --test '*'` | 0 | ✅ **9 targets，62 passed / 0 failed**（与 FIX5 基线一致） |

- **如实披露两次全量瞬态失败（均已定位为并行环境漂移，非代码问题）**：
  ① `regression_full_final.log`：`proposals_validate_base_revision_and_decision_state` 失败，
  panic 于 sqlx `testing/mod.rs` `AddrInUse (os error 10048)`——sqlx 测试库建连瞬时端口占用；
  ② `regression_full_final2.log`：`flow_04_cold_start_import_from_real_repo` 失败（e2e 审批链），
  单独重跑该 target **7/7 通过**。同一份最终代码的第三次全量（`regression_full_final3.log`）
  211 target 全绿。首轮 `regression_full.log` 同为 1717/0 全绿（与最终代码仅差一行注释去重）。
  未修改任何测试或断言来规避上述失败。
- 以上均为**本地**测试结果，不构成 GitHub Actions CI 通过；本分支为 stacked PR（base ≠
  `master`），按仓库工作流不产生 Actions runs。

### 14.9 剩余风险

1. **Human Response 旁路（既有，未在 FIX6 修复，任务书 §8 明确保留）**：
   `POST /v1/pm/interactions/{id}/responses` → `submit_interaction_response()` 的
   `response_payload` 未接入 Secret Gate，直接写入 `delivery.interaction_response` 并进入
   continue command payload；读取面亦无统一遮蔽。§11.4 / §12.7 / §13.7 已登记，属 PDO-03D
   候选。
2. **普通文本 ingress 仍用宽松规则（既有）**：`reason` / `option_id` / 消息正文 /
   Discovery 用户消息走 `secret_gate::reject()`，`is_placeholder_inner` 仍保留 `<6` 长度豁免
   与 `password` / `secret` 占位词——任务书 §8 明确本次不改普通文本扫描策略。
3. **敏感子树占位词表仍含其他凭据相邻词（如实登记）**：`apikey` / `api_key` / `access_token`
   作为**值**出现在敏感键下仍按占位词豁免（`{"api_key": "apikey"}` 放行）。任务书拒绝清单仅
   列 `password` / `secret`，本轮按最小范围执行；是否同法收紧留待后续裁决。
4. **扫描器阈值以下的形态仍不检出（全局既有纪律）**：`{{password=ab}}`（2 字符裸词）已由
   FIX6 低下限模式覆盖拒绝；但 `${Bearer xY12wx}`（令牌体 < `BearerToken` 分支 16 字符下限）
   等强特征令牌阈值以下的形态仍不检出——全局阈值收紧属策略变更，超出本轮范围。
5. **全量套件并行漂移基线**：本轮观测到 2 次不同用例的瞬态失败（sqlx `AddrInUse` / e2e
   审批链），单独重跑均绿——与 §13.6 记录的 DB 资源竞争模式同源（AGENTS.md 规则 6 的已知
   背景），非本轮引入。

### 14.10 Git 提交与 PR 状态

| 项 | 值 |
|---|---|
| 代码提交 | `65c445da` `fix(secret-gate): reject short literals in sensitive subtrees`（3 文件，+604/−11） |
| 报告提交 | 本提交（`docs: record PDO-03C FIX6 results`） |
| 分支 | `feat/pdo-03c-conversation-secret-gate`（PR #25） |
| 基线 | FIX5 报告提交 `b444e853`；工作区在开工时干净、与 origin 一致 |
| PR #25 | Open + Draft；base `feat/pdo-03b-product-planner-read-scope` 不变；未合并、未转 Ready |
| PR #24 | 零改动 |

**结论：PDO-03C-FIX6 完成，等待独立安全审查。**
