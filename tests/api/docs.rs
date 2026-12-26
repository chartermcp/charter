use app::models::{Field, Resource, ResourceField};
use laravel::model::joined;
use laravel::testing::prelude::*;
use serde_json::Value;

fn without_docs() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_DOCS", "true")
        .create()
}

fn without_openapi() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_OPENAPI", "true")
        .create()
}

fn with_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .create()
}

fn with_sso_and_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .create()
}

#[laravel::test]
async fn an_empty_registry_still_renders_the_index(app: Application) {
    // Act
    let page = app
        .get("/docs")
        .header("origin", "http://example.com")
        .await
        .assert_ok()
        .assert_header("access-control-allow-origin", "*")
        .assert_header_missing("set-cookie")
        .assert_inertia();

    // Assert
    assert_eq!(page.page().component, "docs/Index");
    page.has_count("nav.resources", 0)
        .has_count("sections", 3)
        .equals("sections.0.id", "authentication")
        .equals("sections.1.id", "user")
        .equals("sections.2.id", "resources")
        .equals("spec.json", "/openapi.json")
        .equals("spec.yaml", "/openapi.yaml");
    app.get("/docs")
        .await
        .assert_ok()
        .assert_header_missing("set-cookie")
        .assert_dont_see("csrf-token");

    let login = app.get("/login").await;
    login.assert_ok().assert_see("csrf-token");
    app.get("/docs")
        .with_cookies_from(&login)
        .await
        .assert_ok()
        .assert_see("csrf-token");

    let description = page.prop("description").and_then(Value::as_str).expect("description");
    assert!(description.contains("JSON:API"), "{description}");
    assert!(description.contains("GET /v1"), "{description}");
    assert!(description.contains("CHARTER_REVEAL_SECRETS"), "{description}");
    assert!(description.contains("••••••••"), "{description}");
    assert!(!description.contains("CHARTER_AUTH_MODE=sso"), "{description}");
    let resources_intro = page
        .prop("sections.2.intro")
        .and_then(Value::as_str)
        .expect("resources intro");
    assert!(resources_intro.contains("GET /v1"), "{resources_intro}");
}

#[laravel::test]
async fn the_index_lists_enabled_resources(app: Application) -> laravel::Result<()> {
    // Arrange
    seed().await?;

    // Act
    app.get("/docs/posts")
        .header("origin", "http://example.com")
        .await
        .assert_ok()
        .assert_header("access-control-allow-origin", "*")
        .assert_header_missing("set-cookie");

    let page = app.get("/docs").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(page.page().component, "docs/Index");
    page.has_count("nav.resources", 3);
    assert_eq!(page.prop("nav.resources.0.name"), Some(&json!("blog_posts")));
    assert_eq!(page.prop("nav.resources.0.label"), Some(&json!("Blog posts")));
    assert_eq!(page.prop("nav.resources.1.name"), Some(&json!("pages")));
    assert_eq!(page.prop("nav.resources.1.readOnly"), Some(&json!(true)));
    assert_eq!(page.prop("sections.2.resources.2.name"), Some(&json!("posts")));
    assert_eq!(page.prop("sections.2.resources.2.href"), Some(&json!("/docs/posts")));

    let auth = page.prop("nav.authentication.actions").expect("auth actions");
    assert_eq!(action(auth, "issue-token")["href"], "/docs/authentication/issue-token");
    assert_eq!(action(auth, "revoke-token")["path"], "/api/auth/token");
    assert_eq!(
        action(auth, "issue-token-from-session")["href"],
        "/docs/authentication/issue-token-from-session"
    );

    let user = page.prop("nav.user.actions").expect("user actions");
    assert_eq!(action(user, "get")["href"], "/docs/user/get");
    assert_eq!(action(user, "update")["method"], "PATCH");
    assert_eq!(action(user, "update-password")["href"], "/docs/user/update-password");
    assert!(find_action(user, "sign-up").is_none());

    let posts = page
        .prop("nav.resources")
        .expect("resources")
        .as_array()
        .expect("resources")
        .iter()
        .find(|resource| resource["name"] == "posts")
        .expect("posts");
    assert_eq!(action(&posts["actions"], "list")["href"], "/docs/posts/list");
    assert_eq!(action(&posts["actions"], "list")["label"], "List");
    assert_eq!(action(&posts["actions"], "get")["label"], "Show");
    assert_eq!(action(&posts["actions"], "create")["label"], "Create");
    assert_eq!(action(&posts["actions"], "delete")["label"], "Delete");
    assert_eq!(action(user, "get")["label"], "Show");
    assert_eq!(action(auth, "issue-token")["label"], "Issue token");

    Ok(())
}

