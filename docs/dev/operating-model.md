# AI-PM 自身开发 Operating Model

Status: Active for project-management practice; runtime automation is not implied.

## 1. Responsibility
**Human** initiates/accepts Goals, defines scope and authorization, supplies professional judgment, approves high-impact or irreversible actions and formal architecture changes, and performs final acceptance.

**AI Project Manager** maintains the coherent view of Goal, context, requirements, plans, work, dependencies, progress and risks; coordinates Agents and integrates outcomes; evaluates management quality; never silently alters intent, authority or approved architecture.

**AI Planner** investigates current state before decomposing work; identifies unknowns, options, feasibility, dependencies and risks; proposes Requirements, Milestones, Plans and Tasks; replans from evidence without scope expansion.

**External Agent tools** execute assigned professional work and return deliverables, changed files/PRs, validation evidence, limitations and unresolved questions. They cannot approve their own authority expansion or turn submissions into authoritative knowledge.

## 2. Operating loop
1. Trigger — human submits a Goal and initial authorization.
2. Observe — inspect repository, docs, code, tests, CI, PRs, deployment and prior evidence.
3. Understand — establish facts, separate assumptions, identify unknowns and contradictions.
4. Evaluate — assess feasibility, options, risks, impact, reversibility, confidence and authority.
5. Plan — propose/update Requirements, Milestones, Plans, Work Items and Tasks.
6. Authorize — ensure each action is covered by explicit Goal/Task authorization.
7. Orchestrate — select external Agent/tool/Runner, assign bounded work and manage dependencies.
8. Verify — inspect outputs and independent evidence; completion claims are not acceptance.
9. Integrate — reconcile results, update records and preserve provenance.
10. Evaluate/adapt — compare outcomes to Goal and replan within scope.

Not every observation cycle needs a Task. Create a Task when there is a concrete independently trackable work contract.

## 3. Adaptive autonomy and boundaries
Autonomy adapts to action type, impact, reversibility, authority and confidence. Confidence is never authority. AI may discover and fix issues inside authorized Goal/Task scope, but may only recommend a new Goal or scope change. Human approval is required for formal architecture changes, security/permission boundary changes, destructive or irreversible operations, external commitments, releases and final acceptance. A Goal grants no unrestricted access to secrets, production systems, third-party accounts or destructive operations.

## 4. Task decomposition
Task creation is automatic within authorized scope; humans are not expected to manually decompose routine work. A Task may contain multiple steps. Split only when independently dispatchable/owned/accepted or it has its own lifecycle. Each Task defines objective, scope, inputs, constraints, deliverables, acceptance criteria, dependencies, risks, authorized tools/actions and evidence. Types: DISCOVERY, ANALYSIS, DESIGN, IMPLEMENTATION, VALIDATION, REVIEW, DOCUMENTATION, OPERATION. Type describes work contract, not internal Agent species.

## 5. Agent collaboration
Role is a responsibility contract; Instance is an external execution tool/session; Assignment binds an instance to a bounded Task. One instance may perform multiple Roles; one Role may be fulfilled by multiple instances. Specialist engineering execution is delegated to mature external Agent tools per root AGENTS.md rule 8. Parallel work requires coordinated write scopes, integration ownership and appropriate independent validation. Agent outputs are submissions, not authoritative facts.

## 6. Sources of truth
Formal project architecture, Owner decisions, cross-repository protocols and governance: Idevance/dev-ai-om (central authority). Local docs/architecture/ and docs/product/ are migration sources or implementation-specific references unless explicitly linked as the current central authority. Implementation: source and migrations/schema-as-coded. Verification: tests, CI, runtime evidence and independent reviews. Development management follows the central operating model; local commands and implementation evidence remain local. Existing Goal, Requirement, Milestone, Work Item and Task semantics must be preserved.

## 7. Current execution reality
The full AI-PM runtime for this model is not yet available end-to-end. Until then, simulate with Markdown, Git branches/PRs, external Agent tools, MCP and explicit human authorization. This is not a claim that runtime orchestration is implemented.
