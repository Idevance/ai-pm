# DEV-REVIEW-068 — Adversarial Design Review Result

- Review ID: DEV-REVIEW-068
- Parent Task: DEV-TASK-068
- Target: ROOMKIT-COGNITION-INTEGRATION-CONTRACT-CANDIDATE-V0.1
- Candidate blob at review: 9d2d90bf3c8eab4601a5f22eedea82300d7c4799
- Review status: Completed — adversarial author self-review
- Independence: **NOT INDEPENDENT** — reviewer is the same ChatGPT project-control agent that drafted Candidate V0.1. The Owner explicitly authorized this review after the lack of an external reviewer was reported. This report must not be represented as an independent review.
- Verdict: **REVISE**
- Review date: 2026-12-17
- Implementation baseline reviewed: Idevance/congition/main@ade66d5584856921bcddedcc451f46615bea211a
- Documentation authority: Idevance/dev-ai-om

## 1. Executive verdict

Candidate V0.1 has the correct high-level separation: cognition-fs remains a bounded filesystem component; KB, PC and ProjC retain independent authority and repositories; service adapters/workers own their domain-specific intake and execution; Git remains outside cognition-fs; and the CUT protocol is not silently promoted to wire-level readiness.

However, the design is **not implementation-ready**. Four P1 findings block acceptance:

1. ProjC's shared working-tree/index staging isolation is underspecified. A repository Git lock serializes Git commands but does not by itself isolate one Project Writer's staged snapshot from another Project's concurrent mutations.
2. The ProjC per-Project Writer lifetime is not explicitly held through that CUT's Git Commit and durable terminal result. If the Project slot is released after file editing but before Commit, a later CUT for the same Project can mutate the same paths and contaminate the earlier Commit.
3. MutationAuditEvent has no event ID or monotonic operation sequence. Its millisecond wall-clock timestamp is explicitly not an ordering authority. The candidate's "ordered mutation event references" cannot currently be reconstructed deterministically for concurrent tool calls or after restart.
4. The crash window between a successful filesystem mutation and durable recording of its event/manifest is acknowledged but left as an open technology choice. Without a recovery invariant, the Worker cannot reliably attribute post-crash working-tree changes to a CUT or distinguish them from another operation.

Two further P1/P2 boundary clarifications are required: context-free mutations must be rejected by the service adapter, and opaque Revision tokens must not be treated as restart-stable recovery evidence.

The review therefore rejects implementation authorization at this stage. Candidate V0.1 should be revised to V0.2, then reviewed again. This self-review does not satisfy the original requirement for an independent reviewer; it is an Owner-authorized adversarial design check only.

## 2. Findings