#[laravel::test]
async fn the_errors_page_documents_each_status(app: Application) {
    // Act
    let page = app.get("/docs/errors").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(page.page().component, "docs/Errors");
    let statuses = page.prop("statuses").expect("statuses").as_array().expect("statuses");
    let codes = statuses
        .iter()
        .map(|status| status["code"].as_str().expect("code"))
        .collect::<Vec<_>>();
    assert_eq!(codes, ["400", "401", "403", "404", "409", "415", "422", "429"]);

    let unprocessable = statuses.iter().find(|status| status["code"] == "422").expect("422");
    let example = unprocessable["example"].as_str().expect("example");
    assert!(example.contains("\"pointer\": \"/data/attributes/title\""), "{example}");
    assert!(example.contains("\"code\": \"required\""), "{example}");
    let unauthorized = statuses.iter().find(|status| status["code"] == "401").expect("401");
    assert!(
        unauthorized["summary"]
            .as_str()
            .is_some_and(|text| text.contains("wrong current password") && text.contains("422")),
        "{}",
        unauthorized["summary"]
    );
    let unsupported = statuses.iter().find(|status| status["code"] == "415").expect("415");
    assert!(
        unsupported["example"]
            .as_str()
            .is_some_and(|example| example.contains("unsupported_media_type")),
        "{}",
        unsupported["example"]
    );
    let throttled = statuses.iter().find(|status| status["code"] == "429").expect("429");
    assert!(
        throttled["example"]
            .as_str()
            .is_some_and(|example| example.contains("too_many_requests")),
        "{}",
        throttled["example"]
    );

    let fields = page.prop("fields").expect("fields").as_array().expect("fields");
    assert!(
        fields
            .iter()
            .any(|field| field["name"] == "errors[].status" && field["required"] == true)
    );
    assert!(
        fields
            .iter()
            .any(|field| field["name"] == "errors[].source.pointer" && field["required"] == false)
    );
}

#[laravel::test]
async fn authentication_and_user_have_section_pages(app: Application) {
    // Act
    let auth = app.get("/docs/authentication").await.assert_ok().assert_inertia();
    let user = app.get("/docs/user").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(auth.page().component, "docs/Section");
    assert_eq!(auth.prop("section.id"), Some(&json!("authentication")));
    assert_eq!(auth.prop("object.title"), Some(&json!("The access token object")));
    assert_eq!(auth.prop("nav.authentication.object"), Some(&json!(true)));
    let fields = auth
        .prop("object.fields")
        .expect("object fields")
        .as_array()
        .expect("fields");
    assert!(
        fields
            .iter()
            .any(|field| field["name"] == "access_token" && field["required"] == true)
    );
    assert!(
        auth.prop("object.example")
            .and_then(Value::as_str)
            .is_some_and(|example| example.contains("\"access_token\""))
    );
    assert!(action(auth.prop("actions").expect("actions"), "issue-token").is_object());

    assert_eq!(user.page().component, "docs/Section");
    assert_eq!(user.prop("section.id"), Some(&json!("user")));
    assert_eq!(user.prop("object.title"), Some(&json!("The user object")));
    assert_eq!(user.prop("object.status"), Some(&json!(200)));
    assert_eq!(user.prop("nav.user.object"), Some(&json!(true)));
    let user_fields = user
        .prop("object.fields")
        .expect("user fields")
        .as_array()
        .expect("fields");
    assert!(
        user_fields
            .iter()
            .any(|field| field["name"] == "email" && field["required"] == true)
    );
    assert!(
        user_fields
            .iter()
            .any(|field| field["name"] == "roles" && field["required"] == true)
    );
    assert!(
        user.prop("object.example")
            .and_then(Value::as_str)
            .is_some_and(|example| example.contains("\"email\"") && example.contains("\"roles\""))
    );
    assert_eq!(
        action(user.prop("actions").expect("actions"), "get")["href"],
        "/docs/user/get"
    );
}

