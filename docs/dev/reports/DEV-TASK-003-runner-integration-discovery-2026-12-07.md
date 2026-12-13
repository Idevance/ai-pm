# DEV-TASK-003 — Windows / Linux Runner 集成现状调查报告

- Goal: DEV-GOAL-001
- Task: DEV-TASK-003
- Observed: 2026-12-07
- Status: Initial investigation complete; host integration and real E2E remain blocked
- Repositories: luqizheng/smark-window-runner, luqizheng/smark-linux-runner, luqizheng/smark-sem
- Coverage: default branch HEADs, selected feature branches, README/plan/architecture docs, source tree and review artifacts. Not a fresh-clone build or real machine execution test.

## 1. Executive result

Both Runner repositories have meaningful protocol-independent local process/supervision work and identity-client implementation branches. However, the identity branches are not merged, and neither platform has a Data Channel HTTP V1 client. Windows identity is not wired into the Desktop Agent; Linux has no daemon and its identity client is not wired into a resident process. Therefore neither Runner currently provides a complete SEM-managed execution path on its default branch.

## 2. Branch baselines

| Repository | Default branch HEAD | Identity R2 branch HEAD | PR state |
|---|---|---|---|
| Windows Runner | main @ 1203a07472177485f56e3d086225e2fc8f06b460 | feat/windows-sem-identity-r2 @ da5e49b4f38572e6824af274d584396508597ea0 | No Open PR; R2 branch has no PR |
| Linux Runner | main @ 0e135683adf4744a845b8d80a33857c07287e264 | feat/linux-sem-identity-r2 @ 7d90146a6a59dfe15725462db3d51c875b648891 | No Open PR; R2 branch has no PR |

SEM PR #28 records that Runner PR creation was blocked by the connected token's missing Pull requests write permission. This explains the absence of PRs but does not imply review or approval.

## 3. Windows Runner

### 3.1 Default branch

- Product implementation is C#/.NET 10 + WPF.
- README reports REWRITE-01 complete and 232 deterministic/real-machine tests green (reported by repository; not reproduced in this investigation).
- Core Supervisor has a single active/uncertain execution gate, two-phase launch (prepare suspended → persist → resume), timeout handling and fail-closed uncertainty quarantine.
- Windows adapter uses Job Objects, process identity, local durable execution journal/state store, resource telemetry and a desktop/tray control surface.
- The default branch contains no WindowRunner.Sem source project; Supervisor's connection placeholder says SEM WSS is not implemented.
- Main-branch docs/architecture/SEM-INTEGRATION.md is stale: it still describes WSS and predates the current HTTP Data Channel direction.

### 3.2 Identity R2 branch

The R2 branch contains WindowRunner.Sem identity library and shared fixture conformance. The SEM review report records 351 local tests green at the R2 baseline, but this was not independently reproduced here.

The Windows R2 security review explicitly records WIN-R2-01: the identity library is not referenced by Core, Windows adapter, Desktop host or a Rust host; only the test project references it. This blocks product-driven real-machine enrollment/authentication/rotation and host integration. The branch has no Data Channel client.

## 4. Linux Runner

### 4.1 Default branch

- README describes a Linux Headless Runner Supervisor, but explicitly says the standalone process core is not production-ready by itself.
- Process core has structured argv, bounded output capture/redaction, exit observation and /proc PID starttime identity evidence.
- Process groups are only a signaling aid; slot release requires verified systemd scope/cgroup emptiness and restart reconciliation.
- The main plan marks SEM dispatch LNX-06 blocked on a separate execution protocol.
- LNX-07 has cgroup manager/journal foundations and a launch-before-exec barrier design, but the trusted helper/launch integration and real delegated cgroup v2 acceptance remain incomplete.
- Main branch tree has no src/sem_identity module and no daemon entry point implementing SEM Data Channel consumption.

### 4.2 Identity R2 branch

