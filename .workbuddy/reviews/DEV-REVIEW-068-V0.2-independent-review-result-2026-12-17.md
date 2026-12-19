# DEV-REVIEW-068-V0.2 — Independent Adversarial Review Result

- Review ID: DEV-REVIEW-068-V0.2-IND (independent)
- Reviewer: WorkBuddy AI agent（独立评审，非候选作者；作者自查 DEV-REVIEW-068 不计入）
- Reviewed blob: `a064d0eaa460dd89ed170184a12e148d1e065648`（24,726 bytes / 302 行，经 GitHub Blob API 按 SHA 精确取回核对）
- Candidate: `docs/cognition/ROOMKIT-COGNITION-SERVICE-INTEGRATION-CONTRACT-CANDIDATE-V0.2.md`
- Branch: `design/dev-task-068-candidate-v0.2-remediation`
- Date: 2026-12-17
- Governance: 本评审仅为文档/设计评审，不授权源码、测试、schema/数据库选型、API/MCP、协议冻结、实现、部署或合并。CUT Protocol V1 保持 Proposed。

---

## 1. Review Verdict

**REVISE**（架构方向成立，修订范围局部；无需推翻重来，但 3 项 P1 必须先落入候选文档并复审后才可进入实现设计）

总评：V0.2 对 R068-01~08 的 remediation 方向正确——私有 per-CUT index、per-Project FIFO lane、write-ahead journal、CAS ref 更新、终态才接受，这些骨架经对抗推演后**在主路径上成立**（见 §3 Trace A/B：双 Project 并发互不污染、同 Project 串行无重叠）。但候选存在三类「断言了性质却未给出机制」的缺口：fencing（§6.1）、discard-revert（§8）、digest 校验强度（§7.2 "where available"）。这三处不是实现细节，是文档级设计缺口，按评审纪律不得推定为 PASS。

---

## 2. Findings（按严重度排序）

### IND-068-01 · P1 · 无侧效点 fencing 再校验，旧 Writer 迟到写入不被阻止

- **章节**：§6.1（Writer lifetime）、§14(5)（open decision）、对照 §5.1 步骤 4/6、§7.2 步骤 1、§8 步骤 5
- **违反的安全属性**：评审基线 B 组——旧 Writer 在 lease 过期/崩溃/暂停后仍可继续写入；「把进程内锁/lease 存在当成跨进程 fencing」正是评审纪律明令禁止的推定。
- **故障时序**（完整版见 §3 Trace C）：Writer W1 在 intent 持久化后、mutation 执行前被暂停（VM pause / GC / 网络分区）。lease TTL 过期 → 恢复者 R 接管 lane，重试该幂等操作并持久化 completion，随后完成 commit、accepted、释放 lane。W1 苏醒，凭内存中未失效的 Revision 直接执行 mutation，并尝试追加 completion（g1 身份）甚至进入 Git 临界区。设计文档中**没有任何一步强制校验「我的 generation 仍是当前 lease 持有者」**。后果：dead-generation 的 completion 记录进入 journal（重复 completion 的 replay 语义未定义）、lane 已释放后的 worktree 变更（若发生在 commit 后，Git 内容正确但 worktree 静默偏离；若路径被后续 CUT 触及则触发 blocked）。
- **为何现有设计不足**：§6.1 只说 lease「绑定 generation、过期进入 recovery state」，§14(5) 把「fencing-token storage」整个留给 open decision——即 §6.1 声称的隔离性质目前**无机制支撑**。
- **最小修正**：把 fencing 从 open decision 提升为规范性规则：在四个侧效点强制持久化层 generation CAS 校验，失败即 abort 且不留任何 journal/Git 副作用——(a) §5.1 步骤 4 执行 mutation 前；(b) §5.1 步骤 6 追加 completion 前；(c) §7.2 步骤 1 进入 Git 临界区时（已有「verify lane ownership」，须明确为持久化 generation 比对而非内存断言）；(d) §8 步骤 5 终态持久化前。lease 具体存储（§14(5)）可仍留待实现设计，但校验点必须写入本文档。
- **阻塞进入实现设计**：是。

### IND-068-02 · P1 · discarded 状态的 revert 机制未定义，且 pre-image 内容未被保留

