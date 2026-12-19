# KB V1 Service Design Baseline

- Baseline: KB V1
- Status: **Owner-confirmed design direction; implementation contracts remain open**
- Date: 2026-12-16
- Central authority: [KB / PC / ProjC Independent Rewrite Architecture Baseline V1](./KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md)
- Cross-service intake: [CUT Protocol Baseline V1](../../protocol/CUT-PROTOCOL-BASELINE-V1.md)

## 1. Purpose and authority

KB is an autonomous LLM-managed service for maintaining reusable knowledge. It is not a universal object registry, a working-memory service, a Task manager, or an authority for Product Cognition (PC) or Project Cognition (ProjC).

KB owns its reusable knowledge Documents and their Markdown/Git history. PC owns product facts; ProjC owns project/repository technical facts; AI-PM owns conversation/task working context and Task lifecycle.

## 2. Minimal knowledge model

The only KB knowledge object in V1 is **Document**.

V1 explicitly does not introduce:
- a standalone Source object or Source lifecycle;
- a standalone Evidence object or Evidence lifecycle;
- a Memory object (Memory belongs to AI-PM);
- a separate Document Revision domain object or parallel revision state machine;
- a mandatory PostgreSQL database or database-owned content model.

A Document is a Markdown file in the single KB Git repository. Git commit history is the authoritative content history. A commit SHA can identify a historical state when exact historical citation is needed; it is not a separate KB domain object.

### 2.1 Document metadata

Each Document has Markdown front matter maintained by the KB LLM. The initial metadata vocabulary is:

| Field | Purpose |
|---|---|
| `id` | Stable Document identity |
| `title` | Human-readable title |
| `tags` | LLM-managed discovery labels |
| `summary` | Short description for navigation and candidate selection |
| `keywords` | Additional terms useful for retrieval |

The exact serialization and validation rules may be refined during service-contract design. Metadata is navigation/retrieval assistance, not a substitute for the body or an independent authority.

### 2.2 Tags

- Tags are fully managed by the KB LLM.
- The LLM may create, rename, merge, remove and assign tags without per-tag user approval.
- V1 has no mandatory taxonomy, fixed category tree or parent/child tag hierarchy.
- Tags support discovery only; they do not confer authority or approval status.

### 2.3 Sources and evidence

Provenance is recorded directly in Document Markdown. V1 does not model Source or Evidence as independent domain objects.

A Document may record multiple provenance/evidence references, and the same external source/evidence identifier may be referenced by multiple Documents. This provides the required many-to-many traceability without creating separate Source/Evidence lifecycles.

Records should identify the origin and, where useful, a precise locator such as CUT ID, repository/path, URL, commit SHA, section, line range or quoted excerpt. Preserve enough context to understand what supports the Document's claims. Do not treat a reference alone as proof that its content supports a claim.

## 3. Canonical storage and repository topology

- KB uses **its own independent Git repository**. PC and ProjC each use separate Git repositories; KB does not share a repository, working tree, Git index, Commit queue or Remote with either service.
- The KB repository contains only KB-owned canonical Markdown content and service-local repository instructions/configuration.
- Git commits are the only authority for KB content history. No dual-primary content writes are permitted.
- KB must remain able to read and operate on its knowledge corpus without PostgreSQL.
- V1 does not require PostgreSQL, a vector database, embeddings or a separate full-text search service.

The KB repository has this minimal layout:

```text
kb/
├── documents/
│   ├── <document-id>.md
│   └── <topic>/
│       ├── index.md
│       └── <topic-detail>.md
├── INDEX.md
├── README.md
└── AGENTS.md
```

The layout is illustrative. It does not require domain-based top-level folders; the LLM may organize Documents based on knowledge structure.

## 4. Navigation and retrieval

The repository-level `INDEX.md` is a lightweight, LLM-maintained navigation index. It should expose enough information to find candidate Documents, including identity, title, path, summary and tags (and keywords where useful).

- `INDEX.md` is derived navigation, not knowledge authority.
- It must be regenerable by scanning Markdown Documents and their metadata.
- If the index is missing or stale, the LLM uses the Markdown corpus as truth and repairs/rebuilds the index.
- An index entry alone is insufficient evidence for a substantive answer; the LLM reads the relevant Document body and surrounding context.
- PostgreSQL and other search infrastructure may be considered later only if observed scale or latency justifies them. They remain optional, rebuildable accelerators.

### 4.1 Query answering

For a KB query, the LLM:
1. uses `INDEX.md` and Document metadata to locate candidate Markdown files;
2. reads relevant Document bodies and follows useful internal/provenance references;
3. checks context and support rather than relying on titles, tags or summaries alone;
4. synthesizes an answer grounded in the retrieved Markdown;
5. provides traceable Document references (and exact Git commit/path/section when needed).

