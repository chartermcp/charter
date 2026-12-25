use app::models::{Field, Resource};
use laravel::testing::prelude::*;
use serde_json::json;

#[laravel::test]
async fn attaching_a_field_via_prompts_persists_binding_rules(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| field.name("title").field_type("string").content_type("string"))
        .create()
        .await?;
    let resource_label = format!("{} - {}", resource.name, resource.id);

    app.command("fields:attach")
        .expects_search("Which field should be attached?", "title", field.id)
        .expects_question("Which resource should this field be attached to?", &resource_label)
        .expects_confirmation("Required on create?", true)
        .expects_confirmation("Sortable?", true)
        .expects_confirmation("Searchable?", false)
        .expects_confirmation("Unique?", false)
        .expects_multiselect("Validation rules (optional)", ["min_length", "max_length"])
        .expects_question("min_length value", "1")
        .expects_question("max_length value", "255")
        .expects_question("Default value (optional)", "Untitled")
        .expects_confirmation(
            format!("Attach field `{}` to resource `{}`?", field.name, resource.name),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("attached to resource")
        .assert_error_output_contains("2 validation rules");

    let bound = resource.fields().joined().find_or_fail(field.id).await?;

    assert!(bound.join.required);
    assert!(bound.join.sortable);
    assert!(!bound.join.searchable);
    assert!(!bound.join.unique);
    assert_eq!(bound.join.default_value, Some(json!("Untitled")));
    assert_eq!(
        bound.join.validations,
        Some(json!({
            "min_length": 1,
            "max_length": 255
        }))
    );
    assert_eq!(bound.join.generated_from, None);

    Ok(())
}

#[laravel::test]
async fn attaching_with_ids_skips_picker_prompts(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("pages"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| field.name("slug").field_type("string").content_type("string"))
        .create()
        .await?;

    app.command(&format!("fields:attach {} {}", field.id, resource.id))
        .expects_confirmation("Required on create?", false)
        .expects_confirmation("Sortable?", false)
        .expects_confirmation("Searchable?", true)
        .expects_confirmation("Unique?", true)
        .expects_multiselect("Validation rules (optional)", ["email"])
        .expects_question("Default value (optional)", "editor@example.com")
        .expects_confirmation(
            format!("Attach field `{}` to resource `{}`?", field.name, resource.name),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("1 validation rule");

    let bound = resource.fields().joined().find_or_fail(field.id).await?;

    assert!(!bound.join.required);
    assert!(bound.join.searchable);
    assert!(bound.join.unique);
    assert_eq!(bound.join.default_value, Some(json!("editor@example.com")));
    assert_eq!(bound.join.validations, Some(json!({ "email": true })));

    Ok(())
}

#[laravel::test]
async fn attaching_rejects_an_already_attached_field(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;

    resource.fields().attach(&field).await?;

    let result = app
        .command(&format!("fields:attach {} {}", field.id, resource.id))
        .await;

    result.assert_failed().assert_error_output_contains("already attached");

    Ok(())
}

#[laravel::test]
async fn attaching_with_no_fields_reports_an_error(app: Application) -> laravel::Result<()> {
    app.command("fields:attach")
        .await
        .assert_successful()
        .assert_error_output_contains("No fields found.");

    Ok(())
}

#[laravel::test]
async fn attaching_with_no_resources_reports_an_error(app: Application) -> laravel::Result<()> {
    let field = Field::factory().state(|field, _| field.name("title")).create().await?;

    app.command(&format!("fields:attach {}", field.id))
        .await
        .assert_successful()
        .assert_error_output_contains("No resources found.");

    Ok(())
}

#[laravel::test]
async fn declining_attach_leaves_the_database_unchanged(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| field.name("title").field_type("string"))
        .create()
        .await?;

    app.command(&format!("fields:attach {} {}", field.id, resource.id))
        .expects_confirmation("Required on create?", false)
        .expects_confirmation("Sortable?", false)
        .expects_confirmation("Searchable?", false)
        .expects_confirmation("Unique?", false)
        .expects_multiselect("Validation rules (optional)", Vec::<&str>::new())
        .expects_question("Default value (optional)", "")
        .expects_confirmation(
            format!("Attach field `{}` to resource `{}`?", field.name, resource.name),
            false,
        )
        .await
        .assert_successful()
        .assert_output_contains("Attachment cancelled.");

    assert!(resource.fields().joined().find(field.id).await?.is_none());

    Ok(())
}

#[laravel::test]
async fn attaching_a_sensitive_field_skips_unique_search_and_sort(app: Application) -> laravel::Result<()> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("vaults"))
        .create()
        .await?;
    let field = Field::factory()
        .state(|field, _| {
            field
                .name("api_key")
                .field_type("string")
                .content_type("string")
                .sensitive(true)
        })
        .create()
        .await?;

    app.command(&format!("fields:attach {} {}", field.id, resource.id))
        .expects_confirmation("Required on create?", false)
        .expects_multiselect("Validation rules (optional)", Vec::<&str>::new())
        .expects_question("Default value (optional)", "")
        .expects_confirmation(
            format!("Attach field `{}` to resource `{}`?", field.name, resource.name),
            true,
        )
        .await
        .assert_successful()
        .assert_error_output_contains("attached to resource");

    let bound = resource.fields().joined().find_or_fail(field.id).await?;

    assert!(!bound.join.sortable);
    assert!(!bound.join.searchable);
    assert!(!bound.join.unique);

    Ok(())
}
