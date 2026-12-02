//! `charter roles` — list the roles named on accounts and permission rows.
//!
//! A role is not its own table. Assigning one is `charter users update --role`
//! and `charter permissions create`. This command only reports what those two
//! have already written.

#[cfg(test)]
mod parse;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use kernel::db::auth::{UserRow, Users};
use kernel::db::{PermissionRow, Permissions, PermissionsFilter, ResourceRow, Resources};
use serde::Serialize;

use super::users;
use crate::{output, table};

const LS_COMMAND: &str = "charter roles ls";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter roles ls
  charter roles ls --json
  charter roles view editor";

/// List roles named on accounts and permission rows
///
/// A role is a string. This gathers the ones on user accounts and the ones
/// named by permission rows, with how many accounts carry each and which
/// `resource · action` grants mention it.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct RolesArgs {
    #[command(subcommand)]
    command: RolesCommand,
}

#[derive(clap::Subcommand, Debug)]
enum RolesCommand {
    /// List every role
    #[command(name = "ls", alias = "list")]
    List,

    /// Show one role
    #[command(alias = "show")]
    View {
        /// Role name
        role: String,
    },
}

/// One role, as `roles ls` and `roles view` print it.
#[derive(Debug, Serialize, PartialEq, Eq)]
struct RoleRecord {
    name: String,
    users: i64,
    grants: Vec<String>,
}

impl RolesArgs {
    pub(crate) fn run(&self, ctx: &crate::Ctx) -> crate::Result<()> {
        let database_url = crate::settings::database_url()?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(self.dispatch(ctx, database_url))
    }

    async fn dispatch(&self, ctx: &crate::Ctx, database_url: String) -> crate::Result<()> {
        let options = kernel::db::ConnectOptions::new(database_url);
        let pool = kernel::db::connect(&options)
            .await
            .map_err(|e| crate::settings::connect_failed(&options.url, e))?;
        let db = kernel::db::database_for_pool(&pool, otel::noop());
        let user_rows = users::list_every(&Users::new(Arc::clone(&db))).await?;
        let permissions = Permissions::new(Arc::clone(&db))
            .list(PermissionsFilter::default())
            .await
            .map_err(crate::CliError::from)?;
        let resources = Resources::new(db)
            .list()
            .await
            .map_err(crate::CliError::from)?;
        let roles = gather(&user_rows, &permissions, &resources);

        match &self.command {
            RolesCommand::List => list(ctx.json, &roles),
            RolesCommand::View { role } => view(ctx.json, &roles, role),
        }
    }
}

fn list(json: bool, roles: &[RoleRecord]) -> crate::Result<()> {
    if json {
        return crate::json::print(&roles);
    }
    if roles.is_empty() {
        output::status(format_args!("No roles yet."))?;
        return Ok(());
    }
    let rows: Vec<Vec<String>> = roles.iter().map(list_cells).collect();
    table::render(&["ROLE", "ACCOUNTS", "PERMISSIONS"], &rows)
}

fn view(json: bool, roles: &[RoleRecord], name: &str) -> crate::Result<()> {
    let role = roles
        .iter()
        .find(|role| role.name == name)
        .ok_or_else(|| crate::CliError::not_found(format!("no role named `{name}`"), LS_COMMAND))?;
    if json {
        return crate::json::print(role);
    }
    table::key_values(&[
        ("role", role.name.clone()),
        ("accounts", role.users.to_string()),
    ])?;
    let grants: Vec<Vec<String>> = role
        .grants
        .iter()
        .map(|grant| vec![grant.clone()])
        .collect();
    table::section("Permissions", &["GRANT"], &grants, "grant", "grants")
}

fn list_cells(role: &RoleRecord) -> Vec<String> {
    let grants = if role.grants.is_empty() {
        "—".to_owned()
    } else {
        role.grants.join(", ")
    };
    vec![role.name.clone(), role.users.to_string(), grants]
}

/// Accounts and permission rows folded into one row per role name.
///
/// A permission can name a role that no account currently has; that role is
/// still listed, with an account count of zero.
fn gather(
    users: &[UserRow],
    permissions: &[PermissionRow],
    resources: &[ResourceRow],
) -> Vec<RoleRecord> {
    let resource_names: BTreeMap<uuid::Uuid, &str> = resources
        .iter()
        .map(|row| (row.id, row.name.as_str()))
        .collect();
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for user in users {
        let mut seen = BTreeSet::new();
        for role in split_roles(user.role.as_deref()) {
            if seen.insert(role.clone()) {
                *counts.entry(role).or_default() += 1;
            }
        }
    }
    let mut grants: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for permission in permissions {
        let resource = resource_names
            .get(&permission.resource_id)
            .copied()
            .unwrap_or("unknown");
        let grant = format!("{resource} · {}", permission.action);
        let role = permission.role.clone();
        grants.entry(role.clone()).or_default().insert(grant);
        counts.entry(role).or_default();
    }
    counts
        .into_iter()
        .map(|(name, users)| RoleRecord {
            grants: grants
                .remove(&name)
                .map(|set| set.into_iter().collect())
                .unwrap_or_default(),
            users,
            name,
        })
        .collect()
}

fn split_roles(role: Option<&str>) -> Vec<String> {
    role.map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|role| !role.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const USER_ID: &str = "00000000-0000-0000-0000-000000000001";
    const RESOURCE_ID: &str = "00000000-0000-0000-0000-000000000002";
    const PERMISSION_ID: &str = "00000000-0000-0000-0000-000000000003";

    fn user(role: &str) -> UserRow {
        serde_json::from_value(json!({
            "id": USER_ID,
            "name": "Jane",
            "email": "jane@example.com",
            "email_verified": true,
            "image": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
            "role": role,
            "banned": false,
            "ban_reason": null,
            "ban_expires": null,
            "admin_since": null,
        }))
        .unwrap()
    }

    fn resource() -> ResourceRow {
        serde_json::from_value(json!({
            "id": RESOURCE_ID,
            "name": "posts",
            "description": null,
            "enabled": true,
            "read_only": false,
            "allow_anonymous_access": false,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    fn permission(role: &str, action: &str) -> PermissionRow {
        serde_json::from_value(json!({
            "id": PERMISSION_ID,
            "resource_id": RESOURCE_ID,
            "role": role,
            "action": action,
            "fields": ["title"],
            "filters": null,
            "checks": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        }))
        .unwrap()
    }

    #[test]
    fn a_comma_separated_role_counts_once_per_account() {
        let roles = gather(
            &[user("editor, admin")],
            &[permission("editor", "read")],
            &[resource()],
        );

        let editor = roles.iter().find(|role| role.name == "editor").unwrap();
        assert_eq!(editor.users, 1);
        assert_eq!(editor.grants, vec!["posts · read".to_owned()]);

        let admin = roles.iter().find(|role| role.name == "admin").unwrap();
        assert_eq!(admin.users, 1);
        assert_eq!(admin.grants, Vec::<String>::new());
    }

    #[test]
    fn a_permission_with_no_account_is_still_listed() {
        let roles = gather(&[], &[permission("agent", "create")], &[resource()]);

        assert_eq!(
            roles,
            vec![RoleRecord {
                name: "agent".to_owned(),
                users: 0,
                grants: vec!["posts · create".to_owned()],
            }]
        );
    }
}