#[laravel::test]
async fn each_action_has_its_own_uri(app: Application) -> laravel::Result<()> {
    // Arrange
    seed().await?;

    // Act
    let list = app.get("/docs/posts/list").await.assert_ok().assert_inertia();
    let issue = app
        .get("/docs/authentication/issue-token")
        .await
        .assert_ok()
        .assert_inertia();
    let profile = app.get("/docs/user/get").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(list.page().component, "docs/Action");
    assert_eq!(list.prop("parent.id"), Some(&json!("posts")));
    assert_eq!(list.prop("action.id"), Some(&json!("list")));
    assert_eq!(list.prop("action.method"), Some(&json!("GET")));
    assert_eq!(list.prop("action.path"), Some(&json!("/v1/posts")));
    assert_eq!(list.prop("action.href"), Some(&json!("/docs/posts/list")));

    assert_eq!(issue.prop("parent.id"), Some(&json!("authentication")));
    assert_eq!(issue.prop("action.id"), Some(&json!("issue-token")));
    let body = request_json(issue.prop("action").expect("action"));
    assert!(body["email"].is_string());
    assert_eq!(
        issue.prop("action").expect("action")["errors"],
        json!(["400", "401", "415", "422", "429"])
    );

    let password = app.get("/docs/user/update-password").await.assert_ok().assert_inertia();
    assert!(
        password.prop("action").expect("action")["description"]
            .as_str()
            .is_some_and(|text| text.contains("422") && text.contains("bearer token") && text.contains("401")),
        "{}",
        password.prop("action").expect("action")["description"]
    );
    assert_eq!(
        password.prop("action").expect("action")["errors"],
        json!(["400", "401", "415", "422"])
    );

    assert_eq!(profile.prop("parent.id"), Some(&json!("user")));
    assert_eq!(profile.prop("action.path"), Some(&json!("/api/user")));

    Ok(())
}

