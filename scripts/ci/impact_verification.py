#!/usr/bin/env python3
"""Automated verification cases for the CI change-impact analysis and routing.

Three layers, all driven by the real repository artifacts (no duplicated rule
copies that could silently agree with themselves):

1. Synthetic commit scenarios. Creates commits in a temporary shared clone of
   this repository, runs scripts/ci/impact_analysis.py against each scenario,
   and asserts the expected tier / affected-crate closure / routing flags.
   Includes one real-history commit (H1).
2. Real routing evaluation. Parses the actual job conditions of
   .github/workflows/ci.yml, evaluates them against each scenario result the
   way GitHub would, and asserts the tier -> jobs contract (tier 0 runs no
   Rust verification; tier 1 with a closure runs the closure jobs; tier 1
   with an empty closure is only legal when every changed file is covered by
   PA-07's pull_request paths so the targeted regression really fires;
   tier 2 runs full-suite which must call the PA-08 reusable workflow).
   Frontend-flagged files must remain covered by the standalone Frontend CI
   pull_request paths.
3. Static push-coverage sweep. Classifies every tracked file of the real
   repository with the SAME path_rule() used by impact_analysis, and asserts:
   every enumerated tier-2 path is covered by the PA-08 push(master) filter
   (so a tier-2 PR merged to master re-runs the full gate), every frontend
   path is covered by frontend-ci push, PA-07's push/pull policies filters
   equal the Tier-1 whitelist, and the non-enumerable fail-safe residual
   stays within the disclosed register below.

Additionally every synthetic analysis run asserts Cargo.lock is byte-identical
before/after (impact analysis must never rewrite the lock file), and one case
proves a stale lock fails loudly instead of continuing silently.

Run:  python3 scripts/ci/impact_verification.py [--keep-tmp]

Exit code 0 = all cases + all static checks pass. This is the "验证路径过滤
和依赖分析的正确性" harness required by the tiered-CI task; keep it in sync
with impact_analysis.py rules.
"""

from __future__ import annotations

import argparse
import json
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BASELINE = "1e85c77d75cf145838f1068f3c1850fe07261f3d"  # master at task start

CI_WORKFLOW = ".github/workflows/ci.yml"
PA08_WORKFLOW = ".github/workflows/pa08-registry-portability.yml"
FRONTEND_WORKFLOW = ".github/workflows/frontend-ci.yml"

# Non-enumerable fail-safe residual register (§5 of the task): these tracked
# paths classify as "unrecognized" (tier 2 on PRs, correct fail-safe) but no
# GitHub push paths filter can enumerate future unknown paths, so they are a
# disclosed residual of PA-08 master-push coverage. Mitigations: PR-side tier 2
# full verification + workflow_dispatch manual full run + pre-release Release
# regression. Adding a new top-level prefix here requires a conscious decision
# (PA-08 push entry vs. a neutral/tier rule vs. this register).
DISCLOSED_FAILSAFE_TOP_PREFIXES = frozenset(
    {
        ".agents",  # agent skill/docs assets (182 files) — not PA-08-verifiable
        ".workbuddy",  # workspace-local tooling assets
        ".config",  # tooling config dir
        ".codegraph",  # codegraph tooling dir
        ".gitignore",
        ".gitattributes",
        ".dockerignore",
        ".tmp-board04-v2.py",  # stray tracked temp script
    }
)


def impact_analysis_ref():
    sys.path.insert(0, str(Path(__file__).resolve().parent))
    import impact_analysis

    return impact_analysis


impact_analysis = impact_analysis_ref()
PA07_WORKFLOW = impact_analysis.PA07_WORKFLOW_FILE

try:  # Windows console safety; no-op on utf-8 terminals
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
except Exception:
    pass


def git(repo: Path, *args: str) -> str:
    proc = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    if proc.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr.strip()}")
    return proc.stdout.strip()


def make_scenario_repo(tmp: Path) -> Path:
    clone = tmp / "scenario-clone"
    subprocess.run(["git", "clone", "--shared", "--quiet", str(REPO), str(clone)], check=True, capture_output=True)
    git(clone, "checkout", "--detach", BASELINE)
    return clone


