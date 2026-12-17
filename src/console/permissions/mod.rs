//! Console commands for managing permissions.

use std::collections::HashMap;

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::{resources, roles};
use crate::models::{Field, Permission, Resource, Role};
use crate::support::authz::{self, Action};

use crate::actions::permissions::{parse_fields_csv, parse_optional_json_array};

use crate::console::error;

pub mod create;
pub mod delete;
pub mod list;
pub mod update;
pub mod view;

/// Manage permissions.
#[command("permissions")]
pub async fn permissions(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let subcommand = match subcommand.as_deref() {
            Some(subcommand) => subcommand,
            None => {
                console
                    .choice(
                        "Please select a subcommand:",
                        [
                            Choice::new("create", "Grant a permission"),
                            Choice::new("list", "List permissions"),
                            Choice::new("view", "View a permission"),
                            Choice::new("update", "Update a permission"),
                            Choice::new("delete", "Revoke a permission"),
                        ],
                    )
                    .await?
            }
        };

        match subcommand {
            "list" | "ls" => error::propagate(list::list_permissions(None, None, json, console).await?)?,
            "create" | "grant" => error::propagate(
                create::create_permission(None, None, None, None, None, None, None, json, console).await?,
            )?,
            "view" | "show" => error::propagate(view::view_permission(None, json, console).await?)?,
            "update" => error::propagate(update::update_permission(None, json, console).await?)?,
            "delete" | "revoke" => error::propagate(delete::delete_permission(None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

async fn pick_role_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    let roles = Role::all_live().await?;

    if roles.is_empty() {
        return Err(laravel::Error::msg("no roles found"));
    }

    roles::pick_role_id(console, prompt, roles).await
}

async fn pick_resource_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    let resources = Resource::all_live().await?;

    if resources.is_empty() {
        return Err(laravel::Error::msg("no resources found"));
    }

    resources::pick_resource_id(console, prompt, resources).await
}

async fn pick_action(console: &mut Console, current: Option<Action>) -> laravel::Result<Action> {
    let default = current.unwrap_or(Action::Read).as_str();

    let raw = console
        .ask("Action (create, read, update, delete)")
        .default(default.to_string())
        .required(true)
        .validate(|value| value.parse::<Action>().map(|_| ()))
        .await?;

    raw.parse::<Action>()
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

/// Fields on `resource` this permission should include.
///
/// An empty selection means none. `all` grants every field on the resource, including ones added later.
async fn ask_fields(console: &mut Console, resource: &Resource, current: &[String]) -> laravel::Result<Vec<String>> {
    let fields = resource
        .fields()
        .query()
        .filter(Field::deleted_at.is_null())
        .order_by(Field::name)
        .get()
        .await?;

    if fields.is_empty() {
        console.info("No fields found on this resource.");
        return Ok(Vec::new());
    }

    let mut choices = Vec::with_capacity(fields.len() + 1);
    choices.push(Choice::new(authz::ALL_FIELDS.to_string(), "all").hint("Every field on this resource"));
    choices.extend(fields.iter().map(|field| {
        Choice::new(field.name.clone(), field.name.as_str())
            .hint(field.display_name.as_deref().unwrap_or(field.field_type.as_str()))
    }));

    let defaults = if authz::grants_all_fields(current) {
        vec![authz::ALL_FIELDS.to_string()]
    } else {
        fields
            .iter()
            .filter(|field| current.iter().any(|name| name == &field.name))
            .map(|field| field.name.clone())
            .collect()
    };

    let selected = console.multiselect("Fields", choices).default(defaults).await?;

    if authz::grants_all_fields(&selected) {
        return Ok(vec![authz::ALL_FIELDS.to_string()]);
    }

    Ok(selected)
}

async fn pick_permission_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    Ok(console
        .search(prompt, search_permissions)
        .placeholder("Search by role, resource, or action")
        .await?)
}

async fn search_permissions(query: String) -> laravel::Result<Vec<Choice<Uuid>>> {
    let mut permissions = Permission::query();

    if !query.is_empty() {
        let (role_ids, resource_ids) = tokio::try_join!(
            Role::query()
                .filter(Role::deleted_at.is_null() & Role::name.contains(&query))
                .pluck(Role::id),
            Resource::query()
                .filter(Resource::deleted_at.is_null() & Resource::name.contains(&query))
                .pluck(Resource::id),
        )?;
        let mut matches = Permission::description.contains(&query);

        if !role_ids.is_empty() {
            matches |= Permission::role_id.is_in(&role_ids);
        }

        if !resource_ids.is_empty() {
            matches |= Permission::resource_id.is_in(&resource_ids);
        }

        if let Ok(action) = query.to_lowercase().parse::<Action>() {
            matches |= Permission::action.eq(action);
        }

        permissions = permissions.filter(matches);
    }

    let permissions = permissions
        .order_by(Permission::role_id)
        .order_by(Permission::resource_id)
        .order_by(Permission::action)
        .limit(15)
        .get()
        .await?;

    if permissions.is_empty() {
        return Ok(Vec::new());
    }

    let mut role_ids = Vec::with_capacity(permissions.len());
    let mut resource_ids = Vec::with_capacity(permissions.len());

    for permission in &permissions {
        role_ids.push(permission.role_id);
        resource_ids.push(permission.resource_id);
    }

    let (roles, resources) = tokio::try_join!(
        Role::query().filter(Role::id.is_in(&role_ids)).get(),
        Resource::query().filter(Resource::id.is_in(&resource_ids)).get(),
    )?;

    let role_names: HashMap<Uuid, String> = roles.into_iter().map(|role| (role.id, role.name)).collect();
    let resource_names: HashMap<Uuid, String> = resources
        .into_iter()
        .map(|resource| (resource.id, resource.name))
        .collect();

    Ok(permissions
        .into_iter()
        .map(|permission| {
            let role = role_names.get(&permission.role_id).map_or("?", String::as_str);
            let resource = resource_names.get(&permission.resource_id).map_or("?", String::as_str);

            Choice::new(permission.id, format!("{role} / {resource} / {}", permission.action))
        })
        .collect())
}
