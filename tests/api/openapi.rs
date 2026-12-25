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
    Resource::factory()
        .state(|resource, _| resource.name("blog_posts"))
        .create()
        .await?;

    // Act
    let response = app.get("/openapi.json").await;

    // Assert
    response.assert_ok().assert_header("content-type", "application/json");
    let spec = response.json();
    assert_eq!(spec["openapi"], "3.1.0");
    assert!(
        spec["info"]["description"].as_str().is_some_and(|text| {
            text.contains("JSON:API")
                && text.contains("CHARTER_REVEAL_SECRETS")
                && text.contains("••••••••")
                && text.contains("X-Reveal-Secrets")
        }),
        "{}",
        spec["info"]["description"]
    );
    assert!(spec["paths"]["/v1"]["get"].is_object());
    assert_eq!(spec["paths"]["/v1"]["get"]["operationId"], "listResources");
    assert!(
        spec["paths"]["/v1"]["get"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("application/vnd.api+json") && text.contains("401"))
    );
    assert_eq!(
        spec["paths"]["/v1"]["get"]["responses"]["200"]["content"]["application/vnd.api+json"]["schema"]["$ref"],
        "#/components/schemas/ResourceIndex"
    );
    assert!(spec["paths"]["/api/auth/token"]["post"].is_object());
    assert_eq!(
        spec["paths"]["/api/auth/token"]["post"]["responses"]["429"]["$ref"],
        "#/components/responses/TooManyRequests"
    );
    assert_eq!(
        spec["paths"]["/api/auth/token"]["post"]["responses"]["415"]["$ref"],
        "#/components/responses/JsonUnsupportedMediaType"
    );
    assert!(spec["paths"]["/api/auth/token"]["delete"].is_object());
    assert!(spec["paths"]["/api/user"]["get"].is_object());
    assert!(spec["paths"]["/api/user"]["patch"].is_object());
    assert!(spec["paths"]["/api/user/password"]["put"].is_object());
    assert!(
        spec["paths"]["/api/user/password"]["put"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("422") && text.contains("bearer token") && text.contains("401"))
    );
    assert_eq!(
        spec["paths"]["/api/user/password"]["put"]["responses"]["401"]["$ref"],
        "#/components/responses/Unauthenticated"
    );
    assert!(spec["paths"]["/api/users"].is_null());
    assert_eq!(spec["servers"][0]["description"], "This Charter server");
    assert_eq!(spec["components"]["securitySchemes"]["bearerAuth"]["scheme"], "bearer");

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
    assert_eq!(list["operationId"], "listPosts");
    assert_eq!(list["summary"], "List posts");
    assert_eq!(list["tags"][0], "Posts");
    assert_eq!(
        list["responses"]["401"]["$ref"],
        "#/components/responses/Unauthenticated"
    );
    let bad_request = &list["responses"]["400"]["content"]["application/vnd.api+json"];
    assert_eq!(bad_request["schema"]["$ref"], "#/components/schemas/ErrorDocument");
    assert_eq!(bad_request["example"]["errors"][0]["status"], "400");
    assert_eq!(bad_request["example"]["errors"][0]["code"], "invalid_query_param");
    let create = &spec["paths"]["/v1/posts"]["post"]["responses"];
    assert_eq!(create["401"]["$ref"], "#/components/responses/Unauthenticated");
    assert_eq!(create["403"]["$ref"], "#/components/responses/Forbidden");
    assert_eq!(
        create["409"]["content"]["application/vnd.api+json"]["example"]["errors"][0]["code"],
        "conflict"
    );
    assert_eq!(
        create["409"]["content"]["application/vnd.api+json"]["example"]["errors"][0]["detail"],
        "a posts record already holds that value for unique field(s) `views`"
    );
    assert_eq!(
        create["415"]["description"],
        "writes require Content-Type: application/vnd.api+json."
    );
    assert_eq!(
        spec["paths"]["/v1/posts"]["post"]["requestBody"]["content"]["application/vnd.api+json"]["example"]["data"]["type"],
        "posts"
    );
    assert_eq!(
        create["422"]["content"]["application/vnd.api+json"]["example"]["errors"][0]["code"],
        "required"
    );
    assert!(parameter(list, "title__contains").is_some());
    assert!(parameter(list, "views__contains").is_none());
    assert!(parameter(list, "published__gt").is_none());
    assert!(parameter(list, "reveal").is_none());
    let sort = parameter(list, "_sort").expect("sort")["schema"]["enum"]
        .as_array()
        .expect("sort enum");
    assert!(sort.iter().any(|value| value == "views"));
    assert!(sort.iter().any(|value| value == "-views"));
    assert!(sort.iter().all(|value| value != "body" && value != "-body"));

    let get = &spec["paths"]["/v1/posts/{id}"]["get"];
    assert_eq!(get["operationId"], "getPost");
    assert_eq!(get["summary"], "Get a post");
    assert!(get["description"].as_str().is_some_and(|text| !text.is_empty()));
    assert!(parameter(get, "id").is_none());
    assert!(parameter(get, "fields").is_some());
    assert!(parameter(get, "reveal").is_some());
    assert!(parameter(get, "reveal_sensitive").is_some());
    assert_eq!(
        spec["paths"]["/v1/posts/{id}"]["parameters"][0]["$ref"],
        "#/components/parameters/RecordId"
    );
    assert_eq!(get["responses"]["404"]["$ref"], "#/components/responses/NotFound");
    assert_eq!(spec["paths"]["/v1/posts"]["post"]["operationId"], "createPost");
    assert_eq!(spec["paths"]["/v1/posts"]["post"]["summary"], "Create a post");
    assert_eq!(spec["paths"]["/v1/posts/{id}"]["put"]["operationId"], "replacePost");
    assert_eq!(spec["paths"]["/v1/posts/{id}"]["patch"]["operationId"], "updatePost");
    assert_eq!(spec["paths"]["/v1/posts/{id}"]["delete"]["operationId"], "deletePost");
    assert_eq!(spec["paths"]["/v1/posts/{id}"]["delete"]["summary"], "Delete a post");
    assert_eq!(spec["paths"]["/v1/blog_posts"]["get"]["operationId"], "listBlogPosts");
    assert_eq!(
        spec["paths"]["/v1/blog_posts/{id}"]["get"]["operationId"],
        "getBlogPost"
    );
    assert_eq!(
        spec["paths"]["/v1/blog_posts/{id}"]["get"]["summary"],
        "Get a blog post"
    );

    let tag_names = spec["tags"]
        .as_array()
        .expect("tags")
        .iter()
        .filter_map(|tag| tag["name"].as_str())
        .collect::<Vec<_>>();
    assert!(tag_names.contains(&"Posts"));
    assert!(tag_names.contains(&"BlogPosts"));
    assert!(!tag_names.contains(&"Drafts"));

    let schemas = &spec["components"]["schemas"];
    let title = &schemas["PostWriteAttributes"]["properties"]["title"];
    assert_eq!(title["type"], "string");
    assert_eq!(title["minLength"], 3);
    assert!(
        title["examples"][0]
            .as_str()
            .is_some_and(|example| example.chars().count() >= 3)
    );
    assert!(
        schemas["PostWriteAttributes"]["required"]
            .as_array()
            .expect("required")
            .iter()
            .any(|name| name == "title")
    );
    assert!(schemas["PostWriteAttributes"]["properties"].get("created_at").is_none());
    assert!(schemas["PostAttributes"]["properties"].get("created_at").is_some());
    assert!(
        schemas["Post"]["description"]
            .as_str()
            .is_some_and(|text| !text.is_empty())
    );
    assert!(schemas["BlogPost"].is_object());
    assert_eq!(
        schemas["CreatePostRequest"]["properties"]["data"]["$ref"],
        "#/components/schemas/CreatePost"
    );

    let author = &schemas["PostAttributes"]["properties"]["author_id"];
    assert_eq!(author["x-charter-relation"]["resource"], "auth_users");
    assert_eq!(author["x-charter-relation"]["type"], "many-to-one");
    assert_eq!(author["x-charter-relation"]["name"], "author");
    assert_eq!(author["x-charter-relation"]["onDelete"], "restrict");
    assert_eq!(shape(author)["format"], "uuid");

    let status = shape(&schemas["PostAttributes"]["properties"]["status"]);
    let values = status["enum"].as_array().expect("enum");
    assert!(values.iter().any(|value| value == "draft"));
    assert!(values.iter().any(|value| value == "live"));
    assert_eq!(status["examples"][0], "draft");
    assert_eq!(shape(author)["examples"][0], "00000000-0000-4000-8000-000000000000");

    assert_eq!(
        list["responses"]["200"]["content"]["application/vnd.api+json"]["schema"]["$ref"],
        "#/components/schemas/PostCollection"
    );
    assert_eq!(
        schemas["PostCollection"]["properties"]["meta"]["$ref"],
        "#/components/schemas/PaginationMeta"
    );
    assert!(schemas["PaginationMeta"]["properties"]["total"].is_object());
    assert_eq!(schemas["PaginationMeta"]["examples"][0]["limit"], 100);
    assert!(schemas["JsonApiError"]["properties"]["code"].is_object());
    assert!(schemas["JsonApiError"]["properties"]["source"].is_object());
    assert!(schemas["ErrorDocument"]["properties"]["errors"].is_object());

    // Act
    let yaml = app.get("/openapi.yaml").await;

    // Assert
    yaml.assert_ok()
        .assert_header("content-type", "text/yaml; charset=utf-8");
    let yaml = yaml.text();
    assert!(yaml.contains("/v1"), "{yaml}");
    assert!(yaml.contains("/v1/posts"), "{yaml}");
    assert!(yaml.contains("/v1/pages"), "{yaml}");
    assert!(!yaml.contains("drafts"), "{yaml}");

    // Act
    let catalog = app.get("/.well-known/api-catalog").await;

    // Assert
    catalog
        .assert_ok()
        .assert_header("content-type", "application/linkset+json")
        .assert_header(
            "link",
            "</.well-known/api-catalog>; rel=\"api-catalog\", </llms.txt>; rel=\"describedby\"; type=\"text/markdown\"",
        );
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
    let docs = catalog["linkset"][0]["service-doc"][0]["href"]
        .as_str()
        .expect("service-doc");
    assert!(docs.ends_with("/docs"), "{docs}");
    let llms = catalog["linkset"][0]["service-meta"][0]["href"]
        .as_str()
        .expect("service-meta");
    assert!(llms.ends_with("/llms.txt"), "{llms}");

    app.request(Method::HEAD, "/.well-known/api-catalog")
        .await
        .assert_ok()
        .assert_header(
            "link",
            "</.well-known/api-catalog>; rel=\"api-catalog\", </llms.txt>; rel=\"describedby\"; type=\"text/markdown\"",
        );

    Ok(())
}

