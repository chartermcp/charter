use app::actions::resources::{self, NewResource};
use app::jobs::ProcessResource;
use app::models::{Field, Resource, ResourceField};
use app::support::names;
use laravel::db;
use laravel::model::joined;
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn process_resource_creates_data_table_indexes(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    app.job(ProcessResource {
        resource: resource.clone(),
    })
    .await
    .assert_succeeded();

    let connection = db::default_connection()?;

    assert!(connection.schema().has_table("posts").await?);
    assert!(connection.schema().has_index("posts", ["deleted_at"]).await?);
    assert!(connection.schema().has_index("posts", ["created_at"]).await?);
    assert!(connection.schema().has_index("posts", ["data"]).await?);

    Ok(())
}

#[laravel::test]
async fn attaching_a_field_persists_binding_flags(app: Application) -> laravel::Result<()> {
    let _app = app;
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory().state(|field, _| field.name("title")).create().await?;

    resource
        .fields()
        .attach((
            &field,
            joined!(ResourceField {
                required: true,
                sortable: true,
                searchable: true,
                unique: true,
                default_value: Some(json!("Untitled")),
                validations: Some(json!({ "minLength": 1 })),
                generated_from: None,
                section: None,
                position: None,
            }),
        ))
        .await?;

    let bound = resource.fields().joined().find_or_fail(field.id).await?;

    assert!(bound.join.required);
    assert!(bound.join.sortable);
    assert!(bound.join.searchable);
    assert!(bound.join.unique);
    assert_eq!(bound.join.default_value, Some(json!("Untitled")));
    assert_eq!(bound.join.validations, Some(json!({ "minLength": 1 })));
    assert_eq!(bound.join.generated_from, None);

    Ok(())
}

#[laravel::test]
async fn identifier_validation_accepts_docs_compliant_names(_app: Application) -> laravel::Result<()> {
    assert!(names::validate_identifier("posts").is_ok());
    assert!(names::validate_identifier("author_id").is_ok());
    assert!(names::validate_identifier("BlogPosts").is_ok());

    assert!(
        names::validate_identifier("_internal")
            .unwrap_err()
            .contains("reserved for system tables")
    );
    assert!(
        names::validate_identifier("auth_users")
            .unwrap_err()
            .contains("reserved resource name")
    );
    assert!(
        names::validate_identifier("blog-posts")
            .unwrap_err()
            .contains("letters, digits, and underscores")
    );
    assert!(
        names::validate_identifier("1posts")
            .unwrap_err()
            .contains("must start with a letter")
    );

    Ok(())
}

#[laravel::test]
async fn reserved_resource_names_are_refused(_app: Application) -> laravel::Result<()> {
    for name in [
        "users",
        "Users",
        "sessions",
        "jobs",
        "migrations",
        "auth_users",
        "errors",
    ] {
        let error = names::validate_resource_name(name).expect_err(name);

        assert!(error.contains("reserved"), "{name}: {error}");
    }

    assert!(names::validate_resource_name("posts").is_ok());

    Ok(())
}

#[laravel::test]
async fn a_resource_cannot_take_the_name_of_an_existing_table(_app: Application) -> laravel::Result<()> {
    let error = resources::create(NewResource {
        name: "users".to_string(),
        enabled: true,
        description: None,
        read_only: false,
        allow_anonymous_access: false,
    })
    .await
    .expect_err("users is reserved");

    assert!(error.to_string().contains("reserved"));

    db::default_connection()?
        .schema()
        .create("legacy_orders", |table| {
            table.uuid("id").primary();
        })
        .await?;

    let error = resources::validate_name("legacy_orders")
        .await
        .expect_err("table already exists");

    assert!(error.contains("already exists"), "{error}");
    assert!(resources::validate_name("fresh_name").await.is_ok());

    Ok(())
}

#[laravel::test]
async fn a_resource_may_keep_the_table_it_already_owns(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    app.job(ProcessResource { resource }).await.assert_succeeded();

    assert!(resources::validate_name("posts").await.is_ok());

    Ok(())
}