| ID | Severity | Candidate section | Finding | Required disposition |
|---|---|---|---|---|
| R068-01 | P1 | §§7.3, 8 | ProjC Git isolation is incomplete. A repository lock serializes staging/Commit/Push commands, but Project A and Project B may continue mutating their separate directories while another Project's Git transaction runs. The design does not specify isolated per-CUT index/staging state or prove that a shared index contains only the current CUT's paths. | Specify a deterministic isolation design. At minimum, use an isolated per-CUT Git index/snapshot (or prove an equivalent safe mechanism), stage only the manifest's exact paths, serialize ref updates/Commit at repository scope, and verify the resulting tree/path set before accepting. Explicitly prohibit broad staging and commit-all operations. |
| R068-02 | P1 | §§7.1–7.3, 8–10 | The per-Project active Writer lifetime is ambiguous. "At most one active Writer per Project" could mean only the LLM/file-edit phase. If the slot is released before Git Commit, another CUT for the same Project can modify the same Workspace while the first CUT is staging or committing. | Define the Project Writer lease/slot as covering reservation ownership through domain evaluation, all mutations, manifest finalization, Git staging/Commit, durable terminal-result recording and callback enqueue. Do not admit the next same-Project CUT until the prior CUT reaches a durable terminal state. Different Project Writers may still mutate concurrently. |
| R068-03 | P1 | §§6.1–6.3 | MutationAuditEvent has no stable event ID or monotonic sequence. It currently carries UNIX epoch milliseconds; source comments explicitly say timestamps are evidence, not ordering authority. Concurrent mutation tool calls can therefore produce an event collection whose order is not provably the mutation order. | Add an explicit ordering contract. Prefer a per-Workspace monotonic sequence allocated while holding the mutation permit, plus a stable operation/event ID. If the filesystem API is intentionally unchanged, require serialized mutation tool invocation and Worker-assigned durable sequence before each call; prove cancellation/retry behavior. Do not sort by timestamp. Any API change needs a separate implementation Task. |
| R068-04 | P1 | §§6.2, 6.4, 10 | Crash consistency is deferred rather than solved. A process may crash after the file mutation succeeds but before the returned event or manifest is durably stored. On restart, the Worker has no guaranteed durable record of the exact operation/path/CUT attribution. This is especially problematic for ProjC concurrent Project Writers. | Define a recovery invariant and write ordering before implementation. A viable candidate is a durable operation intent written before dispatch, containing request/CUT/Workspace/Writer identity and operation ID, followed by a completion record containing the returned audit event. Recovery must reconcile incomplete intents against a scoped Git diff without widening ownership. State precisely how an intent that never executed is distinguished from a mutation that executed but whose completion record was lost. If this cannot be guaranteed with current APIs, identify the required adapter/API change as a separate prerequisite. |
| R068-05 | P2 | §§4–6 | The service adapter does not explicitly fail closed when MutationAuditEvent has no CUT/Writer context. The current crate deliberately emits events with absent cut_id/writer_run when context-free mutations occur. | Require every service-owned mutation to run under a validated bound request context. Reject dispatch before exposing mutation tools if CUT ID, service request ID or Writer identity is absent. Do not accept context-free mutation events into a CUT manifest. |
| R068-06 | P2 | §§6, 10 | Revision tokens are described as opaque and are known to include a per-process session nonce. They are useful for in-process optimistic concurrency, not restart-stable recovery identity. | State explicitly that revisions are not durable IDs, not content hashes and not valid across process restart. Recovery must use persisted operation IDs, actual bytes/Git blobs, path evidence and Git history; never replay a stale Revision token after restart. |
| R068-07 | P2 | §§7.1, 7.3 | "One logical FIFO queue with per-Project ordering" does not define the scheduling rule when an earlier item for Project A is blocked while a later item for Project B is runnable. | Specify FIFO enqueue order globally plus per-Project head-of-line ordering: the scheduler may dispatch the earliest queued request for each currently idle Project, but must never dispatch a later request for a Project ahead of that Project's earlier request. Clarify whether strict global FIFO dispatch is intended; strict global FIFO would unnecessarily block cross-Project concurrency. |
| R068-08 | P2 | §§8–10 | Ambiguous Commit recovery searches by CUT ID, but the service request UUID is the per-service idempotency identity. A CUT may be independently consumed by each service, and retries must distinguish the exact service request. | Put both CUT ID and service request UUID in Commit metadata (message trailer or equivalent). Reconcile against request UUID, expected parent/tree/path evidence and manifest; CUT ID alone is insufficient to identify one service-local request. |

## 3. Verified source facts relevant to findings

At the reviewed congition main baseline:

- MutationAuditEvent has fields for operation, service, Workspace ID, optional CUT ID, optional Writer/run ID, path, related path, timestamp_unix_ms, pre_revision and outcome.
- The timestamp is UNIX epoch milliseconds. The source comment explicitly states that timestamps are evidence, not ordering authority.
- There is no event ID or sequence field in MutationAuditEvent.
- set_audit_context and clear_audit_context serialize with mutations through the Workspace mutation permit, but the source explicitly documents a residual assumption: multiple Writers interleaving set → mutate sequences can attribute operations to whichever context was attached last. The service must enforce one active Writer per Workspace.
- Workspace mutation permits serialize mutations within one Workspace. There is no global lock; independent Workspace roots run concurrently.
- Revision binds a per-process session nonce and is therefore not a durable cross-restart token.
- MutationAuditEvent is returned to the trusted caller; cognition-fs has no Worker, durable persistence layer, Git coordinator or CUT lifecycle.
- The public crate surface exposes the filesystem operations but not a Git or service runtime.

These facts support the findings above and confirm that the review is not asking cognition-fs to take on Git, CUT or domain authority.

## 4. Positive findings

The following Candidate V0.1 decisions should be preserved:

