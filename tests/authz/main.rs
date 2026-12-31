use std::sync::Arc;

use app::jobs::ProcessResource;
use app::models::{Field, Resource, Role, User};
use app::support::api::query::{ListQuery, MAX_LIMIT};
use app::support::api::sql;
use app::support::authz::{
    self, Action, AuthzError, Check, Claims, CompareOp, Expected, FilterMatch, SqlFilter, apply_checks, filters_to_sql,
    parse_checks, parse_filters, resolve_for_user, row_matches,
};
use app::support::registry::{Registry, ResourceDef};
use laravel::db;
use laravel::str::{Uuid, uuid7};
use laravel::testing::prelude::*;
use serde_json::{Map, Value, json};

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
            assert_eq!(binds, vec![json!("7"), json!("7")]);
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

/// Stored rows that the same rules run over twice: by PostgreSQL and by `row_matches`.
struct Rows {
    resource: Arc<ResourceDef>,
    rows: Vec<(Uuid, Value)>,
}

impl Rows {
    /// Store each `(created_at, data)` pair in a new resource's table.
    async fn store(app: &Application, rows: Vec<(&str, Value)>) -> laravel::Result<Self> {
        let resource = Resource::factory()
            .state(|resource, _| resource.name("readings"))
            .create()
            .await?;
        app.job(ProcessResource { resource }).await.assert_succeeded();

        let mut stored = Vec::with_capacity(rows.len());

        for (created_at, data) in rows {
            let id = uuid7();
            db::default_connection()?
                .query(
                    "INSERT INTO readings (id, data, created_at, updated_at) \
                     VALUES ($1, $2, $3::text::timestamptz, $3::text::timestamptz)",
                )
                .bind(id)
                .bind(data.clone())
                .bind(created_at.to_string())
                .insert()
                .await?;
            stored.push((id, json!({ "id": id, "created_at": created_at, "data": data })));
        }

        let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;

        Ok(Self {
            resource: snapshot.resource("readings").expect("readings is registered"),
            rows: stored,
        })
    }

    /// Store one row per value, each in a field named `value`, plus a row without the field.
    async fn of_values(app: &Application, values: &[Value]) -> laravel::Result<Self> {
        let rows = values
            .iter()
            .map(|value| json!({ "value": value }))
            .chain([json!({})])
            .map(|data| ("2026-01-15T10:30:00Z", data))
            .collect();

        Self::store(app, rows).await
    }

    async fn admitted_by_sql(&self, filters: &Value, claims: &Claims) -> laravel::Result<Vec<Value>> {
        let filters = parse_filters(filters).expect("filters parse");
        let query = ListQuery {
            filters: Vec::new(),
            sort: None,
            limit: MAX_LIMIT,
            offset: 0,
            fields: Vec::new(),
            reveal: false,
            search_any: Vec::new(),
        };
        let found = sql::list(&self.resource, &query, &filters, claims)
            .query()?
            .select()
            .await?
            .iter()
            .map(|row| row.try_get::<Option<Uuid>>("id"))
            .collect::<Result<Vec<_>, _>>()?;

        Ok(self.data_where(|id, _| found.contains(&Some(id))))
    }

    fn admitted_in_memory(&self, filters: &Value, claims: &Claims) -> Vec<Value> {
        let filters = parse_filters(filters).expect("filters parse");

        self.data_where(|_, row| row_matches(&filters, row, claims) == FilterMatch::Allow)
    }

    fn data_where(&self, admits: impl Fn(Uuid, &Value) -> bool) -> Vec<Value> {
        self.rows
            .iter()
            .filter(|(id, row)| admits(*id, row))
            .map(|(_, row)| row["data"].clone())
            .collect()
    }

    /// Both paths admit exactly the rows whose `value` is listed.
    async fn assert_admits(&self, filters: Value, claims: &Claims, values: &[Value]) -> laravel::Result<()> {
        let expected = values.iter().map(|value| json!({ "value": value })).collect::<Vec<_>>();
        self.assert_admits_data(filters, claims, &expected).await
    }

