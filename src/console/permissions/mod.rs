//! Console commands for managing permissions.

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::console::picker::{Entry, pick};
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

async fn pick_permission_id(
    console: &mut Console,
    prompt: &str,
    permissions: Vec<Permission>,
) -> laravel::Result<Uuid> {
    pick(
        console,
        prompt,
        "permission",
        permissions.into_iter().map(|permission| {
            Entry::labeled(
                permission.id,
                format!(
                    "{} / {} / {} - {}",
                    permission.role_id, permission.resource_id, permission.action, permission.id
                ),
            )
        }),
    )
    .await
}
