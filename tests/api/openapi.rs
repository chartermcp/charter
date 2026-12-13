use app::models::{Field, Resource, ResourceField};
use laravel::http::Method;
use laravel::model::joined;
use laravel::testing::prelude::*;
use serde_json::Value;

fn without_openapi() -> Application {
    app::testing::configure()
        .with_env("CHARTER_DISABLE_OPENAPI", "true")
        .create()
}

#[laravel::test]
async fn the_spec_matches_the_enabled_resources(app: Application) -> laravel::Result<()> {
    // Arrange
    let posts = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;

    let title = Field::factory()
        .state(|field, _| {
            field
                .name("title")
                .field_type("string")
                .display_name("Title")
                .description("The title")
        })
        .create()
        .await?;
    attach(
        &posts,
        &title,
        true,
        true,
        true,
        false,
        Some(json!({ "min_length": 3 })),
    )
    .await?;

    let body = Field::factory()
        .state(|field, _| field.name("body").field_type("text"))
        .create()
        .await?;
    attach(&posts, &body, false, false, true, false, None).await?;

    let views = Field::factory()
        .state(|field, _| field.name("views").field_type("number"))
        .create()
        .await?;
    attach(&posts, &views, false, true, false, true, None).await?;

    let published = Field::factory()
        .state(|field, _| field.name("published").field_type("boolean"))
        .create()
        .await?;
    attach(&posts, &published, false, false, false, false, None).await?;

    let author = Field::factory()
        .state(|field, _| {
            field.name("author_id").field_type("relation").relations(Some(json!({
                "resource": "auth_users",
                "type": "many-to-one",
                "name": "author",
                "onDelete": "restrict",
            })))
        })
        .create()
        .await?;
    attach(&posts, &author, false, false, false, false, None).await?;

    let status = Field::factory()
        .state(|field, _| {
            field
                .name("status")
                .field_type("enum")
                .enum_values(Some(json!(["draft", "live"])))
        })
        .create()
        .await?;
    attach(&posts, &status, false, false, false, false, None).await?;

    Resource::factory()
        .disabled()
        .state(|resource, _| resource.name("drafts"))
        .create()
        .await?;
    Resource::factory()
        .read_only()
        .state(|resource, _| resource.name("pages"))
        .create()
        .await?;

    // Act
    let response = app.get("/openapi.json").await;

    // Assert
    response.assert_ok().assert_header("content-type", "application/json");
    let spec = response.json();
    assert_eq!(spec["openapi"], "3.1.0");
    assert_eq!(spec["components"]["securitySchemes"]["bearer"]["scheme"], "bearer");

    assert!(spec["paths"]["/v1/posts"]["get"].is_object());
    assert!(spec["paths"]["/v1/posts"]["post"].is_object());
    assert!(spec["paths"]["/v1/posts/{id}"]["put"].is_object());
    assert!(spec["paths"]["/v1/posts/{id}"]["patch"].is_object());
    assert!(spec["paths"]["/v1/posts/{id}"]["delete"].is_object());
    assert!(spec["paths"]["/v1/drafts"].is_null());
    assert!(spec["paths"]["/v1/pages"]["get"].is_object());
    assert!(spec["paths"]["/v1/pages"]["post"].is_null());
    assert!(spec["paths"]["/v1/pages/{id}"]["put"].is_null());

    let list = &spec["paths"]["/v1/posts"]["get"];
    assert!(parameter(list, "title__contains").is_some());
    assert!(parameter(list, "views__contains").is_none());
    assert!(parameter(list, "published__gt").is_none());
    let sort = parameter(list, "_sort").expect("sort")["schema"]["enum"]
        .as_array()
        .expect("sort enum");
    assert!(sort.iter().any(|value| value == "views"));
    assert!(sort.iter().any(|value| value == "-views"));
    assert!(sort.iter().all(|value| value != "body" && value != "-body"));

    let schemas = &spec["components"]["schemas"];
    let title = &schemas["posts_write_attributes"]["properties"]["title"];
    assert_eq!(title["type"], "string");
    assert_eq!(title["minLength"], 3);
    assert!(
        schemas["posts_write_attributes"]["required"]
            .as_array()
            .expect("required")
            .iter()
            .any(|name| name == "title")
    );
    assert!(
        schemas["posts_write_attributes"]["properties"]
            .get("created_at")
            .is_none()
    );
    assert!(schemas["posts_attributes"]["properties"].get("created_at").is_some());

    let author = &schemas["posts_attributes"]["properties"]["author_id"];
    assert_eq!(author["x-charter-relation"]["resource"], "auth_users");
    assert_eq!(author["x-charter-relation"]["type"], "many-to-one");
    assert_eq!(author["x-charter-relation"]["name"], "author");
    assert_eq!(author["x-charter-relation"]["onDelete"], "restrict");
    assert_eq!(shape(author)["format"], "uuid");

    let status = shape(&schemas["posts_attributes"]["properties"]["status"]);
    let values = status["enum"].as_array().expect("enum");
    assert!(values.iter().any(|value| value == "draft"));
    assert!(values.iter().any(|value| value == "live"));

    assert_eq!(
        list["responses"]["200"]["content"]["application/vnd.api+json"]["schema"]["$ref"],
        "#/components/schemas/posts_collection"
    );
    assert_eq!(
        schemas["posts_collection"]["properties"]["meta"]["$ref"],
        "#/components/schemas/Meta"
    );
    assert!(schemas["Meta"]["properties"]["total"].is_object());
    assert!(schemas["Error"]["properties"]["code"].is_object());
    assert!(schemas["Error"]["properties"]["source"].is_object());

    // Act
    let yaml = app.get("/openapi.yaml").await;

    // Assert
    yaml.assert_ok().assert_header("content-type", "application/yaml");
    let yaml = yaml.text();
    assert!(yaml.contains("/v1/posts"), "{yaml}");
    assert!(yaml.contains("/v1/pages"), "{yaml}");
    assert!(!yaml.contains("drafts"), "{yaml}");

    // Act
    let catalog = app.get("/.well-known/api-catalog").await;

    // Assert
    catalog
        .assert_ok()
        .assert_header("content-type", "application/linkset+json")
        .assert_header("link", "</.well-known/api-catalog>; rel=\"api-catalog\"");
    let catalog = catalog.json();
    let anchor = catalog["linkset"][0]["anchor"].as_str().expect("anchor");
    assert!(anchor.ends_with("/v1"), "{anchor}");
    let hrefs = catalog["linkset"][0]["service-desc"]
        .as_array()
        .expect("service-desc")
        .iter()
        .filter_map(|link| link["href"].as_str())
        .collect::<Vec<_>>();
    assert!(hrefs.iter().any(|href| href.ends_with("/openapi.json")));
    assert!(hrefs.iter().any(|href| href.ends_with("/openapi.yaml")));
    assert!(catalog["linkset"][0].get("service-doc").is_none());
    assert!(catalog["linkset"][0].get("service-meta").is_none());

    app.request(Method::HEAD, "/.well-known/api-catalog")
        .await
        .assert_ok()
        .assert_header("link", "</.well-known/api-catalog>; rel=\"api-catalog\"");

    Ok(())
}