    /// Both paths admit exactly these stored `data` objects, including a missing field as `{}`.
    async fn assert_admits_data(&self, filters: Value, claims: &Claims, expected: &[Value]) -> laravel::Result<()> {
        assert_eq!(
            self.admitted_by_sql(&filters, claims).await?,
            expected,
            "SQL: {filters}"
        );
        assert_eq!(self.admitted_in_memory(&filters, claims), expected, "memory: {filters}");

        Ok(())
    }
}

/// Every kind of stored value, numbers first and in ascending order.
fn mixed_values() -> Vec<Value> {
    vec![
        json!(-12),
        json!(-3),
        json!(0),
        json!(900),
        json!(4999.5),
        json!(5000),
        json!(12000),
        json!(9_007_199_254_740_992_u64),
        json!(9_007_199_254_740_993_u64),
        json!(1e20),
        json!(""),
        json!("12000"),
        json!("1e400"),
        json!("900"),
        json!("NaN"),
        json!("inf"),
        json!("abc"),
        json!(true),
        json!([1]),
        json!({ "a": 1 }),
        Value::Null,
    ]
}

#[laravel::test]
async fn numeric_ordering_rules_compare_stored_numbers_by_value(app: Application) -> laravel::Result<()> {
    let values = mixed_values();
    let numbers = &values[..10];
    let rows = Rows::of_values(&app, &values).await?;

    for (operator, limit, expected) in [
        ("lte", json!(5000), &numbers[..6]),
        ("lt", json!(5000), &numbers[..5]),
        ("gt", json!(5000), &numbers[6..]),
        ("gte", json!(5000), &numbers[5..]),
        ("lte", json!(5000.0), &numbers[..6]),
        ("gte", json!(4999.5), &numbers[4..]),
        ("lt", json!(4999.51), &numbers[..5]),
        ("lte", json!(-3), &numbers[..2]),
        ("gt", json!(-12), &numbers[1..]),
        ("gte", json!(-0.0), &numbers[2..]),
        ("lt", json!(1e3), &numbers[..4]),
        ("gt", json!(1e-7), &numbers[3..]),
        ("lte", json!(9_007_199_254_740_992_u64), &numbers[..8]),
        ("gt", json!(9_007_199_254_740_992_u64), &numbers[8..]),
        ("gte", json!(1e20), &numbers[9..]),
        ("lt", json!(1e300), numbers),
    ] {
        rows.assert_admits(
            json!([{ "field": "value", "operator": operator, "value": limit }]),
            &Claims::default(),
            expected,
        )
        .await?;
    }

    Ok(())
}

#[laravel::test]
async fn quoted_rule_values_and_claims_compare_with_values_of_the_same_type(app: Application) -> laravel::Result<()> {
    let values = mixed_values();
    let rows = Rows::of_values(&app, &values).await?;
    let claims = Claims {
        id: Some("5000".to_string()),
    };
    let numbers_then_text = [&values[..6], &values[10..13]].concat();

    for expected in [json!({ "value": "5000" }), json!({ "claim": "id" })] {
        let mut filter = json!({ "field": "value", "operator": "lte" });
        filter
            .as_object_mut()
            .expect("object")
            .extend(expected.as_object().expect("object").clone());

        rows.assert_admits(json!([filter]), &claims, &numbers_then_text).await?;
    }

    for (operator, value, expected) in [
        ("lte", json!("zzz"), &values[10..18]),
        ("lte", json!("1e400"), &values[10..13]),
        ("gte", json!(true), &values[17..18]),
        ("lte", Value::Null, &[]),
        ("lte", json!([1]), &[]),
        ("gte", json!({ "a": 1 }), &[]),
    ] {
        rows.assert_admits(
            json!([{ "field": "value", "operator": operator, "value": value }]),
            &claims,
            expected,
        )
        .await?;
    }

    rows.assert_admits(
        json!([{ "operator": "_or", "filters": [
            { "field": "value", "operator": "lte", "value": "5000" },
            { "field": "value", "operator": "eq", "value": "abc" },
        ] }]),
        &claims,
        &[numbers_then_text, vec![json!("abc")]].concat(),
    )
    .await?;

    Ok(())
}

