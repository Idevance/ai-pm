# Harness Task Dispatch Contract

- Status: Proposed — not yet effective; becomes Active only after PR #40 is merged and the project owner explicitly confirms activation.
- Applies to: Tasks delegated to external execution Harnesses such as Codex, Claude Code, Trae, DSH or OpenCode
- Authority: A dispatch document communicates an existing Task and its authorization; it does not create or enlarge authorization by itself.

## 1. Purpose

This standard defines the minimum structure for a Task that AI-PM dispatches to an external Harness. It makes the work independently executable, bounded, verifiable and reviewable.

The Harness performs the assigned professional work in its execution environment. AI Project Manager remains responsible for task coherence, coordination and integration; an independent Reviewer evaluates the submission and evidence. A Harness completion claim is not acceptance.

This is a documentation/process standard. It does not imply that the complete AI-PM runtime dispatch workflow is already implemented.

## 2. Required contract sections

Every dispatched Task must contain the following sections. Sections may be marked “Not applicable” with a reason; do not silently omit material constraints.

### 2.1 Task Information

Identify:
- Task ID and title;
- Task Type (DISCOVERY, ANALYSIS, DESIGN, IMPLEMENTATION, VALIDATION, REVIEW, DOCUMENTATION or OPERATION);
- associated Goal, Requirements and Work Items, where applicable;
- target repository/system and exact URL;
- branch, base ref/commit and expected starting HEAD when relevant;
- related PR/issue and current state, where applicable;
- assigned Harness/Agent Role, if known;
- Task status and authorization source.

Do not invent IDs, branches, commits, PRs, owners or execution capabilities. Mark unknown values explicitly.

### 2.2 Objective

State:
- the problem or need being addressed;
- the intended outcome;
- what evidence or deliverable will demonstrate completion.

Describe outcomes, not merely a list of commands.

### 2.3 Inputs and Context

Provide the minimum authoritative context needed to execute:
- relevant files, documents, code locations, PRs and prior findings;
- known facts, assumptions and unresolved questions, clearly distinguished;
- dependencies and prerequisite states;
- applicable repository instructions (for example AGENTS.md) and policies.

Do not ask the Harness to rediscover known context unnecessarily. Do not present assumptions as facts.

### 2.4 Scope, Non-goals, Risk and Impact

Define:
- included files, components, systems, environments and operations;
- explicit exclusions;
- whether changes are allowed and which change classes are allowed;
- whether commits, pushes, PR creation/update, merge, deployment or release are allowed;
- material risks and plausible failure modes;
- expected impact, affected users/systems/data and blast radius;
- reversibility, rollback or recovery approach, including any irreversible effects.

For low-risk work, concise statements such as “no production impact” or “fully reversible by reverting this documentation commit” are acceptable when accurate. Do not omit the assessment merely because the Task is documentation-only.

Prefer an explicit file/system boundary when practical. “Fix whatever is needed” is not an acceptable scope boundary.

### 2.5 Authorization and Safety Boundaries

Record the human authorization source and its exact limits.

Separate:
- **Allowed** — actions expressly covered by authorization;
- **Prohibited** — actions outside authorization or explicitly disallowed;
- **Stop and escalate** — conditions requiring the Harness to stop without proceeding.

Authorization must not be inferred from a Goal, role name, confidence, technical necessity or the existence of credentials. A Task cannot authorize a higher-impact action than its authorizing decision.

When scope expansion or a new decision is needed, the Harness must report the issue and wait. It must not treat a recommendation as approval.

### 2.6 Execution Plan

Give ordered, actionable steps. Include as applicable:
1. preflight checks (repository, branch, HEAD, worktree, PR state);
2. review of relevant implementation and project instructions;
3. environment and dependency preparation;
4. execution or modification steps;
5. tests, experiments or other validation;
6. diff/scope inspection and cleanup;
7. evidence capture and report preparation.

Commands should be copyable and exact when the environment is known. State required environment variables and safe handling rules without exposing secrets. Do not prescribe invented commands or assume unavailable services.

### 2.7 Acceptance Criteria

Define objective, observable pass conditions. Use a checklist or table.

Each criterion should identify:
- what must be true;
- how it is verified;
- what evidence proves it.

Distinguish implementation success, test execution, test pass, CI pass, runtime reproduction and independent acceptance. A compile-only result must not be reported as a passing integration test.

### 2.8 Evidence Requirements

Require enough evidence for an independent reviewer to reproduce or assess the result:
- repository, branch, exact HEAD and worktree state;
- commands actually executed and exit codes;
- test names, counts and outcomes;
- relevant logs, outputs, screenshots or artifact references;
- changed-file list and diff summary;
- environment facts and limitations;
- deviations, failures, skipped checks and unresolved questions.

Redact credentials, tokens, private keys, connection-string secrets and personal data. Never include secrets in logs or reports.

### 2.9 Delivery Report

Specify a predictable report structure. At minimum:

#### Harness Execution Report
- Task ID / title:
- Repository / target:
- Branch / base / final HEAD:
- Worktree status:
- PR / issue status:
- Execution environment:

#### Results
| Acceptance criterion | Result | Evidence |
|---|---|---|

#### Commands and Validation
| Command / check | Executed | Exit code | Result |
|---|---|---|---|

#### Scope Compliance
- Production files changed:
- Test files changed:
- Documentation/configuration/schema changes:
- Commits / pushes / PR actions:
- Other changes:

#### Deviations and Limitations
- Deviations from the plan:
- Blockers / skipped checks:
- Remaining risks / unresolved questions:

#### Final Status
Use one of:
- `PASS` — all acceptance criteria met with sufficient evidence;
- `BLOCKED` — execution could not proceed or complete due to a blocker;
- `FAILED` — execution occurred but acceptance criteria were not met;
- `SCOPE_VIOLATION` — unauthorized action or change occurred.

A Harness may report its execution status, but must not self-approve a formal review, architecture decision, authorization change or human final acceptance.

### 2.10 Follow-up Workflow

State what happens after submission:
- who receives the report;
- which independent review or validation is required;
- whether a separate implementation/fix Task may be created;
- which decisions require human approval;
- whether merge, deployment or release is explicitly out of scope.

Do not imply that follow-up work is authorized unless it is expressly included.

## 3. Dispatch quality rules

A Task is ready for dispatch only when:
- its objective and deliverables are unambiguous;
- inputs and starting state are sufficiently identified;
- scope, authorization and stop conditions are explicit;
- risks, impact and reversibility are assessed at a level proportionate to the work;
- acceptance criteria are testable;
- evidence and report requirements are defined;
- dependencies and required environment are known or have a safe discovery step;
- the Harness can execute without making product/authority decisions on behalf of the owner.

If one critical detail is missing, the AI Project Manager should resolve it before dispatch rather than making the Harness guess.

## 4. Tailoring by Task Type

The required contract sections remain consistent; the execution and evidence details vary:
- DISCOVERY / ANALYSIS: emphasize read-only boundaries, source provenance, facts vs. hypotheses, alternatives and open questions.
- DESIGN: emphasize constraints, options, trade-offs, diagrams/specifications and decision points; design output is not automatically an approved architecture decision.
- IMPLEMENTATION: emphasize exact change scope, invariants, tests, compatibility/greenfield policy and diff review.
- VALIDATION: emphasize target baseline, environment, exact test commands, reproducibility and runtime evidence; distinguish reproduction from remediation.
- REVIEW: emphasize review baseline, independence, severity classification and evidence; reviewers must not silently modify the reviewed implementation.
- DOCUMENTATION: emphasize authoritative sources, intended audience, terminology, links and consistency checks.
- OPERATION: emphasize environment, impact, reversibility, backup/recovery, explicit approvals and stop conditions.

## 5. Reusable Dispatch Template

The following is a concrete, copyable template that satisfies the minimum structure in §2.1–§2.10. Tailor its detail to the Task Type, but do not remove material authorization, risk or evidence information.

```markdown
# Harness Task — <Task ID>: <Title>

## 1. Task Information
- Task ID / Type:
- Goal / Requirements / Work Items:
- Repository / Target:
- Branch / Base / Expected HEAD:
- Related PR / Issue:
- Assigned Harness / Role:
- Status:
- Authorization source:

## 2. Objective
<Problem, intended outcome and completion result>

## 3. Inputs and Context
<Authoritative files, prior findings, known facts, assumptions, unknowns and dependencies>

## 4. Scope, Non-goals, Risk and Impact
### In scope
- ...

### Out of scope
- ...

### Risks and impact
- Risks / failure modes:
- Affected systems / users / data and blast radius:

### Reversibility and recovery
- Reversible effects:
- Rollback / recovery:
- Irreversible effects, if any:

## 5. Authorization and Safety Boundaries
### Allowed
- ...

### Prohibited
- ...

### Stop and escalate if
- ...

## 6. Execution Plan
1. ...
2. ...

## 7. Acceptance Criteria
| ID | Criterion | Verification / Evidence |
|---|---|---|
| A | ... | ... |

## 8. Evidence Requirements
- ...
- Redact all secrets and sensitive data.

## 9. Delivery Report
### Harness Execution Report
- Task ID / title:
- Repository / target:
- Branch / base / final HEAD:
- Worktree status:
- PR / issue status:
- Execution environment:

### Results
| Acceptance criterion | Result | Evidence |
|---|---|---|

### Commands and Validation
| Command / check | Executed | Exit code | Result |
|---|---|---|---|

### Scope Compliance
- Production files changed:
- Test files changed:
- Documentation/configuration/schema changes:
- Commits / pushes / PR actions:
- Other changes:

### Deviations and Limitations
- Deviations from the plan:
- Blockers / skipped checks:
- Remaining risks / unresolved questions:

### Final Status
PASS / BLOCKED / FAILED / SCOPE_VIOLATION

## 10. Follow-up Workflow
<Reviewer, human decisions, next Task boundaries and prohibited follow-up actions>
```

## 6. Lifecycle and ownership

1. AI Project Manager prepares the Task contract from the Goal, current evidence and approved boundaries.
2. Human provides authorization where required; dispatch does not itself grant authority.
3. Harness executes the bounded Task and submits deliverables plus evidence.
4. AI Project Manager checks completeness, coordinates dependencies and routes the submission.
5. An independent Reviewer verifies the work where required.
6. Human retains required approvals and final acceptance.
7. AI Project Manager updates Task/Goal records and proposes follow-up work within the existing authorization; new scope or elevated authority requires approval.

## 7. Change history

- 2026-12-07 — Initial standard distilled from the Harness dispatch structure used for DEV-TASK-007; see [the Task record](https://github.com/luqizheng/ai-pm/blob/test/sem-submit-claim-race-2026-12-07/docs/dev/tasks/DEV-TASK-007-sem-submit-claim-race-validation.md), [the evidence report](https://github.com/luqizheng/ai-pm/blob/test/sem-submit-claim-race-2026-12-07/docs/dev/reports/DEV-TASK-007-sem-submit-claim-race-2026-12-07.md) and [PR #38](https://github.com/luqizheng/ai-pm/pull/38).
- 2026-12-07 — Independent review remediation: added explicit risk/impact/reversibility requirements; aligned the reusable template with the delivery-report minimum; corrected lifecycle status and source provenance.