#[laravel::test]
async fn a_writable_resource_documents_each_action(app: Application) -> laravel::Result<()> {
    // Arrange
    seed().await?;

    // Act
    let page = app.get("/docs/posts").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(page.page().component, "docs/Show");
    assert_eq!(page.prop("resource.name"), Some(&json!("posts")));
    assert_eq!(page.prop("resource.label"), Some(&json!("Posts")));
    assert_eq!(page.prop("resource.objectTitle"), Some(&json!("The Post object")));
    assert_eq!(page.prop("resource.readOnly"), Some(&json!(false)));
    assert_eq!(page.prop("resource.anonymous"), Some(&json!(false)));
    assert!(
        page.prop("resource.example")
            .and_then(Value::as_str)
            .is_some_and(|example| example.contains("\"type\": \"posts\""))
    );

    let returns = page
        .prop("resource.returns")
        .expect("returns")
        .as_array()
        .expect("returns");
    assert!(
        returns
            .iter()
            .any(|row| row["attribute"] == "id" && row["type"] == "uuid")
    );
    assert!(
        returns
            .iter()
            .any(|row| row["attribute"] == "attributes.title" && row["type"] == "string")
    );
    assert!(returns.iter().any(|row| row["attribute"] == "attributes.created_at"));

    let actions = page.prop("actions").expect("actions");
    let ids = ["list", "get", "create", "replace", "update", "delete"];
    for id in ids {
        assert_eq!(action(actions, id)["href"], format!("/docs/posts/{id}"));
    }
    assert_eq!(action(actions, "list")["summary"], "List posts");
    assert_eq!(action(actions, "create")["method"], "POST");

    let create = app.get("/docs/posts/create").await.assert_ok().assert_inertia();
    let created = request_json(create.prop("action").expect("action"));
    assert_eq!(created["data"]["type"], "posts");
    assert!(created["data"].get("id").is_none());
    let curl = create.prop("action").expect("action")["request"]["curl"]
        .as_str()
        .expect("curl");
    assert!(curl.contains("POST"));
    assert!(curl.contains("/v1/posts"));
    assert!(curl.contains("Authorization: Bearer {token}"));
    assert!(curl.contains("application/vnd.api+json"));
    assert_eq!(
        create.prop("action").expect("action")["errors"],
        json!(["400", "401", "403", "409", "415", "422"])
    );
    assert!(
        create.prop("action").expect("action")["returns"]["summary"]
            .as_str()
            .is_some_and(|text| text.contains("post"))
    );
    assert!(
        create.prop("action").expect("action")["returns"]["rows"]
            .as_array()
            .expect("returns")
            .iter()
            .any(|row| row["attribute"] == "attributes.title")
    );
    let request_attributes = create.prop("action").expect("action")["requestAttributes"]
        .as_array()
        .expect("requestAttributes");
    assert!(
        request_attributes
            .iter()
            .any(|field| field["name"] == "title" && field["required"] == true)
    );
    assert!(request_attributes.iter().any(|field| field["name"] == "published"));

    let patch = app.get("/docs/posts/update").await.assert_ok().assert_inertia();
    assert!(
        patch.prop("action").expect("action")["requestAttributes"]
            .as_array()
            .expect("requestAttributes")
            .iter()
            .all(|field| field["required"] == false)
    );

    let list = app.get("/docs/posts/list").await.assert_ok().assert_inertia();
    let list_action = list.prop("action").expect("action");
    let list_parameters = parameter_names(list_action);
    assert!(list_parameters.contains(&"_limit"));
    assert!(list_parameters.contains(&"title__contains"));
    assert!(!list_parameters.contains(&"views__contains"));
    assert!(
        list_action["returns"]["rows"]
            .as_array()
            .expect("returns")
            .iter()
            .any(|row| row["attribute"] == "meta.total")
    );
    let list_curl = list_action["request"]["curl"].as_str().expect("list curl");
    assert!(list_curl.contains("GET"), "{list_curl}");
    assert!(list_curl.contains("/v1/posts"), "{list_curl}");
    assert!(list_curl.contains("Authorization: Bearer {token}"), "{list_curl}");
    assert!(list_action["request"]["body"].is_null());

    let title_filter = list_filter(list_action, "title");
    assert_eq!(title_filter["type"], "string");
    assert_eq!(title_filter["sensitive"], false);
    let title_operators = operator_names(title_filter);
    assert!(title_operators.contains(&"eq"));
    assert!(title_operators.contains(&"contains"));
    assert!(title_operators.contains(&"starts_with"));

    let views_filter = list_filter(list_action, "views");
    let views_operators = operator_names(views_filter);
    assert!(views_operators.contains(&"gte"));
    assert!(!views_operators.contains(&"contains"));

    let status_filter = list_filter(list_action, "status");
    assert_eq!(status_filter["enumValues"], json!(["draft", "live"]));
    assert!(!operator_names(status_filter).contains(&"contains"));

    let author_filter = list_filter(list_action, "author_id");
    assert_eq!(author_filter["relationResource"], "auth_users");

    let listed = response_json(list.prop("action").expect("action"));
    assert_eq!(listed["meta"]["limit"], 100);
    assert_eq!(listed["data"][0]["type"], "posts");
    assert!(
        listed["data"][0]["attributes"]["title"]
            .as_str()
            .is_some_and(|title| title.starts_with("Title") && title.chars().count() >= 8),
        "{}",
        listed["data"][0]["attributes"]["title"]
    );

    let get = app.get("/docs/posts/get").await.assert_ok().assert_inertia();
    let get_curl = get.prop("action").expect("action")["request"]["curl"]
        .as_str()
        .expect("get curl");
    assert!(get_curl.contains("GET"), "{get_curl}");
    assert!(get_curl.contains("/v1/posts/{id}"), "{get_curl}");
    assert!(get.prop("action").expect("action")["request"]["body"].is_null());
    assert_eq!(get.prop("action").expect("action")["filters"], json!([]));

    let delete = app.get("/docs/posts/delete").await.assert_ok().assert_inertia();
    assert_eq!(
        delete.prop("action").expect("action")["returns"]["summary"],
        "Empty body."
    );
    assert_eq!(delete.prop("action").expect("action")["returns"]["rows"], json!([]));
    let delete_curl = delete.prop("action").expect("action")["request"]["curl"]
        .as_str()
        .expect("delete curl");
    assert!(delete_curl.contains("DELETE"), "{delete_curl}");
    assert!(delete_curl.contains("/v1/posts/{id}"), "{delete_curl}");
    assert!(delete.prop("action").expect("action")["request"]["body"].is_null());

    let title = page
        .prop("resource.fields")
        .expect("fields")
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "title")
        .expect("title");
    assert_eq!(title["type"], "string");
    assert_eq!(title["required"], true);
    assert_eq!(title["enumValues"], json!([]));
    assert_eq!(title["relationResource"], Value::Null);
    assert_eq!(title["searchable"], true);
    assert_eq!(title["writable"], true);

    let status = page
        .prop("resource.fields")
        .expect("fields")
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "status")
        .expect("status");
    assert_eq!(status["enumValues"], json!(["draft", "live"]));

    let author = page
        .prop("resource.fields")
        .expect("fields")
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "author_id")
        .expect("author_id");
    assert_eq!(author["relationResource"], "auth_users");
    assert_eq!(author["type"], "relation");

    Ok(())
}

