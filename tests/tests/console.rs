//! The pro console: same session cookie and the same record permissions as `/v1`.

#![cfg(feature = "pro")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::str_to_string
)]

use integration_tests::{SpawnOptions, TestApp, unique_email};
use serde_json::{Value, json};

#[tokio::test]
async fn sign_in_sets_the_session_cookie() {
    let app = TestApp::spawn().await;
    let email = unique_email("console");
    let password = "console-password-1";
    app.signup(&app.client, "Console User", &email, password)
        .await;

    let client = TestApp::cookie_client();
    let response = client
        .post(app.url("/console/sign-in"))
        .form(&[("email", email.as_str()), ("password", password)])
        .send()
        .await
        .expect("sign in");
    assert_eq!(response.status(), 303);
    let set_cookie = response
        .headers()
        .get(reqwest::header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    assert!(
        set_cookie.contains("charter_auth_session_token"),
        "sign-in should set the session cookie: {set_cookie}"
    );

    let home = client.get(app.url("/console")).send().await.expect("home");
    assert_eq!(home.status(), 200);
    let body = home.text().await.expect("home body");
    assert!(body.contains(&email), "home should name the signed-in user");
}

#[tokio::test]
async fn a_reader_sees_rows_and_cannot_create() {
    let app = TestApp::spawn_with_homes_registry().await;
    let (agent, agent_id) = app
        .signup_with_role(
            "Agent",
            &unique_email("agent"),
            "agent-password-1",
            Some("agent"),
        )
        .await;
    let property = agent
        .post(app.url("/v1/properties"))
        .json(&property_body("Console House", &agent_id.to_string()))
        .send()
        .await
        .expect("create property");
    assert_eq!(property.status(), 201, "agent can create a property");

    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;
    let list = user
        .get(app.url("/console/resources/properties"))
        .send()
        .await
        .expect("list properties");
    assert_eq!(list.status(), 200);
    let body = list.text().await.expect("list body");
    assert!(
        body.contains("Console House"),
        "a reader should see the row"
    );

    let create = user
        .post(app.url("/console/resources/properties/new"))
        .form(&[("title", "Nope")])
        .send()
        .await
        .expect("create");
    assert_eq!(create.status(), 200);
    let body = create.text().await.expect("create body");
    assert!(
        body.contains("Saving changes is not allowed for your role."),
        "a reader should be refused on create: {body}"
    );
}

#[tokio::test]
async fn row_filters_still_apply() {
    let app = TestApp::spawn_with_homes_registry().await;
    let (agent, agent_id) = app
        .signup_with_role(
            "Agent",
            &unique_email("agent"),
            "agent-password-1",
            Some("agent"),
        )
        .await;
    let created = agent
        .post(app.url("/v1/properties"))
        .json(&property_body("Shared House", &agent_id.to_string()))
        .send()
        .await
        .expect("create property");
    let created: Value = created.json().await.expect("property json");
    let property_id = created["data"]["id"].as_str().expect("property id");

    let (first, first_id) = app
        .signup_with_role(
            "First",
            &unique_email("first"),
            "first-password-1",
            Some("user"),
        )
        .await;
    let (second, _) = app
        .signup_with_role(
            "Second",
            &unique_email("second"),
            "second-password-1",
            Some("user"),
        )
        .await;
    let favorite = first
        .post(app.url("/v1/favorites"))
        .json(&json!({
            "data": {
                "type": "favorites",
                "attributes": {
                    "property_id": property_id,
                    "user_id": first_id.to_string(),
                }
            }
        }))
        .send()
        .await
        .expect("create favorite");
    assert_eq!(favorite.status(), 201);
    let favorite: Value = favorite.json().await.expect("favorite json");
    let favorite_id = favorite["data"]["id"].as_str().expect("favorite id");

    let own = first
        .get(app.url("/console/resources/favorites"))
        .send()
        .await
        .expect("own favorites");
    let own_body = own.text().await.expect("own body");
    assert!(own_body.contains(favorite_id), "owner should see the row");

    let other = second
        .get(app.url("/console/resources/favorites"))
        .send()
        .await
        .expect("other favorites");
    let other_body = other.text().await.expect("other body");
    assert!(
        !other_body.contains(favorite_id),
        "the other user should not see the row"
    );
}

#[tokio::test]
async fn a_non_operator_gets_no_permissions_page() {
    let app = TestApp::spawn().await;
    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;
    let response = user
        .get(app.url("/console/permissions"))
        .send()
        .await
        .expect("permissions");
    assert_eq!(response.status(), 200);
    let body = response.text().await.expect("body");
    assert!(body.contains("isn't available"));
    assert!(!body.contains("Save permission"));
}

#[tokio::test]
async fn an_operator_can_create_a_permission() {
    let app = TestApp::spawn_with_homes_registry().await;
    let (operator, operator_id) = app
        .signup_with_role(
            "Operator",
            &unique_email("operator"),
            "operator-password-1",
            Some("user"),
        )
        .await;
    app.set_admin(operator_id, true).await;

    let page = operator
        .get(app.url("/console/permissions"))
        .send()
        .await
        .expect("permissions page");
    assert_eq!(page.status(), 200);
    let html = page.text().await.expect("permissions html");
    let resource_id = option_value(&html, "properties").expect("properties option");

    let saved = operator
        .post(app.url("/console/permissions"))
        .form(&[
            ("intent", "save"),
            ("resource_id", resource_id.as_str()),
            ("role", "console-reader"),
            ("action", "read"),
            ("fields", "title"),
        ])
        .send()
        .await
        .expect("save permission");
    assert_eq!(saved.status(), 200);
    let body = saved.text().await.expect("saved body");
    assert!(
        body.contains("console-reader"),
        "the new permission should be listed: {body}"
    );
}

#[tokio::test]
async fn disabling_the_console_returns_not_found() {
    let app = TestApp::spawn_opts(SpawnOptions {
        console_enabled: false,
        ..SpawnOptions::default()
    })
    .await;
    let response = app
        .client
        .get(app.url("/console"))
        .send()
        .await
        .expect("console");
    assert_eq!(response.status(), 404);
}

#[tokio::test]
async fn an_operator_sees_the_getting_started_steps() {
    let app = TestApp::spawn().await;
    let (operator, operator_id) = app
        .signup_with_role(
            "Operator",
            &unique_email("operator"),
            "operator-password-1",
            Some("user"),
        )
        .await;
    app.set_admin(operator_id, true).await;

    let page = operator
        .get(app.url("/console"))
        .send()
        .await
        .expect("overview");
    assert_eq!(page.status(), 200);
    let body = page.text().await.expect("overview body");
    assert!(body.contains("Define a resource"));
    assert!(body.contains("Grant permissions"));
    assert!(body.contains("Review records"));
}

#[tokio::test]
async fn a_reader_overview_omits_the_operator_steps() {
    let app = TestApp::spawn().await;
    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;

    let page = user
        .get(app.url("/console"))
        .send()
        .await
        .expect("overview");
    assert_eq!(page.status(), 200);
    let body = page.text().await.expect("overview body");
    assert!(!body.contains("Define a resource"));
    assert!(body.contains("Open resources"));
}

#[tokio::test]
async fn a_reader_sees_the_resource_list_without_schema_editing() {
    let app = TestApp::spawn_with_homes_registry().await;
    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;

    let page = user
        .get(app.url("/console/resources"))
        .send()
        .await
        .expect("resources");
    assert_eq!(page.status(), 200);
    let body = page.text().await.expect("resources body");
    assert!(
        body.contains("properties"),
        "the readable resource is listed"
    );
    assert!(
        !body.contains("/console/schema/"),
        "a reader should not be offered the schema editor: {body}"
    );
}

#[tokio::test]
async fn an_operator_can_define_a_resource_and_open_its_records() {
    let app = TestApp::spawn().await;
    let (operator, operator_id) = app
        .signup_with_role(
            "Operator",
            &unique_email("operator"),
            "operator-password-1",
            Some("user"),
        )
        .await;
    app.set_admin(operator_id, true).await;

    let created = operator
        .post(app.url("/console/schema/new"))
        .form(&[
            ("name", "notes"),
            ("description", "Notes"),
            ("enabled", "on"),
        ])
        .send()
        .await
        .expect("create resource");
    assert_eq!(created.status(), 303);
    assert!(
        location_of(&created).ends_with("/console/schema/notes"),
        "create should open the new resource"
    );

    let added = operator
        .post(app.url("/console/schema/notes"))
        .form(&[
            ("intent", "add-field"),
            ("name", "title"),
            ("label", "Title"),
            ("field_type", "string"),
            ("required", "on"),
        ])
        .send()
        .await
        .expect("add field");
    assert_eq!(added.status(), 303);

    let permissions = operator
        .get(app.url("/console/permissions"))
        .send()
        .await
        .expect("permissions");
    let html = permissions.text().await.expect("permissions html");
    let resource_id = option_value(&html, "notes").expect("notes option");
    for action in ["read", "create"] {
        let saved = operator
            .post(app.url("/console/permissions"))
            .form(&[
                ("intent", "save"),
                ("resource_id", resource_id.as_str()),
                ("role", "user"),
                ("action", action),
                ("fields", "title"),
            ])
            .send()
            .await
            .expect("save permission");
        assert_eq!(saved.status(), 200);
    }

    let list = operator
        .get(app.url("/console/resources/notes"))
        .send()
        .await
        .expect("record list");
    assert_eq!(list.status(), 200);
    let body = list.text().await.expect("record list body");
    assert!(body.contains("No records"), "the record table should open");
    assert!(
        !body.contains("You don't have access"),
        "the operator's role should be allowed to read: {body}"
    );

    let record = operator
        .post(app.url("/console/resources/notes/new"))
        .form(&[("title", "Hello")])
        .send()
        .await
        .expect("create record");
    assert_eq!(record.status(), 303);

    let listed = operator
        .get(app.url("/console/resources/notes"))
        .send()
        .await
        .expect("record list again");
    let listed = listed.text().await.expect("listed body");
    assert!(listed.contains("Hello"), "the new record should be listed");
}

#[tokio::test]
async fn a_non_operator_cannot_post_a_schema_change() {
    let app = TestApp::spawn().await;
    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;

    let response = user
        .post(app.url("/console/schema/new"))
        .form(&[("name", "nope"), ("enabled", "on")])
        .send()
        .await
        .expect("create resource");
    assert_eq!(response.status(), 200);
    let body = response.text().await.expect("body");
    assert!(body.contains("isn't available"));
    assert!(!body.contains("Create resource"));
}

#[tokio::test]
async fn the_sidebar_lists_the_snaapi_groups() {
    let app = TestApp::spawn().await;
    let (user, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;

    let page = user.get(app.url("/console")).send().await.expect("home");
    assert_eq!(page.status(), 200);
    let body = page.text().await.expect("home body");
    for label in [
        "Manage",
        "Access",
        "Monitor",
        "Configure",
        "Overview",
        "Resources",
        "MCP",
        "Import",
        "Webhooks",
        "API keys",
        "Roles",
        "Permissions",
        "Users",
        "Audit",
        "Logs",
        "Settings",
    ] {
        assert!(body.contains(label), "sidebar should include {label}");
    }
    assert!(
        anchor_is_active(&body, "/console"),
        "overview should be the active item"
    );

    let logs = user
        .get(app.url("/console/logs"))
        .send()
        .await
        .expect("logs");
    assert_eq!(logs.status(), 200);
    let logs_body = logs.text().await.expect("logs body");
    assert!(logs_body.contains("Application logs are not stored."));
    assert!(
        anchor_is_active(&logs_body, "/console/logs"),
        "logs should be the active item"
    );
}

#[tokio::test]
async fn an_operator_sees_accounts_and_a_reader_does_not() {
    let app = TestApp::spawn().await;
    let email = unique_email("operator");
    let (operator, operator_id) = app
        .signup_with_role(
            "Console Operator",
            &email,
            "operator-password-1",
            Some("user"),
        )
        .await;
    app.set_admin(operator_id, true).await;

    let page = operator
        .get(app.url("/console/users"))
        .send()
        .await
        .expect("users");
    assert_eq!(page.status(), 200);
    let body = page.text().await.expect("users body");
    assert!(
        body.contains("Console Operator"),
        "the operator should see the account"
    );
    assert!(body.contains(&email), "the operator should see the email");

    let schema = operator
        .get(app.url("/console/schema/new"))
        .send()
        .await
        .expect("new resource");
    assert_eq!(schema.status(), 200);
    let schema_body = schema.text().await.expect("schema body");
    assert!(
        anchor_is_active(&schema_body, "/console/resources"),
        "schema pages stay highlighted under Resources"
    );
    assert!(schema_body.contains("New resource"));

    let (reader, _) = app
        .signup_with_role(
            "Reader",
            &unique_email("reader"),
            "reader-password-1",
            Some("user"),
        )
        .await;
    let denied = reader
        .get(app.url("/console/users"))
        .send()
        .await
        .expect("reader users");
    assert_eq!(denied.status(), 200);
    let denied_body = denied.text().await.expect("reader body");
    assert!(denied_body.contains("isn't available"));
    assert!(
        !denied_body.contains("Console Operator"),
        "a reader should not see another account"
    );
}

fn anchor_is_active(html: &str, href: &str) -> bool {
    let needle = format!("href=\"{href}\"");
    html.match_indices(&needle).any(|(index, _)| {
        let start = html[..index].rfind("<a").unwrap_or(index);
        let end = tag_end(&html[start..])
            .map(|offset| start + offset)
            .unwrap_or(html.len());
        html[start..end].contains("data-active=\"true\"")
    })
}

/// The index of the tag's closing `>`, ignoring `>` inside a quoted attribute.
fn tag_end(from_tag: &str) -> Option<usize> {
    let mut quoted = false;
    for (index, ch) in from_tag.char_indices() {
        match ch {
            '"' => quoted = !quoted,
            '>' if !quoted => return Some(index),
            _ => {}
        }
    }
    None
}

fn property_body(title: &str, listed_by: &str) -> Value {
    json!({
        "data": {
            "type": "properties",
            "attributes": {
                "title": title,
                "price": 750_000,
                "bedrooms": 3,
                "bathrooms": 2,
                "property_type": "house",
                "status": "active",
                "address": "123 Main St",
                "city": "Austin",
                "state": "TX",
                "zip_code": "78701",
                "listed_by": listed_by,
            }
        }
    })
}

fn location_of(response: &reqwest::Response) -> String {
    response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_owned()
}

fn option_value(html: &str, label: &str) -> Option<String> {
    let needle = format!(">{label}</option>");
    let index = html.find(&needle)?;
    let before = &html[..index];
    let marker = "value=\"";
    let value_at = before.rfind(marker)? + marker.len();
    let id = before[value_at..].split('"').next()?;
    if id.is_empty() {
        None
    } else {
        Some(id.to_owned())
    }
}
