from pathlib import Path

p = Path("apps/pm-api/tests/project_members.rs")
s = p.read_text(encoding="utf-8")

# cross-tenant site: create customer in other tenant
old = r'''    let other_project: Uuid = sqlx::query_scalar(
        "WITH t AS (INSERT INTO core.team (tenant_id, name) VALUES ($1, 'pm-other') RETURNING id) \
          INSERT INTO core.project (tenant_id, customer_id, code, name, team_id) \
          SELECT $1, (SELECT id FROM core.customer WHERE tenant_id = $1 LIMIT 1), 'PM-OTHER', 'PM-OTHER', (SELECT id FROM t) RETURNING id",
    )
    .bind(other_tenant)
    .fetch_one(&pool)
    .await
    .unwrap();'''
new = r'''    let other_project: Uuid = sqlx::query_scalar(
        "WITH c AS ( \
             INSERT INTO core.customer (tenant_id, name) VALUES ($1, 'other-cust') RETURNING id \
         ), t AS ( \
             INSERT INTO core.team (tenant_id, name) VALUES ($1, 'pm-other') RETURNING id \
         ) \
          INSERT INTO core.project (tenant_id, customer_id, code, name, team_id) \
          SELECT $1, (SELECT id FROM c), 'PM-OTHER', 'PM-OTHER', (SELECT id FROM t) RETURNING id",
    )
    .bind(other_tenant)
    .fetch_one(&pool)
    .await
    .unwrap();'''
assert old in s, "cross-tenant anchor"
s = s.replace(old, new, 1)

# revoke test: semantics rewritten for Team-wide
old2 = r'''/// A007：撤销后成员的**下一次请求**即被拒（不等 token 过期）。
#[sqlx::test(migrations = "../../migrations")]
async fn revoke_takes_effect_immediately(pool: PgPool) {
    let w = world(&pool).await;
    let (status, _) = call(
        &w.app,
        "POST",
        &members_uri(w.project_id),
        &token("usr-owner"),
        Some(json!({ "principal_id": w.member_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(project_visible(&w.app, &token("usr-member"), w.project_id).await);

    let (status, body) = call(
        &w.app,
        "DELETE",
        &format!("{}/{}", members_uri(w.project_id), w.member_id),
        &token("usr-owner"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "revoke must succeed: {body}");
    assert_eq!(body["revoked"], json!(true));

    assert!(
        !project_visible(&w.app, &token("usr-member"), w.project_id).await,
        "revoked member must lose project visibility immediately"
    );
    let (status, _) = call(
        &w.app,
        "GET",
        &members_uri(w.project_id),
        &token("usr-member"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);'''

new2 = r'''/// A007（TEAM-COLLAB 修订）：撤销移除的是**责任记录**——普通可见性由 owning
/// Team 成员关系承载，撤销后成员仍可见项目；移除 Team 成员行才移除可见性。
#[sqlx::test(migrations = "../../migrations")]
async fn revoke_takes_effect_immediately(pool: PgPool) {
    let w = world(&pool).await;
    let (status, _) = call(
        &w.app,
        "POST",
        &members_uri(w.project_id),
        &token("usr-owner"),
        Some(json!({ "principal_id": w.member_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(project_visible(&w.app, &token("usr-member"), w.project_id).await);

    let (status, body) = call(
        &w.app,
        "DELETE",
        &format!("{}/{}", members_uri(w.project_id), w.member_id),
        &token("usr-owner"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "revoke must succeed: {body}");
    assert_eq!(body["revoked"], json!(true));

    // 责任行即刻消失；可见性经 Team 成员关系保持。
    assert_eq!(member_row_count(&pool, w.project_id, w.member_id).await, 0);
    assert!(
        project_visible(&w.app, &token("usr-member"), w.project_id).await,
        "team membership keeps ordinary visibility after responsibility revoke"
    );
    let (status, _) = call(
        &w.app,
        "GET",
        &members_uri(w.project_id),
        &token("usr-member"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Team 成员行移除 → 可见性立即失效（下一请求即拒，不等 token 过期）。
    sqlx::query("DELETE FROM core.team_member WHERE team_id = $1 AND principal_id = $2")
        .bind(w.team_id)
        .bind(w.member_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        !project_visible(&w.app, &token("usr-member"), w.project_id).await,
        "removed team member must lose project visibility immediately"
    );
    let (status, _) = call(
        &w.app,
        "GET",
        &members_uri(w.project_id),
        &token("usr-member"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);'''

assert old2 in s, "revoke anchor"
s = s.replace(old2, new2, 1)
p.write_text(s, encoding="utf-8", newline="\n")
print("both patched")