#[laravel::test]
async fn error_responses_document_the_error_document(app: Application) {
    // Act
    let spec = app.get("/openapi.json").await.assert_ok().json();

    // Assert
    let responses = &spec["components"]["responses"];

    for (name, status) in [
        ("BadRequest", "400"),
        ("Unauthenticated", "401"),
        ("Forbidden", "403"),
        ("NotFound", "404"),
        ("Conflict", "409"),
        ("UnsupportedMediaType", "415"),
        ("UnprocessableEntity", "422"),
        ("TooManyRequests", "429"),
    ] {
        let media = &responses[name]["content"]["application/vnd.api+json"];
        assert_eq!(media["schema"]["$ref"], "#/components/schemas/ErrorDocument", "{name}");
        assert_eq!(media["example"]["errors"][0]["status"], status, "{name}");
        assert!(
            media["example"]["errors"][0]["code"]
                .as_str()
                .is_some_and(|code| !code.is_empty()),
            "{name}"
        );
        assert!(
            media["example"]["errors"][0]["title"]
                .as_str()
                .is_some_and(|title| !title.is_empty()),
            "{name}"
        );
    }

    let issue = &spec["paths"]["/api/auth/token"]["post"]["responses"];
    assert_eq!(issue["400"]["$ref"], "#/components/responses/BadRequest");
    assert_eq!(issue["401"]["$ref"], "#/components/responses/Unauthenticated");
    assert_eq!(issue["422"]["$ref"], "#/components/responses/UnprocessableEntity");
    let password = &spec["paths"]["/api/user/password"]["put"]["responses"];
    assert_eq!(password["400"]["$ref"], "#/components/responses/BadRequest");
    assert_eq!(password["401"]["$ref"], "#/components/responses/Unauthenticated");
    assert_eq!(
        password["422"]["content"]["application/vnd.api+json"]["example"]["errors"][0]["detail"],
        "current password is incorrect"
    );
    assert!(
        spec["components"]["responses"]["Unauthenticated"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("bearer token"))
    );
}