def commit_files(clone: Path, rel_paths: list[str], content: str = "// ci tiering probe\n") -> None:
    """Write all scenario files and commit them as ONE commit (so the
    analyzed diff covers the full scenario)."""
    for rel_path in rel_paths:
        target = clone / rel_path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
    git(clone, "add", "-A")
    git(clone, "-c", "user.name=ci-probe", "-c", "user.email=ci-probe@example.invalid", "commit", "--quiet", "-m", "probe")


def delete_files(clone: Path, rel_paths: list[str]) -> None:
    for rel_path in rel_paths:
        (clone / rel_path).unlink()
    git(clone, "add", "-A")
    git(clone, "-c", "user.name=ci-probe", "-c", "user.email=ci-probe@example.invalid", "commit", "--quiet", "-m", "probe")


def analyze(clone: Path) -> dict:
    head = git(clone, "rev-parse", "HEAD")
    base = git(clone, "rev-parse", "HEAD~1")
    return impact_analysis.analyze(clone, base, head)


# ---------------------------------------------------------------------------
# GitHub Actions paths-filter matcher (subset sufficient for this repo's
# filters: exact names, `*` not crossing `/`, `?`, and `/**` suffixes).
# ---------------------------------------------------------------------------


def glob_to_regex(pattern: str) -> str:
    out: list[str] = []
    i = 0
    while i < len(pattern):
        c = pattern[i]
        if c == "*":
            if pattern[i + 1 : i + 2] == "*":
                out.append(".*")
                i += 2
                continue
            out.append("[^/]*")
        elif c == "?":
            out.append("[^/]")
        else:
            out.append(re.escape(c))
        i += 1
    return "".join(out)


def path_filter_matcher(patterns: list[str]):
    regexes = [re.compile(glob_to_regex(p)) for p in patterns]

    def matches(path: str) -> bool:
        return any(r.fullmatch(path) for r in regexes)

    return matches


def workflow_paths_or_raise(workflow: str, trigger: str) -> list[str]:
    entries = impact_analysis.workflow_trigger_paths(REPO, workflow, trigger)
    if entries is None:
        raise RuntimeError(f"cannot parse on.{trigger}.paths in {workflow} — routing checks must fail loudly, not silently pass")
    return entries


# ---------------------------------------------------------------------------
# Real routing evaluation: parse ci.yml job conditions and evaluate them the
# way GitHub would. Unknown condition atoms raise, so a ci.yml evolution that
# the checker does not understand fails the harness visibly.
# ---------------------------------------------------------------------------


def parse_ci_jobs(text: str) -> dict[str, dict[str, str]]:
    jobs: dict[str, dict[str, str]] = {}
    in_jobs = False
    current = None
    for raw in text.splitlines():
        line = raw.rstrip()
        if re.fullmatch(r"jobs:", line):
            in_jobs = True
            continue
        if not in_jobs:
            continue
        m = re.fullmatch(r"  ([A-Za-z0-9_-]+):", line)
        if m:
            current = m.group(1)
            jobs[current] = {}
            continue
        if current is None:
            continue
        m = re.fullmatch(r"    if: (.+)", line)
        if m:
            jobs[current]["if"] = m.group(1).strip()
        m = re.fullmatch(r"    uses: (.+)", line)
        if m:
            jobs[current]["uses"] = m.group(1).strip()
    if not jobs:
        raise RuntimeError("parsed no jobs from ci.yml — parser out of sync with the workflow layout")
    return jobs


_CI_ATOMS = [
    (re.compile(r"^needs\.triage\.outputs\.tier == '(\d)'$"), lambda r, m: r["tier"] == int(m.group(1))),
    (re.compile(r"^needs\.triage\.outputs\.crates != ''$"), lambda r, m: bool(r["affected_crates"])),
    (re.compile(r"^needs\.triage\.outputs\.windows == '1'$"), lambda r, m: bool(r["needs_windows"])),
]


def eval_condition(expr: str, result: dict) -> bool:
    for atom in expr.split("&&"):
        atom = atom.strip()
        for rx, fn in _CI_ATOMS:
            m = rx.match(atom)
            if m:
                break
        else:
            raise RuntimeError(f"unsupported ci.yml condition atom: {atom!r}")
        if not fn(result, m):
            return False
    return True


