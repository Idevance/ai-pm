# AI-PM Current State Baseline

- Report status: Initial baseline; discovery incomplete
- Observed: 2026-12-06
- Repository: luqizheng/ai-pm
- Branch baseline: master
- Commit: 07f8197bbd47608716669591f9dc2c56bd635efd
- Scope: Repository/documentation and known project-management state; not a full code, CI, runtime or security audit

## Verified repository facts
1. Root AGENTS.md exists and, at the baseline commit, contains 8 rule groups. Rule 8 establishes that AI-PM manages and dispatches work to mature external Agent tools; it must not build a replacement coding Agent/Harness.
2. .agents/skills/ exists and contains reusable skills, including design/UI-related skills. This is not the same as the proposed project-development Agent Role catalog.
3. docs/README.md is the documentation index and points to existing product, architecture, governance, task, scenario, audit, implementation and acceptance materials.
4. docs/architecture/engineering-lifecycle-policy.md is Active and states that AI-PM is pre-production, with no historical production data, customers or formally released version. It preserves engineering quality requirements and says the policy itself does not authorize destructive work.
5. docs/tasks/ contains existing Task-domain specifications. These are product/system design materials, not an operational Task backlog for dogfooding AI-PM development.
6. At this baseline, docs/dev/ did not exist. This change introduces it as the operational development-management record area.

## Existing domain and architecture facts to preserve
Prior repository inspection at this baseline established the following semantics; Planner should revalidate exact code paths and current status during deeper discovery:
- Project Goal is represented as the formal project document ai.project_document with doc_key='project-goal', rather than an independent core.goal entity. Formal versions require human confirmation/publishing.
- Product is a durable domain entity with independent identity and lifecycle; Product–Project is many-to-many.
- PA-05 defines Work Item as a unified registry/relation/activity layer around independent domain objects. Work Item is not a parent container for multiple Tasks.
- Task, Requirement, ADR and other domain objects retain their own semantics and lifecycle; Work Item relations do not collapse them into one generic object.

Discovery locations:
- crates/pm-application/src/project_goal.rs
- crates/pm-application/src/product.rs
- crates/pm-application/src/work_item.rs
- migrations/0051_pa05_work_item.sql
- docs/architecture/smark-pm-architecture-decisions/PA-05-work-item-and-activity-feed.md

These are discovery leads, not a claim that every implementation detail has been freshly re-audited in this report.

## Open documentation and governance state
- Draft PR #36 (docs/product-function-domain-object-2026-12-06) was open and unmerged when observed. It proposes DM-01 Product Function semantics; it must not be treated as merged/master authority until reviewed and merged.
- The architecture decision index and existing formal decisions remain authoritative according to their recorded status.
- This report does not determine whether all open PRs, branches or implementation tracks are current, complete or blocked.

## Not yet assessed
A dedicated discovery pass is needed before an implementation roadmap is credible:
- Current branch/PR inventory and merge/CI state across active development tracks.
- Code-level capability coverage against approved product requirements and architecture.
- Test-suite health, flaky/slow tests, CI results and reproducibility.
- Current full-dev/runtime deployment state and environment-specific blockers.
- Current status of KB/Project Cognition, Artifact Service, SEM/Runner and external integrations.
- Security, permission and operational readiness gaps.
- Product UX/design completeness and end-to-end user workflows.
- Current technical debt, defects, dependency risks and external prerequisites.
- A prioritized, evidence-based milestone and requirements proposal.

## Initial assessment
The repository has substantial product, architecture, implementation, task-domain, governance, audit and acceptance documentation. The immediate management gap is the lack of a unified operational record for managing AI-PM's own development as a Goal-driven project.

Next step is structured discovery, not immediate bulk Task generation. Planner should gather current evidence, identify highest-value gaps and decision points, then propose a phased plan for human review.

## Limitations
This is a documentation/repository baseline, not a full fresh-clone build, test, runtime, database or security audit. No code or runtime behavior is certified by this report. Supersede it with evidence-based updates as discovery proceeds.