The normal query path is direct Markdown access, not a database query. The LLM may answer that the corpus does not contain enough support rather than inventing missing facts.

## 5. Document size governance and hierarchical splitting

A Markdown file reaching approximately **15 KB (15 KiB threshold is a planning convention, not a hard limit)** triggers the KB LLM to assess whether the Document should be split. The threshold is a review signal, not an automatic line-count split or an unconditional size cap.

The LLM considers topic independence, coherent sections, independent citation/use, maintenance boundaries and retrieval noise. It may keep a larger file intact when its content is cohesive.

When splitting a standalone file, the LLM first creates a directory named for the Document/topic and moves the Document's entry point to `index.md`. It then distributes the content into focused child Markdown files.

Before:

```text
documents/architecture.md
```

After first split:

```text
documents/architecture/
├── index.md
├── architecture-overview.md
├── retrieval-architecture.md
└── cognition-boundaries.md
```

If a child file later needs splitting, it is promoted in the same way:

```text
documents/architecture/
├── index.md
├── architecture-overview.md
├── cognition-boundaries.md
└── retrieval-architecture/
    ├── index.md
    ├── retrieval-overview.md
    ├── bm25.md
    └── ranking.md
```

Rules:
- The directory is an organizational container, not a new domain object.
- Each `index.md` is the entry-point Document for that directory/topic.
- The index explains scope and navigates to child Documents; detailed knowledge belongs in focused files.
- Preserve stable Document identity where a logical Document is continued through the directory promotion; define exact ID/path migration mechanics in implementation design.
- Preserve all useful content, provenance and evidence references during splitting.
- Update affected internal links and the repository `INDEX.md`.
- Commit the structural move, child files, links and navigation-index update together as one coherent Git change.
- Splitting must be semantic; never cut content mechanically just to meet 15 KB.

## 6. Autonomous CUT curation

Every user-confirmed CUT is dispatched to KB under the central CUT Protocol. KB independently decides what, if anything, should enter its corpus.

For each CUT, KB may:
- create one or more Documents;
- update one or more existing Documents;
- make no content change and discard the CUT;
- combine content curation with a separate AI-PM Task request when investigation, clarification or a user decision is needed.

There is no one-CUT/one-Document mapping. A CUT is an intake work request, not a command to create a file.

The KB LLM autonomously:
- evaluates reusable knowledge value and domain relevance;
- locates existing relevant Documents and assesses overlap;
- chooses create/update/discard;
- organizes and rewrites Markdown;
- manages tags and metadata;
- maintains provenance/evidence records;
- performs appropriate document splitting, merging, correction or deletion;
- updates `INDEX.md`;
- commits accepted knowledge changes to Git.

No second general-purpose human confirmation gate is added after the user confirms a CUT. KB's autonomy does not authorize it to change PC- or ProjC-owned facts. It may explain or cite those facts, while preserving the owning authority and exact reference.

### 6.1 Problems and AI-PM Tasks

When the KB LLM encounters missing information, unresolved contradictions, unverifiable claims, or a question requiring investigation/user judgment, it may independently request an AI-PM Task.

- Task creation is independent of the CUT outcome.
- KB may create/update some Documents and request a Task in the same consumption.
- KB may discard the CUT and still request a Task if the issue merits follow-up.
- The consumed CUT is not reopened or mutated.
- A later user discussion may produce a new CUT.
- Task identity and lifecycle remain AI-PM-authoritative.
- Follow the central `source + source_request_id` idempotency contract and maintain KB's service-local `todo.md` as a work-tracking aid, not as Task authority.

### 6.2 Terminal outcomes and commit ordering

The per-service CUT outcomes remain `accepted`, `discarded` and `failed`.

- `accepted`: all intended authoritative Markdown changes and the corresponding `INDEX.md` update are committed to KB Git; record commit SHA and update locator, durably persist the terminal result, then callback AI-PM.
- `discarded`: KB completed its evaluation and chose not to absorb the CUT; no content commit is required.
- `failed`: KB determined it cannot complete the request after its own recovery process. Temporary Git/network/dependency failures are not immediate failure.

The LLM must not report `accepted` before the authoritative Git commit and durable terminal result exist.

## 7. Update, deletion and history

The KB LLM may autonomously create, update, reorganize, split, merge and delete Documents without a second user approval.

Deleting a Document removes it from the current corpus and navigation index. A normal deletion is a Git commit; prior Git history remains available for traceability and recovery. Deleting one Document must not delete provenance material or references still used by other Documents.

