use app::actions::fields::{self, Binding, FieldInput};
use app::actions::resources::{self, NewResource};
use app::ai::tools::{AssistantAgent as Agent, describe_resource, list_records, list_resources, show_record};
use app::ai::{AssistantAgent, Identity};
use app::jobs::ProcessResource;
use app::models::{Resource, Role, User};
use app::support::authz::Action;
use laravel::ai::{Agent as _, ProviderTarget, Reply};
use laravel::db;
use laravel::testing::prelude::*;

use super::admin;

async fn resource(app: &Application, name: &str) -> laravel::Result<Resource> {
    let resource = resources::create(NewResource {
        name: name.to_string(),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await?;

    for (name, kind) in [("title", "string"), ("views", "number"), ("secret", "string")] {
        let field = match app::models::Field::find_live_by_name_or_fail(name).await {
            Ok(field) => field,
            Err(_) => {
                fields::create(FieldInput {
                    name: name.to_string(),
                    content_type: Some(kind.to_string()),
                    ..FieldInput::default()
                })
                .await?
            }
        };
        fields::attach(&field, &resource, Binding::default()).await?;
    }

    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    Ok(resource)
}

async fn insert(table: &str, title: &str, views: i64, secret: &str) -> laravel::Result<String> {
    let id = laravel::str::uuid7();
    db::table(table)
        .insert(db::values! {
            id: id,
            data: json!({ "title": title, "views": views, "secret": secret }),
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
        .await?;

    Ok(id.to_string())
}

async fn agent(user: User) -> laravel::Result<Agent> {
    Agent::new(&Identity::from(&user), ProviderTarget::from("openai")).await
}

#[laravel::test]
async fn record_tools_apply_field_permissions_and_row_filters(app: Application) -> laravel::Result<()> {
    let posts = resource(&app, "posts").await?;
    resource(&app, "private_notes").await?;
    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;
    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    role.give_permission_to(
        &posts,
        Action::Read,
        vec!["title".into(), "views".into()],
        Some(json!([{ "field": "views", "operator": "eq", "value": 1 }])),
        None,
        None,
    )
    .await?;

    let visible = insert("posts", "visible", 1, "hidden-secret").await?;
    let hidden = insert("posts", "hidden", 2, "hidden-secret").await?;
    let agent = agent(user).await?;

    let listed = list_records(&agent, "posts".into(), None, None, None, None, None).await?;
    let titles = listed["data"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|record| record["attributes"]["title"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert_eq!(titles, ["visible"]);
    assert!(!listed.to_string().contains("hidden-secret"));

    let secret = list_records(
        &agent,
        "posts".into(),
        None,
        None,
        None,
        None,
        Some(vec!["secret".into()]),
    )
    .await;
    assert!(secret.is_err());

    let shown = show_record(&agent, "posts".into(), visible, None).await?;
    assert_eq!(shown["data"]["attributes"]["title"], "visible");
    assert!(shown["data"]["attributes"].get("secret").is_none());

    assert!(show_record(&agent, "posts".into(), hidden, None).await.is_err());
    assert!(
        list_records(&agent, "private_notes".into(), None, None, None, None, None)
            .await
            .is_err()
    );

    let resources = list_resources(&agent).await?;
    let names = resources["resources"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|resource| resource["name"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert_eq!(names, ["posts"]);
    assert!(resources.get("management").is_none());

    let description = describe_resource(&agent, "posts".into()).await?;
    let fields = description["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|field| field["name"].as_str().unwrap_or_default())
        .collect::<Vec<_>>();
    assert!(!fields.contains(&"secret"));

    for schema in ["users", "roles", "permissions", "configuration"] {
        let error = describe_resource(&agent, schema.into()).await;
        assert!(error.is_err(), "{schema} should be limited to operators");
    }

    Ok(())
}

#[laravel::test]
async fn operators_can_describe_management_schema(app: Application) -> laravel::Result<()> {
    resource(&app, "posts").await?;
    let operator = admin().await?;
    let agent = agent(operator).await?;

    for schema in ["users", "roles", "permissions", "configuration"] {
        assert!(describe_resource(&agent, schema.into()).await.is_ok(), "{schema}");
    }

    let resources = list_resources(&agent).await?;
    assert_eq!(
        resources["management"],
        json!(["users", "roles", "permissions", "configuration"])
    );

    let description = describe_resource(&agent, "posts".into()).await?;
    assert!(description.to_string().contains("secret"));

    Ok(())
}

#[laravel::test]
async fn streamed_chat_runs_read_only_tools_for_the_signed_in_user(app: Application) -> laravel::Result<()> {
    let posts = resource(&app, "posts").await?;
    let user = admin().await?;
    let role = Role::find_live_by_name("admin")
        .await?
        .ok_or_else(|| laravel::Error::msg("admin role missing"))?;
    role.give_permission_to(&posts, Action::Read, vec!["title".into()], None, None, None)
        .await?;
    insert("posts", "from tool", 1, "tool-secret").await?;

    let fake = AssistantAgent::fake().script([
        Reply::call("list_records", json!({ "resource": "posts" })),
        Reply::text("There is one post."),
    ]);

    let response = app
        .post("/console/assistant/messages")
        .acting_as(&user)
        .json(json!({ "message": "List posts" }))
        .await;
    response
        .assert_ok()
        .assert_see("There is one post.")
        .assert_see("from tool")
        .assert_dont_see("tool-secret");

    fake.assert_tool_called("list_records");

    let stored: Vec<(String, Option<String>)> = db::table("agent_conversation_messages")
        .select(["content", "payload"])
        .get()
        .await?;
    let stored = serde_json::to_string(&stored)?;
    assert!(!stored.contains("tool-secret"));

    Ok(())
}

#[laravel::test]
async fn the_local_operator_reads_what_the_admin_role_may_read(app: Application) -> laravel::Result<()> {
    let posts = resource(&app, "posts").await?;
    resource(&app, "private_notes").await?;
    insert("posts", "first", 1, "hidden-secret").await?;

    let agent = Agent::new(&Identity::LocalCli, ProviderTarget::from("openai")).await?;
    assert!(describe_resource(&agent, "permissions".into()).await.is_ok());
    assert!(
        list_records(&agent, "posts".into(), None, None, None, None, None)
            .await
            .is_err(),
        "records stay closed without an admin role"
    );

    let role = Role::factory().state(|role, _| role.name("admin")).create().await?;
    role.give_permission_to(&posts, Action::Read, vec!["title".into()], None, None, None)
        .await?;

    let agent = Agent::new(&Identity::LocalCli, ProviderTarget::from("openai")).await?;
    let listed = list_records(&agent, "posts".into(), None, None, None, None, None).await?;
    assert_eq!(listed["data"][0]["attributes"]["title"], "first");
    assert!(!listed.to_string().contains("hidden-secret"));
    assert!(
        list_records(&agent, "private_notes".into(), None, None, None, None, None)
            .await
            .is_err()
    );

    Ok(())
}

#[laravel::test]
async fn filters_on_the_callers_id_match_nothing_for_the_local_operator(app: Application) -> laravel::Result<()> {
    let posts = resource(&app, "posts").await?;
    insert("posts", "someone's", 1, "x").await?;
    let role = Role::factory().state(|role, _| role.name("admin")).create().await?;
    role.give_permission_to(
        &posts,
        Action::Read,
        vec!["title".into()],
        Some(json!([{ "field": "title", "operator": "eq", "claim": "id" }])),
        None,
        None,
    )
    .await?;

    let agent = Agent::new(&Identity::LocalCli, ProviderTarget::from("openai")).await?;
    let listed = list_records(&agent, "posts".into(), None, None, None, None, None).await?;
    assert_eq!(listed["meta"]["total"], 0);

    Ok(())
}
