#!/usr/bin/env python3
"""CI change-impact analysis for the ai-pm workspace.

Computes the CI tier (0=docs-only, 1=impact-scoped, 2=full) for a commit
range, the affected workspace-crate closure (reverse dependency closure,
including dev-dependency edges), and job-routing flags. Consumed by
.github/workflows/ci.yml to decide which verification jobs run on a pull
request. Full coverage (tier 2) is preserved for high-risk paths, CI/workflow
changes, and anything unrecognized; full-workspace verification always runs
post-merge on master push (PA-08 push trigger unchanged).

Design contract: dev-ai-om docs/dev/architecture/ai-pm-ci-tiered-testing.md.
Fail-safe rule: when impact cannot be determined, widen (tier 2), never narrow.

Standard library only. Usage:
  python3 scripts/ci/impact_analysis.py --base <sha> --head <sha> \
      [--format text|github|json] [--summary-file <path>]
"""

from __future__ import annotations

import argparse
import fnmatch
import json
import subprocess
import sys
from pathlib import Path, PurePosixPath

# ---------------------------------------------------------------------------
# Path rules. Evaluated in order; the first matching rule decides the tier
# contribution of a file. Frontend and gate-script flags are additive.
# ---------------------------------------------------------------------------

TIER2_ROOT_FILES = ("Cargo.toml", "Cargo.lock", "Dockerfile")
TIER2_PATTERNS = ("rust-toolchain", "rust-toolchain.toml", "docker-compose")
TIER2_PREFIXES = (
    ".github/",
    ".cargo/",
    "migrations/",
    "services/",
    "skills/",
    "test-case/",
    "tools/",
    "infrastructure/",
)
# Closure width at which the sharded full suite is both more thorough and
# faster (4 parallel shards) than a single-job closure test run.
WIDE_CLOSURE_ESCALATION = 6
TIER1_PREFIXES = ("crates/", "apps/")
# AI-lead policy: targeted regression is owned by PA-07 (self-triggered paths).
TIER1_NO_CRATE_PREFIXES = ("policies/",)
DOCS_ONLY_SUFFIXES = (".md", ".markdown", ".txt", ".svg", ".png", ".jpg", ".gif")

FRONTEND_PREFIX = "ai-frontend/"
# Frontend gate scripts live at repo-root scripts/ and are executed by the
# frontend CI job (check:prism-tokens / check:i18n / check:viz).
FRONTEND_SCRIPTS = (
    "scripts/check-prism-tokens.js",
    "scripts/check-i18n-namespace.js",
    "scripts/check-i18n-hardcode.js",
    "scripts/check-viz.sh",
    "scripts/i18n-hardcode-baseline.json",
)
CI_SCRIPTS_PREFIX = "scripts/ci/"
# Local-only test tooling and documentation; not executed by CI, so a change
# here does not alter CI verification scope.
NEUTRAL_PREFIXES = ("scripts/", "docs/")

# Permission/audit/auth-sensitive source paths must trigger full verification
# (high-risk changes keep full coverage).
SECURITY_TOKENS = ("audit", "auth", "permission", "security", "iam", "credential")

TIER_NAMES = {0: "docs-only", 1: "impact", 2: "full"}


def run_git(repo: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", "-C", str(repo), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr.strip()}")
    return proc.stdout


def merge_base(repo: Path, base: str, head: str) -> str:
    return run_git(repo, "merge-base", base, head).strip()


def changed_files(repo: Path, base: str, head: str) -> list[str]:
    out = run_git(repo, "diff", "--name-only", "--diff-filter=ACMRDT", "-z", base, head)
    return [f for f in out.split("\0") if f]


def load_workspace(repo: Path) -> tuple[dict[str, str], dict[str, set[str]]]:
    """Return (crate -> repo-relative dir prefix, crate -> set of workspace
    crates that depend on it). Dev-dependency edges included: a dev-dep change
    recompiles and re-runs the dependent's test suite (contract tests)."""
    meta = cargo_metadata(repo, no_deps=True)
    members = {p["name"]: p for p in meta["packages"]}
    root = Path(meta["workspace_root"]).as_posix()

    prefixes: dict[str, str] = {}
    for name, pkg in members.items():
        manifest_dir = Path(pkg["manifest_path"]).as_posix()
        manifest_dir = manifest_dir[: manifest_dir.rfind("/")]
        rel = manifest_dir[len(root) + 1:] if manifest_dir.startswith(root + "/") else manifest_dir
        prefixes[name] = rel

    edges: dict[str, set[str]] = {name: set() for name in members}
    full = cargo_metadata(repo, no_deps=False)
    member_names = set(members)
    for pkg in full["packages"]:
        dependent = pkg["name"]
        if dependent not in member_names:
            continue
        for dep in pkg["dependencies"]:
            dep_name = dep.get("name")
            if dep_name in member_names and dep_name != dependent:
                edges[dep_name].add(dependent)
    return prefixes, edges


