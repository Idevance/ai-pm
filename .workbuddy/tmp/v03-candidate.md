# RoomKit Cognition Service Integration Contract — Candidate V0.3

- Design ID: ROOMKIT-COGNITION-INTEGRATION-CONTRACT-CANDIDATE-V0.3
- Status: DRAFT / REMEDIATED DESIGN CANDIDATE — independent incremental review required; not approved for implementation
- Parent Task: DEV-TASK-068
- Supersedes: Candidate V0.2 for future review only; V0.2 is retained unchanged
- Prepared: 2026-12-18
- Governing architecture: IV-COG-REWRITE-001
- Reconciliation decision: IV-COG-REWRITE-002
- CUT protocol: IVP-AI-PM-COGNITION-CUT-001 v1.0 (Proposed; wire-level details TBD)
- Implementation target: Idevance/congition
- Source baseline: congition/main@ade66d5584856921bcddedcc451f46615bea211a
- Revision inputs: DEV-REVIEW-068-V0.2-IND (REVISE) and Owner-confirmed multi-instance / directory-single-writer / service-only working-tree constraints

> V0.3 is a documentation-only design proposal. It does not approve an API, transport, wire format, database, journal implementation, process supervisor, runtime deployment or source implementation. It does not freeze CUT Protocol V1. The concrete mechanisms below are normative requirements for subsequent design and review, not implementation authorization.

## 1. Executive summary

The integration remains service-owned: each cognition service owns its Worker, domain decision, durable request/operation recovery, and Git adapter. cognition-fs remains a bounded Workspace file-operation component.

V0.3 incorporates the independent V0.2 review and the Owner-confirmed runtime constraints:

1. Cognition services may run as multiple service instances, coordinated through durable DB-backed task and Writer scheduling state.
2. **Each canonical directory/Workspace has at most one active Writer process.** Multiple service instances may exist, but they must never concurrently mutate the same directory. The DB determines FIFO order and the one current lane owner.
3. Only Cognition service processes may modify canonical working trees. Manual/editor/unrelated-program edits are prohibited.
4. An unfinished oldest task is recovered before later requests in the same Writer lane can execute. A new process must not take over while the previous Writer process can still execute side effects.
5. Business correction of already accepted content is a new CUT that writes the desired prior value; it is not an in-place discard/revert of the old CUT.
6. Every expected Git staged change must match the durable operation journal and manifest exactly; missing or mismatched integrity evidence fails closed.

The DB is an operational coordination/recovery facility only. Markdown + Git remains the sole canonical cognition content/history authority. KB, PC and ProjC remain independent authorities and repositories.

The critical ownership rule is **directory-level process exclusivity**, not a global single-process Cognition service. KB and PC each have one service-wide lane; ProjC has one lane per Project directory. Different ProjC Project directories may be mutated concurrently by different Writer processes, while Git operations remain serialized at the ProjC repository level.

## 2. Baseline and scope

The source baseline remains the merged RoomKit Filesystem V1 implementation at `congition/main@ade66d5584856921bcddedcc451f46615bea211a`. The current `congition/main` repository rules and exact cognition-fs source were re-read for this revision.

Relevant verified source facts:
- `Workspace` owns an in-process mutation lock and audit-context slot.
- A `MutationPermit` serializes mutations only within the specific Workspace instance that issued it.
- `Workspace::open` creates a process-unique Workspace instance identity; opening the same root in another process does not share the first process's in-memory lock or audit context.
- `MutationAuditEvent` is immutable result evidence returned to the trusted caller, but is not durable, globally ordered, or a recovery credential.
- The audit context may be absent; the current filesystem component deliberately permits context-free mutation events. The service adapter must therefore enforce a bound operation envelope before dispatch.
- Revision tokens are process/session scoped and must not be reused as restart-stable recovery evidence.

This candidate does not require changing cognition-fs. It specifies the service-side contract required to use it safely. If implementation later proves that the current filesystem API cannot satisfy a required invariant, that becomes a separately authorized design/API task; it must not be silently patched within this contract.

The operating model explicitly requires that no two service processes open a write-capable Writer for the same canonical directory at the same time. DB scheduling is the logical arbitration mechanism; process lifecycle/OS-level ownership is the physical single-writer enforcement. A DB lease expiry alone is not proof that the old process has stopped.