The branch feat/linux-sem-identity-r2 contains the identity client and fixes from the R2 cross-platform review. The SEM cross-repository report records shared identity fixture parity and origin/transport policy parity with Windows.

However:
- The identity client is not wired to a daemon; the R2 report explicitly says no daemon exists.
- It implements identity only, not heartbeat, resource reporting, execution poll, receipt, observation or release.
- The Data Channel client remains absent.
- Linux R2 branch CI run 47535796118 (Linux process core) completed successfully. This run is evidence for that workflow only; it is not SEM Data Channel E2E.

## 5. Cross-platform protocol alignment

The R2 cross-repository report records the same identity fixtures and byte-level fixture hashes across SEM/Linux/Windows, and matching origin grammar / HTTP-only transport behavior on the identity R2 branches.

The Data Channel HTTP V1 is a separate protocol. Its client-side shared fixtures are currently present only in SEM; neither Runner consumes the Data Session crypto fixture. WSS is a stale Windows main-branch document and must not be treated as the active V1 data-channel contract.

## 6. Execution authority and recovery matrix

| Capability | Windows main | Windows identity R2 | Linux main | Linux identity R2 |
|---|---|---|---|---|
| Local single-execution gate | Implemented | Implemented | Process core/supervisor foundations | Same plus identity library |
| Process containment | Job Object implementation | Same | cgroup manager foundations; launch barrier incomplete | Same |
| Durable local execution evidence | Journal/state store | Same | cgroup/journal foundations | Same |
| SEM identity library | Absent | Present, test-integrated only | Absent | Present, not daemon-wired |
| Host/daemon identity wiring | Absent | Absent | No daemon | No daemon |
| SEM Data Channel client | Absent | Absent | Absent | Absent |
| Heartbeat/resource reporting to SEM | Absent | Absent | Absent | Absent |
| Delivery poll/receipt/observation/release | Absent | Absent | Absent | Absent |
| Real SEM → Harness E2E | Not established | Not established | Not established | Not established |

## 7. Blocking findings

### RNR-01 — No Data Channel client on either Runner

Neither platform can consume the current SEM HTTP Data Channel. This is the primary bilateral integration blocker.

### RNR-02 — Identity client branches not integrated into host processes

Windows identity library is test-only; Linux identity library has no daemon host. Enrollment/rotation libraries alone do not make an operational Runner.

### RNR-03 — Linux containment/recovery incomplete

The launch-before-exec helper, verified cgroup v2 attachment, durable journal recovery and real systemd/cgroup acceptance are prerequisites before enabling SEM dispatch.

### RNR-04 — Windows main integration document is stale

It still describes WSS and must be reconciled to the current HTTP identity/Data Channel split before implementation is planned.

### RNR-05 — No real bilateral E2E

Existing identity fixtures, mock tests, local machine tests and SEM server-side socket tests are separate evidence classes. None proves the full real Runner Data Channel + Harness process lifecycle across both platforms.

## 8. Recommended sequence

1. Complete SEM PR #28 R3 independent review and freeze the Data Channel contract.
2. Open/authorize review PRs for the Windows/Linux identity R2 branches; resolve host integration and independent review status.
3. Implement Data Channel client libraries from SEM's frozen OpenAPI/JSON Schema/crypto fixtures.
4. Wire Windows identity/data clients into the Desktop Agent and Linux clients into a daemon.
5. Complete Linux launch-before-exec + cgroup v2/systemd containment/recovery.
6. Add bilateral tests for one Computer slot, duplicate delivery, receipts, session rotation/revocation, cancellation, process exit, uncertain state and restart recovery.
7. Only then run end-to-end Harness dispatch from AI-PM through SEM to each Runner.

## 9. Authorization and limitations

Read-only investigation only. No Runner source, branches, PRs, CI or deployments were changed. Reported test counts are attributed to repository reports; this investigation did not reproduce the builds/tests or access physical Windows/Linux machines. This report does not certify security, production readiness or end-to-end execution.