A content correction is committed as a new Git state. Do not create a separate Document Revision object or duplicate Git's history model.

## 8. Explicit V1 non-goals

- PostgreSQL as a required query or content dependency.
- Vector databases, embeddings or a mandatory RAG pipeline.
- Standalone Source or Evidence domain objects.
- KB-owned Memory or working-context lifecycle.
- Separate Document Revision objects or a second revision state machine.
- Fixed document categories or hierarchical tag taxonomies.
- Mandatory human review/approval of KB curation after CUT confirmation.
- Mechanical splitting based only on byte count.
- A one-CUT/one-Document constraint.
- KB ownership of PC, ProjC, Requirement or Task facts/lifecycles.

## 9. Open design/implementation details

The following are not yet authorized or specified by this design baseline:
- exact Git write credentials, commit identity and protected-branch/write mechanism;
- exact metadata schema validation and stable ID format;
- exact provenance/evidence record syntax and locator normalization;
- repository scanning, index regeneration and integrity-check implementation;
- precise size calculation convention (UTF-8 bytes; 15 KB remains approximate until finalized);
- link rewriting and stable identity/path handling when promoting a file into a directory;
- LLM execution, tool permissions, resource limits and operational safeguards;
- service APIs and transport details beyond the central CUT behavior.

Do not infer implementation authorization from this design baseline. Do not create database schemas, migrations, APIs or production code until the relevant contracts are designed and explicitly authorized.

## 10. Direct read/write directory

KB V1 uses the KB repository's canonical directory for both queries and CUT processing. There is no separate Read Worktree or Write Worktree.

- KB queries read Markdown directly from the KB-owned directory.
- The KB Writer edits files directly in the KB repository's canonical directory. PC has its own independent repository and Writer.
- Queries may observe uncommitted or partially updated Markdown while a CUT is being processed. This best-effort behavior is intentional for V1.
- No Read Worktree pool, periodic Read synchronization, temporary-write-and-rename mechanism, read locks, snapshot pinning, directory rotation or query-drain coordination is required.
- After each CUT, the KB service checks the actual Git diff against the recorded changed-file list and commits the CUT directly in the KB repository. Git remains the committed history and recovery mechanism; it is not a separate query snapshot mechanism.

## 11. KB Writer and repository-local Git operations

- KB has its own Writer and FIFO queue. It does not share a Writer, queue, working tree, Git index, Remote or Git lock with PC or ProjC.
- The LLM reads and edits Markdown directly through bounded file tools. It does not generate or execute Python/shell programs to perform file changes, and it does not independently run Git commands.
- After a CUT's file operations finish, the KB service records the changed-file list and checks it against the actual Git diff. The Git diff is authoritative; the LLM's list alone is not sufficient.
- The KB service immediately commits the completed CUT in its own repository. One CUT produces at most one knowledge commit, and the commit message includes the complete CUT ID.
- Git staging, Commit and Push are serialized within the KB repository only, using a lightweight repository-local lock. No global Commit Coordinator, global Git queue or cross-service Git lock is required.
- KB configures and manages its own Git Remote URL, credentials and target branch through runtime/deployment configuration. Do not store credentials or deployment-specific Remote URLs in Markdown or CUT content.
- KB performs a scheduled `git push` once per minute. During Push, the LLM/Writer may continue reading and editing files; Commit waits until Push completes. A successful Push may synchronize multiple local CUT commits.
- A failed Push does not roll back local commits or change any CUT's `accepted` result; retry at the next one-minute interval. Never force-push or reset local history. If the remote branch diverges, stop blind retries and report the conflict.
- If Commit fails, preserve the failed CUT's Markdown changes. Do not automatically roll back or delete them. After repairing the cause, inspect the full Git history for the exact CUT ID before retrying: one match means Commit succeeded and only operational finalization remains; zero matches permits retrying the preserved changes; multiple matches require intervention as an integrity error. Later CUTs in the same KB directory wait behind the failed CUT.


### 11.1 V1 RoomKit filesystem implementation and KB-specific policy

The cross-service filesystem contract is defined in Section 16.1 of the [KB / PC / ProjC Independent Rewrite Architecture Baseline](./KB-PC-PROJC-INDEPENDENT-REWRITE-ARCHITECTURE-BASELINE-V1.md). This section records its KB-specific application.

