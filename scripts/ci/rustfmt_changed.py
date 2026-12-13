#!/usr/bin/env python3
"""Run `rustfmt --check` on the .rs files changed in a commit range.

Same per-edition grouping semantics as the PA-08 "Check Rust formatting for
changed files" step (kept byte-compatible in behavior; PA-08 retains its
inline copy until an owner-approved cleanup unifies them).

Usage:
  python3 scripts/ci/rustfmt_changed.py --base <sha> --head <sha> [--repo .]

Fails (exit 1) if any changed .rs file is not properly formatted.
"""

from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path


def run_git(repo: Path, *args: str) -> str:
    proc = subprocess.run(["git", "-C", str(repo), *args], capture_output=True, text=True, encoding="utf-8", errors="replace")
    if proc.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} failed: {proc.stderr.strip()}")
    return proc.stdout


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", default=".")
    parser.add_argument("--base", required=True)
    parser.add_argument("--head", required=True)
    args = parser.parse_args()

    repo = Path(args.repo).resolve()
    base = run_git(repo, "merge-base", args.base, args.head).strip()
    files = [
        f
        for f in run_git(repo, "diff", "--diff-filter=ACMR", "--name-only", base, args.head).splitlines()
        if f.endswith(".rs")
    ]
    if not files:
        print("No changed Rust files.")
        return 0

    meta = json.loads(
        subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=str(repo), text=True)
    )
    root = Path(meta["workspace_root"])
    pkgs = sorted(
        ((Path(p["manifest_path"]).parent.as_posix(), p["edition"]) for p in meta["packages"]),
        key=lambda item: len(item[0]),
        reverse=True,
    )
    by_edition: dict[str, list[str]] = {}
    for rel in files:
        abs_path = (root / rel).as_posix()
        edition = "2021"
        for pkg_dir, pkg_edition in pkgs:
            pkg_dir_abs = pkg_dir if os.path.isabs(pkg_dir) else (root / pkg_dir).as_posix()
            if abs_path == pkg_dir_abs or abs_path.startswith(pkg_dir_abs + "/"):
                edition = pkg_edition
                break
        by_edition.setdefault(edition, []).append(rel)

    for edition in sorted(by_edition):
        group = by_edition[edition]
        print(f"rustfmt --edition {edition} ({len(group)} file(s))")
        subprocess.check_call(
            [
                "rustfmt",
                "--edition",
                edition,
                "--check",
                "--config",
                "skip_children=true,reorder_modules=false",
                *group,
            ],
            cwd=str(root),
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