#[laravel::test]
async fn sensitive_fields_are_masked_in_docs(app: Application) -> laravel::Result<()> {
    // Arrange
    let vaults = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    attach(
        &vaults,
        &title,
        Binding {
            required: true,
            sortable: true,
            searchable: true,
            ..Binding::default()
        },
    )
    .await?;
    let pin = Field::factory()
        .state(|field, _| field.name("pin").field_type("number").sensitive(true))
        .create()
        .await?;
    attach(
        &vaults,
        &pin,
        Binding {
            required: true,
            ..Binding::default()
        },
    )
    .await?;

    // Act
    let page = app.get("/docs/vaults").await.assert_ok().assert_inertia();
    let list = app.get("/docs/vaults/list").await.assert_ok().assert_inertia();
    let get = app.get("/docs/vaults/get").await.assert_ok().assert_inertia();
    let create = app.get("/docs/vaults/create").await.assert_ok().assert_inertia();

    // Assert
    let pin_field = page
        .prop("resource.fields")
        .expect("fields")
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "pin")
        .expect("pin");
    assert_eq!(pin_field["sensitive"], true);
    assert_eq!(pin_field["type"], "number");
    assert!(
        pin_field["description"]
            .as_str()
            .is_some_and(|text| text.contains("sensitive") && text.contains("CHARTER_REVEAL_SECRETS")),
        "{}",
        pin_field["description"]
    );

    let example = page.prop("resource.example").and_then(Value::as_str).expect("example");
    assert!(example.contains("••••••••"), "{example}");
    assert!(!example.contains("1234"), "{example}");

    let returns = page
        .prop("resource.returns")
        .expect("returns")
        .as_array()
        .expect("returns");
    assert!(
        returns.iter().any(|row| {
            row["attribute"] == "attributes.pin"
                && row["type"]
                    .as_str()
                    .is_some_and(|kind| kind.contains("••••••••") && kind.contains("number"))
        }),
        "{returns:?}"
    );
    assert!(
        returns
            .iter()
            .any(|row| row["attribute"] == "attributes.title" && row["type"] == "string")
    );

    let list_parameters = parameter_names(list.prop("action").expect("action"));
    assert!(list_parameters.contains(&"reveal"));
    assert!(list_parameters.contains(&"reveal_sensitive"));
    assert!(list_parameters.contains(&"X-Reveal-Secrets"));
    assert!(!list_parameters.contains(&"pin"));
    assert!(list_parameters.contains(&"pin__is_null"));
    let pin_filter = list_filter(list.prop("action").expect("action"), "pin");
    assert_eq!(pin_filter["sensitive"], true);
    assert_eq!(pin_filter["operators"], json!(["is_null", "is_not_null"]));
    let listed = response_json(list.prop("action").expect("action"));
    assert_eq!(listed["data"][0]["attributes"]["pin"], "••••••••");

    let get_parameters = parameter_names(get.prop("action").expect("action"));
    assert!(get_parameters.contains(&"reveal"));
    assert!(get_parameters.contains(&"X-Reveal-Secrets"));
    assert!(
        get.prop("action").expect("action")["description"]
            .as_str()
            .is_some_and(|text| text.contains("CHARTER_REVEAL_SECRETS")),
        "{}",
        get.prop("action").expect("action")["description"]
    );

    let created = request_json(create.prop("action").expect("action"));
    assert!(created["data"]["attributes"]["pin"].is_number());
    let create_response = response_json(create.prop("action").expect("action"));
    assert_eq!(create_response["data"]["attributes"]["pin"], "••••••••");

    Ok(())
}