## 3. Fixed topology and ownership

| Domain | Canonical directory / Workspace | Writer scheduling across service instances | Git coordination |
|---|---|---|---|
| KB | One stable service Workspace | One service-wide FIFO lane; at most one active Writer process for the directory | One KB repository Git lane |
| PC | One stable service Workspace | One service-wide FIFO lane; at most one active Writer process for the directory | One PC repository Git lane |
| ProjC | One stable Workspace directory per Project in one repository/worktree | One FIFO lane per Project; at most one active Writer process per Project directory; different Project directories may run concurrently | One ProjC repository-wide Git lane |

A Workspace is a file-operation and authorization context, not a Git Worktree. ProjC does not create per-Project Git repositories, branches or worktrees.

**Directory-level single-process rule:**
- The service scheduler records which process instance owns a lane and its generation.
- A process may mutate only while it is the sole active Writer process for that exact directory.
- The same directory must not be opened for concurrent write execution by another service instance.
- Different ProjC Project directories are independent Writer lanes and may be mutated concurrently.
- Reads may observe working-tree state as permitted by the central architecture; no snapshot-read guarantee is introduced.
- If ownership is uncertain, the directory remains unavailable for new writes.

Ownership:
- cognition-fs: bounded file operations, path/revision validation, per-Workspace-instance mutation exclusion and returned mutation evidence.
- Service adapter: authentication/authorization, trusted directory derivation, immutable operation envelope and bounded LLM tools.
- Service Worker process: one lane-owned request, domain decision, journal orchestration, manifest, recovery and terminal result.
- DB coordination: durable enqueue order, lane owner/generation/process identity, recovery state and operational evidence references.
- Service Git adapter: isolated staging, diff validation, commit/ref verification and scheduled push.
- AI-PM: CUT creation/confirmation/dispatch and Task lifecycle.

No shared Worker state machine or cross-service transaction is introduced.

## 4. Trusted context and operation envelope

The service derives service identity, Project scope, repository root, canonical directory/Workspace root, CUT ID, service-generated request ID, service instance ID, operating-system process identity and Writer generation from trusted server-side context. LLM input cannot select a root, repository, service or Project. ProjC Project ID must be explicit and authorized.

Each mutation is wrapped in a service-owned immutable operation envelope:
- `service_request_id`, `cut_id`, `workspace_id`, optional `project_id`, `writer_id`;
- `service_instance_id`, process identity, and monotonically increasing Writer generation;
- unique `operation_id` and strictly increasing per-request `operation_seq`;
- operation kind and normalized Workspace-relative source/destination paths;
- expected precondition and intended postcondition, including content digest for byte-bearing operations;
- enqueue sequence and lane identity.

Every mutation must have a complete validated envelope. The adapter must reject a missing CUT/request/Writer/instance/generation context before exposing or invoking mutation tools. It must not rely on cognition-fs's optional audit context as the authorization mechanism.

The opaque cognition-fs Revision remains an optimistic-concurrency token only. It is not serialized as a durable recovery credential and is not assumed to survive process restart.

## 5. Durable Mutation Journal and crash recovery

### 5.1 Write-ahead protocol

For each operation, the owning Writer process:
1. Allocates the next `operation_seq` and unique `operation_id` under the durable lane ownership.
2. Appends an immutable `OperationIntent` containing the complete envelope and precondition.
3. Flushes the intent to the journal's actual durability boundary before invoking cognition-fs.
4. Executes exactly one filesystem operation in the lane's sole active Writer process.
5. Captures the returned MutationAuditEvent and independently observes the resulting bytes/path state.
6. Appends `OperationCompleted` with returned event fields, content digest, path evidence and outcome; flushes durably.
7. Only then begins the next operation for that CUT.

The journal is outside canonical content directories and excluded from Git staging. It is operational recovery metadata, not a second content authority. KB must satisfy this contract without requiring PostgreSQL. The concrete journal backend remains unselected.

If durable intent cannot be confirmed, no filesystem mutation begins. If completion cannot be durably recorded, the lane remains occupied and recovery reconciles the intent against observed state.

### 5.2 Process crash and restart recovery