1. KB, PC and ProjC remain independent cognition authorities and own separate Git repositories, histories, remotes and credentials.
2. cognition-fs remains domain-neutral and does not own authentication, CUT lifecycle, Git, approval, publication or persistence.
3. Workspace roots are derived from trusted service/domain context; arbitrary LLM-supplied roots are prohibited.
4. KB and PC each retain one service-level FIFO Writer; ProjC retains per-Project Writer concurrency within one shared repository.
5. Git operations remain outside cognition-fs and outside the LLM-facing tool surface.
6. CUT outcomes remain independently decided by each service; accepted requires canonical Git-committed changes; discarded is a normal terminal outcome.
7. CUT V1 remains Proposed with wire-level bindings TBD. No routes, JSON schemas, authentication scheme or transport are silently frozen.
8. Option A (service-specific adapters over cognition-fs) remains the safer V1 direction than introducing a universal cognition-runtime/Worker abstraction.
9. Legacy ai-pm Worker/Queue/Git code remains historical evidence only, not a direct porting target.

## 5. Required V0.2 revision checklist

- [ ] Define the complete lifetime of a KB/PC/ProjC Writer and when queue ownership is released.
- [ ] Define ProjC per-CUT Git staging isolation over the shared repository/worktree, including isolated index or equivalent, exact path staging and repository ref serialization.
- [ ] Define operation IDs and deterministic ordering for mutation evidence; do not rely on millisecond timestamps.
- [ ] Define write-ahead intent/completion recording and crash recovery across the filesystem mutation → durable evidence gap.
- [ ] Enforce non-empty CUT/request/Writer audit context for every service mutation.
- [ ] Clarify Revision's process-local lifetime and recovery non-use.
- [ ] Specify ProjC queue scheduling semantics preserving per-Project FIFO while allowing independent Projects to run.
- [ ] Include both CUT ID and service request UUID in Commit evidence and ambiguous-Commit reconciliation.
- [ ] Add sequence diagrams for concurrent Project A / Project B mutations, staging and Commit, plus crash points before/after mutation, event persistence and Commit.
- [ ] Keep all wire-level protocol details TBD unless separately approved through the protocol governance process.

## 6. Required conformance tests before any implementation can be accepted

1. Same-Project CUT B cannot begin mutation until CUT A has a durable terminal result.
2. Project A and Project B can mutate concurrently, while their Git staging/Commit transactions remain isolated.
3. A Project A Commit never includes Project B's uncommitted changes, and vice versa.
4. A pre-existing staged change cannot be swept into a CUT Commit.
5. A mutation event sequence is deterministic under concurrent tool-call attempts and does not depend on wall-clock ordering.
6. Crash after intent but before mutation is safely recognized as not executed or safely retried.
7. Crash after mutation but before completion-event persistence is recovered without losing or misattributing the change.
8. Crash after Commit but before terminal-ledger persistence is reconciled to exactly one Commit for the service request UUID.
9. Context-free or mismatched CUT/Writer audit events cannot enter an accepted manifest.
10. A process restart invalidates old Revision tokens without breaking operation/Git recovery.
11. KB can satisfy the operational recovery contract without requiring PostgreSQL as a canonical content authority.
12. Push failure preserves local commits; remote divergence stops blind retries and never triggers reset/force-push.

## 7. Owner decisions still required

This review does not decide the following:

- Whether the service-local durable operation journal is an append-only filesystem journal, an optional operational database, or another mechanism compatible with KB's no-PostgreSQL requirement.
- Whether operation IDs/sequences should be added to cognition-fs (requiring a separate implementation Task) or minted by a strictly serialized service adapter.
- Whether ProjC uses a per-CUT temporary Git index or another formally proven staging isolation mechanism.
- Whether any of these decisions require a CUT protocol amendment. Wire-level protocol details remain TBD.

## 8. Review disposition

**REVISE — Candidate V0.1 is not accepted.**

The author should produce Candidate V0.2 addressing all P1 findings and the relevant P2 clarifications. Then request another review. Because this review was performed by the Candidate author, the next review must be independent if the governance process requires independent acceptance. The Owner may explicitly decide to waive that requirement, but this report does not waive it.

No implementation, database selection, protocol freeze, service API freeze, deployment or production operation is authorized by this review.
