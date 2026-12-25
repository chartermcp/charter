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

fn revealing() -> Application {
    app::testing::configure()
        .with_env("CHARTER_REVEAL_SECRETS", "true")
        .create()
}

async fn vault(app: &Application) -> laravel::Result<(Resource, User)> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    let api_key = Field::factory()
        .state(|field, _| field.name("api_key").field_type("string").sensitive(true))
        .create()
        .await?;

    resource
        .fields()
        .attach((
            &title,
            joined!(ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                unique: false,
                default_value: None,
                validations: None,
                generated_from: None,
                section: None,
                position: None,
            }),
        ))
        .await?;
    resource
        .fields()
        .attach((
            &api_key,
            joined!(ResourceField {
                required: false,
                sortable: false,
                searchable: false,
                unique: false,
                default_value: None,
                validations: None,
                generated_from: None,
                section: None,
                position: None,
            }),
        ))
        .await?;

    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    let (user, role) = user_with_role("vault-editor").await?;
    grant(&role, &resource, Action::Read, &["title", "api_key"]).await?;
    grant(&role, &resource, Action::Create, &["title", "api_key"]).await?;
    grant(&role, &resource, Action::Update, &["title", "api_key"]).await?;

    Ok((resource, user))
}

#[laravel::test]
async fn default_record_reads_mask_sensitive_fields(app: Application) -> laravel::Result<()> {
    // Arrange
    let (_resource, user) = vault(&app).await?;
    let client = connect_as(&user).await;
    let id = create(
        &client,
        "vaults",
        json!({ "title": "Prod", "api_key": "sk_live_secret" }),
    )
    .await;

    // Act
    let shown = client
        .call("get_record", json!({ "resource": "vaults", "id": id }))
        .await;
    let listed = client.call("list_records", json!({ "resource": "vaults" })).await;

    // Assert
    assert_eq!(
        shown.assert_ok()["data"]["attributes"]["api_key"],
        app::support::sensitive::MASK
    );
    assert_eq!(
        listed.assert_ok()["data"][0]["attributes"]["api_key"],
        app::support::sensitive::MASK
    );

    Ok(())
}

#[laravel::test]
async fn reveal_is_ignored_when_charter_reveal_secrets_is_off(app: Application) -> laravel::Result<()> {
    // Arrange
    let (_resource, user) = vault(&app).await?;
    let client = connect_as(&user).await;
    let id = create(
        &client,
        "vaults",
        json!({ "title": "Prod", "api_key": "sk_live_secret" }),
    )
    .await;

    // Act
    let shown = client
        .call("get_record", json!({ "resource": "vaults", "id": id, "reveal": true }))
        .await;
    let listed = client
        .call("list_records", json!({ "resource": "vaults", "reveal": true }))
        .await;

    // Assert
    assert_eq!(
        shown.assert_ok()["data"]["attributes"]["api_key"],
        app::support::sensitive::MASK
    );
    assert_eq!(
        listed.assert_ok()["data"][0]["attributes"]["api_key"],
        app::support::sensitive::MASK
    );

    Ok(())
}

#[laravel::test(app = revealing)]
async fn reveal_returns_plaintext_when_allowed(app: Application) -> laravel::Result<()> {
    // Arrange
    let (_resource, user) = vault(&app).await?;
    let client = connect_as(&user).await;
    let id = create(
        &client,
        "vaults",
        json!({ "title": "Prod", "api_key": "sk_live_secret" }),
    )
    .await;

    // Act
    let masked = client
        .call("get_record", json!({ "resource": "vaults", "id": id }))
        .await;
    let shown = client
        .call("get_record", json!({ "resource": "vaults", "id": id, "reveal": true }))
        .await;
    let listed = client
        .call("list_records", json!({ "resource": "vaults", "reveal": true }))
        .await;

    // Assert
    assert_eq!(
        masked.assert_ok()["data"]["attributes"]["api_key"],
        app::support::sensitive::MASK
    );
    assert_eq!(shown.assert_ok()["data"]["attributes"]["api_key"], "sk_live_secret");
    assert_eq!(listed.assert_ok()["data"][0]["attributes"]["api_key"], "sk_live_secret");

    Ok(())
}

#[laravel::test(app = revealing)]
async fn reveal_still_requires_field_read_permission(app: Application) -> laravel::Result<()> {
    // Arrange
    let (resource, _) = vault(&app).await?;
    let writer = User::query().first_or_fail().await?;
    let writer_client = connect_as(&writer).await;
    let id = create(
        &writer_client,
        "vaults",
        json!({ "title": "Prod", "api_key": "sk_live_secret" }),
    )
    .await;
    let (reader, role) = user_with_role("vault-reader").await?;
    grant(&role, &resource, Action::Read, &["title"]).await?;
    let client = connect_as(&reader).await;

    // Act
    let shown = client
        .call("get_record", json!({ "resource": "vaults", "id": id, "reveal": true }))
        .await;

    // Assert
    let attributes = &shown.assert_ok()["data"]["attributes"];
    assert_eq!(attributes["title"], "Prod");
    assert!(attributes.get("api_key").is_none());

    Ok(())
}

#[laravel::test]
async fn filters_and_sort_on_sensitive_fields_are_refused_except_null_checks(app: Application) -> laravel::Result<()> {
    // Arrange
    let (_resource, user) = vault(&app).await?;
    let client = connect_as(&user).await;
    create(
        &client,
        "vaults",
        json!({ "title": "Prod", "api_key": "sk_live_secret" }),
    )
    .await;

    // Act
    let filtered = client
        .call(
            "list_records",
            json!({ "resource": "vaults", "filter": { "api_key": "sk_live_secret" } }),
        )
        .await;
    let sorted = client
        .call("list_records", json!({ "resource": "vaults", "sort": "api_key" }))
        .await;
    let nulls = client
        .call(
            "list_records",
            json!({ "resource": "vaults", "filter": { "api_key__is_null": true } }),
        )
        .await;
    let present = client
        .call(
            "list_records",
            json!({ "resource": "vaults", "filter": { "api_key__is_not_null": true } }),
        )
        .await;

    // Assert
    filtered.assert_error_contains("sensitive and cannot be filtered");
    sorted.assert_error_contains("sensitive and cannot be sorted");
    assert_eq!(nulls.assert_ok()["data"].as_array().expect("data").len(), 0);
    assert_eq!(present.assert_ok()["data"].as_array().expect("data").len(), 1);

    Ok(())
}