def cargo_metadata(repo: Path, no_deps: bool) -> dict:
    cmd = ["cargo", "metadata", "--format-version", "1"]
    if no_deps:
        cmd.append("--no-deps")
    proc = subprocess.run(
        cmd,
        cwd=str(repo),
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise RuntimeError(f"cargo metadata failed: {proc.stderr.strip()[:400]}")
    return json.loads(proc.stdout)


def reverse_closure(changed_crates: set[str], edges: dict[str, set[str]]) -> set[str]:
    closure = set(changed_crates)
    frontier = set(changed_crates)
    while frontier:
        nxt = set()
        for crate in frontier:
            for dependent in edges.get(crate, ()):
                if dependent not in closure:
                    closure.add(dependent)
                    nxt.add(dependent)
        frontier = nxt
    return closure


def crates_needing_db(repo: Path, crates: list[str], prefixes: dict[str, str]) -> set[str]:
    """Crates whose tests use #[sqlx::test] (need a PostgreSQL service)."""
    need_db = set()
    for crate in crates:
        root = Path(repo, prefixes[crate])
        for target in (root / "tests", root / "src"):
            if target.is_dir() and subprocess.run(
                ["grep", "-rq", "sqlx::test", str(target)], capture_output=True
            ).returncode == 0:
                need_db.add(crate)
                break
    return need_db


def resolve_crate(path: str, prefixes: dict[str, str]) -> str | None:
    best: str | None = None
    best_len = -1
    for crate, prefix in prefixes.items():
        pfx = prefix + "/"
        if path.startswith(pfx) and len(prefix) > best_len:
            best, best_len = crate, len(prefix)
    return best


def analyze(repo: Path, base: str, head: str) -> dict:
    mb = merge_base(repo, base, head)
    files = changed_files(repo, mb, head)
    prefixes, edges = load_workspace(repo)

    tier = 0
    flags = {"frontend": False}
    reasons: list[str] = []
    changed_crates: set[str] = set()
    orphans: list[str] = []

    for f in files:
        posix = PurePosixPath(f).as_posix()

        if posix in TIER2_ROOT_FILES or any(fnmatch.fnmatch(posix, pat + "*") for pat in ("rust-toolchain",)):
            tier = max(tier, 2)
            reasons.append(f"workspace-level file: {posix}")
            continue
        if any(posix.startswith(p) for p in TIER2_PREFIXES):
            tier = max(tier, 2)
            reasons.append(f"high-risk path: {posix}")
            continue
        if posix in FRONTEND_SCRIPTS:
            flags["frontend"] = True
            reasons.append(f"frontend gate script: {posix}")
            continue
        if posix.startswith(CI_SCRIPTS_PREFIX):
            tier = max(tier, 2)
            reasons.append(f"CI tooling changed: {posix}")
            continue
        if posix.startswith(FRONTEND_PREFIX):
            flags["frontend"] = True
            reasons.append(f"frontend source: {posix}")
            continue
        if posix.startswith(TIER1_NO_CRATE_PREFIXES):
            tier = max(tier, 1)
            reasons.append(f"policy rule source (PA-07 targeted regression self-triggers): {posix}")
            continue
        if posix.startswith(TIER1_PREFIXES):
            crate = resolve_crate(posix, prefixes)
            if crate is None:
                orphans.append(posix)
            else:
                changed_crates.add(crate)
            continue
        if any(posix.startswith(p) for p in NEUTRAL_PREFIXES):
            reasons.append(f"local tooling/docs (no CI scope change): {posix}")
            continue
        # Root-level docs/assets (README.md, plan.md, ...) without any other
        # scope; files with a directory component in unknown locations are
        # NOT covered by this rule and fall through to fail-safe.
        if "/" not in posix and posix.lower().endswith(DOCS_ONLY_SUFFIXES):
            reasons.append(f"root docs/asset: {posix}")
            continue
        # Unknown path — fail safe.
        tier = max(tier, 2)
        reasons.append(f"unrecognized path — widening to full: {posix}")

    if orphans:
        tier = max(tier, 2)
        reasons.append("crate layout change (new/removed member or non-member path) — widening to full: " + ", ".join(orphans[:5]))

    closure: set[str] = set()
    db_crates: set[str] = set()
    if changed_crates:
        closure = reverse_closure(changed_crates, edges)
        db_crates = crates_needing_db(repo, sorted(closure), prefixes)
        reasons.append(
            "dependency closure: {" + ", ".join(sorted(changed_crates))
            + "} -> affected {" + ", ".join(sorted(closure)) + "}"
        )
        tier = max(tier, 1)

    # Permission/audit/auth-sensitive source widens to full verification.
    if tier == 1:
        sensitive = [
            f for f in files
            if f.startswith(("crates/", "apps/"))
            and any(tok in f.lower() for tok in SECURITY_TOKENS)
            and f.lower().endswith((".rs", ".sql", ".yaml", ".yml"))
        ]
        if sensitive:
            tier = 2
            reasons.append("permission/audit/auth-sensitive source changed — full verification: " + ", ".join(sensitive[:6]))

    # Wide closure: the sharded full suite covers more and finishes sooner
    # than a single-job closure run.
    if tier == 1 and len(closure) >= WIDE_CLOSURE_ESCALATION:
        tier = 2
        reasons.append(
            f"wide closure ({len(closure)} crates >= {WIDE_CLOSURE_ESCALATION}) — sharded full suite is faster and broader"
        )

    needs_db = bool(db_crates)
    needs_windows = tier == 1 and bool(closure)

    return {
        "tier": tier,
        "tier_name": TIER_NAMES[tier],
        "merge_base": mb,
        "changed_files": len(files),
        "changed_crates": sorted(changed_crates),
        "affected_crates": sorted(closure),
        "db_crates": sorted(db_crates),
        "frontend": flags["frontend"],
        "needs_db": needs_db,
        "needs_windows": needs_windows,
        "reasons": reasons,
    }


def write_summary(path: str, result: dict) -> None:
    tier = result["tier"]
    lines = ["## CI 变更影响分析（triage）", ""]
    lines.append(f"- **Tier: {tier} — {result['tier_name']}**")
    lines.append(f"- 变更文件数（vs merge-base `{result['merge_base'][:10]}`）: {result['changed_files']}")
    if result["changed_crates"]:
        lines.append(f"- 直接变更 crate: {', '.join(result['changed_crates'])}")
    if result["affected_crates"]:
        lines.append(f"- 受影响闭包（反向依赖，含 dev-deps）: {', '.join(result['affected_crates'])}")
    if result["db_crates"]:
        lines.append(f"- 需要 PostgreSQL 的受影响 crate: {', '.join(result['db_crates'])}")
    lines.append(f"- 前端受影响: {'是' if result['frontend'] else '否'}")
    lines.append("")
    lines.append("### 决策")
    if tier == 2:
        lines.append("- 本 PR 立即执行完整验证：ci.yml 通过 reusable workflow 调用 PA-08 全 workspace 门禁（check/clippy/archive + 4 shard 全量测试 + doctests + Windows）。")
        lines.append("- ci.yml 的 impact 作业跳过，因为完整套件已在运行。")
    elif tier == 1:
        lines.append("- 本 PR 执行：fmt 变更文件检查 + 受影响闭包的 check/clippy + 闭包全量测试 + Windows 闭包编译检查。")
        if result["frontend"]:
            lines.append("- 前端受影响：由独立 Frontend CI workflow 按路径触发（不依赖本 workflow 的 tier/job）。")
        lines.append("- 延后至合并后 master push 执行（PA-08 push 触发，保持不变）：全 workspace 分片测试、全量 doctests、全量 clippy、promtool/迁移唯一性门禁。")
        lines.append("- 发布前必须具备 master 全量绿 + Release 回归，完整覆盖不因分级而减少。")
    else:
        lines.append("- 无 Rust 验证作业需要运行（docs-only 或空变更）。")
        if result["frontend"]:
            lines.append("- 前端受影响：独立 Frontend CI workflow 按路径触发。")
    lines.append("")
    lines.append("### 判定依据")
    for r in result["reasons"]:
        lines.append(f"- {r}")
    lines.append("")
    lines.append("Fail-safe：无法识别的影响一律放宽为 full（tier 2）。")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default=".", help="repository working tree")
    parser.add_argument("--base", required=True, help="base commit (PR base or push parent)")
    parser.add_argument("--head", required=True, help="head commit")
    parser.add_argument("--format", choices=("text", "github", "json"), default="text")
    parser.add_argument("--summary-file", help="write a markdown job summary here")
    args = parser.parse_args()

    repo = Path(args.repo).resolve()
    result = analyze(repo, args.base, args.head)

    if args.format == "json":
        print(json.dumps(result, indent=2))
    elif args.format == "github":
        print(
            "\n".join(
                [
                    f"tier={result['tier']}",
                    f"crates={' '.join(result['affected_crates'])}",
                    f"frontend={'1' if result['frontend'] else '0'}",
                    f"db={'1' if result['needs_db'] else '0'}",
                    f"windows={'1' if result['needs_windows'] else '0'}",
                ]
            )
        )
        if args.summary_file:
            write_summary(args.summary_file, result)
    else:
        print(json.dumps(result, indent=2))
        if args.summary_file:
            write_summary(args.summary_file, result)
    return 0


if __name__ == "__main__":
    sys.exit(main())
