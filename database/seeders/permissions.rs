use laravel::db::seeder;

use crate::models::{Field, Resource, Role};
use crate::support::authz::Action;

const READ: &[Action] = &[Action::Read];
const READ_WRITE: &[Action] = &[Action::Create, Action::Read, Action::Update];
const ALL: &[Action] = &[Action::Create, Action::Read, Action::Update, Action::Delete];

const GRANTS: [(&str, &[Action]); 4] = [("admin", ALL), ("editor", READ_WRITE), ("user", READ), ("viewer", READ)];

/// Grant each seeded role its actions on every resource. Read-only resources only ever grant `read`.
#[seeder]
pub async fn permissions() -> laravel::Result<()> {
    super::roles().await?;
    super::fields().await?;
    super::resources().await?;

    let mut field_names = Field::all_live()
        .await?
        .into_iter()
        .map(|field| field.name)
        .collect::<Vec<_>>();
    field_names.sort();
    field_names.splice(0..0, [String::from("id")]);
    field_names.extend([String::from("created_at"), String::from("updated_at")]);

    let resources = Resource::all_live().await?;

    for (role_name, actions) in GRANTS {
        let role = Role::find_live_by_name(role_name)
            .await?
            .ok_or_else(|| laravel::Error::msg(format!("role `{role_name}` was not seeded")))?;

        for resource in &resources {
            for &action in actions {
                if resource.read_only && action != Action::Read {
                    continue;
                }

                if role.has_permission_to(resource.id, action).await? {
                    continue;
                }

                role.give_permission_to(resource, action, field_names.clone(), None, None, None)
                    .await?;
            }
        }
    }

    Ok(())
}