CI_JOBS = parse_ci_jobs((REPO / CI_WORKFLOW).read_text(encoding="utf-8"))
RUST_JOBS = ("full-suite", "rust-quick", "rust-tests-affected", "windows-affected")


def fired_jobs(result: dict) -> dict[str, bool]:
    fired = {}
    for name, job in CI_JOBS.items():
        fired[name] = eval_condition(job["if"], result) if "if" in job else True
    return fired


def routing_invariants(case: dict, result: dict, files: list[str], problems: list[str]) -> None:
    """Assert the tier -> real-execution contract for one scenario result."""
    whitelist = impact_analysis.pa07_policy_whitelist(REPO)
    pa07_pull = path_filter_matcher(workflow_paths_or_raise(PA07_WORKFLOW, "pull_request"))
    pa08_push = path_filter_matcher(workflow_paths_or_raise(PA08_WORKFLOW, "push"))
    fe_push = path_filter_matcher(workflow_paths_or_raise(FRONTEND_WORKFLOW, "push"))
    fe_pull = path_filter_matcher(workflow_paths_or_raise(FRONTEND_WORKFLOW, "pull_request"))
    cid = case["id"]
    tier = result["tier"]
    fired = fired_jobs(result)

    if tier == 0:
        for job in RUST_JOBS:
            if fired.get(job):
                problems.append(f"{cid}: tier 0 but ci.yml would run {job}")

    if tier == 2:
        if not fired.get("full-suite"):
            problems.append(f"{cid}: tier 2 but full-suite would not run")
        uses = CI_JOBS.get("full-suite", {}).get("uses", "")
        if not uses.endswith("pa08-registry-portability.yml"):
            problems.append(f"{cid}: full-suite does not call the PA-08 reusable workflow (uses={uses!r})")
        residual = [
            f for f in files
            if not pa08_push(f) and not fe_push(f)  # frontend files carry their own PA-08-independent push coverage
        ]
        for f in residual:
            kind, _ = impact_analysis.path_rule(f, whitelist)
            if kind == "failsafe":
                continue  # non-enumerable residual — disclosed register, see sweep
            problems.append(f"{cid}: tier 2 file not covered by PA-08 push(master) filter: {f} (kind={kind})")

    if tier == 1:
        if result["affected_crates"]:
            if not (fired.get("rust-quick") and fired.get("rust-tests-affected")):
                problems.append(f"{cid}: tier 1 with closure but closure jobs would not run")
            if fired.get("windows-affected") != result["needs_windows"]:
                problems.append(f"{cid}: windows-affected routing disagrees with needs_windows")
        else:
            for job in RUST_JOBS:
                if fired.get(job):
                    problems.append(f"{cid}: tier 1 with empty closure but {job} would run")
            uncovered = [f for f in files if not pa07_pull(f)]
            if uncovered:
                problems.append(f"{cid}: tier 1 empty closure but files outside PA-07 pull paths (targeted regression would NOT fire): {uncovered}")

    if result["frontend"]:
        fe_files = [f for f in files if impact_analysis.path_rule(f, whitelist)[0] in ("frontend", "frontend-script")]
        uncovered = [f for f in fe_files if not fe_pull(f)]
        if uncovered:
            problems.append(f"{cid}: frontend files not covered by frontend-ci pull paths: {uncovered}")


# ---------------------------------------------------------------------------
# Scenario cases.
# ---------------------------------------------------------------------------

