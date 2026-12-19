# DEV-REVIEW-068-V0.2 — Author Adversarial Self-Review Result

- Review ID: DEV-REVIEW-068-V0.2
- Parent Task: DEV-TASK-068
- Target: ROOMKIT-COGNITION-INTEGRATION-CONTRACT-CANDIDATE-V0.2
- Candidate creation commit: d108ac44f398333337e8bd5f30fce7514953d1fc
- Review date: 2026-12-17
- Review status: Completed — author adversarial self-review
- Independence: **NOT INDEPENDENT** — reviewer is the same project-control agent that authored V0.2.
- Verdict: **PASS WITH CONDITIONS — design-level remediation only**
- Implementation baseline: congition/main@ade66d5584856921bcddedcc451f46615bea211a

## 1. Verdict

V0.2 materially closes the eight findings raised against V0.1 at the design-contract level. It makes explicit the complete Writer lease lifetime, write-ahead operation journal, strict per-request operation sequence, private per-CUT Git index, Project path scoping, compare-and-swap branch advancement, service request correlation and recovery-blocked state.

This is not an independent review and must not be represented as one. The verdict means only that the author has checked that the V0.1 findings now have concrete proposed dispositions and that the document is internally coherent enough to submit for independent review. It does not prove the algorithms on target Git/platform versions and does not authorize implementation.

## 2. V0.1 finding disposition

| Finding | V0.2 sections | Self-review assessment | Remaining proof |
|---|---|---|---|
| R068-01 shared ProjC index contamination | §7 | Addressed by isolated per-CUT index, explicit manifest path staging, Project prefix checks, tree verification and CAS ref update | Target-platform Git integration tests with concurrent A/B writes and external-edit injection |
| R068-02 incomplete Writer lifetime | §6, §8 | Addressed; lane held through durable terminal record and callback/outbox persistence; recovery blocks reuse | Crash/fencing tests proving stale Writer generations cannot continue |
| R068-03 missing operation ordering | §§4–5 | Addressed by durable operation_id and monotonically allocated operation_seq before each side effect; timestamps diagnostic only | Journal concurrency/replay tests and sequence-conflict tests |
| R068-04 mutation-to-audit crash window | §5 | Addressed by intent flush before mutation and completion flush after; postcondition reconciliation; ambiguous state blocks lane | Fault injection at every write/flush boundary; prove exact pre/postcondition checks for each filesystem operation |
| R068-05 context-free mutation | §4, §5 | Addressed by mandatory immutable operation envelope and fail-closed service adapter | Adapter conformance tests for missing/mismatched context |
| R068-06 Revision restart semantics | §§4–5 | Addressed; Revision is an optimistic-concurrency token only, not durable recovery evidence | Restart tests proving old Revision is not reused |
| R068-07 ProjC scheduling fairness | §6.2 | Addressed by per-Project FIFO lanes and oldest eligible head dispatch; blocked Project does not block unrelated lanes | Scheduler tests under blocked and runnable mixed lanes |
| R068-08 CUT correlation | §§4, 8–9 | Addressed by service_request_id + CUT ID + manifest digest in commit evidence and reconciliation | Commit metadata parser and duplicate/recovery tests |

## 3. Adversarial traces checked at design level

### 3.1 Concurrent Project A and Project B

1. A and B each hold their own Project lane and mutate only their respective Workspace roots.
2. A acquires the ProjC repository Git lock, reads HEAD H, initializes private index IA from H and stages only A's manifest paths.
3. B may continue mutating B's distinct directory while A stages. Those paths are absent from IA because the index is private and A stages only its exact manifest paths.
4. A verifies IA's tree diff, creates commit CA with parent H and advances the branch ref using compare-and-swap H→CA.
5. B then acquires the repository lock, reads the new HEAD CA, initializes IB from CA and stages only B's manifest paths; B's commit CB therefore has parent CA and excludes A's already committed paths from its own delta.
6. If A's index sees a changed file outside A's manifest, or a manifest path's bytes do not match journal evidence, A fails closed. It does not widen staging.

This trace depends on the service enforcing disjoint Project roots and no external/manual mutation of A's authorized paths during A's commit. V0.2 detects evidence mismatch but cannot prevent an OS-level actor from writing files; implementation must enforce repository ownership and test the race.

### 3.2 Crash around filesystem mutation

1. Worker durably appends intent(seq=n, op_id, path, precondition, expected postcondition).
2. If crash occurs before filesystem operation, recovery observes precondition and absent postcondition; it may retry only when the operation is proven idempotent.
3. If crash occurs after mutation but before completion append, recovery observes the exact postcondition and records a recovered completion.
4. If neither condition matches or evidence is ambiguous, the Project lane remains recovery_blocked; no subsequent same-Project mutation begins.

This is a design invariant. It requires operation-specific pre/postcondition evidence and a journal whose flush guarantee is real on the target filesystem.

### 3.3 Crash around Commit/ref update

1. Manifest and its digest are durable before Git staging.
2. Private-index tree and commit metadata bind service_request_id, CUT ID and manifest digest.
3. If the process crashes after commit object creation but before ref update, recovery finds the exact commit object, validates parent/tree/path evidence and advances the ref only with compare-and-swap if the intended parent remains current.
4. If the ref already points to the verified commit, recovery records commit evidence and continues terminal persistence.
5. If the branch advanced incompatibly, recovery rebuilds from current HEAD after revalidating the manifest or blocks for diagnosis; it never blindly retries or force-updates.

Implementation must verify actual Git behavior for private indexes, object creation and ref CAS on supported platforms.

## 4. Remaining conditions / design risks

The following remain mandatory before any implementation acceptance:

1. **Journal durability contract:** choose a concrete backend in a separate authorized design and prove append+flush semantics, torn-record detection, integrity and recovery. Do not infer durability from an API returning success.
2. **Writer fencing:** implement a generation/fencing token checked before every mutation and before Git/terminal transitions; an expired process must not continue after lease recovery.
3. **Git platform semantics:** validate `GIT_INDEX_FILE`, exact path staging, file reads during concurrent writes, private index cleanup, commit-object creation and compare-and-swap ref updates on every supported OS.
4. **External mutation policy:** enforce that no non-Worker actor writes canonical worktrees during active processing, or detect and block every affected manifest path. Tests must include manual/untracked/pre-staged changes.
5. **Operation-specific recovery:** define exact pre/postcondition algorithms for write, edit, move, delete and auto-created parent directories; ambiguous cases must block.
6. **Callback outbox:** callback scheduling/persistence is included in the Writer lease, but its exact durability and delivery contract remains an implementation dependency.

These are conditions and implementation proof obligations, not claims that they have been implemented.

## 5. Positive decisions preserved

- cognition-fs remains domain-neutral and does not gain Git, CUT, approval, publication or persistence authority.
- KB, PC and ProjC remain separate authorities with separate content repositories.
- KB/PC service FIFO and ProjC per-Project FIFO topology is preserved.
- ProjC file mutation concurrency remains cross-Project; Git serialization remains repository-wide.
- KB does not require PostgreSQL.
- CUT V1 remains Proposed; transport, route, JSON and auth bindings remain TBD.
- Option A (service-owned adapters/Workers) remains preferred; no generic cognition-runtime or global Worker is introduced.
- ai-pm legacy implementation remains historical evidence only.

## 6. Final disposition

**PASS WITH CONDITIONS for submission to independent design review only.**

This self-review does not satisfy independence. DEV-REVIEW-068-V0.2 must be performed by a reviewer other than the candidate author against the exact V0.2 blob. Until that review and any Owner decisions are complete, the candidate remains DRAFT and implementation remains unauthorized.