- KB uses the Rust filesystem component from [RoomKit Tools](https://github.com/roomkit-live/roomkit-tools) as a library/component only; it does not adopt the broader RoomKit Agent framework.
- The KB repository's canonical working directory is the single KB Workspace root. KB has one service-owned Writer/FIFO queue and one RoomKit Workspace mutation scope. Reads may run concurrently; mutations serialize within the KB Workspace.
- KB query and CUT processing use the same real directory. Queries may observe uncommitted or intermediate changes; V1 does not provide snapshot isolation or a separate Read/Write Worktree.
- The LLM receives only the bounded file operations defined by the central contract: \`read\`, \`list\`, \`glob\`, \`grep\`, \`write\`, \`edit\`, \`diff\`, restricted \`delete\`, and \`move\` when document reorganization requires it. \`trash\`, \`patch\`, \`copy\`, shell/process execution and Git operations are not exposed.
- KB may autonomously delete a Document after explicitly selecting its target. A Document directory may be recursively deleted only with a current directory revision and only when the target is beneath the KB Workspace. The KB Workspace/repository root cannot be deleted. Deletion changes the current corpus and navigation index, not Git history; prior commits and CUT intake records remain available.
- Every mutation of an existing file requires the exact \`expected_revision\` returned by a prior read. Directory deletion requires a revision representing the current descendant set. Stale revisions fail closed; the LLM rereads and reassesses and cannot force an overwrite or deletion.
- New files use \`write\`; localized modifications use \`edit\`; intentional whole-document rewrites may use full-content \`write\`. Writes use same-directory temporary-file staging followed by atomic rename. The tool layer does not create Git commits.
- KB file content is UTF-8 text, with Markdown as the primary format. Binary and invalid UTF-8 files are rejected; no automatic encoding conversion occurs. The per-file hard limit is 1 MiB (1,048,576 UTF-8 bytes). The existing approximately 15 KB semantic split threshold remains a review signal, not a hard cap.
- \`read\` reads one file per call. \`list\`, \`glob\` and \`grep\` are bounded and paginated (defaults: 200 entries/paths and 100 matches per page; grep response text is capped at 256 KiB). Truncation/continuation is explicit.
- KB rejects symlinks, hard links, special filesystem objects and paths outside its Workspace. Only ordinary directories and regular files are supported. A regular file with hard-link count greater than one is rejected. Container/OS isolation remains required because RoomKit path checks are not a security sandbox.
- Every successful mutation produces a Worker-owned append-only operational audit event containing CUT ID, Workspace/Writer identity, operation, relative path, time, pre-revision and post-revision (or deleted marker). Read operations are not individually audited in V1. The audit is operational evidence; Markdown/Git remain the knowledge authority.
- The KB Worker verifies the actual repository Git diff against the CUT's operation/change manifest, commits all accepted Document and \`INDEX.md\` changes together in at most one Commit per CUT, and includes the complete CUT ID in the Commit message. The LLM cannot alter audit records or perform Git operations.
- The KB Worker retains the existing commit-failure recovery behavior: preserve the working-tree changes, inspect full Git history for the exact CUT ID before retry, and pause subsequent CUTs in the affected KB Workspace until recovery is safe.

## 12. Change history

- 2026-12-16: Initial KB V1 design decisions consolidated from Owner-confirmed discussion.
- 2026-12-16: Owner superseded the two-Worktree model: V1 queries and Writers use the same directory; no Read Worktree or periodic synchronization.
- 2026-12-16: Owner confirmed RoomKit Tools Rust filesystem component as KB's V1 file-operation implementation, with bounded tools, shared mutation scope, revision-checked edits/overwrites and same-directory temporary-file-and-rename writes; Git remains Worker-owned.
- 2026-12-16: Owner confirmed three independent Git repositories, with KB managing its own Remote and one-minute Push; LLMs use bounded file tools to edit Markdown, and KB validates the changed-file list against Git diff before immediate per-CUT Commit.
- 2026-12-16: Owner confirmed non-destructive commit recovery: preserve the current CUT's Markdown changes, do not automatically roll back, check full Git history by exact CUT ID before retry, and pause only subsequent work in the failed directory.
- 2026-12-16: Owner confirmed restricted Document deletion through the KB file tools, with explicit target selection, revision-checked recursive directory deletion, Workspace-root protection and preserved Git history.
- 2026-12-16: Owner confirmed the shared RoomKit Workspace is a file-operation context, not a Git Worktree; KB uses its single canonical repository directory for both queries and writes.
- 2026-12-16: Owner confirmed symlink/hard-link prohibition, ordinary-file/directory-only filesystem objects, UTF-8 text-only content, 1 MiB per-file limit and bounded single-file read/paginated search behavior.
- 2026-12-16: Owner delegated remaining RoomKit filesystem implementation defaults; KB's complete V1 application is recorded in Section 11.1 and the cross-service contract in the central architecture baseline.