#[laravel::test]
async fn the_spec_is_cached_and_refreshes_after_a_schema_change(app: Application) -> laravel::Result<()> {
    let mut posts = Resource::factory()
        .state(|resource, _| resource.name("posts").description("Blog posts"))
        .create()
        .await?;

    let first = app.get("/openapi.json").await;
    first.assert_ok().assert_header("cache-control", "public, max-age=30");
    assert!(
        first.json()["paths"]["/v1/posts"]["get"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("Blog posts"))
    );

    let cached = app.get("/openapi.json").await.assert_ok().json();
    assert_eq!(cached, first.json());

    laravel::model::update!(posts {
        description: Some("Updated posts".to_string()),
    })
    .await?;

    let fresh = app.get("/openapi.json").await.assert_ok().json();
    assert!(
        fresh["paths"]["/v1/posts"]["get"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("Updated posts")),
        "{fresh}"
    );

    app.travel(31.seconds());

    let expired = app.get("/openapi.json").await.assert_ok().json();
    assert!(
        expired["paths"]["/v1/posts"]["get"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("Updated posts")),
        "{expired}"
    );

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
                section: None,
                position: None,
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

fn with_sso_and_signup() -> Application {
    app::testing::configure()
        .with_env("CHARTER_AUTH_MODE", "sso")
        .with_env("CHARTER_ALLOW_SIGNUP", "true")
        .create()
}

#[laravel::test]
async fn writable_enums_and_examples_follow_binding_rules(app: Application) -> laravel::Result<()> {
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
        true,
        false,
        false,
        false,
        Some(json!({ "one_of": ["published", "archived"] })),
    )
    .await?;

    let email = Field::factory()
        .state(|field, _| field.name("email").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &email,
        true,
        false,
        false,
        false,
        Some(json!({ "email": true })),
    )
    .await?;

    let website = Field::factory()
        .state(|field, _| field.name("website").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &website,
        true,
        false,
        false,
        false,
        Some(json!({ "url": true })),
    )
    .await?;

    let sku = Field::factory()
        .state(|field, _| field.name("sku").field_type("string"))
        .create()
        .await?;
    attach(
        &articles,
        &sku,
        true,
        false,
        false,
        true,
        Some(json!({ "regex": "^[A-Z]{3}-[0-9]{4}$" })),
    )
    .await?;

    let due_at = Field::factory()
        .state(|field, _| field.name("due_at").field_type("datetime"))
        .create()
        .await?;
    attach(
        &articles,
        &due_at,
        true,
        false,
        false,
        false,
        Some(json!({ "after_today": true })),
    )
    .await?;

    // Act
    let spec = app.get("/openapi.json").await.assert_ok().json();

    // Assert
    let status_schema = &spec["components"]["schemas"]["ArticleWriteAttributes"]["properties"]["status"];
    let status = shape(status_schema);
    let values = status["enum"].as_array().expect("enum");
    assert_eq!(values, &vec![json!("published"), json!("archived")]);
    assert_eq!(status["examples"][0], "published");
    assert!(
        status_schema["description"]
            .as_str()
            .is_some_and(|text| text.contains("One of published, archived.") && !text.contains("draft")),
        "{}",
        status_schema["description"]
    );

    let read_status = shape(&spec["components"]["schemas"]["ArticleAttributes"]["properties"]["status"]);
    assert_eq!(
        read_status["enum"].as_array().expect("read enum"),
        &vec![json!("published"), json!("archived")]
    );

    let example = &spec["paths"]["/v1/articles"]["post"]["requestBody"]["content"]["application/vnd.api+json"]["example"]
        ["data"]["attributes"];
    assert_eq!(example["email"], "ada@example.com");
    assert_eq!(example["website"], "https://example.com");
    assert_eq!(example["sku"], "DOC-0001");
    assert_eq!(example["status"], "published");
    let due = example["due_at"].as_str().expect("due_at");
    assert_ne!(due, "2020-01-01T00:00:00Z");
    assert!(due > "2020-01-01T00:00:00Z", "{due}");

    assert_eq!(
        spec["paths"]["/v1/articles"]["post"]["responses"]["409"]["content"]["application/vnd.api+json"]["example"]["errors"]
            [0]["detail"],
        "an articles record already holds that value for unique field(s) `sku`"
    );
    assert_eq!(
        spec["components"]["responses"]["Conflict"]["content"]["application/vnd.api+json"]["example"]["errors"][0]["detail"],
        "an articles record already holds that value for unique field(s) `sku`"
    );

    Ok(())
}