On restart, the scheduler reads the DB's durable task/lane state and selects the oldest unfinished request for that lane before admitting later requests. Recovery replays journal records in sequence:
- exact precondition holds and postcondition absent: operation did not take effect; retry only if its operation-specific idempotency predicate permits;
- exact postcondition holds: record recovered completion from observed bytes and path evidence;
- neither or both ambiguous: preserve the working tree and set `recovery_blocked`; do not guess, overwrite, reset or release the lane.

Operation-specific predicates are mandatory:
- create: target absent means not executed; target digest equals intended digest means executed; any other target state is ambiguous;
- replace/edit: current digest equal to pre-image means not executed; current digest equal to intended post-image means executed; otherwise ambiguous;
- delete: target exists with recorded pre-image evidence means not executed; target absence means executed only when the journal proves the exact target and parent/path scope; unexpected replacement/type is ambiguous;
- move: source/destination pair must match one of the exact before/after states; both present, both absent or conflicting destination content is ambiguous.

The journal must detect torn/invalid records. A torn tail may be ignored only if verified prior records remain intact and there is proof no side effect could have occurred after the last verified intent. Otherwise the lane is `recovery_blocked`.

### 5.3 Durable coordination and outbox

DB coordination records contain request identity/payload digest/enqueue sequence, lane identity, owner instance/process identity, generation, lease/recovery state, operation/journal references, manifest and Git evidence references, terminal state and outbox delivery state. Enqueue order is durable and never inferred from timestamps.

If accepted terminal state is durable but callback delivery is absent, recovery reconstructs/retries the outbox using the same service request identity; it must not create a second commit or reverse acceptance. A coordination-store outage before intent persistence prevents new mutations. An outage during recovery keeps the lane blocked.

### 5.4 Ordering guarantees

Operation sequence is allocated and durably recorded before side effects. There is one active Writer process per directory, so operations in that directory have a strict total order. Wall-clock timestamps are diagnostic only. Duplicate sequence numbers with different operation IDs or duplicate IDs with different envelopes are integrity errors.

## 6. Writer ownership and queue scheduling

### 6.1 One process per directory

The DB determines FIFO order and the current logical lane owner across multiple Cognition service instances. The physical invariant is stronger and mandatory: **at most one process may hold write authority for a canonical directory at any moment.**

A lane owner record includes service, exact directory/Workspace, request/CUT, service instance ID, process identity, generation, lease/heartbeat state and recovery state. Acquiring a lane must be atomic in the coordination mechanism. The winning process opens/uses the write-capable Workspace; losing instances wait and do not open a competing Writer for that directory.

A service instance may own multiple distinct ProjC Project lanes only when each lane maps to a different directory and each directory has its own exclusive Writer process. No two processes may mutate one Project directory.

### 6.2 Lease expiry is not process termination

A heartbeat timeout or lease expiry moves the lane to `recovery_pending`; it does not permit a second Writer process to begin writing. The previous process must be confirmed unable to execute further side effects before a replacement process is activated.

The takeover invariant is:
> The new Writer process may begin only after the previous Writer process is known to have terminated or has been reliably prevented from executing any further filesystem, Git or terminal-state side effect.

A DB compare-and-swap, row lock, TTL or incremented generation alone cannot prove this invariant if an old process can resume and still access the directory. The design therefore requires a process-lifecycle/host-level exclusivity mechanism or equivalent resource-enforced ownership. The concrete mechanism is deliberately not selected here. If termination/fencing cannot be proven, keep the directory lane blocked; do not start another Writer process.

This is not a requirement for two Writer processes to race and then rely on application-level generation checks. It is a prohibition on concurrent same-directory Writer processes. Generation is an additional stale-owner identity and audit guard, not a substitute for physical exclusivity.

### 6.3 Writer lifetime and FIFO

The Writer owns its lane from before the first mutation through:
- domain decision and all file operations;
- manifest finalization;
- Git staging/commit/ref verification if accepted;
- durable terminal-state and evidence persistence;
- callback/outbox persistence.

The lane is not released when the LLM finishes editing or file operations complete. Later same-lane requests wait until the request is durably terminal and no mutation/commit ambiguity remains.

KB and PC each have one service-wide FIFO lane. ProjC has one FIFO lane per Project directory; the scheduler may dispatch the oldest eligible head request from each idle Project lane, while preserving FIFO within that Project. A blocked Project does not block unrelated Project directories.

### 6.4 cognition-fs Workspace and audit-context scope