- **章节**：§8（Discarded transition）；关联 §4（envelope 只含 precondition **digest**，不含内容）
- **违反的安全属性**：§8 自身要求「speculative file edits must be safely reconciled/reverted under a separate recorded operation」——但按当前 envelope 设计，**该 revert 在信息上不可实现**。
- **故障时序**：CUT 修改既有文件 F（mutation 前 F 内容 X，digest d(X) 已记录；新内容 Y 已落盘）。domain decision 为 discard，尚未 commit。revert 需要把 F 恢复为 X。可选路径均不可用：(a) `git checkout HEAD -- F` —— 若 F 在 HEAD 中的内容恰好等于 X 才安全；若 F 在本 CUT 之前就有未提交的外部编辑（HEAD≠X），checkout 会**摧毁外部编辑**；(b) 内容还原 —— journal 只存 d(X) 不存 X，无从还原。
- **为何现有设计不足**：「safely reconciled/reverted」是断言不是机制；两条候选实现一条危险一条缺数据。
- **最小修正**（三选一写入文档）：(a) intent 持久化时对被 modify 的既有文件捕获 pre-image 快照（存于 journal 侧带，内容树之外）；(b) 规定 discard 的 revert 仅当「HEAD 中该路径内容 digest == mutation 前 digest」时允许 checkout 恢复，否则进入 recovery_blocked 等显式裁决；(c) 禁止对含 modify 的 CUT 在 commit 前 discard——必须走完 commit 后以一次新的 journaled revert-commit 收尾。
- **阻塞进入实现设计**：是。

### IND-068-03 · P1 · digest 校验写成「where available」，可静默放行污染 commit

- **章节**：§7.2 步骤 6（"content digests and Git blob/tree evidence agree with the completed journal **where available**"）；§5.2（"expected content digest **where determinable**"）
- **违反的安全属性**：§7.1 不变量——「unexplained staged delta / 外部编辑不得进入 commit」。
- **故障时序**：A 的文件 a1 在 mutation（journal 记录 d(X)）之后、staging 之前被外部 actor 改写为 X'。staging 读入 X'。若该路径的 postcondition digest 被实现判定为「not available」（或实现按字面只在可用时比对），diff 校验通过，X' 进入 commit——恰好是 §7.1 声称绝不允许的情形。
- **为何现有设计不足**：两处「where available / where determinable」给实现留下了合法跳过校验的口径。
- **最小修正**：改为规范性强制——create/modify 的 staged blob digest 与 journal completion digest **无条件全量比对**；delete 比对缺席；move 比对双路径。任一不符 → manifest mismatch → fail closed（对应 §15(4) 测试加严为「digest 缺失即失败」）。
- **阻塞进入实现设计**：是（文档措辞级修订，成本低但必须做）。

### IND-068-04 · P2 · 「proven idempotent」无判据，未按操作类型枚举

- **章节**：§5.2 第一条 recovery 分支
- **时序**：intent-only 恢复时，「may be safely retried only if proven idempotent」——谁来 prove、按什么证明？create 在「已存在且内容不符」时显然不可重试；move 在 destination 已存在时不可重试；这些边界未枚举。
- **最小修正**：按 kind 枚举幂等判据：replace（precondition 相同 → 幂等）；create（目标存在且 digest 相符 → 视为已完成；存在但 digest 不符 → ambiguous）；delete（缺席 → 视为已完成）；move（src 缺席且 dst digest 相符 → 已完成；dst 存在且不符 → ambiguous）。
- **阻塞**：否（可与 IND-068-03 一同修订）。

### IND-068-05 · P2 · recovery_blocked 的「显式 service recovery」操作未定义

- **章节**：§5.2、§13
- **风险**：(a) lane 无限阻塞、Project 永久停摆且无解除路径定义；(b) 反向风险——恢复操作若不设约束，会成为绕过 CUT/journal 管道的**权威旁路**（人/运维直接改 canonical 内容）。
- **最小修正**：定义恢复动作白名单（确认 postcondition 采纳为完成 / 以新的 journaled operation 回滚 / 人工裁决后归档关闭），并规定一切内容变动必须经 operation envelope + journal。
- **阻塞**：否，但实现设计前必须补。

### IND-068-06 · P2 · audit-context 作用域 UNKNOWN，可能要求 cognition-fs API 变更而候选未披露

