use app::jobs::ProcessResource;
use app::models::{Field, Resource, ResourceField, Role, User};
use app::support::authz::Action;
use app::support::tokens;
use laravel::model::joined;
use laravel::testing::prelude::*;

pub const FIELDS: [&str; 4] = ["title", "body", "views", "published"];

/// A `posts` resource with its data table, plus a user whose role holds the given permissions.
pub struct Api {
    pub resource: Resource,
    pub role: Role,
    pub user: User,
    pub token: String,
}

pub fn names(fields: &[&str]) -> Vec<String> {
    fields.iter().map(|field| field.to_string()).collect()
}

pub async fn posts(app: &Application, grants: &[(Action, &[&str])]) -> laravel::Result<Api> {
    let resource = Resource::factory()
        .state(|resource, _| resource.name("posts"))
        .create()
        .await?;

    for (name, kind, required, sortable, searchable, unique) in [
        ("title", "string", true, true, true, false),
        ("body", "text", false, false, true, false),
        ("views", "number", false, true, false, true),
        ("published", "boolean", false, false, false, false),
    ] {
        let field = Field::factory()
            .state(move |field, _| field.name(name).field_type(kind))
            .create()
            .await?;

        resource
            .fields()
            .attach((
                &field,
                joined!(ResourceField {
                    required: required,
                    sortable: sortable,
                    searchable: searchable,
                    unique: unique,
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

    let role = Role::factory().state(|role, _| role.name("editor")).create().await?;

    for (action, fields) in grants {
        role.give_permission_to(&resource, *action, names(fields), None, None, None)
            .await?;
    }

    let user = User::factory().create().await?;
    user.assign_role(&role).await?;
    let token = tokens::issue(&user, "test", Some(3600)).await?.token;

    Ok(Api {
        resource,
        role,
        user,
        token,
    })
}

pub const ALL: &[&str] = &FIELDS;

/// Dedicated `refresh_database` slot for tests that boot with `CHARTER_DEFAULT_ROLE=member`,
/// keeping the shared default test slots free of migrated roles.
#[laravel::db::seeder]
pub async fn member_default_role() -> laravel::Result<()> {
    Ok(())
}