#[laravel::test]
async fn sensitive_fields_document_masking_and_reveal(app: Application) -> laravel::Result<()> {
    // Arrange
    let vaults = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;

    let title = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;
    attach(&vaults, &title, true, true, true, false, None).await?;

    let pin = Field::factory()
        .state(|field, _| field.name("pin").field_type("number").sensitive(true))
        .create()
        .await?;
    attach(&vaults, &pin, false, false, false, false, None).await?;

    // Act
    let spec = app.get("/openapi.json").await.assert_ok().json();

    // Assert
    let list = &spec["paths"]["/v1/vaults"]["get"];
    assert!(parameter(list, "reveal").is_some());
    assert!(parameter(list, "reveal_sensitive").is_some());
    assert!(parameter(list, "X-Reveal-Secrets").is_some());
    assert_eq!(parameter(list, "X-Reveal-Secrets").expect("header")["in"], "header");
    assert!(parameter(list, "pin").is_none());
    assert!(parameter(list, "pin__eq").is_none());
    assert!(parameter(list, "pin__is_null").is_some());
    assert!(parameter(list, "title").is_some());
    let sort = parameter(list, "_sort").expect("sort")["schema"]["enum"]
        .as_array()
        .expect("sort enum");
    assert!(sort.iter().any(|value| value == "title"));
    assert!(sort.iter().all(|value| value != "pin" && value != "-pin"));
    assert!(
        list["description"]
            .as_str()
            .is_some_and(|text| text.contains("CHARTER_REVEAL_SECRETS") && text.contains("••••••••")),
        "{}",
        list["description"]
    );

    let get = &spec["paths"]["/v1/vaults/{id}"]["get"];
    assert!(parameter(get, "reveal").is_some());
    assert!(parameter(get, "reveal_sensitive").is_some());
    assert!(parameter(get, "X-Reveal-Secrets").is_some());
    assert!(
        get["description"]
            .as_str()
            .is_some_and(|text| text.contains("reveal") && text.contains("CHARTER_REVEAL_SECRETS")),
        "{}",
        get["description"]
    );

    let pin_read = &spec["components"]["schemas"]["VaultAttributes"]["properties"]["pin"];
    assert_eq!(pin_read["x-charter-sensitive"], true);
    assert_eq!(pin_read["examples"][0], "••••••••");
    let options = pin_read["anyOf"].as_array().expect("masked union");
    assert!(
        options
            .iter()
            .any(|option| option["const"] == "••••••••" && option["type"] == "string")
    );
    assert!(options.iter().any(|option| option["type"] == "number"));
    assert!(options.iter().any(|option| option["type"] == "null"));
    assert!(
        pin_read["description"]
            .as_str()
            .is_some_and(|text| text.contains("sensitive") && text.contains("stored value")),
        "{}",
        pin_read["description"]
    );

    let pin_write = shape(&spec["components"]["schemas"]["VaultWriteAttributes"]["properties"]["pin"]);
    assert_eq!(pin_write["type"], "number");
    assert_eq!(
        spec["components"]["schemas"]["VaultWriteAttributes"]["properties"]["pin"]["x-charter-sensitive"],
        true
    );
    assert!(
        spec["components"]["schemas"]["VaultWriteAttributes"]["properties"]["pin"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("plaintext")),
        "{}",
        spec["components"]["schemas"]["VaultWriteAttributes"]["properties"]["pin"]["description"]
    );

    let title_read = shape(&spec["components"]["schemas"]["VaultAttributes"]["properties"]["title"]);
    assert_eq!(title_read["type"], "string");
    assert!(
        spec["components"]["schemas"]["VaultAttributes"]["properties"]["title"]
            .get("x-charter-sensitive")
            .is_none()
    );

    Ok(())
}

#[laravel::test(app = with_sso_and_signup)]
async fn auth_paths_follow_config(app: Application) -> laravel::Result<()> {
    let spec = app.get("/openapi.json").await.assert_ok().json();

    assert!(spec["paths"]["/api/auth/token"]["post"].is_null());
    assert!(spec["paths"]["/api/auth/token"]["delete"].is_object());
    assert!(spec["paths"]["/api/auth/token/session"]["post"].is_object());
    assert!(spec["paths"]["/api/user/password"].is_null());
    assert!(spec["paths"]["/api/users"].is_null());
    assert!(
        spec["info"]["description"]
            .as_str()
            .is_some_and(|text| text.contains("CHARTER_AUTH_MODE=sso"))
    );

    Ok(())
}
