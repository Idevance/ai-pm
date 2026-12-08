"""Replace inline fixture-team literal in direct core.project INSERTs with
core.fixture_team_id(<tenant expr>), where <tenant expr> is the placeholder /
literal found at the tenant_id column position in the same statement.
Also handles INSERT..SELECT forms that select a tenant column.
"""
from pathlib import Path
import re

ROOTS = [Path("crates"), Path("apps")]
LIT = "'00000000-0000-0000-0000-000000007ea1'"

stmt_re = re.compile(
    r"INSERT INTO core\.project\s*\(([^)]*?)\)[\s\\]*VALUES[\s\\]*\(([^)]*?)\)", re.S)
sel_re = re.compile(
    r"INSERT INTO core\.project\s*\(([^)]*?)\)[\s\\]*SELECT([\s\S]*?)(FROM\s+core\.project)",
    re.I)


def split_values(values: str):
    parts, depth, cur = [], 0, []
    for ch in values:
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        if ch == "," and depth == 0:
            parts.append("".join(cur).strip())
            cur = []
        else:
            cur.append(ch)
    tail = "".join(cur).strip()
    if tail:
        parts.append(tail)
    return parts


total = 0
for root in ROOTS:
    for p in root.rglob("*.rs"):
        s = p.read_text(encoding="utf-8")
        orig = s
        # VALUES form
        for m in list(stmt_re.finditer(s)):
            cols = [c.strip() for c in m.group(1).split(",")]
            vals = split_values(m.group(2))
            if "team_id" not in cols:
                continue
            ti = cols.index("tenant_id")
            if ti >= len(vals):
                continue
            tv = vals[ti]
            vi = cols.index("team_id")
            if vals[vi].strip() != LIT:
                continue
            tenant_expr = tv
            vals[vi] = f"core.fixture_team_id({tenant_expr})"
            new = (
                "INSERT INTO core.project ("
                + ", ".join(cols)
                + ") VALUES ("
                + ", ".join(vals)
                + ")"
            )
            s = s[: m.start()] + new + s[m.end():]
            total += 1
        # INSERT..SELECT form (tenant selected as a column)
        def sel_repl(m):
            nonlocal total
            cols = [c.strip() for c in m.group(1).split(",")]
            select_body = m.group(2)
            if "team_id" not in cols:
                return m.group(0)
            if LIT not in select_body:
                return m.group(0)
            total += 1
            return m.group(0).replace(LIT, "core.fixture_team_id(tenant_id)")
        s = sel_re.sub(sel_repl, s)
        if s != orig:
            p.write_text(s, encoding="utf-8", newline="\n")
print("rewritten:", total)