At source baseline `ade66d5584856921bcddedcc451f46615bea211a`, the mutation lock and audit-context slot belong to an in-process `Workspace` instance. Permits are bound to that instance; opening the same canonical root in another process creates a separate lock/context. Therefore cognition-fs does not itself coordinate two service instances accessing the same directory.

The service contract must ensure only the lane-owning process creates/uses a write-capable Workspace for that directory. Within that process, mutation calls and `set_audit_context` / `clear_audit_context` must use the same Workspace mutation permit and be serialized. The adapter must always attach validated CUT/Writer context and reject context-free mutation results. No cognition-fs source change is authorized by this document.

## 7. ProjC private-index Git isolation

### 7.1 Required invariant

ProjC shares one repository and working tree, while Project directories have independent Writer processes. Repository Git commands are serialized, but distinct Project directories may continue mutating concurrently. A repository lock alone does not isolate the staged snapshot.

A CUT Commit must contain only the verified changes belonging to its manifest and authorized Project directory. No other Project's changes, pre-existing staged content, journal files or unrelated paths may be included.

### 7.2 Private-index algorithm

Under the repository-wide Git lock:
1. Revalidate that the Project lane's owning process/request/generation is still current and all journal operations are complete.
2. Read current service branch HEAD.
3. Create a unique private `GIT_INDEX_FILE` outside the canonical content tree and initialize it from that exact HEAD tree.
4. Stage only explicit normalized manifest paths beneath the authorized Project directory; never use shared-index staging or `git add -A`.
5. Verify the private-index tree diff has exactly the manifest path set and expected operation outcomes.
6. For every create/replace, require staged Git blob digest to equal the durable journal completion digest. For delete, require exact path absence. For move, require source absence and destination blob digest equality.
7. Missing digest, unexplained staged path, path-prefix violation, mismatch or inability to determine a required blob is a hard integrity failure. Do not commit; reconcile or set `recovery_blocked`.
8. Create commit metadata binding service request ID, CUT ID and manifest digest.
9. Advance branch ref only with compare-and-swap against the expected parent; never force update.
10. Verify resulting HEAD, parent, tree, commit and path evidence; durably record them before accepted terminal state.

The private index isolates staging state; it is not a snapshot of the working tree and does not itself prevent concurrent file mutation. Directory-level Writer ownership plus exact journal-to-working-tree-to-index digest comparison supplies the required proof.

### 7.3 Concurrent Project writes

Project A and Project B may mutate distinct directories concurrently. A's private index stages only A's manifest paths and must verify their exact digests. B's changes remain unstaged in A's index. B later constructs its own private index from the then-current HEAD under the repository Git lock.

If any path changes during staging or digest verification, the operation fails closed. Do not widen the manifest or adopt unexplained changes.

### 7.4 KB and PC

KB and PC also use isolated staging and exact journal-to-index verification. Each has its own repository, working tree, index, credentials and Git lock.

## 8. Manifest, commit and terminal-state protocol

The canonical manifest is derived from durable journal completion records. It includes request/CUT/service/Workspace/Project/Writer/process/generation identity, enqueue and operation sequences, ordered operation IDs, normalized paths and move mappings, exact pre/postcondition evidence, content digests and operation outcomes.

Before commit, the Git adapter must prove equality between:
1. journaled operation completion;
2. observed working-tree paths and bytes;
3. private-index staged tree/blob contents.

No optional `where available` digest check is permitted for a content-bearing operation. Missing or mismatched evidence prevents commit.

Accepted transition:
1. all operations are complete and journaled;
2. manifest is finalized and durable;
3. private-index tree is exactly verified;
4. commit and ref advancement are verified;
5. commit evidence is durably recorded;
6. terminal `accepted` state is durably persisted;
7. callback/outbox delivery is attempted/retried with the same request identity.

A callback failure does not undo acceptance. A timeout never creates a second logical commit.

**Business correction:** an accepted CUT is immutable. To restore an earlier value, create a new CUT that writes that value. Example: CUT-1 writes A→B and is accepted; CUT-2 later writes B→A and is independently accepted. The first CUT and its commit remain unchanged.