CASES: list[dict] = [
    {
        "id": "S1-single-crate",
        "task_row": "修改单个 Rust crate → 执行相关模块测试",
        "file": "crates/pm-mcp/src/ci_probe.rs",
        "expect": lambda r: (
            r["tier"] == 1
            and "pm-mcp" in r["affected_crates"]
            and "pm-api" in r["affected_crates"]  # direct dependent in closure
            and r["needs_db"] is True  # pm-mcp tests use sqlx::test → DB service runs
        ),
        "expect_desc": "tier=1; closure⊇{pm-mcp, pm-api}; db=1",
    },
    {
        "id": "S2-frontend-module",
        "task_row": "修改前端单个模块 → 执行相关前端测试",
        "file": "ai-frontend/src/stores/ci_probe.ts",
        "expect": lambda r: r["frontend"] is True and r["tier"] == 0 and not r["affected_crates"],
        "expect_desc": "frontend=1（前端作业按原步骤全量执行）; rust tier=0",
    },
    {
        "id": "S3-cargo-lock",
        "task_row": "修改 Cargo.lock → 扩大依赖验证",
        "append": [["Cargo.lock", "# ci tiering probe: lock touch\n"]],
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "tier=2（依赖面文件变化→完整验证）；锁内容解析不变，--locked 分析照常执行",
    },
    {
        "id": "S4-db-migration",
        "task_row": "修改数据库迁移 → 执行相关数据库测试",
        "file": "migrations/0063_ci_tiering_probe.sql",
        "content": "-- probe\nSELECT 1;\n",
        "expect": lambda r: r["tier"] == 2 and any("high-risk path: migrations/0063_ci_tiering_probe.sql" in x for x in r["reasons"]),
        "expect_desc": "tier=2（迁移=高风险；sqlx::test 迁移列表编译期固化，必须全量）",
    },
    {
        "id": "S5-permission-audit",
        "task_row": "修改权限和审计 → 执行完整相关回归",
        "file": "apps/pm-api/src/routes/audit_probe.rs",
        "expect": lambda r: r["tier"] == 2 and any("audit" in x for x in r["reasons"]),
        "expect_desc": "tier=2（audit 敏感路径→完整回归）",
    },
    {
        "id": "S6-public-api",
        "task_row": "修改公共 API → 执行契约测试",
        "file": "crates/kb-pc-contracts/src/lib.rs",
        "expect": lambda r: r["tier"] == 2 and len(r["affected_crates"]) >= 6,
        "expect_desc": "tier=2（kb-pc-contracts 闭包≥6：全部直接依赖方及其契约测试都在执行集内）",
    },
    {
        "id": "S7-ci-workflow",
        "task_row": "修改 CI workflow → 执行完整 CI",
        "file": ".github/workflows/ci_probe.yml",
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "tier=2（workflow 自身变更→完整 CI 验证）",
    },
    {
        "id": "S8-unknown-scope",
        "task_row": "无法识别变更范围 → 执行 Full CI",
        "file": "totally-new-dir/probe.txt",
        "expect": lambda r: r["tier"] == 2 and any("unrecognized" in x for x in r["reasons"]),
        "expect_desc": "tier=2（fail-safe 放宽）",
    },
    {
        "id": "S9-multi-unrelated",
        "task_row": "修改多个无关模块 → 合并各模块测试范围",
        "files": ["crates/idevance-sem-sdk/src/ci_probe.rs", "ai-frontend/src/ci_probe.ts", "crates/pm-mcp/src/ci_probe.rs"],
        "expect": lambda r: (
            {"pm-mcp", "pm-api", "idevance-sem-sdk"}.issubset(set(r["affected_crates"]))
            and r["frontend"] is True
            and r["changed_crates"] == ["idevance-sem-sdk", "pm-mcp"]
        ),
        "expect_desc": "闭包=各模块闭包并集（实测 8 crate ≥6 → tier=2 分片全量，union 全覆盖且更快）；frontend=1",
    },
    {
        "id": "S10-q10-preserved",
        "task_row": "q10 所在 crate 变更不漏测",
        "file": "crates/pm-application/src/analysis_report.rs",
        "expect": lambda r: r["tier"] == 2 and "pm-application" in r["affected_crates"],
        "expect_desc": "tier=2（宽闭包→分片全量；q10 三套件必在其内）",
    },
    {
        "id": "S11-e2e-flow-preserved",
        "task_row": "e2e_flow 所在 crate 变更不漏测（不使用 fast profile）",
        "file": "apps/pm-api/tests/e2e_flow.rs",
        "expect": lambda r: r["tier"] == 1 and r["affected_crates"] == ["pm-api"],
        "expect_desc": "tier=1 且闭包={pm-api}；CI 作业不使用 fast profile，e2e_flow 原样执行",
    },
    {
        "id": "S12-docs-only",
        "task_row": "docs-only → 不触发测试作业",
        "file": "docs/ci_probe.md",
        "expect": lambda r: r["tier"] == 0 and r["frontend"] is False,
        "expect_desc": "tier=0; frontend=0",
    },
    {
        "id": "S13-pa07-whitelist-policy",
        "task_row": "PA-07 白名单策略文件变更 → tier 1 且 PA-07 定向回归真实触发",
        "file": "policies/ai-pm-ai-lead-v2.yaml",
        "content": "# ci tiering probe: threshold touch\n",
        "expect": lambda r: r["tier"] == 1 and not r["affected_crates"],
        "expect_desc": "tier=1、无 crate 闭包；路由校验强制该文件被 PA-07 pull_request paths 覆盖（定向回归真实触发），闭包作业跳过",
    },
    {
        "id": "S14-cross-crate-move",
        "task_row": "Rust 文件跨 crate 移动 → 源/目标两个 crate 都进入影响范围",
        "setup": ["crates/pm-domain/src/ci_probe.rs"],
        "move": [["crates/pm-domain/src/ci_probe.rs", "crates/pm-ai/src/ci_probe.rs"]],
        "expect": lambda r: (
            r["changed_crates"] == ["pm-ai", "pm-domain"]
            and {"pm-domain", "pm-ai"}.issubset(set(r["affected_crates"]))
            and r["tier"] >= 1
        ),
        "expect_desc": "旧路径（pm-domain 删除）与新路径（pm-ai 新增）都进入 changed_crates，闭包含两 crate 及其完整反向依赖",
    },
    {
        "id": "S15-intra-crate-rename",
        "task_row": "crate 内文件重命名 → 该 crate 不漏测",
        "setup": ["crates/pm-mcp/src/ci_probe.rs"],
        "move": [["crates/pm-mcp/src/ci_probe.rs", "crates/pm-mcp/src/ci_probe_renamed.rs"]],
        "expect": lambda r: (
            r["changed_crates"] == ["pm-mcp"]
            and {"pm-mcp", "pm-api"}.issubset(set(r["affected_crates"]))
        ),
        "expect_desc": "rename 拆分为旧路径删除+新路径新增，pm-mcp 进入闭包（含 pm-api 依赖方）",
    },
    {
        "id": "S16-rust-file-delete",
        "task_row": "Rust 文件删除 → 所在 crate 进入影响范围",
        "setup": ["crates/pm-mcp/src/ci_probe_gone.rs"],
        "delete": ["crates/pm-mcp/src/ci_probe_gone.rs"],
        "expect": lambda r: (
            r["changed_crates"] == ["pm-mcp"]
            and {"pm-mcp", "pm-api"}.issubset(set(r["affected_crates"]))
        ),
        "expect_desc": "删除路径解析回 pm-mcp，闭包含 pm-mcp 及依赖方",
    },
    {
        "id": "S17-move-out-of-workspace",
        "task_row": "crate 文件移出 workspace → fail-safe tier 2 且源 crate 仍入闭包",
        "setup": ["crates/pm-mcp/src/ci_probe_ext.rs"],
        "move": [["crates/pm-mcp/src/ci_probe_ext.rs", "vendored-external/ci_probe_ext.rs"]],
        "expect": lambda r: (
            r["tier"] == 2
            and "pm-mcp" in r["affected_crates"]
            and any("unrecognized" in x for x in r["reasons"])
        ),
        "expect_desc": "新路径无法识别→tier 2；旧路径删除仍使 pm-mcp 进入影响范围",
    },
    {
        "id": "S18-uncovered-policy",
        "task_row": "未覆盖的 policy 文件 → tier 2（不得 tier 1 空闭包）",
        "file": "policies/viz-relation-registry.yaml",
        "content": "# ci tiering probe\n",
        "expect": lambda r: r["tier"] == 2 and any("policy file outside PA-07" in x for x in r["reasons"]),
        "expect_desc": "policies/ 下不在 PA-07 白名单的文件一律 tier 2",
    },
    {
        "id": "S19-policy-add",
        "task_row": "policies 新增文件 → tier 2",
        "file": "policies/ci-probe-new.yaml",
        "expect": lambda r: r["tier"] == 2 and any("policy file outside PA-07" in x for x in r["reasons"]),
        "expect_desc": "新增策略文件默认 tier 2（fail-safe）",
    },
    {
        "id": "S20-policy-delete",
        "task_row": "policies 删除文件 → tier 2",
        "delete": ["policies/viz-relation-registry.yaml"],
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "删除策略文件同样是策略面变更 → tier 2",
    },
    {
        "id": "S21-stale-lock-fails-loudly",
        "task_row": "Cargo.lock 与 manifest 漂移 → 分析必须响亮失败，不得悄悄继续或改写锁文件",
        "mutations": [("crates/pm-mcp/Cargo.toml", "[dependencies]", "anyhow.workspace = true\n")],
        "expect_error": "lock file",
        "expect_desc": "analyze 抛出 RuntimeError 且消息含 'lock file'（--locked 拒绝静默更新）；Cargo.lock 字节不变",
    },
    {
        "id": "H1-real-sdk-commit",
        "task_row": "真实历史：1e85c77d SDK 合并提交（含 Cargo.lock/.github）",
        "history": (BASELINE + "~1", BASELINE),
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "tier=2",
    },
]