#[laravel::test]
async fn rule_values_that_only_look_numeric_never_admit_numbers(app: Application) -> laravel::Result<()> {
    let rows = Rows::of_values(&app, &mixed_values()[..10]).await?;

    for value in [
        "NaN",
        "inf",
        "-inf",
        "Infinity",
        "+5",
        "5.",
        ".5",
        " 5",
        "0x10",
        "1_000",
        "0e99999999999",
        "",
    ] {
        for operator in ["gt", "gte", "lt", "lte"] {
            rows.assert_admits(
                json!([{ "field": "value", "operator": operator, "value": value }]),
                &Claims::default(),
                &[],
            )
            .await?;
        }
    }

    Ok(())
}

#[laravel::test]
async fn dates_and_system_timestamps_keep_ordering_as_text(app: Application) -> laravel::Result<()> {
    let old = json!({ "published_on": "2025-12-31" });
    let new = json!({ "published_on": "2026-02-01" });
    let rows = Rows::store(
        &app,
        vec![
            ("2025-12-31T23:59:59Z", old.clone()),
            ("2026-01-15T10:30:00Z", new.clone()),
        ],
    )
    .await?;

    for (field, operator, value, expected) in [
        ("published_on", "gte", json!("2026-01-01"), &new),
        ("published_on", "gte", json!("2026"), &new),
        ("published_on", "lt", json!("2026-01-01"), &old),
        ("created_at", "gte", json!("2026-01-01T00:00:00Z"), &new),
        ("created_at", "lt", json!("2026-01-01T00:00:00Z"), &old),
        ("created_at", "gte", json!("2026"), &new),
        ("created_at", "gte", json!(2026), &new),
    ] {
        let filters = json!([{ "field": field, "operator": operator, "value": value }]);
        let claims = Claims::default();

        assert_eq!(
            rows.admitted_by_sql(&filters, &claims).await?,
            std::slice::from_ref(expected),
            "SQL: {filters}"
        );
        assert_eq!(
            rows.admitted_in_memory(&filters, &claims),
            std::slice::from_ref(expected),
            "memory: {filters}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn equality_rules_treat_differently_written_numbers_as_one(app: Application) -> laravel::Result<()> {
    let present = vec![
        json!(5),
        json!(5.0),
        json!(-5),
        json!(0),
        json!(-0.0),
        json!(0.5),
        json!(1e20),
        json!(9_007_199_254_740_992_u64),
        json!(9_007_199_254_740_993_u64),
        json!("5"),
        json!("5.0"),
        json!("abc"),
        json!("true"),
        json!(""),
        json!(true),
        json!(false),
        json!([1]),
        json!([1, 2]),
        json!({ "a": 1 }),
    ];
    let mut stored = present.clone();
    stored.push(Value::Null);
    let rows = Rows::of_values(&app, &stored).await?;
    let claims = Claims::default();

    for (listed, equal) in [
        (vec![json!(5)], vec![json!(5), json!(5.0), json!("5")]),
        (vec![json!(5.0)], vec![json!(5), json!(5.0), json!("5.0")]),
        (vec![json!("5")], vec![json!(5), json!(5.0), json!("5")]),
        (vec![json!("5.0")], vec![json!(5), json!(5.0), json!("5.0")]),
        (vec![json!("5e0")], vec![json!(5), json!(5.0)]),
        (vec![json!(-5.0)], vec![json!(-5)]),
        (vec![json!(0)], vec![json!(0), json!(-0.0)]),
        (vec![json!("0.50")], vec![json!(0.5)]),
        (vec![json!(1e20)], vec![json!(1e20)]),
        (vec![json!("100000000000000000000")], vec![json!(1e20)]),
        (vec![json!("100000000000000000001")], vec![]),
        (
            vec![json!(9_007_199_254_740_992_u64)],
            vec![json!(9_007_199_254_740_992_u64)],
        ),
        (vec![json!("9007199254740992.5")], vec![]),
        (vec![json!("abc")], vec![json!("abc")]),
        (vec![json!("")], vec![json!("")]),
        (vec![json!(true)], vec![json!("true"), json!(true)]),
        (vec![json!("false")], vec![json!(false)]),
        (vec![json!([1])], vec![json!([1])]),
        (vec![json!([1, 2])], vec![]),
        (vec![json!("[1, 2]")], vec![json!([1, 2])]),
        (vec![json!("+5")], vec![]),
        (vec![json!("NaN")], vec![]),
        (vec![json!("inf")], vec![]),
        (vec![json!("1e400")], vec![]),
        (vec![json!("1e-99999999999")], vec![]),
        (vec![json!("0e99999999999")], vec![]),
        (
            vec![json!(5), json!("abc"), json!("NaN")],
            vec![json!(5), json!(5.0), json!("5"), json!("abc")],
        ),
        (vec![json!("abc"), json!(false)], vec![json!("abc"), json!(false)]),
    ] {
        let different = present
            .iter()
            .filter(|value| !equal.contains(value))
            .cloned()
            .collect::<Vec<_>>();

        rows.assert_admits(
            json!([{ "field": "value", "operator": "in", "values": listed }]),
            &claims,
            &equal,
        )
        .await?;
        let mut nin_expected = different
            .iter()
            .map(|value| json!({ "value": value }))
            .collect::<Vec<_>>();
        nin_expected.push(json!({ "value": Value::Null }));
        nin_expected.push(json!({}));
        rows.assert_admits_data(
            json!([{ "field": "value", "operator": "nin", "values": listed }]),
            &claims,
            &nin_expected,
        )
        .await?;

        if let [value] = listed.as_slice() {
            rows.assert_admits(
                json!([{ "field": "value", "operator": "eq", "value": value }]),
                &claims,
                &equal,
            )
            .await?;
            rows.assert_admits(
                json!([{ "field": "value", "operator": "neq", "value": value }]),
                &claims,
                &different,
            )
            .await?;
        }
    }

    Ok(())
}

#[laravel::test]
async fn equality_rules_treat_missing_and_null_values(app: Application) -> laravel::Result<()> {
    let rows = Rows::of_values(&app, &[json!(5), json!(7), Value::Null]).await?;
    let claims = Claims {
        id: Some("5".to_string()),
    };

    for (filter, expected) in [
        (json!({ "operator": "neq", "value": 5 }), vec![json!(7)]),
        (json!({ "operator": "nin", "values": [5] }), vec![json!(7), Value::Null]),
        (json!({ "operator": "neq", "value": "abc" }), vec![json!(5), json!(7)]),
        (json!({ "operator": "eq", "value": null }), vec![]),
        (json!({ "operator": "neq", "value": null }), vec![]),
        (json!({ "operator": "in", "values": [5, null] }), vec![json!(5)]),
        (json!({ "operator": "nin", "values": [5, null] }), vec![Value::Null]),
        (json!({ "operator": "nin", "values": ["abc", null] }), vec![Value::Null]),
        (json!({ "operator": "eq", "claim": "id" }), vec![json!(5)]),
        (json!({ "operator": "neq", "claim": "id" }), vec![json!(7)]),
    ] {
        let mut filter = filter;
        filter["field"] = json!("value");
        let filters = json!([filter]);

        if filter["operator"] == "nin" {
            let mut expected = expected
                .iter()
                .map(|value| json!({ "value": value }))
                .collect::<Vec<_>>();
            expected.push(json!({}));
            rows.assert_admits_data(filters, &claims, &expected).await?;
        } else {
            rows.assert_admits(filters, &claims, &expected).await?;
        }
    }

    Ok(())
}

#[laravel::test]
async fn equality_rules_compare_ids_and_timestamps_as_text(app: Application) -> laravel::Result<()> {
    let first = json!({ "value": "first" });
    let second = json!({ "value": "second" });
    let rows = Rows::store(
        &app,
        vec![
            ("2025-12-31T23:59:59Z", first.clone()),
            ("2026-01-15T10:30:00Z", second.clone()),
        ],
    )
    .await?;
    let id = rows.rows[0].0;

    for (filter, expected) in [
        (json!({ "field": "id", "operator": "eq", "value": id }), &first),
        (json!({ "field": "id", "operator": "neq", "value": id }), &second),
        (json!({ "field": "id", "operator": "in", "values": [id, 5] }), &first),
        (json!({ "field": "id", "operator": "nin", "values": [id, 5] }), &second),
        (
            json!({ "field": "created_at", "operator": "eq", "value": "2025-12-31T23:59:59Z" }),
            &first,
        ),
        (
            json!({ "field": "created_at", "operator": "neq", "value": "2025-12-31T23:59:59Z" }),
            &second,
        ),
    ] {
        let filters = json!([filter]);
        let claims = Claims::default();

        assert_eq!(
            rows.admitted_by_sql(&filters, &claims).await?,
            std::slice::from_ref(expected),
            "SQL: {filters}"
        );
        assert_eq!(
            rows.admitted_in_memory(&filters, &claims),
            std::slice::from_ref(expected),
            "memory: {filters}"
        );
    }

    Ok(())
}

#[laravel::test]
async fn id_rules_compare_as_uuid_only_for_canonical_values(app: Application) -> laravel::Result<()> {
    let first = json!({ "value": "first" });
    let second = json!({ "value": "second" });
    let rows = Rows::store(
        &app,
        vec![
            ("2026-01-15T10:30:00Z", first.clone()),
            ("2026-01-15T10:30:00Z", second.clone()),
        ],
    )
    .await?;
    let id = rows.rows[0].0;
    let other = rows.rows[1].0;
    let upper = id.to_string().to_uppercase();
    let simple = id.simple().to_string();
    let claims = Claims {
        id: Some(id.to_string()),
    };

    for (filter, as_uuid, expected) in [
        (
            json!({ "field": "id", "operator": "eq", "claim": "id" }),
            true,
            vec![first.clone()],
        ),
        (
            json!({ "field": "id", "operator": "in", "values": [id, other] }),
            true,
            vec![first.clone(), second.clone()],
        ),
        (
            json!({ "field": "id", "operator": "nin", "values": [id] }),
            true,
            vec![second.clone()],
        ),
        (
            json!({ "field": "id", "operator": "eq", "value": upper }),
            false,
            vec![],
        ),
        (
            json!({ "field": "id", "operator": "eq", "value": simple }),
            false,
            vec![],
        ),
        (
            json!({ "field": "id", "operator": "neq", "value": upper }),
            false,
            vec![first.clone(), second.clone()],
        ),
        (
            json!({ "field": "id", "operator": "in", "values": [upper, other] }),
            false,
            vec![second.clone()],
        ),
    ] {
        let filters = json!([filter]);
        let SqlFilter::Clause { sql, .. } = filters_to_sql(&parse_filters(&filters).expect("filters parse"), &claims)
        else {
            panic!("expected a clause for {filters}");
        };

        assert_eq!(sql.contains("?::uuid"), as_uuid, "{sql}");
        rows.assert_admits_data(filters, &claims, &expected).await?;
    }

    Ok(())
}
