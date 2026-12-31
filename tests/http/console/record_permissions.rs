use app::actions::fields::{self, Binding, FieldInput};
use app::actions::permissions::{self, Rules};
use app::actions::resources::{self, NewResource};
use app::models::{Resource, Role, User};
use app::support::authz::{ALL_FIELDS, Action};
use laravel::db;
use laravel::str::Uuid;
use laravel::testing::prelude::*;
use laravel::time::{Dates, ToSpan};
use serde_json::Value;

use super::create_admin;

/// Books that point at authors, and a console user whose role holds every action on books and
/// nothing on authors.
struct Library {
    authors: Resource,
    user: User,
    role: Role,
}

async fn library() -> laravel::Result<Library> {
    let (user, role) = create_admin().await?;
    let authors = resource("authors").await?;
    let books = resource("books").await?;

    for (name, content_type, relations, resources) in [
        ("title", "string", None, vec![&authors, &books]),
        ("name", "string", None, vec![&authors]),
        ("rank", "number", None, vec![&authors]),
        (
            "author",
            "relation",
            Some(json!({ "resource": "authors", "type": "many-to-one" })),
            vec![&books],
        ),
    ] {
        let field = fields::create(FieldInput {
            name: name.to_string(),
            content_type: Some(content_type.to_string()),
            relations,
            ..FieldInput::default()
        })
        .await?;

        for resource in resources {
            fields::attach(&field, resource, Binding::default()).await?;
        }
    }

    for action in Action::all() {
        permissions::grant(&role, &books, action, reading(&[ALL_FIELDS], None)).await?;
    }

    Ok(Library { authors, user, role })
}

async fn resource(name: &str) -> laravel::Result<Resource> {
    resources::create(NewResource {
        name: name.to_string(),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
}

fn reading(fields: &[&str], filters: Option<Value>) -> Rules {
    Rules {
        fields: fields.iter().map(|field| field.to_string()).collect(),
        filters,
        ..Rules::default()
    }
}

fn low_ranks() -> Option<Value> {
    Some(json!([{ "field": "rank", "operator": "lte", "value": 5 }]))
}

/// Store a row last updated `age` minutes ago. Relation options list the newest first.
async fn insert(table: &str, data: Value, age: i64) -> laravel::Result<Uuid> {
    let id = Uuid::new_v4();
    let at = laravel::now().timestamp().minus(age.minutes());

    db::table(table)
        .insert(db::values! {
            id: id,
            data: db::Value::json(data),
            created_at: at,
            updated_at: at,
        })
        .await?;

    Ok(id)
}

async fn author_options(app: &Application, user: &User) -> Value {
    let page = app
        .get("/console/resources/books/records/create")
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();

    page.page().props["relationOptions"]["authors"].clone()
}

fn option(id: Uuid, name: &str) -> Value {
    json!({ "id": id, "label": format!("{name} ({})", &id.to_string()[..8]) })
}

#[laravel::test]
async fn relation_options_offer_allowed_records_behind_a_hundred_hidden_ones(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&[ALL_FIELDS], low_ranks()),
    )
    .await?;
    let allowed = insert("authors", json!({ "name": "Allowed", "rank": 1 }), 60).await?;
    for _ in 0..101 {
        insert("authors", json!({ "name": "Hidden", "rank": 10 }), 0).await?;
    }

    assert_eq!(
        author_options(&app, &library.user).await,
        json!([option(allowed, "Allowed")])
    );

    Ok(())
}

#[laravel::test]
async fn relation_options_label_records_with_readable_fields_only(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    let id = insert(
        "authors",
        json!({ "title": "Secret title", "name": "Pen name", "rank": 1 }),
        0,
    )
    .await?;
    permissions::grant(&library.role, &library.authors, Action::Read, reading(&["rank"], None)).await?;

    assert_eq!(
        author_options(&app, &library.user).await,
        json!([{ "id": id, "label": id.to_string() }])
    );

    let names = Role::factory().state(|role, _| role.name("names")).create().await?;
    permissions::grant(&names, &library.authors, Action::Read, reading(&["name"], None)).await?;
    library.user.assign_role(&names).await?;

    assert_eq!(
        author_options(&app, &library.user).await,
        json!([option(id, "Pen name")])
    );

    Ok(())
}

