use app::models::{Field, Resource, Role, User};
use app::support::authz::{
    self, Action, AuthzError, Check, Claims, CompareOp, Expected, FilterMatch, SqlFilter, apply_checks, filters_to_sql,
    parse_checks, parse_filters, resolve_for_user, row_matches,
};
use laravel::testing::prelude::*;
use serde_json::{Map, json};

#[laravel::test]
async fn resolve_unions_fields_and_ors_filters_across_roles(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    let owner = Role::factory().state(|role, _| role.name("owner")).create().await?;
    let member = Role::factory().state(|role, _| role.name("member")).create().await?;

    user.assign_role(&owner).await?;
    user.assign_role(&member).await?;

    owner
        .give_permission_to(
            &resource,
            Action::Read,
            vec!["title".to_string(), "body".to_string()],
            Some(json!([{ "field": "author_id", "operator": "eq", "claim": "id" }])),
            None,
            None,
        )
        .await?;

    member
        .give_permission_to(
            &resource,
            Action::Read,
            vec!["title".to_string(), "status".to_string()],
            Some(json!([{ "field": "published", "operator": "eq", "value": true }])),
            None,
            None,
        )
        .await?;

    let resolved = resolve_for_user(&user, resource.id, Action::Read)
        .await?
        .expect("should resolve");

    assert_eq!(resolved.fields, vec!["body", "status", "title"]);

    Ok(())
}

#[laravel::test]
async fn an_all_fields_grant_resolves_to_every_bound_field(_app: Application) -> laravel::Result<()> {
    let user = User::factory().create().await?;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    user.assign_role(&role).await?;

    for name in ["title", "body"] {
        let name = name.to_string();
        let field = Field::factory()
            .state(move |field, _| field.name(name.clone()))
            .create()
            .await?;
        resource.fields().attach(&field).await?;
    }

    role.give_permission_to(&resource, Action::Read, vec!["*".to_string()], None, None, None)
        .await?;

    let resolved = resolve_for_user(&user, resource.id, Action::Read)
        .await?
        .expect("should resolve");

    assert_eq!(resolved.fields, vec!["body".to_string(), "title".to_string()]);

    Ok(())
}

#[laravel::test]
async fn apply_checks_injects_claim_values_on_create(_app: Application) -> laravel::Result<()> {
    let checks = parse_checks(&json!([
        { "field": "author_id", "operator": "eq", "claim": "id" },
        { "field": "status", "operator": "in", "values": ["draft", "published"] }
    ]))
    .unwrap();

    let claims = Claims {
        id: Some("42".to_string()),
    };

    let mut attributes = Map::from_iter([
        ("title".to_string(), json!("Hello")),
        ("author_id".to_string(), json!("spoofed")),
        ("status".to_string(), json!("draft")),
    ]);

    apply_checks(
        &mut attributes,
        &checks,
        &claims,
        Some(&["title", "author_id", "status"]),
    )
    .unwrap();

    assert_eq!(attributes.get("author_id"), Some(&json!("42")));
    assert_eq!(attributes.get("status"), Some(&json!("draft")));

    attributes.insert("status".to_string(), json!("archived"));
    let err = apply_checks(&mut attributes, &checks, &claims, Some(&["status"])).unwrap_err();

    assert!(matches!(
        err,
        authz::ApplyChecksError::ForbiddenValue { field } if field == "status"
    ));

    Ok(())
}

#[laravel::test]
async fn row_matches_and_filters_to_sql_honor_eq_claim(_app: Application) -> laravel::Result<()> {
    let filters = parse_filters(&json!([
        { "field": "author_id", "operator": "eq", "claim": "id" }
    ]))
    .unwrap();

    let claims = Claims {
        id: Some("7".to_string()),
    };

    assert_eq!(
        row_matches(&filters, &json!({ "data": { "author_id": "7" } }), &claims),
        FilterMatch::Allow
    );
    assert_eq!(
        row_matches(&filters, &json!({ "data": { "author_id": "9" } }), &claims),
        FilterMatch::Deny
    );

    match filters_to_sql(&filters, &claims) {
        SqlFilter::Clause { sql, binds } => {
            assert!(sql.contains("data->>'author_id'"));
            assert!(sql.contains('='));
            assert_eq!(binds, vec![json!("7")]);
        }
        other => panic!("expected clause, got {other:?}"),
    }

    Ok(())
}

#[laravel::test]
async fn parse_filters_rejects_nested_or_and_unknown_claims(_app: Application) -> laravel::Result<()> {
    let nested = parse_filters(&json!([{
        "operator": "_or",
        "filters": [{
            "operator": "_or",
            "filters": [{ "field": "a", "operator": "eq", "value": 1 }]
        }]
    }]));
    assert_eq!(nested, Err(AuthzError::NestedOr));

    let unknown = parse_filters(&json!([
        { "field": "author_id", "operator": "eq", "claim": "email" }
    ]));
    assert_eq!(unknown, Err(AuthzError::UnknownClaim("email".to_string())));

    let parsed = parse_filters(&json!([{
        "operator": "_or",
        "filters": [
            { "field": "owner_id", "operator": "eq", "claim": "id" },
            {
                "field": "id",
                "operator": "in",
                "claim": "id",
                "refTable": {
                    "table": "memberships",
                    "field": "list_id",
                    "claimField": "user_id"
                }
            }
        ]
    }]))
    .unwrap();

    assert_eq!(parsed.len(), 1);
    match &parsed[0] {
        authz::Filter::Or(arms) => {
            assert_eq!(arms.len(), 2);
            match &arms[0] {
                authz::Filter::Compare { op, expected, .. } => {
                    assert_eq!(*op, CompareOp::Eq);
                    assert_eq!(expected, &Expected::Claim("id".to_string()));
                }
                other => panic!("unexpected arm: {other:?}"),
            }
            match &arms[1] {
                authz::Filter::InRef { .. } => {}
                other => panic!("unexpected arm: {other:?}"),
            }
        }
        other => panic!("expected or group: {other:?}"),
    }

    let checks = parse_checks(&json!([
        { "field": "status", "operator": "eq", "value": "draft" }
    ]))
    .unwrap();
    assert!(matches!(checks[0], Check::Eq { .. }));

    Ok(())
}

#[laravel::test]
async fn unresolved_claim_makes_filters_match_none(_app: Application) -> laravel::Result<()> {
    let filters = parse_filters(&json!([
        { "field": "author_id", "operator": "eq", "claim": "id" }
    ]))
    .unwrap();

    let claims = Claims { id: None };

    assert_eq!(
        row_matches(&filters, &json!({ "data": { "author_id": "7" } }), &claims),
        FilterMatch::Deny
    );
    assert_eq!(filters_to_sql(&filters, &claims), SqlFilter::MatchNone);

    Ok(())
}
