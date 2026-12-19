# Cognition Loading Policy

- Status: **Owner-directed repository operating rule**
- Applies to: all AI-assisted feature discovery, analysis, design, planning, implementation dispatch and review performed from this repository.

## Mandatory context loading

A new feature discussion or development task must not start from the user prompt alone. The Agent must first load the three cognition domains relevant to the task:

1. **KB** — domain knowledge, technical constraints, standards, prior decisions, evidence and relevant published revisions.
2. **ProjC (Project Cognition)** — current project/repository identity, technology stack, repository modules, dependencies and source evidence.
3. **PC (Product Cognition)** — product vision, business domain, capability/module/feature map, actors, scenarios, processes, rules and product decisions.

Load all three domain indexes for every new feature. Then retrieve the relevant objects and documents within each domain; do not dump every record into the prompt.

## Retrieval order and context packet

For each feature, assemble a compact context packet:

| Section | Required contents |
|---|---|
| User intent | Problem, expected outcome, constraints, explicit non-goals |
| KB | Relevant published knowledge, technical decisions, standards and evidence |
| ProjC | Target project/repositories, tech stack, modules, dependencies, observed commit |
| PC | Product area, capabilities, affected modules/features, actors/scenarios/rules |
| Existing business objects | Related Requirements, Design Revisions, ADRs, Tasks, risks and acceptance criteria |
| Conflicts / gaps | Contradictions, stale sources, missing links, unknowns and unresolved decisions |
| Authority | Source revision/status, human approval requirements and access constraints |

## Source selection and authority

- Prefer current authoritative sources over stale summaries.
- For code reality, inspect the target repository's current default branch and cite exact commit/file/test evidence.
- For formal product intent, use approved product documents and PC published versions.
- For formal technical/project facts, use ProjC evidence and the inspected repository commit.
- For reusable knowledge, use KB published revisions; draft/proposal content must be labeled as non-authoritative.
- If sources conflict, report the conflict. Do not silently choose the most convenient version.
- Never treat a model-generated summary, unmerged PR, Draft document or speculative relationship as approved truth.
- For human users, enforce tenant and owning-Team boundaries before retrieval. An active human Team Member may retrieve relevant data across Projects owned by that Team without separate Project Member grants.
- Product Member and Project Member rows are not ordinary read ACLs. They remain responsibility/assignment metadata.
- AI Agents and service principals do not inherit the human's Team-wide visibility. Their retrieval and tool access remain limited to explicit Project assignment/binding and approved execution capabilities.
- Cross-Team and cross-Tenant retrieval is denied by default. A Product–Project link is a semantic association, not an access grant.

## Minimum consistency checks before proposing a feature

- Is the capability already present, partially present or only designed?
- Does the feature duplicate an existing PC capability or project module?
- Which ProjC repository/module owns the implementation?
- Which KB decisions or constraints apply?
- Which Requirements, Design Revisions and ADRs are affected?
- Are there open PRs, branches or known implementation gaps that conflict?
- Does the proposal alter product scope, data authority, security, permissions or lifecycle?
- What human decisions/approvals are required?

## Human and Agent access distinction

- Human collaboration scope: all Products and Projects owned by the active Team membership, subject to tenant isolation.
- Agent execution scope: explicit Project binding/assignment; no automatic expansion to all Team Projects.
- Formal PC/KB confirmation: active human Team Member only; AI/service principals may propose but may not confirm or publish.
- Protected Team/Tenant administration, credentials, destructive operations and external sharing retain their dedicated controls.

## Fail-closed behavior

If one cognition domain cannot be loaded:
- Do not pretend the context is complete.
- State which domain/source is unavailable and why.
- Continue only with a clearly labeled partial analysis when safe and useful.
- Do not make irreversible changes, formal decisions, permission changes, releases or final acceptance based on an incomplete context packet.

## Agent entry-point requirements

Root `AGENTS.md` must direct every Agent to this policy. Every executable Task created in `docs/dev/tasks/` should include a cognition-loading section or explicitly justify why a domain is irrelevant.

For external Agents that do not automatically read repository instructions, the dispatch prompt must include the repository instruction entry point and the exact relevant cognition documents. A link alone is not proof that the Agent loaded them.