# ---------------------------------------------------------------------------
# Static push-coverage sweep over the real tracked tree.
# ---------------------------------------------------------------------------


def sweep_static_coverage(problems: list[str]) -> dict:
    whitelist = impact_analysis.pa07_policy_whitelist(REPO)
    prefixes, _edges = impact_analysis.load_workspace(REPO)
    tracked_raw = subprocess.run(
        ["git", "-C", str(REPO), "ls-files", "-z"],
        capture_output=True,
        check=True,
    ).stdout
    tracked = [f for f in tracked_raw.decode("utf-8", errors="replace").split("\0") if f]

    pa07_pull = workflow_paths_or_raise(PA07_WORKFLOW, "pull_request")
    pa07_push = workflow_paths_or_raise(PA07_WORKFLOW, "push")
    fe_push_entries = workflow_paths_or_raise(FRONTEND_WORKFLOW, "push")
    fe_pull_entries = workflow_paths_or_raise(FRONTEND_WORKFLOW, "pull_request")
    pa08_push = path_filter_matcher(workflow_paths_or_raise(PA08_WORKFLOW, "push"))
    pa07_pull_match = path_filter_matcher(pa07_pull)
    pa07_push_match = path_filter_matcher(pa07_push)
    fe_push_match = path_filter_matcher(fe_push_entries)
    fe_pull_match = path_filter_matcher(fe_pull_entries)

    # frontend-ci push and pull_request filters must stay identical, so the
    # PR-side and post-merge frontend coverage never diverge.
    if fe_push_entries != fe_pull_entries:
        problems.append(f"frontend-ci push/pull paths filters diverge: push={fe_push_entries} pull={fe_pull_entries}")

    counts: Counter = Counter()
    failsafe_prefixes: set[str] = set()
    for f in tracked:
        kind, _ = impact_analysis.path_rule(f, whitelist)
        if kind == "crate-path":
            kind = "crate" if impact_analysis.resolve_crate(f, prefixes) else "orphan"
        counts[kind] += 1
        if kind in ("root-file", "tier2-path", "ci-script", "policy-uncovered", "orphan"):
            if not pa08_push(f):
                problems.append(f"sweep: enumerated tier-2 path not covered by PA-08 push filter: {f} (kind={kind})")
        elif kind == "policy-covered":
            if not pa07_pull_match(f) or not pa07_push_match(f):
                problems.append(f"sweep: PA-07 whitelisted policy not covered by PA-07 pull+push filters: {f}")
        elif kind in ("frontend", "frontend-script"):
            if not fe_push_match(f) or not fe_pull_match(f):
                problems.append(f"sweep: frontend path not covered by frontend-ci push/pull filters: {f}")
        elif kind == "failsafe":
            failsafe_prefixes.add(f if "/" not in f else f.split("/", 1)[0])

    policies_pull = sorted(e for e in pa07_pull if e.startswith("policies/"))
    policies_push = sorted(e for e in pa07_push if e.startswith("policies/"))
    if policies_pull != policies_push:
        problems.append(f"sweep: PA-07 push/pull policies filters diverge: push={policies_push} pull={policies_pull}")
    if sorted(whitelist) != policies_pull:
        problems.append(f"sweep: impact_analysis Tier-1 whitelist != PA-07 pull policies entries: {sorted(whitelist)} vs {policies_pull}")

    unknown = failsafe_prefixes - DISCLOSED_FAILSAFE_TOP_PREFIXES
    if unknown:
        problems.append(
            "sweep: new non-enumerable fail-safe top-level prefixes appeared — decide consciously "
            f"(PA-08 push entry, dedicated tier rule, or this register): {sorted(unknown)}"
    )

    return {
        "tracked_files": len(tracked),
        "kind_counts": dict(sorted(counts.items())),
        "pa08_push_filter": workflow_paths_or_raise(PA08_WORKFLOW, "push"),
        "failsafe_residual_prefixes": sorted(failsafe_prefixes),
    }


