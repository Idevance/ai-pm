from pathlib import Path

OLD = r"""    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'member')",
    )
    .bind(tenant_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    principal
}"""

NEW = r"""    sqlx::query(
        "INSERT INTO core.tenant_member (tenant_id, principal_id, role) \
         VALUES ($1, $2, 'member')",
    )
    .bind(tenant_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    // TEAM-COLLAB：主体加 fixture-team 成员行（普通可见性边界 = owning Team）。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, 'member') ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(principal)
    .execute(pool)
    .await
    .unwrap();
    principal
}"""

FILES = [
    "apps/pm-api/tests/task_dependencies.rs",
    "apps/pm-api/tests/security_p0_regression.rs",
    "apps/pm-api/tests/pm_runs.rs",
]
for name in FILES:
    p = Path(name)
    s = p.read_text(encoding="utf-8")
    if "INSERT INTO core.team_member" in s:
        print(name, "skip (already has team rows)")
        continue
    n = s.count(OLD)
    if n:
        s = s.replace(OLD, NEW)
        p.write_text(s, encoding="utf-8", newline="\n")
        print(name, f"patched {n} site(s)")
    else:
        print(name, "shape differs")