#[laravel::test]
async fn a_read_only_resource_omits_writes(app: Application) -> laravel::Result<()> {
    // Arrange
    seed().await?;

    // Act
    let page = app.get("/docs/pages").await.assert_ok().assert_inertia();

    // Assert
    assert_eq!(page.prop("resource.readOnly"), Some(&json!(true)));
    let actions = page.prop("actions").expect("actions");
    let ids = actions
        .as_array()
        .expect("actions")
        .iter()
        .filter_map(|action| action["id"].as_str())
        .collect::<Vec<_>>();
    assert_eq!(ids, ["list", "get"]);
    assert!(find_action(actions, "create").is_none());
    app.get("/docs/pages/create").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn unknown_and_disabled_resources_are_not_found(app: Application) -> laravel::Result<()> {
    // Arrange
    seed().await?;

    // Act / Assert
    app.get("/docs/missing").await.assert_not_found();
    app.get("/docs/drafts").await.assert_not_found();
    app.get("/docs/posts/missing").await.assert_not_found();
    app.get("/docs/authentication/missing").await.assert_not_found();

    Ok(())
}

#[laravel::test]
async fn anonymous_resources_omit_the_bearer_header(app: Application) -> laravel::Result<()> {
    // Arrange
    let notes = Resource::factory()
        .state(|resource, _| resource.name("notes").allow_anonymous_access(true))
        .create()
        .await?;
    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    attach(
        &notes,
        &title,
        Binding {
            required: true,
            ..Binding::default()
        },
    )
    .await?;

    // Act
    let page = app.get("/docs/notes/create").await.assert_ok().assert_inertia();

    // Assert
    let curl = page.prop("action").expect("action")["request"]["curl"]
        .as_str()
        .expect("curl");
    assert!(!curl.contains("Authorization"), "{curl}");
    assert!(curl.contains("application/vnd.api+json"), "{curl}");

    Ok(())
}

#[laravel::test(app = without_docs)]
async fn docs_are_off_when_disabled(app: Application) {
    app.get("/docs").await.assert_not_found();
    app.get("/docs/posts").await.assert_not_found();
    app.get("/docs/posts/list").await.assert_not_found();
}

#[laravel::test(app = without_openapi)]
async fn docs_render_when_openapi_is_disabled(app: Application) {
    let page = app.get("/docs").await.assert_ok().assert_inertia();
    assert_eq!(page.page().component, "docs/Index");
    assert!(page.prop("spec").is_some_and(Value::is_null));
}

#[laravel::test(app = with_signup)]
async fn password_signup_is_documented(app: Application) {
    let page = app.get("/docs/user").await.assert_ok().assert_inertia();
    assert_eq!(
        action(page.prop("actions").expect("actions"), "sign-up")["href"],
        "/docs/user/sign-up"
    );

    let sign_up = app.get("/docs/user/sign-up").await.assert_ok().assert_inertia();
    assert_eq!(sign_up.prop("action.path"), Some(&json!("/api/users")));
    assert_eq!(sign_up.prop("action.method"), Some(&json!("POST")));
    assert_eq!(
        sign_up.prop("action").expect("action")["errors"],
        json!(["400", "403", "409", "415", "422", "429"])
    );
}

#[laravel::test(app = with_sso_and_signup)]
async fn sso_docs_use_the_session_token(app: Application) {
    let page = app.get("/docs").await.assert_ok().assert_inertia();
    let description = page.prop("description").and_then(Value::as_str).expect("description");
    assert!(description.contains("CHARTER_AUTH_MODE=sso"), "{description}");

    let auth = page.prop("nav.authentication.actions").expect("auth");
    assert!(find_action(auth, "issue-token").is_none());
    assert_eq!(
        action(auth, "issue-token-from-session")["href"],
        "/docs/authentication/issue-token-from-session"
    );

    let user = page.prop("nav.user.actions").expect("user");
    assert!(find_action(user, "sign-up").is_none());
    assert!(find_action(user, "update-password").is_none());
    assert!(action(user, "get").is_object());
}

#[laravel::test]
async fn create_examples_follow_field_validations(app: Application) -> laravel::Result<()> {
    // Arrange
    let articles = Resource::factory()
        .state(|resource, _| resource.name("articles"))
        .create()
        .await?;

    let status = Field::factory()
        .state(|field, _| {
            field
                .name("status")
                .field_type("enum")
                .enum_values(Some(json!(["draft", "published", "archived"])))
        })
        .create()
        .await?;
    attach(
        &articles,
        &status,
        Binding {
            required: true,
            validations: Some(json!({ "one_of": ["published", "archived"] })),
            ..Binding::default()
        },
    )
    .await?;

    let email = Field::factory()
        .state(|field, _| field.name("email").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &email,
        Binding {
            required: true,
            validations: Some(json!({ "email": true })),
            ..Binding::default()
        },
    )
    .await?;

    let website = Field::factory()
        .state(|field, _| field.name("website").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &website,
        Binding {
            required: true,
            validations: Some(json!({ "url": true })),
            ..Binding::default()
        },
    )
    .await?;

    let sku = Field::factory()
        .state(|field, _| field.name("sku").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &sku,
        Binding {
            required: true,
            unique: true,
            validations: Some(json!({ "regex": "^[A-Z]{3}-[0-9]{4}$" })),
            ..Binding::default()
        },
    )
    .await?;

    let due_at = Field::factory()
        .state(|field, _| field.name("due_at").field_type("datetime"))
        .create()
        .await?;
    attach(
        &articles,
        &due_at,
        Binding {
            required: true,
            validations: Some(json!({ "after_today": true })),
            ..Binding::default()
        },
    )
    .await?;

    // Act
    let page = app.get("/docs/articles").await.assert_ok().assert_inertia();
    let create = app.get("/docs/articles/create").await.assert_ok().assert_inertia();

    // Assert
    let status = page
        .prop("resource.fields")
        .expect("fields")
        .as_array()
        .expect("fields")
        .iter()
        .find(|field| field["name"] == "status")
        .expect("status");
    assert!(
        status["description"]
            .as_str()
            .is_some_and(|text| text.contains("One of published, archived.") && !text.contains("draft")),
        "{}",
        status["description"]
    );

    let created = request_json(create.prop("action").expect("action"));
    assert_eq!(created["data"]["attributes"]["email"], "ada@example.com");
    assert_eq!(created["data"]["attributes"]["website"], "https://example.com");
    assert_eq!(created["data"]["attributes"]["sku"], "DOC-0001");
    assert_eq!(created["data"]["attributes"]["status"], "published");
    let due = created["data"]["attributes"]["due_at"].as_str().expect("due_at");
    assert_ne!(due, "2020-01-01T00:00:00Z");

    let errors = app.get("/docs/errors").await.assert_ok().assert_inertia();
    let conflict = errors
        .prop("statuses")
        .expect("statuses")
        .as_array()
        .expect("statuses")
        .iter()
        .find(|status| status["code"] == "409")
        .expect("409");
    assert!(
        conflict["example"]
            .as_str()
            .is_some_and(|example| example.contains("an articles record")),
        "{}",
        conflict["example"]
    );

    Ok(())
}

async fn seed() -> laravel::Result<()> {
    let posts = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;

    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    attach(
        &posts,
        &title,
        Binding {
            required: true,
            sortable: true,
            searchable: true,
            validations: Some(json!({ "min_length": 8 })),
            ..Binding::default()
        },
    )
    .await?;

    let body = Field::factory()
        .state(|field, _| field.name("body").field_type("text"))
        .create()
        .await?;
    attach(
        &posts,
        &body,
        Binding {
            searchable: true,
            ..Binding::default()
        },
    )
    .await?;

    let published = Field::factory()
        .state(|field, _| field.name("published").field_type("boolean"))
        .create()
        .await?;
    attach(
        &posts,
        &published,
        Binding {
            default_value: Some(json!(true)),
            ..Binding::default()
        },
    )
    .await?;

    let views = Field::factory()
        .state(|field, _| field.name("views").field_type("number"))
        .create()
        .await?;
    attach(
        &posts,
        &views,
        Binding {
            sortable: true,
            ..Binding::default()
        },
    )
    .await?;

    let author = Field::factory()
        .state(|field, _| {
            field.name("author_id").field_type("relation").relations(Some(json!({
                "resource": "auth_users",
                "type": "many-to-one",
                "name": "author",
            })))
        })
        .create()
        .await?;
    attach(&posts, &author, Binding::default()).await?;

    let status = Field::factory()
        .state(|field, _| {
            field
                .name("status")
                .field_type("enum")
                .enum_values(Some(json!(["draft", "live"])))
        })
        .create()
        .await?;
    attach(&posts, &status, Binding::default()).await?;

    Resource::factory()
        .disabled()
        .state(|resource, _| resource.name("drafts"))
        .create()
        .await?;
    Resource::factory()
        .read_only()
        .state(|resource, _| resource.name("pages").description(""))
        .create()
        .await?;
    Resource::factory()
        .state(|resource, _| resource.name("blog_posts"))
        .create()
        .await?;

    Ok(())
}

#[derive(Default)]
struct Binding {
    required: bool,
    sortable: bool,
    searchable: bool,
    unique: bool,
    default_value: Option<Value>,
    validations: Option<Value>,
}

async fn attach(resource: &Resource, field: &Field, binding: Binding) -> laravel::Result<()> {
    resource
        .fields()
        .attach((
            field,
            joined!(ResourceField {
                required: binding.required,
                sortable: binding.sortable,
                searchable: binding.searchable,
                unique: binding.unique,
                default_value: binding.default_value,
                validations: binding.validations,
                generated_from: None,
                section: None,
                position: None,
            }),
        ))
        .await?;

    Ok(())
}

fn find_action<'a>(actions: &'a Value, id: &str) -> Option<&'a Value> {
    actions
        .as_array()
        .expect("actions")
        .iter()
        .find(|action| action["id"] == id)
}

fn action<'a>(actions: &'a Value, id: &str) -> &'a Value {
    find_action(actions, id).unwrap_or_else(|| panic!("missing action {id}"))
}

fn parameter_names(action: &Value) -> Vec<&str> {
    action["parameters"]
        .as_array()
        .expect("parameters")
        .iter()
        .filter_map(|parameter| parameter["name"].as_str())
        .collect()
}

fn list_filter<'a>(action: &'a Value, field: &str) -> &'a Value {
    action["filters"]
        .as_array()
        .expect("filters")
        .iter()
        .find(|filter| filter["field"] == field)
        .unwrap_or_else(|| panic!("missing filter {field}"))
}

fn operator_names(filter: &Value) -> Vec<&str> {
    filter["operators"]
        .as_array()
        .expect("operators")
        .iter()
        .filter_map(Value::as_str)
        .collect()
}

fn request_json(action: &Value) -> Value {
    serde_json::from_str(action["request"]["body"].as_str().expect("request body")).expect("request JSON")
}

fn response_json(action: &Value) -> Value {
    serde_json::from_str(action["response"]["body"].as_str().expect("response body")).expect("response JSON")
}
