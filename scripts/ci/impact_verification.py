#!/usr/bin/env python3
"""Automated verification cases for the CI change-impact analysis.

Creates synthetic commits in a temporary shared clone of this repository,
runs scripts/ci/impact_analysis.py against each scenario, and asserts the
expected tier / affected-crate closure / routing flags. Also verifies one
real-history commit.

Run:  python3 scripts/ci/impact_verification.py [--keep-tmp]

Exit code 0 = all cases pass. This is the "验证路径过滤和依赖分析的正确性"
harness required by the tiered-CI task; keep it in sync with
impact_analysis.py rules.
"""

from __future__ import annotations

import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
BASELINE = "1e85c77d75cf145838f1068f3c1850fe07261f3d"  # master at task start

sys.path.insert(0, str(Path(__file__).resolve().parent))
import impact_analysis  # noqa: E402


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


def analyze(clone: Path) -> dict:
    head = git(clone, "rev-parse", "HEAD")
    base = git(clone, "rev-parse", "HEAD~1")
    return impact_analysis.analyze(clone, base, head)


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
        "file": "Cargo.lock",
        "content": "# probe lock touch\n",
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "tier=2（依赖图变化→完整验证）",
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
        "id": "S13-policies-pa07",
        "task_row": "policies 变更 → PA-07 定向回归（自身路径触发），闭包不误判",
        "file": "policies/ci-probe.yaml",
        "expect": lambda r: r["tier"] == 1 and not r["affected_crates"],
        "expect_desc": "tier=1、无 crate 闭包（ci.yml 闭包作业跳过；PA-07 自触发）",
    },
    {
        "id": "H1-real-sdk-commit",
        "task_row": "真实历史：1e85c77d SDK 合并提交（含 Cargo.lock/.github）",
        "history": (BASELINE + "~1", BASELINE),
        "expect": lambda r: r["tier"] == 2,
        "expect_desc": "tier=2",
    },
]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--keep-tmp", action="store_true")
    args = parser.parse_args()

    tmp = Path(tempfile.mkdtemp(prefix="ci-impact-verify-"))
    failed = 0
    try:
        clone = make_scenario_repo(tmp)
        print(f"scenario repo: {clone}")
        print()
        header = f"{'case':<24} {'tier':<5} {'crates':<42} {'fe/db':<6} result"
        print(header)
        print("-" * len(header))
        for case in CASES:
            if "history" in case:
                base, head = case["history"]
                result = impact_analysis.analyze(REPO, base, head)
            else:
                files = case.get("files") or [case["file"]]
                commit_files(clone, files, case.get("content", "// ci tiering probe\n"))
                result = analyze(clone)
                # reset to baseline for next synthetic case; discard first
                # because cargo metadata may rewrite Cargo.lock while probing
                git(clone, "checkout", "--quiet", "--", ".")
                git(clone, "clean", "--quiet", "-fd")
                git(clone, "checkout", "--quiet", "--detach", BASELINE)

            ok = False
            err = ""
            try:
                ok = bool(case["expect"](result))
            except Exception as exc:  # assertion raised
                err = str(exc)
            status = "PASS" if ok else "FAIL"
            if not ok:
                failed += 1
            crates = ",".join(result["affected_crates"])
            if len(crates) > 40:
                crates = crates[:37] + "..."
            print(
                f"{case['id']:<24} {result['tier']:<5} {crates:<42} "
                f"{int(result['frontend'])}/{int(result['needs_db']):<4} {status}"
            )
            if not ok:
                print(f"    task row : {case['task_row']}")
                print(f"    expected : {case['expect_desc']}")
                print(f"    actual   : {json.dumps(result, ensure_ascii=False)[:400]}")
                if err:
                    print(f"    error    : {err}")
        print()
        print(f"{len(CASES) - failed}/{len(CASES)} cases passed")
        return 0 if failed == 0 else 1
    finally:
        if args.keep_tmp:
            print(f"kept scenario repo: {tmp}")
        else:
            shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