#[laravel::test]
async fn relation_options_and_counts_are_empty_without_a_read_grant(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    insert("authors", json!({ "name": "Hidden", "rank": 1 }), 0).await?;

    assert_eq!(author_options(&app, &library.user).await, json!([]));
    assert_record_count(&app, &library.user, 0).await;

    Ok(())
}

#[laravel::test]
async fn record_counts_match_the_rows_the_user_can_list(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&[ALL_FIELDS], low_ranks()),
    )
    .await?;
    insert("authors", json!({ "name": "Allowed", "rank": 1 }), 0).await?;
    insert("authors", json!({ "name": "Hidden", "rank": 10 }), 0).await?;
    insert("authors", json!({ "name": "Hidden", "rank": 12 }), 0).await?;

    app.get("/console/resources/authors/records")
        .acting_as(&library.user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("pagination.total", 1);
    assert_record_count(&app, &library.user, 1).await;

    // The count describes the resource. Search is a no-op when no field is searchable.
    app.get("/console/resources/authors/records?search=nobody")
        .acting_as(&library.user)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("records", 1)
        .equals("resource.recordCount", 1)
        .equals("queryError", Value::Null);

    Ok(())
}

async fn assert_record_count(app: &Application, user: &User, count: u64) {
    for path in ["authors/records", "authors", "authors/settings"] {
        app.get(format!("/console/resources/{path}"))
            .acting_as(user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("resource.recordCount", count);
    }
}

#[laravel::test]
async fn an_unrestricted_role_sees_every_option_and_record(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&["rank"], low_ranks()),
    )
    .await?;
    let owner = Role::factory().state(|role, _| role.name("owner")).create().await?;
    permissions::grant(&owner, &library.authors, Action::Read, reading(&[ALL_FIELDS], None)).await?;
    library.user.assign_role(&owner).await?;
    let newest = insert("authors", json!({ "name": "Newest", "rank": 10 }), 0).await?;
    let oldest = insert("authors", json!({ "name": "Oldest", "rank": 1 }), 60).await?;

    assert_eq!(
        author_options(&app, &library.user).await,
        json!([option(newest, "Newest"), option(oldest, "Oldest")])
    );
    assert_record_count(&app, &library.user, 2).await;

    Ok(())
}

#[laravel::test]
async fn editing_a_record_keeps_its_hidden_relation_without_naming_it(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&[ALL_FIELDS], low_ranks()),
    )
    .await?;
    let hidden = insert("authors", json!({ "name": "Hidden author", "rank": 10 }), 0).await?;
    let book = insert("books", json!({ "title": "Draft", "author": hidden }), 0).await?;
    let path = format!("/console/resources/books/records/{book}");

    let page = app.get(&path).acting_as(&library.user).await;
    page.assert_ok();
    let inertia = page.assert_inertia();
    inertia
        .equals("record.attributes.author", hidden.to_string())
        .equals("relationOptions.authors", json!([]));
    assert!(!json!(inertia.page().props).to_string().contains("Hidden author"));

    // The form sends every writable field back, so the hidden id returns with the new title...
    app.patch(&path)
        .acting_as(&library.user)
        .json(json!({ "attributes": { "title": "Final", "author": hidden } }))
        .await
        .assert_redirect_to(&path);

    app.get(&path)
        .acting_as(&library.user)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("record.attributes.title", "Final")
        .equals("record.attributes.author", hidden.to_string());

    Ok(())
}

#[laravel::test]
async fn editing_includes_the_current_relation_outside_the_hundred_newest(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&[ALL_FIELDS], None),
    )
    .await?;
    let oldest = insert("authors", json!({ "name": "Oldest author", "rank": 1 }), 120).await?;
    for index in 0..100 {
        insert("authors", json!({ "name": format!("Recent {index}"), "rank": 1 }), 0).await?;
    }
    let book = insert("books", json!({ "title": "Draft", "author": oldest }), 0).await?;

    let page = app
        .get(format!("/console/resources/books/records/{book}"))
        .acting_as(&library.user)
        .await
        .assert_ok()
        .assert_inertia();

    let options = page.page().props["relationOptions"]["authors"]
        .as_array()
        .expect("author options");
    assert!(
        options.iter().any(|option| option["id"] == oldest.to_string()
            && option["label"] == format!("Oldest author ({})", &oldest.to_string()[..8])),
        "current author should be listed with a real label"
    );

    Ok(())
}