- **章节**：§6.3；对照 §2「This candidate does not require changing cognition-fs」
- **UNKNOWN**：候选用条件句（"**if** the current cognition-fs API requires mutable audit context…"）带过，未对照 baseline `congition/main@ade66d5` 核实 audit-context 是 per-Workspace 还是进程级全局。**评审请求 §2(3) 明确问了这一问题，候选未回答。** 若为全局槽位：跨 Project 并发 Writer 互相污染 MutationAuditEvent——而 MutationAuditEvent 正是 journal completion 的证据来源（§5.1 步骤 5-6），§6.3 给出的「serialize within the one active Workspace Writer」对**跨 Writer** 并发无效。
- **最小修正**：实现设计前核实 baseline API；若为全局槽位，必须披露 cognition-fs API 变更需求并给出 per-Workspace context 方案。
- **阻塞**：核实本身阻塞实现设计；结论待定。

### IND-068-07 · P2 · lease 过期判定依赖时钟但机制未定义

- **章节**：§6.1（"the lease expires only into a recovery state"）
- **说明**：TTL 过期必然使用时间；§5.3 只禁止时间戳做**操作排序**，二者不冲突，但过期判定方式、时钟偏移容忍、TTL 与 recovery 耗时的关系、续租语义均未定义，而 fencing（IND-068-01）依赖它。
- **最小修正**：明确 lease 持久化记录字段（generation / owner / expires_at）与续租规则；具体后端仍归 §14(5)。
- **阻塞**：否（与 IND-068-01 合并处理）。

### IND-068-08 · P3 · §9「search relevant commit objects」未定义不可达对象搜索

- **最小修正**：收敛为只按分支可达历史 + 期望 parent/tree/trailer 判定；不可达悬挂 commit 无需搜索，重建新 commit 无害（不同时间戳 → 不同 SHA，悬挂对象由 gc 处理）。

### IND-068-09 · P3 · journal torn/partial record 策略未定义

- **章节**：§5.1 要求 "integrity detection"，但校验失败时是拒绝整条、截断恢复还是 recovery_blocked 未写。

### IND-068-10 · P3 · accepted 之后、outbox 持久化之前的崩溃恢复未显式写出

- terminal accepted 已持久 → 应从终态重建 outbox 投递（§8 步骤 6 的 retry 语义可覆盖，建议写明恢复入口）。

### IND-068-11 · P3 · accepted 后 worktree 被外部改写的监控对账

- Git 内容仍正确（Git 是权威）；若该路径被后续 CUT 触及，IND-068-03 修复后会 fail closed；若永不被触及则 worktree 永久脏。属于 §14(10) 范畴，建议补一条定期 worktree/HEAD 对账的运维要求。

---

## 3. Concurrency Traces

### Trace A — 两个 Project 并发修改同一 repository（设计成立的路径）

```
t0  HEAD=C0；Project A Writer WA、Project B Writer WB 各持 lane，文件互不相交（A/* 与 B/*）
t1  WA: intent(a1) flush → 改写 A/a1 → completion flush；同时 WB: intent(b1) flush → 改写 B/b1
t2  WA 取得 repo-wide Git lock：
      read-tree C0 → 私有 index；stage A/a1（显式路径）；
      B/b1 的 worktree 变更【不在】index 中（显式路径 + HEAD 初始化挡住）；
      diff 校验 vs manifest ✓ → commit CA(parent=C0) → CAS C0→CA ✓ → 证据持久化 → accepted；释放 lock
t3  WB 取得 lock：read-tree CA → stage B/b1 → commit CB(parent=CA) → CAS ✓
结论：A 的 commit 不含 B 变更 ✓；B 的 commit 包含 A 已提交内容（树继承）✓；无 lost update、无污染 ✓
对抗变体：t1.5 外部 actor 改写 A/a1 为 X'（在 WA staging 前）→ IND-068-03 修复后 digest 强制比对失败 → blocked ✓；
          若按现文 "where available" → X' 静默入 commit ✗ —— 即 P1-03 的实证。
```

### Trace B — 同一 Project 两个 CUT 连续提交

```
CUT1: lane 占用至 terminal durable（accepted）→ lane 才释放 → CUT2 出队。
CUT1 Writer 崩溃于 commit 前 → lease 过期进 recovery（不重派 mutation）→ 恢复者按 journal 对账后才允许 CUT2。
CUT1 recovery_blocked → CUT2 在同 Project lane 上无限等待（仅同 Project head-of-line；其他 Project 不受影响，§6.2 ✓）。
残留风险：CUT2 等待无上限、无告警语义 → IND-068-05。
```

### Trace C — lease 失效后旧 Writer 继续执行（IND-068-01 实证，设计当前不安全）