The CUT Protocol V1 outcome vocabulary is not changed here. A non-accepted CUT that has made no canonical mutation may follow its existing domain outcome. If an interrupted/failed CUT has partially mutated the working tree, its journaled effects must first be reconciled. Do not treat business `discarded` as an undo operation for accepted content. Any required compensating mutation must be a new journaled forward operation within a controlled recovery context; if safe attribution is impossible, remain `recovery_blocked`.

Terminal `failed` must not be used merely to release an ambiguous lane.

## 9. Idempotency and ambiguous commit recovery

The service request ID is immutable for one service-local CUT consumption. Same ID/same payload returns existing state; same ID/different payload conflicts.

Commit recovery searches branch-reachable history for the exact service request ID, CUT ID and manifest digest, then verifies parent/tree/path evidence:
- one exact reachable commit with matching evidence: record commit evidence and continue terminal persistence;
- no matching commit: retry only after verifying current HEAD and exact manifest;
- conflicting/multiple matches or ambiguous ref state: block for adjudication;
- do not search unbounded dangling/unreachable objects as a required recovery mechanism;
- never blindly duplicate commit, reset, force-push or discard unrelated work.

Outbox recovery reuses the durable terminal accepted state and same request identity; it never repeats the content commit.

## 10. Push behavior

Push is independent of CUT acceptance. Each service attempts scheduled Push according to the architecture baseline (once per minute). Push failure retains local commits and does not reverse accepted CUTs. Remote divergence stops blind retry and surfaces a diagnosable condition. Push uses the service repository lock and never force-pushes, resets or rewrites history.

## 11. Domain authority and lifecycle

- KB independently curates or discards its domain content; no additional general human confirmation gate is introduced after CUT confirmation.
- PC preserves its protected human decision/publication boundary; a CUT is not approval to publish.
- ProjC independently owns Project-scoped technical facts and relationships such as `implements`.
- AI-PM owns CUT creation/confirmation/dispatch and Task lifecycle, not the service's domain decision.
- No shared infrastructure layer can approve, publish, classify or transfer authority between services.

## 12. Alternatives and trade-offs

**A — Service-specific adapters and Workers (recommended).** Small repeated adapters, clear authority, least coupling. Share only neutral value types and conformance tests after approval.

**B — Shared cognition-runtime.** Less duplication but creates premature coupling and risks a hidden fourth authority, universal Worker lifecycle or queue semantics that do not fit ProjC.

**C — Shared Git coordinator library only.** Could later extract private-index mechanics, but only after KB/PC/ProjC independently validate the same contract and the extraction does not own request lifecycle or domain state.

Option A remains the V1 recommendation. C may be considered later as a narrow technical extraction; B is not recommended.

## 13. Error and recovery states

At minimum distinguish:
- authorization denied / invalid trusted scope;
- lane already owned / same-directory Writer process already active;
- owner heartbeat/lease expired but prior process termination not proven;
- recovery pending / recovery blocked;
- stale generation or process identity;
- coordination store unavailable / journal durability failure / torn journal;
- intent-only operation / operation-specific pre/postcondition ambiguity;
- missing or mismatched journal, working-tree or staged-blob digest;
- manifest/path-prefix mismatch;
- private-index staging/verification failure;
- branch compare-and-swap conflict / ambiguous commit-ref outcome;
- terminal-state persistence failure;
- outbox delivery pending / push failure / remote divergence.

No failure path may start a second same-directory Writer or release a lane while canonical file or Git state remains ambiguous.

## 14. Open decisions (not frozen)

1. Authentication mechanism and exact identity claims.
2. CUT reservation/submission/status/callback routes, schemas and payload limits.
3. Canonical serialization and digest algorithm/version for manifest and payload.
4. Concrete durable journal and coordination backend; KB must not require PostgreSQL.
5. Exact cross-instance lane coordination and process/host fencing mechanism, including shared-filesystem or multi-host topology.
6. Git process/library choice and supported private-index behavior on target platforms.
7. Commit metadata/trailer syntax and commit identity policy.
8. Callback/outbox transport and retry policy.
9. Operational journal encryption, access control, compaction and retention.
10. OS/service-account enforcement that only Cognition service processes can mutate canonical working trees.

These choices remain open. No DB product/schema, host orchestration, API/MCP, deployment or CUT wire contract is selected by this candidate.

## 15. Required conformance and fault-injection evidence