async fn attach_to_many(name: &str, target: &str) -> laravel::Result<()> {
    let books = Resource::find_live_by_name_or_fail("books").await?;
    let field = fields::create(FieldInput {
        name: name.to_string(),
        content_type: Some("relation".to_string()),
        relations: Some(json!({ "resource": target, "type": "many-to-many" })),
        ..FieldInput::default()
    })
    .await?;
    fields::attach(&field, &books, Binding::default()).await?;

    Ok(())
}

async fn current_options(app: &Application, user: &User, book: Uuid, target: &str) -> Vec<Value> {
    let page = app
        .get(format!("/console/resources/books/records/{book}"))
        .acting_as(user)
        .await
        .assert_ok()
        .assert_inertia();

    page.page().props["relationOptions"][target]
        .as_array()
        .expect("relation options")[100..]
        .to_vec()
}

#[laravel::test]
async fn current_relations_are_appended_once_in_stored_order(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    attach_to_many("coauthors", "authors").await?;
    permissions::grant(
        &library.role,
        &library.authors,
        Action::Read,
        reading(&[ALL_FIELDS], low_ranks()),
    )
    .await?;
    let older = insert("authors", json!({ "name": "Older", "rank": 1 }), 180).await?;
    let old = insert("authors", json!({ "name": "Old", "rank": 1 }), 120).await?;
    let hidden = insert("authors", json!({ "name": "Hidden", "rank": 10 }), 120).await?;
    for index in 0..100 {
        insert("authors", json!({ "name": format!("Recent {index}"), "rank": 1 }), 0).await?;
    }
    let book = insert(
        "books",
        json!({ "title": "Draft", "coauthors": [older, "not-a-uuid", hidden, old, older, Uuid::new_v4()] }),
        0,
    )
    .await?;

    assert_eq!(
        current_options(&app, &library.user, book, "authors").await,
        [option(older, "Older"), option(old, "Old")]
    );

    Ok(())
}

#[laravel::test]
async fn current_user_relations_are_appended_once_in_stored_order(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    attach_to_many("reviewers", "auth_users").await?;
    db::query!(
        "INSERT INTO users (id, name, email, created_at, updated_at) \
         SELECT gen_random_uuid(), '000 ' || n, 'u' || n || '@example.com', now(), now() \
         FROM generate_series(1, 100) n"
    )
    .insert()
    .await?;
    let mut users = Vec::new();
    for name in ["zzz second", "zzz first"] {
        let user = User::factory().state(move |user, _| user.name(name)).create().await?;
        users.push(user);
    }
    let (second, first) = (&users[0], &users[1]);
    let book = insert(
        "books",
        json!({ "title": "Draft", "reviewers": [second.id, "not-a-uuid", first.id, second.id] }),
        0,
    )
    .await?;

    let expected = users
        .iter()
        .map(|user| json!({ "id": user.id, "label": format!("{} ({})", user.name, user.email) }))
        .collect::<Vec<_>>();
    assert_eq!(current_options(&app, &library.user, book, "auth_users").await, expected);

    Ok(())
}

#[laravel::test]
async fn the_record_count_ignores_search_and_invalid_sorting(app: Application) -> laravel::Result<()> {
    let library = library().await?;
    let books = Resource::find_live_by_name_or_fail("books").await?;
    let field = fields::create(FieldInput {
        name: "isbn".to_string(),
        content_type: Some("string".to_string()),
        ..FieldInput::default()
    })
    .await?;
    let binding = Binding {
        searchable: true,
        ..Binding::default()
    };
    fields::attach(&field, &books, binding).await?;
    insert("books", json!({ "isbn": "111" }), 0).await?;
    insert("books", json!({ "isbn": "222" }), 0).await?;

    for (query, total) in [
        ("", 2),
        ("?page=9&per_page=1", 2),
        ("?search=111", 1),
        ("?sort=nope", 0),
    ] {
        app.get(format!("/console/resources/books/records{query}"))
            .acting_as(&library.user)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("pagination.total", total)
            .equals("resource.recordCount", 2);
    }

    Ok(())
}