```
t0  W1(g1) 持 lane，intent(op2) flush 完成，进程暂停
t1  lease TTL 过期 → 恢复者 R(g2) 接管：op2 intent-only 且 precondition 成立 → 判定幂等 → 以 op2 重试并完成 →
    manifest → commit CC → CAS ✓ → 证据持久化 → accepted → lane 释放
t2  W1 苏醒（同进程未死），凭内存 Revision 直接执行 op2 的 mutation：
    - 若 R 已按 op2 完成改写：replace 同内容 → 无害；move → source 缺失 → W1 记 failure；
    - 但 W1 随后追加 g1 的 completion / 尝试进入 Git 临界区：设计【无任何机制】阻止。
    - 若 W1 的 mutation 发生在 t1 的 commit 之后、且内容不同（如 W1 执行的是 R 未重试的另一 intent）：worktree 静默偏离已提交内容。
当前设计结果：dead-generation completion 入 journal（重复 completion 的 replay 规则未定义）+ worktree 后置污染。
修复后（fencing 四点校验）：W1 在 mutation 前 generation CAS 失败 → abort、零副作用 ✓
```

### Trace D — Git commit 成功但服务未收到成功响应

```
ref CAS 成功（C0→CA）→ 进程在「证据持久化」前崩溃/响应丢失。
重启：§9 沿分支可达历史搜索 trailer(service_request_id, cut_id, manifest_digest) →
  找到 CA 且 parent==C0、tree==manifest 树 → 记录 commit 证据 → 续做 terminal persistence，不产生第二个逻辑 commit ✓
变体：commit 对象已建但 ref 未推进（悬挂）→ 不需搜索不可达对象（IND-068-08）；
  重建新 commit（parent=当前 HEAD）→ 旧对象悬挂由 gc 清理，无害 ✓
残余 UNKNOWN：若 commit 对象存在、ref 未推进、且当前 HEAD 已被外部推进 → §9 已规定 rebuild from current HEAD ✓
```

---

## 4. Crash Recovery Matrix

| # | 崩溃点 | 崩溃前已完成 | 重启后可见状态 | 可判定？ | 处置 | 可能错误 commit？ |
|---|---|---|---|---|---|---|
| C1 | intent flush 前 | —（无记录无 mutation） | 无痕迹 | ✓ | 无需动作 | 否 |
| C2 | intent flush 后、mutation 前 | intent 持久 | intent-only | ✓ | precondition 成立→按幂等判据重试（IND-068-04）；否则 blocked | 否 |
| C3 | mutation 中（半写） | intent 持久 | 文件撕裂：pre/postcondition 均不成立 | ✓ | recovery_blocked，保留 worktree | 否 |
| C4 | mutation 后、completion 前 | intent 持久 | mutation 已生效 | ✓（digest 可判定时） | postcondition 精确匹配→补记 recovered completion；否则 blocked | 否 |
| C5 | completion flush 前（completion 半写） | intent 持久 | completion 损坏 | ✓（integrity 检测） | 按 C4 逻辑；torn record 策略待定（IND-068-09） | 否 |
| C6 | manifest finalization 前 | 各 completion 持久 | 可由 journal 重建 manifest | ✓ | 续做 finalization | 否 |
| C7 | staging/验证中 | lane 持有 | 私有 index 临时文件残留 | ✓ | 启动清理（§7.2 已要求，不触碰共享 index） | 否 |
| C8 | commit 对象已建、ref 未推进 | 私有 index+commit 对象 | 悬挂 commit | ✓ | 按期望 parent 重 CAS 或重建（Trace D） | 否（悬挂无害） |
| C9 | ref CAS 后、commit 证据持久化前 | CA 已可达 | 分支已含本 CUT commit | ✓ | §9 搜索→补记证据→续 terminal | 否 |
| C10 | commit 证据后、terminal accepted 前 | 证据持久 | accepted 未落 | ✓ | 重校验后持久化 terminal | 否 |
| C11 | accepted 后、outbox 持久化前 | terminal 持久 | 回调未投递 | ✓ | 从终态重建 outbox（IND-068-10） | 否 |
| C12 | 任意时刻，旧 Writer 苏醒 | 见 Trace C | dead-generation 副作用 | **当前不可判定** | **需 fencing（IND-068-01）；未修复前本行为不可判** | **可能** |

结论：C1–C11 在修复 IND-068-03/04 后均为可判定恢复，fail-closed 路径完整；**唯一不可判定点是 C12，由 fencing 缺失造成**——这正是 verdict 为 REVISE 而非 ACCEPT WITH CONDITIONS 的核心理由。

---

