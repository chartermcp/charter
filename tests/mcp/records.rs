use app::jobs::ProcessResource;
use app::models::{Field, Resource, ResourceField, Role, User};
use app::support::authz::Action;
use laravel::model::joined;
use laravel::testing::prelude::*;
use serde_json::Value;

use crate::{Client, connect_as};

const REGISTRY_PREFIXES: [&str; 7] = [
    "resources_",
    "fields_",
    "roles_",
    "permissions_",
    "users_",
    "ledger_",
    "config_",
];

/// Resources sharing a required `title`, a `views` number and a `secret` string, with their data tables.
pub async fn resources(app: &Application, names: &[(&'static str, bool)]) -> laravel::Result<Vec<Resource>> {
    let mut fields = Vec::new();

    for (name, kind) in [("title", "string"), ("views", "number"), ("secret", "string")] {
        fields.push(
            Field::factory()
                .state(move |field, _| field.name(name).field_type(kind))
                .create()
                .await?,
        );
    }

    let mut resources = Vec::new();

    for &(name, read_only) in names {
        let resource = Resource::factory()
            .state(move |resource, _| resource.name(name).read_only(read_only))
            .create()
            .await?;

        for field in &fields {
            resource
                .fields()
                .attach((
                    field,
                    joined!(ResourceField {
                        required: field.name == "title",
                        sortable: field.name != "secret",
                        searchable: field.name == "title",
                        unique: false,
                        default_value: None,
                        validations: None,
                        generated_from: None,
                        section: None,
                        position: None,
                    }),
                ))
                .await?;
        }

        app.job(ProcessResource {
            resource: resource.clone(),
        })
        .await
        .assert_succeeded();

        resources.push(resource);
    }

    Ok(resources)
}

pub async fn user_with_role(name: &str) -> laravel::Result<(User, Role)> {
    let name = name.to_string();
    let role = Role::factory()
        .state(move |role, _| role.name(name.clone()))
        .create()
        .await?;
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;

    Ok((user, role))
}

async fn grant(role: &Role, resource: &Resource, action: Action, fields: &[&str]) -> laravel::Result<()> {
    let fields = fields.iter().map(|field| field.to_string()).collect();
    role.give_permission_to(resource, action, fields, None, None, None)
        .await?;

    Ok(())
}

pub async fn grant_everything(role: &Role, resource: &Resource) -> laravel::Result<()> {
    for action in Action::all() {
        grant(role, resource, action, &["title", "views", "secret"]).await?;
    }

    Ok(())
}

async fn create(client: &Client, resource: &str, attributes: Value) -> String {
    let reply = client
        .call(
            "create_record",
            json!({ "resource": resource, "attributes": attributes }),
        )
        .await;

    reply.assert_ok()["data"]["id"].as_str().expect("id").to_string()
}

fn titles(value: &Value) -> Vec<String> {
    value["data"]
        .as_array()
        .expect("a page of records")
        .iter()
        .map(|record| record["attributes"]["title"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[laravel::test]
async fn a_caller_gets_record_tools_only_for_the_actions_and_resources_their_role_holds(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false), ("notes", false), ("archive", true)]).await?;
    let [posts, notes, archive] = &resources[..] else {
        unreachable!()
    };
    let (user, role) = user_with_role("editor").await?;
    grant(&role, posts, Action::Read, &["title"]).await?;
    grant(&role, notes, Action::Read, &["title"]).await?;
    grant(&role, posts, Action::Create, &["title"]).await?;
    grant(&role, archive, Action::Create, &["title"]).await?;

    // Act
    let client = connect_as(&user).await;

    // Assert
    assert_eq!(
        client.tool_names().await,
        ["create_record", "get_record", "list_records"]
    );
    assert_eq!(client.offered_resources("list_records").await, ["notes", "posts"]);
    assert_eq!(client.offered_resources("get_record").await, ["notes", "posts"]);
    assert_eq!(client.offered_resources("create_record").await, ["posts"]);

    Ok(())
}

#[laravel::test]
async fn a_caller_without_admin_role_gets_no_registry_tools(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;

    // Act
    let names = connect_as(&user).await.tool_names().await;

    // Assert
    assert_eq!(
        names,
        [
            "create_record",
            "delete_record",
            "get_record",
            "list_records",
            "update_record"
        ]
    );
    assert!(
        !names
            .iter()
            .any(|name| REGISTRY_PREFIXES.iter().any(|prefix| name.starts_with(prefix)))
    );

    Ok(())
}

#[laravel::test]
async fn a_caller_whose_roles_hold_no_permissions_gets_no_tools(_app: Application) -> laravel::Result<()> {
    // Arrange
    let (user, _) = user_with_role("visitor").await?;

    // Act
    let names = connect_as(&user).await.tool_names().await;

    // Assert
    assert!(names.is_empty(), "expected no tools, got {names:?}");

    Ok(())
}

#[laravel::test]
async fn holders_of_the_admin_role_get_the_registry_tools_and_their_record_tools(
    app: Application,
) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("admin").await?;
    grant(&role, &resources[0], Action::Read, &["title"]).await?;

    // Act
    let names = connect_as(&user).await.tool_names().await;

    // Assert
    for expected in [
        "resources_list",
        "roles_assign",
        "permissions_grant",
        "list_records",
        "get_record",
    ] {
        assert!(names.iter().any(|name| name == expected), "missing tool `{expected}`");
    }
    assert!(!names.iter().any(|name| name == "create_record"));

    Ok(())
}

#[laravel::test]
async fn a_record_goes_through_the_whole_lifecycle(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    // Act
    let id = create(&client, "posts", json!({ "title": "Hello", "views": 3 })).await;
    let shown = client
        .call("get_record", json!({ "resource": "posts", "id": id }))
        .await;
    let updated = client
        .call(
            "update_record",
            json!({ "resource": "posts", "id": id, "attributes": { "views": 4 } }),
        )
        .await;
    let listed = client.call("list_records", json!({ "resource": "posts" })).await;
    let deleted = client
        .call("delete_record", json!({ "resource": "posts", "id": id }))
        .await;
    let gone = client
        .call("get_record", json!({ "resource": "posts", "id": id }))
        .await;

    // Assert
    assert_eq!(shown.assert_ok()["data"]["attributes"]["title"], "Hello");
    assert_eq!(updated.assert_ok()["data"]["attributes"]["views"], 4);
    assert_eq!(updated.assert_ok()["data"]["attributes"]["title"], "Hello");
    assert_eq!(listed.assert_ok()["meta"]["total"], 1);
    deleted.assert_ok();
    gone.assert_error_contains("No posts record matched that id");

    Ok(())
}

#[laravel::test]
async fn listing_filters_sorts_and_pages_like_the_api(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    for (title, views) in [("launch plan", 1), ("launch notes", 2), ("retro", 3)] {
        create(&client, "posts", json!({ "title": title, "views": views })).await;
    }

    // Act
    let filtered = client
        .call(
            "list_records",
            json!({
                "resource": "posts",
                "filter": { "title__contains": "launch", "views__in": [1, 2, 3] },
                "sort": "-views",
                "limit": 1,
                "fields": ["title"],
            }),
        )
        .await;
    let reserved = client
        .call(
            "list_records",
            json!({ "resource": "posts", "filter": { "_limit": 5 } }),
        )
        .await;
    let unsortable = client
        .call("list_records", json!({ "resource": "posts", "sort": "secret" }))
        .await;

    // Assert
    let page = filtered.assert_ok();
    assert_eq!(titles(page), ["launch notes"]);
    assert_eq!(page["meta"]["total"], 2);
    assert_eq!(page["data"][0]["attributes"].get("views"), None);
    reserved.assert_error_contains("`_limit` is not a filter");
    unsortable.assert_error_contains("field `secret` is not sortable");

    Ok(())
}

#[laravel::test]
async fn record_tools_enforce_field_permissions_and_row_filters(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let posts = &resources[0];
    let (user, role) = user_with_role("editor").await?;
    grant(&role, posts, Action::Create, &["title", "views"]).await?;
    role.give_permission_to(
        posts,
        Action::Read,
        vec!["title".into(), "views".into()],
        Some(json!([{ "field": "views", "operator": "eq", "value": 1 }])),
        None,
        None,
    )
    .await?;
    let client = connect_as(&user).await;

    // Act
    let visible = create(&client, "posts", json!({ "title": "visible", "views": 1 })).await;
    let hidden = create(&client, "posts", json!({ "title": "hidden", "views": 2 })).await;
    let secret_write = client
        .call(
            "create_record",
            json!({ "resource": "posts", "attributes": { "title": "x", "secret": "s" } }),
        )
        .await;
    let listed = client.call("list_records", json!({ "resource": "posts" })).await;
    let secret_read = client
        .call("list_records", json!({ "resource": "posts", "fields": ["secret"] }))
        .await;
    let shown_visible = client
        .call("get_record", json!({ "resource": "posts", "id": visible }))
        .await;
    let shown_hidden = client
        .call("get_record", json!({ "resource": "posts", "id": hidden }))
        .await;

    // Assert
    secret_write.assert_error_contains("writing field `secret` is not allowed for your role");
    assert_eq!(titles(listed.assert_ok()), ["visible"]);
    secret_read.assert_error_contains("field `secret` is not available to your role");
    assert_eq!(shown_visible.assert_ok()["data"]["attributes"]["title"], "visible");
    shown_hidden.assert_error_contains("No posts record matched that id");

    Ok(())
}

#[laravel::test]
async fn a_resource_the_tool_does_not_offer_is_still_refused(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false), ("notes", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant(&role, &resources[0], Action::Create, &["title"]).await?;
    grant(&role, &resources[1], Action::Read, &["title"]).await?;
    let client = connect_as(&user).await;

    // Act
    let notes = client
        .call(
            "create_record",
            json!({ "resource": "notes", "attributes": { "title": "x" } }),
        )
        .await;
    let missing = client
        .call(
            "create_record",
            json!({ "resource": "nope", "attributes": { "title": "x" } }),
        )
        .await;

    // Assert
    notes.assert_error_contains("creating notes records is not allowed for your role");
    missing.assert_error_contains("resource `nope` does not exist");

    Ok(())
}

#[laravel::test]
async fn record_tools_reject_unknown_arguments(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    let calls = [
        ("list_records", json!({ "resource": "posts", "resouce": "posts" })),
        (
            "get_record",
            json!({ "resource": "posts", "id": "1", "resouce": "posts" }),
        ),
        (
            "create_record",
            json!({ "resource": "posts", "attributes": { "title": "x" }, "resouce": "posts" }),
        ),
        (
            "update_record",
            json!({ "resource": "posts", "id": "1", "attributes": { "title": "x" }, "resouce": "posts" }),
        ),
        (
            "delete_record",
            json!({ "resource": "posts", "id": "1", "resouce": "posts" }),
        ),
    ];

    // Act
    for (tool, arguments) in calls {
        let reply = client.call(tool, arguments).await;

        // Assert
        reply.assert_error_contains("resouce");
    }

    Ok(())
}

#[laravel::test]
async fn an_in_filter_keeps_a_comma_inside_a_value(app: Application) -> laravel::Result<()> {
    // Arrange
    let resources = resources(&app, &[("posts", false)]).await?;
    let (user, role) = user_with_role("editor").await?;
    grant_everything(&role, &resources[0]).await?;
    let client = connect_as(&user).await;

    for title in ["Smith, John", "Smith", "John"] {
        create(&client, "posts", json!({ "title": title })).await;
    }

    // Act
    let listed = client
        .call(
            "list_records",
            json!({
                "resource": "posts",
                "filter": { "title__in": ["Smith, John", "retro"] },
                "sort": "title",
            }),
        )
        .await;

    // Assert
    assert_eq!(titles(listed.assert_ok()), ["Smith, John"]);

    Ok(())
}