#[laravel::test(app = without_openapi)]
async fn openapi_is_off_when_disabled(app: Application) {
    // Act
    let json = app.get("/openapi.json").await;
    let yaml = app.get("/openapi.yaml").await;
    let catalog = app.get("/.well-known/api-catalog").await;

    // Assert
    json.assert_not_found();
    yaml.assert_not_found();
    catalog.assert_not_found();
}

async fn attach(
    resource: &Resource,
    field: &Field,
    required: bool,
    sortable: bool,
    searchable: bool,
    unique: bool,
    validations: Option<Value>,
) -> laravel::Result<()> {
    resource
        .fields()
        .attach((
            field,
            joined!(ResourceField {
                required: required,
                sortable: sortable,
                searchable: searchable,
                unique: unique,
                default_value: None,
                validations: validations,
                generated_from: None,
            }),
        ))
        .await?;

    Ok(())
}

fn parameter<'a>(operation: &'a Value, name: &str) -> Option<&'a Value> {
    operation["parameters"]
        .as_array()?
        .iter()
        .find(|parameter| parameter["name"] == name)
}

/// The schema itself, or the non-null branch when the field is optional.
fn shape(schema: &Value) -> &Value {
    schema.get("anyOf").and_then(|options| options.get(0)).unwrap_or(schema)
}