## 5. V0.1 Findings（R068-01~08）独立复核

| Finding | V0.2 声称 | 独立结论 | 备注 |
|---|---|---|---|
| R068-01 共享 index 污染 | 私有 index + 显式路径 + 校验 + CAS | 🟡 大体成立 | 但 digest 校验强度不足（IND-068-03）、CAS 重建重读 worktree 依赖同一强制比对 |
| R068-02 Writer 生命周期 | lane 持至 terminal durable | 🟡 部分成立 | 生命周期定义完整；**fencing 缺失**（IND-068-01），旧 Writer 迟到写入不被阻止 |
| R068-03 操作序列 | 持久化 operation_seq 先于副作用 | ✅ 成立 | 时间戳仅诊断、重复 seq/op-id 冲突拒绝规则明确 |
| R068-04 mutation/audit 崩溃窗 | 写前 intent + 完成后 completion | 🟡 设计层成立 | 幂等判据未枚举（IND-068-04）；撕裂写 → blocked 可接受 |
| R068-05 无上下文 mutation | 强制 operation envelope | 🟡 待核实 | audit-context 作用域 UNKNOWN（IND-068-06），可能需 cognition-fs API 变更而未披露 |
| R068-06 Revision 当恢复凭据 | 仅作乐观并发 token | ✅ 成立 | §4 明确不入持久恢复凭据 |
| R068-07 调度公平性 | per-Project FIFO + 最老可执行头 | ✅ 成立 | blocked lane 不阻塞其他 Project；缺 blocked 告警/上限语义（IND-068-05） |
| R068-08 CUT 关联太弱 | request/CUT/manifest digest 三元组入 commit 证据 | ✅ 成立 | 依赖 §14(3) 序列化定稿（已声明未冻结） |

---

## 6. Open Decisions

**当前设计缺陷（须修订候选本身）**
1. fencing 校验点缺失（IND-068-01）
2. discard-revert 机制与 pre-image 保留（IND-068-02）
3. digest 校验强制化（IND-068-03）
4. 幂等判据按 kind 枚举（IND-068-04）
5. recovery 操作白名单（IND-068-05）

**实现设计前必须确定（可作为实现设计 Task 的前置输入，不必回改本文档太多）**
6. lease/fencing token 具体存储与续租（§14(5) + IND-068-07）
7. journal 具体后端与 flush 契约（§14(4)；KB 无 PostgreSQL 约束不变）
8. audit-context 作用域核实（IND-068-06，对照 `congition/main@ade66d5`）
9. manifest/payload canonical 序列化与 digest 算法（§14(3)，commit trailer 依赖它）

**可留给实现阶段的细节**
10. torn record 截断策略（IND-068-09）
11. 临时 index 清理细节、Git 进程/库选型（§14(6)）
12. 空 dir / 文件类型变更等 Git 边角（conformance 覆盖）
13. worktree/HEAD 定期对账运维（IND-068-11）

---

## 7. Implementation Gate

| 问题 | 回答 |
|---|---|
| 是否允许进入**实现设计**？ | **否（当前版本）。** 须先完成 §6 第 1–5 项修订并复审（可限定为修订小节的增量复审，不必全量重审）；IND-068-06 的 baseline 核实须在实现设计 Task 内首先完成 |
| 是否允许进入**源码实现**？ | **否。** 实现设计通过且 §15 十二项 conformance/fault-injection 测试在独立实现 Task 中定义后，另行审批；本评审不构成任何实现授权 |
| 必须满足的条件 | P1×3 修订落盘并复审；fencing 校验点写入规范；digest 强制比对；discard-revert 机制定稿；恢复操作白名单；audit-context 核实 |

**授权边界确认**：本评审不授权源码实现、数据库/lease backend 选型、CUT Protocol V1 冻结、API/MCP 变更、部署、合并或任何对 Candidate 的直接修改；修订应由作者按本报告另行产出新候选。

---

## 8. 评审纪律自查

- 未假设作者设计正确：三处「断言无机制」均被构造出反例（Trace C、IND-068-02 时序、IND-068-03 时序）。
- 未把 private index 当工作区快照：Trace A 对抗变体显式依赖「staging 读 worktree 现值」这一事实。
- 未把 journal 存在等同崩溃一致性：C12 行显式标为不可判定。
- 未把幂等 ID 存在等同幂等实现：IND-068-04。
- UNKNOWN 显式标注：IND-068-06（audit-context 作用域）、lease 过期判定机制（IND-068-07）。
