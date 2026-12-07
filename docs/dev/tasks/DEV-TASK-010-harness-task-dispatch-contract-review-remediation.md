# DEV-TASK-010 — 收敛 Harness Task 派发契约独立审查发现

- Status: Remediation in progress on PR #40; pending independent re-review
- Goal: DEV-GOAL-001
- Task Type: DOCUMENTATION
- Owner: AI Project Manager
- Target repository: https://github.com/luqizheng/ai-pm
- Branch: `docs/harness-task-dispatch-contract`
- Base: PR #40 head `19529bed0b5b4146e0b9200900b53744d808d164`
- Related PR: [#40](https://github.com/luqizheng/ai-pm/pull/40)
- Related review: DEV-TASK-009 independent review, conclusion `APPROVED_WITH_FOLLOW_UP`

## Objective

Resolve the independent review findings F-01 through F-06 for the Harness Task Dispatch Contract, preserve the approved authorization model and documentation-only scope, and prepare PR #40 for a fresh independent review.

## Inputs and Context

- [Harness Task Dispatch Contract](../standards/harness-task-dispatch-contract.md)
- [DEV-TASK-008](DEV-TASK-008-harness-task-dispatch-contract.md)
- [Task index](README.md)
- [Development documentation index](../README.md)
- Independent review report supplied for DEV-TASK-009 on 2026-12-07.
- DEV-TASK-007 source records in PR #38:
  - [Task record](https://github.com/luqizheng/ai-pm/blob/test/sem-submit-claim-race-2026-12-07/docs/dev/tasks/DEV-TASK-007-sem-submit-claim-race-validation.md)
  - [Evidence report](https://github.com/luqizheng/ai-pm/blob/test/sem-submit-claim-race-2026-12-07/docs/dev/reports/DEV-TASK-007-sem-submit-claim-race-2026-12-07.md)

The review found no P0/P1 issues and concluded `APPROVED_WITH_FOLLOW_UP`. The standard body was assessed as sound; this Task addresses documentation consistency, completeness and provenance.

## Scope

### In scope

- Correct the Task index summary so read-only authorization applies only to DEV-TASK-001–006.
- Correct the standard lifecycle status and explicitly state its activation condition.
- Restore ascending Task ID order in the index.
- Add explicit risk, impact, reversibility and recovery requirements to the standard and reusable template.
- Clarify that the reusable template is a concrete instance of the §2.1–§2.10 minimum structure and align its delivery-report fields with §2.9.
- Repair DEV-TASK-007 provenance with exact links to its Task record, evidence report and PR #38.
- Update DEV-TASK-008 context to identify DEV-TASK-007 accurately as the source task whose dispatch structure was adopted.
- Register this remediation Task in the Task index.

### Out of scope

- Any product/application source code, tests, database, migration, API, MCP, Runner or runtime changes.
- Root `AGENTS.md`, product documentation, formal architecture decisions or authorization-model changes.
- Changes to DEV-TASK-007 implementation or its execution scope.
- PR merge, deployment, release or activation of the standard.

## Risk, Impact and Reversibility

- Risk: documentation inconsistency or an inaccurate provenance link could mislead future task dispatch.
- Impact: limited to AI-PM development-management documentation and its future Harness dispatch practice; no runtime behavior changes.
- Reversibility: all changes are Markdown-only and reversible by reverting the remediation commit(s).
- No production systems, user data, credentials or external repositories are affected.

## Authorization

The project owner approved continuing the previously proposed remediation workflow by replying “好，请继续” on 2026-12-07. Authorization is limited to the documentation changes listed in this Task on the existing PR #40 branch.

## Allowed Operations

- Read repository documents and PR metadata.
- Modify only the in-scope Markdown files under `docs/dev/` on the existing PR #40 branch.
- Commit and push the documentation remediation to the existing PR branch.
- Request or prepare an independent review after changes are complete.

## Prohibited Operations

- Modify production code, tests, schema, migrations, APIs, MCP, Runner or runtime configuration.
- Modify root `AGENTS.md` or formal product/architecture decisions.
- Merge PR #40, deploy, release, or mark the standard Active.
- Expand the scope beyond the listed findings without further human authorization.

## Acceptance Criteria

| ID | Criterion | Verification |
|---|---|---|
| A | F-01 corrected; read-only summary applies only to DEV-TASK-001–006 | Inspect Task index wording |
| B | F-03 corrected; standard remains Proposed and activation requires merge plus explicit owner confirmation | Inspect standard header and lifecycle statement |
| C | F-06 corrected; Task index is in ascending ID order | Inspect index ordering |
| D | F-02 corrected; standard and template explicitly capture risk, impact, reversibility and recovery | Inspect §2.4, §3 and §5 |
| E | F-04 corrected; DEV-TASK-007 source provenance points to the actual Task record, evidence report and PR #38 | Resolve all relative links and inspect referenced records |
| F | F-05 corrected; template is explicitly identified as satisfying §2.1–§2.10 and report fields align with §2.9 | Compare §2.9 and §5 |
| G | DEV-TASK-008 accurately describes DEV-TASK-007 provenance | Inspect DEV-TASK-008 Context |
| H | Changes remain documentation-only and within authorized files | Inspect PR changed-file list and diff |
| I | Markdown fences, relative links, Task index and document consistency checks pass | Run available checks and record evidence |

## Execution Plan

1. Reconfirm PR #40 remains open and targets master; verify the expected branch and HEAD before writing.
2. Apply F-01, F-03 and F-06 corrections to the Task index and standard status.
3. Apply F-02 and F-05 corrections to the standard requirements and reusable template.
4. Apply F-04 provenance links and clarify DEV-TASK-008 source context.
5. Record this remediation Task and update the Task index.
6. Inspect the final diff, changed-file list, Markdown fences and relative links.
7. Commit/push only to the existing PR #40 branch; leave PR #40 Draft and unmerged.
8. Hand the resulting exact HEAD to an independent Reviewer for fresh review of F-01–F-06.

## Stop Conditions

Stop and request human direction if the existing PR branch has moved unexpectedly, a required source record cannot be verified, a change outside the authorized documentation scope appears necessary, or any proposed correction would alter the underlying authorization model.

## Delivery and Review

- Deliverables remain part of PR #40.
- A fresh independent Reviewer must verify closure of F-01–F-06 and confirm scope compliance.
- The project owner retains final acceptance, merge authority and explicit standard-activation authority.
- This Task does not authorize PR merge or standard activation.

## Execution Log

- 2026-12-07: Created as the bounded remediation Task following DEV-TASK-009 `APPROVED_WITH_FOLLOW_UP`.
- 2026-12-07: Applied F-01–F-06 remediations on the existing PR #40 branch; clarified DEV-TASK-007 provenance in DEV-TASK-008 and added this Task record.
- 2026-12-07: Final documentation HEAD: `2e49fa125699011c8af677544aa333b94c087adf`.
- 2026-12-07: Compare against master `1efa1822ed5d886ec256ebcc72da36d712efa2e7`: 11 commits ahead, 0 behind; changed files remain limited to five `docs/dev/**` Markdown files.
- 2026-12-07: Structural checks: contract fenced-code count 2 (balanced); explicit risk/impact/reversibility present; §5 template identified as satisfying §2.1–§2.10 and contains the §2.9 report fields; DEV-TASK-007 Task and report source files fetched successfully from PR #38's source branch.
- 2026-12-07: No pull_request workflow runs were returned for the final HEAD; CI remains pending/not evidenced. Markdown lint was not run.
- 2026-12-07: PR #40 remains OPEN / Draft / unmerged. Fresh independent review is the next gate; merge and standard activation remain unauthorized.
