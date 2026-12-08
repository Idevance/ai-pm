from pathlib import Path

p1 = Path("crates/pm-application/tests/q10_classify_matrix.rs")
s1 = p1.read_text(encoding="utf-8")
old1 = r'''            "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
             VALUES ($1, $2, $3, 'owner') ON CONFLICT DO NOTHING",
        )
        .bind(tenant)
        .bind(project)
        .bind(pid)
        .execute(pool)
        .await
        .unwrap();'''
new1 = old1 + r'''
        // TEAM-COLLAB：principal 加 fixture-team 成员行（治理闸 = owning Team）。
        sqlx::query(
            "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
             VALUES (core.fixture_team_id($1), $2, $1, 'owner') ON CONFLICT DO NOTHING",
        )
        .bind(tenant)
        .bind(pid)
        .execute(pool)
        .await
        .unwrap();'''
assert old1 in s1, "classify anchor"
s1 = s1.replace(old1, new1, 1)
p1.write_text(s1, encoding="utf-8", newline="\n")

p2 = Path("crates/pm-application/tests/q10_r3_snapshot_check.rs")
s2 = p2.read_text(encoding="utf-8")
old2 = r'''    "INSERT INTO core.project_member (tenant_id, project_id, principal_id, role) \
     VALUES ($1, $2, $3, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(project)
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();'''
new2 = old2.replace(
    "    .unwrap();",
    r"""    .unwrap();
    // TEAM-COLLAB：LEAD 加 fixture-team 成员行（治理闸 = owning Team）。
    sqlx::query(
        "INSERT INTO core.team_member (team_id, principal_id, tenant_id, role) \
         VALUES (core.fixture_team_id($1), $2, $1, 'owner') ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(LEAD)
    .execute(pool)
    .await
    .unwrap();""",
    1,
)
assert old2 in s2, "r3 anchor"
s2 = s2.replace(old2, new2, 1)
p2.write_text(s2, encoding="utf-8", newline="\n")
print("both q10 files patched")