# ---------------------------------------------------------------------------


def write_mutation(clone: Path, rel_path: str, anchor: str, insertion: str) -> None:
    """Insert a line after the first occurrence of an anchor line — WITHOUT
    committing. Cargo metadata reads the working tree, so the manifest/lock
    drift is visible to the analysis while the analyzed git range stays put."""
    target = clone / rel_path
    text = target.read_text(encoding="utf-8")
    if anchor not in text:
        raise RuntimeError(f"mutation anchor {anchor!r} not found in {rel_path}")
    target.write_text(text.replace(anchor, f"{anchor}\n{insertion.rstrip(chr(10))}", 1), encoding="utf-8")


def case_diff_files(case: dict) -> list[str]:
    """Paths that the analyzed commit actually touches (the scenario diff),
    not the setup-commit paths."""
    files = list(case.get("files") or [])
    if "file" in case:
        files.append(case["file"])
    files.extend(p for pair in case.get("move") or [] for p in pair)
    files.extend(case.get("delete") or [])
    files.extend(p for p, _a, _i in case.get("mutations") or [])
    files.extend(p for p, _c in case.get("append") or [])
    return sorted(set(files))


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--keep-tmp", action="store_true")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="ci-impact-verify-"))
    case_failed = 0
    problems: list[str] = []
    try:
        clone = make_scenario_repo(tmp)
        print(f"scenario repo: {clone}")
        print()
        header = f"{'case':<26} {'tier':<5} {'crates':<38} {'fe/db':<6} lock result"
        print(header)
        print("-" * len(header))
        for case in CASES:
            if "history" in case:
                base, head = case["history"]
                result = impact_analysis.analyze(REPO, base, head)
                lock_ok = True
                err = ""
                ok = bool(case["expect"](result))
            else:
                if "expect_error" in case:
                    if set(case) & {"file", "files", "move", "delete", "setup"}:
                        raise RuntimeError(f"{case['id']}: expect_error cases support mutations only")
                    lock_before = (clone / "Cargo.lock").read_bytes()
                    err_msg = ""
                    try:
                        for rel_path, anchor, insertion in case["mutations"]:
                            write_mutation(clone, rel_path, anchor, insertion)
                        result = analyze(clone)
                        err_msg = f"analyze unexpectedly succeeded: tier={result['tier']}"
                        result = None
                    except Exception as exc:  # expected path
                        err_msg = str(exc)
                        result = None
                    lock_ok = lock_before == (clone / "Cargo.lock").read_bytes()
                    ok = case["expect_error"] in err_msg and lock_ok
                    err = "" if ok else err_msg
                    if not lock_ok:
                        problems.append(f"{case['id']}: Cargo.lock modified by analysis run")
                    if not ok:
                        case_failed += 1
                    err_str = f"{err_msg[:160]!r}" if not ok else "raised as required"
                    print(f"{case['id']:<26} {'-':<5} {'-':<38} {'-':<6} {'ok' if lock_ok else 'LOCK!'} {'PASS' if ok else 'FAIL'}  {err_str}")
                    # restore clean baseline for the next case
                    git(clone, "checkout", "--quiet", "--", ".")
                    git(clone, "clean", "--quiet", "-fd")
                    git(clone, "checkout", "--quiet", "--detach", BASELINE)
                    continue

                if case.get("setup"):
                    commit_files(clone, case["setup"], case.get("content", "// ci tiering probe\n"))

                if case.get("move"):
                    # one commit: deletions + additions together (with
                    # --no-renames the analyzed diff sees the move as
                    # old-path D + new-path A)
                    for old, _new in case["move"]:
                        (clone / old).unlink(missing_ok=False)
                    commit_files(clone, [new for _old, new in case["move"]], case.get("content", "// ci tiering probe\n"))
                elif case.get("delete"):
                    delete_files(clone, case["delete"])
                else:
                    for rel_path, extra in case.get("append") or []:
                        target = clone / rel_path
                        target.write_text(target.read_text(encoding="utf-8", errors="replace") + extra, encoding="utf-8")
                    commit_files(clone, [case["file"]] if "file" in case else case.get("files", []), case.get("content", "// ci tiering probe\n"))

                # snapshot AFTER the case's own (committed) file writes: the
                # byte-check below must isolate the ANALYSIS call — it proves
                # impact analysis itself never rewrites Cargo.lock.
                lock_before = (clone / "Cargo.lock").read_bytes()
                result = analyze(clone)
                lock_ok = lock_before == (clone / "Cargo.lock").read_bytes()
                if not lock_ok:
                    problems.append(f"{case['id']}: Cargo.lock rewritten by impact analysis")
                routing_invariants(case, result, case_diff_files(case), problems)
                err = ""
                try:
                    ok = bool(case["expect"](result)) and lock_ok
                except Exception as exc:  # assertion raised
                    ok = False
                    err = str(exc)

                # reset to baseline for next synthetic case; discard first
                # because a buggy analysis could leave worktree changes
                git(clone, "checkout", "--quiet", "--", ".")
                git(clone, "clean", "--quiet", "-fd")
                git(clone, "checkout", "--quiet", "--detach", BASELINE)

            if not ok:
                case_failed += 1
            crates = ",".join(result["affected_crates"])
            if len(crates) > 34:
                crates = crates[:31] + "..."
            print(
                f"{case['id']:<26} {result['tier']:<5} {crates:<38} "
                f"{int(result['frontend'])}/{int(result['needs_db']):<4} {'ok' if lock_ok else 'LOCK!'} {'PASS' if ok else 'FAIL'}"
            )
            if not ok:
                print(f"    task row : {case['task_row']}")
                print(f"    expected : {case['expect_desc']}")
                print(f"    actual   : {json.dumps(result, ensure_ascii=False)[:400]}")
                if err:
                    print(f"    error    : {err}")

        print()
        print("=== static routing / coverage checks ===")
        sweep = sweep_static_coverage(problems)
        print(f"tracked files swept: {sweep['tracked_files']}")
        print(f"kind counts: {json.dumps(sweep['kind_counts'], ensure_ascii=False)}")
        print(f"PA-08 push filter ({len(sweep['pa08_push_filter'])}): {sweep['pa08_push_filter']}")
        print(f"disclosed fail-safe residual prefixes: {sweep['failsafe_residual_prefixes']}")
        jobs = {name: CI_JOBS[name].get("if", "(always)") for name in sorted(CI_JOBS)}
        print(f"ci.yml jobs parsed: {json.dumps(jobs)}")
        if problems:
            print(f"\nrouting/coverage problems ({len(problems)}):")
            for p in problems:
                print(f"  - {p}")
        else:
            print("routing/coverage problems: none")

        print()
        print(f"{len(CASES) - case_failed}/{len(CASES)} cases passed; routing/coverage problems: {len(problems)}")
        return 0 if case_failed == 0 and not problems else 1
    finally:
        if args.keep_tmp:
            print(f"kept scenario repo: {tmp}")
        else:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