Before implementation authorization, a separate implementation Task must define tests proving:
1. Two service instances contend for one KB/PC lane; only one process opens a write-capable Workspace.
2. Two instances contend for one ProjC Project lane; only one process mutates that directory.
3. Two distinct ProjC Project directories mutate concurrently; Git operations remain repository-serialized.
4. A Writer process pauses or loses heartbeat; a second process cannot start until the first is proven terminated/fenced.
5. A DB lease expires while the old process remains alive; lane remains blocked and old process cannot be treated as safely replaced.
6. Same-directory Workspace instances cannot be independently opened for write by competing processes under the selected runtime enforcement.
7. Coordination DB outage before intent flush prevents mutation; outage during recovery blocks later same-lane requests.
8. Accepted CUT A→B followed by corrective CUT B→A preserves both commits.
9. Partial unaccepted operation recovery follows exact create/replace/delete/move predicates.
10. Staged blob digest differs from journal completion digest; commit is rejected.
11. Stale process/generation cannot mutate, complete journal, enter Git critical section or persist terminal state.
12. Accepted terminal state with missing callback delivery reconstructs outbox without another commit.
13. Torn journal tail is handled without losing verified history or overlooking possible side effects.
14. Prohibited manual/external working-tree edit is detected as integrity incident and never silently absorbed.
15. Private index excludes pre-existing staged/untracked content and other Project paths.
16. Branch-reachable commit recovery finds exactly one request/CUT/manifest identity or fails closed.

These are future conformance/fault-injection requirements. No implementation tests are executed or changed by this documentation task.

## 16. Independent V0.2 review finding traceability

| Finding | V0.3 disposition |
|---|---|
| IND-068-01 stale Writer after lease expiry | Normative same-directory single-process ownership; lease expiry enters recovery_pending; replacement forbidden until old process termination/fencing is proven; DB CAS/TTL alone insufficient |
| IND-068-02 discard/revert pre-image | Accepted-CUT correction is a new CUT; no business rollback/discard of accepted content; partial unaccepted operations use journaled recovery |
| IND-068-03 optional digest verification | Fail-closed equality required among journal completion, observed working-tree content and private-index staged blobs/tree |
| IND-068-04 operation idempotency | Exact create/replace/delete/move pre/postcondition predicates |
| IND-068-05 recovery allowlist | Resume/reconcile exact intent; verify exact postcondition; journaled compensating forward operation; explicit adjudication; no direct unjournaled file edits |
| IND-068-06 audit-context scope | Verified from source: context/permit/lock are per Workspace instance and process; adapter must ensure one Writer process per directory and bind context per operation |
| IND-068-07 lease semantics | Owner/process/generation/heartbeat/expiry and recovery-pending semantics; expiry is not takeover authorization |
| IND-068-08 Git history search | Search branch-reachable history using request/CUT/manifest and parent/tree evidence |
| IND-068-09 torn journal/outbox | Torn-tail fail-closed rules and terminal-state-driven outbox reconstruction |
| IND-068-10 worktree reconciliation | Detect drift; no external mutation is allowed; never silently adopt unexpected bytes |

## 17. Provenance and status

V0.3 is a new candidate derived from V0.2 and the independent V0.2 review. It preserves V0.2 unchanged as the historical review target.

Sources read for this revision:
- `Idevance/dev-ai-om/AGENTS.md` and Cognition Loading Policy.
- IV-COG-REWRITE-001, KB V1 baseline, PC V1 candidate, ProjC domain baseline and CUT Protocol V1.
- RoomKit Filesystem V1 Task 00–05 taskbooks and Task 05 implementation baseline.
- V0.2 Candidate, author self-review, independent review request, and Owner-provided independent review result IND-068-01…09.
- `Idevance/congition/main@ade66d5584856921bcddedcc451f46615bea211a`: `audit.rs`, `workspace.rs`, `lib.rs`, and concurrency/audit tests.

Key source facts: cognition-fs locks and audit context are per Workspace instance, not cross-process; same-root opens in distinct processes do not share the in-memory lock/context. The service layer must enforce directory-level single-process ownership.

Status: **DRAFT / REMEDIATED DESIGN CANDIDATE**. Independent incremental review and Owner decisions remain required. No implementation, database selection, CUT Protocol V1 freeze, API/MCP, deployment, merge or runtime change is authorized.
