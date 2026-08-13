//! `charter permissions` — manage a resource's role-based access rules
//! directly against Postgres, without going through the HTTP API.
//!
//! CLI-only, like `charter resources` and `charter fields`: no HTTP route
//! grants this. `--json` is available on every subcommand so an AI agent
//! driving this from a shell gets structured output instead of columns.

mod errors;
mod json;

use std::collections::HashMap;
use std::sync::Arc;

use db::Database;
use serde_json::Value;
use types::Patch;
use uuid::Uuid;

use crate::output;

/// Progress prose repeated by every mutation: a running server caches a
/// resource's lookup — including its permissions — for 60s.
const CACHE_NOTE: &str = "A running server caches resource lookups — a resource and its \
                           permissions — for 60s, so this may take that long to take effect.";

/// Usage examples appended to the long help output.
const EXAMPLES: &str = "\
Examples:
  charter permissions list posts
  charter permissions list --role editor
  charter permissions view posts editor read
  charter permissions create posts editor read --fields title,body
  charter permissions update posts editor read --fields title,body,slug
  charter permissions delete posts editor read --yes";

/// Manage a resource's role-based access rules
///
/// A permission grants one role the ability to perform one action (create,
/// read, update, delete) against one resource, scoped to a set of visible
/// fields and optional filter/check predicates. This talks to Postgres
/// directly, the same way `charter resources` and `charter fields` do,
/// rather than through the HTTP metadata API.
#[derive(clap::Args, Debug)]
#[command(after_long_help = EXAMPLES)]
pub(crate) struct PermissionsArgs {
    /// Print machine-readable JSON on stdout instead of columns
    #[arg(long, global = true)]
    json: bool,

    #[command(subcommand)]
    command: PermissionsCommand,
}

#[derive(clap::Subcommand, Debug)]
enum PermissionsCommand {
    /// List permissions, optionally scoped to one resource
    List {
        /// Resource id or name; omit to list every permission across every
        /// resource
        resource: Option<String>,

        /// Only permissions granted to this role
        #[arg(long)]
        role: Option<String>,
    },

    /// Show one permission
    #[command(alias = "show")]
    View {
        /// Resource id or name
        resource: String,

        /// Role this permission is granted to
        role: String,

        /// Action this permission grants: create, read, update, or delete
        action: String,
    },

    /// Grant a role permission to perform an action on a resource
    ///
    /// `import` is not grantable here: the registry validates `action`
    /// against the same create/read/update/delete allow-list the HTTP API
    /// uses — only `charter import` produces an `import`-actioned
    /// permission. This passes `action` straight through unvalidated so an
    /// out-of-vocabulary value gets the same multi-line validation error
    /// the HTTP API would.
    #[command(alias = "grant")]
    Create {
        /// Resource id or name
        resource: String,

        /// Role to grant
        role: String,

        /// Action to grant: create, read, update, or delete
        action: String,

        /// Fields visible to this role for this action; comma-separated or
        /// repeated
        ///
        /// Required: an empty or omitted `--fields` grants no fields at
        /// all, never "all fields" — `project_fields` treats a non-array
        /// or empty `fields` as "no fields visible", and the same list
        /// gates writes through `ResourceContext.allowed_fields`. Omitting
        /// this would create a permission that looks successful but
        /// silently grants nothing.
        #[arg(long, value_delimiter = ',', required = true)]
        fields: Vec<String>,

        /// Row-level filter predicates, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array)]
        filters: Option<Value>,

        /// Field-level check predicates, as a JSON array; stored but not
        /// yet read by any request path — reserved for future use
        #[arg(long, value_parser = crate::flags::json_array)]
        checks: Option<Value>,
    },

    /// Update a permission's fields, filters, or checks
    ///
    /// The role and action can't be changed here — there is no `--role` or
    /// `--action` flag — because this command addresses the row by
    /// `RESOURCE ROLE ACTION`; renaming either would leave the updated row
    /// no longer described by its own arguments. Delete and re-create to
    /// change either.
    Update {
        /// Resource id or name
        resource: String,

        /// Role this permission is granted to
        role: String,

        /// Action this permission grants: create, read, update, or delete
        action: String,

        /// Set the fields visible to this role for this action;
        /// comma-separated or repeated. Omit to leave unchanged
        #[arg(long, value_delimiter = ',')]
        fields: Vec<String>,

        /// Set the row-level filter predicates, as a JSON array
        #[arg(long, value_parser = crate::flags::json_array, conflicts_with = "clear_filters")]
        filters: Option<Value>,

        /// Clear the filter predicates back to none
        #[arg(long, conflicts_with = "filters")]
        clear_filters: bool,

        /// Set the field-level check predicates, as a JSON array; stored
        /// but not yet read by any request path — reserved for future use
        #[arg(long, value_parser = crate::flags::json_array, conflicts_with = "clear_checks")]
        checks: Option<Value>,

        /// Clear the check predicates back to none
        #[arg(long, conflicts_with = "checks")]
        clear_checks: bool,
    },

    /// Revoke a permission
    ///
    /// Refused without --yes. If this removes the resource's last
    /// permission, the resource is left with no permissions at all: every
    /// role gets 403 on every action, with no admin bypass, until a new
    /// permission is created.
    #[command(alias = "revoke")]
    Delete {
        /// Resource id or name
        resource: String,

        /// Role this permission is granted to
        role: String,

        /// Action this permission grants: create, read, update, or delete
        action: String,

        /// Confirm the deletion without prompting
        #[arg(long)]
        yes: bool,
    },
}

impl PermissionsArgs {
    pub(crate) fn run(&self, _ctx: &crate::Ctx) -> std::io::Result<()> {
        // Checked before any DB work, mirroring `fields/mod.rs`'s `--yes`
        // guard: never prompts, so this is safe for scripts and agents.
        if let PermissionsCommand::Delete { yes, .. } = &self.command
            && !*yes
        {
            return Err(std::io::Error::other(
                "`permissions delete` permanently revokes the permission. Re-run with `--yes` \
                 to confirm.",
            ));
        }

        let database_url = crate::settings::database_url()?;

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;

        rt.block_on(async {
            let options = db::ConnectOptions::new(database_url);
            let pool = db::connect(&options).await.map_err(std::io::Error::other)?;
            let db: Arc<dyn Database> = Arc::new(db::Postgres::new(pool));
            let registry = registry::Permissions::new(Arc::clone(&db));
            // `db::Resources` has `find()`, which accepts a UUID or a name
            // and also returns a resource's permissions; `registry::Permissions`
            // doesn't expose either.
            let finder = db::Resources::new(db);

            match &self.command {
                PermissionsCommand::List { resource, role } => {
                    handle_list(
                        &registry,
                        &finder,
                        self.json,
                        resource.as_deref(),
                        role.as_deref(),
                    )
                    .await
                }

                PermissionsCommand::View {
                    resource,
                    role,
                    action,
                } => handle_view(&finder, self.json, resource, role, action).await,

                PermissionsCommand::Create {
                    resource,
                    role,
                    action,
                    fields,
                    filters,
                    checks,
                } => {
                    // Resolved first so a bad resource fails with a clear
                    // message, not a raw FK violation from the insert.
                    let resource_row = require_resource(&finder, resource).await?;
                    let input = types::CreatePermissionInput {
                        resource_id: resource_row.id,
                        role: role.clone(),
                        action: action.clone(),
                        fields: fields.clone(),
                        filters: array_items(filters.as_ref()),
                        checks: array_items(checks.as_ref()),
                    };
                    handle_create(&registry, self.json, resource_row, input).await
                }

                PermissionsCommand::Update {
                    resource,
                    role,
                    action,
                    fields,
                    filters,
                    clear_filters,
                    checks,
                    clear_checks,
                } => {
                    // Resolved here rather than inside `handle_update`, to
                    // keep that function's argument count under clippy's
                    // limit.
                    let (resource_row, target) =
                        require_permission(&finder, resource, role, action).await?;
                    let input = types::UpdatePermissionInput {
                        role: None,
                        action: None,
                        fields: (!fields.is_empty()).then(|| fields.clone()),
                        filters: patch_array(filters.as_ref(), *clear_filters),
                        checks: patch_array(checks.as_ref(), *clear_checks),
                    };
                    handle_update(&registry, self.json, resource_row, target, input).await
                }

                PermissionsCommand::Delete {
                    resource,
                    role,
                    action,
                    ..
                } => {
                    let (resource_row, target) =
                        require_permission(&finder, resource, role, action).await?;
                    handle_delete(&registry, self.json, resource_row, target).await
                }
            }
        })
    }
}

async fn handle_list(
    registry: &registry::Permissions,
    finder: &db::Resources,
    json: bool,
    resource: Option<&str>,
    role: Option<&str>,
) -> std::io::Result<()> {
    let resource_id = match resource {
        Some(name) => Some(require_resource(finder, name).await?.id),
        None => None,
    };

    let rows = registry
        .list(db::PermissionsFilter {
            resource_id,
            role: role.map(str::to_owned),
        })
        .await
        .map_err(|e| errors::render_registry_error(e, resource))?;

    if json {
        return crate::json::print(&rows);
    }
    if rows.is_empty() {
        output::status(format_args!("No permissions."))?;
        return Ok(());
    }

    if resource_id.is_some() {
        let table_rows: Vec<Vec<String>> = rows.iter().map(permission_row_cells).collect();
        return crate::table::render(
            &["ROLE", "ACTION", "FIELDS", "FILTERS", "CHECKS"],
            &table_rows,
        );
    }

    // Unscoped: one extra lookup to label each row with its resource name
    // rather than a raw `resource_id` uuid.
    let resources = finder.list().await.map_err(std::io::Error::other)?;
    let name_by_id: HashMap<Uuid, String> = resources.into_iter().map(|r| (r.id, r.name)).collect();
    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            let mut cells = permission_row_cells(row);
            cells.insert(
                0,
                name_by_id
                    .get(&row.resource_id)
                    .cloned()
                    .unwrap_or_default(),
            );
            cells
        })
        .collect();
    crate::table::render(
        &["RESOURCE", "ROLE", "ACTION", "FIELDS", "FILTERS", "CHECKS"],
        &table_rows,
    )
}

/// `list`'s row cells common to both the scoped and unscoped table; the
/// unscoped caller prepends a `RESOURCE` cell.
///
/// No id column: a 36-character uuid forces every row to wrap on an
/// 80-column terminal, and every subcommand addresses a permission as
/// `RESOURCE ROLE ACTION` anyway. `permissions view` and `--json` still
/// carry the id.
fn permission_row_cells(row: &db::PermissionRow) -> Vec<String> {
    vec![
        row.role.clone(),
        row.action.clone(),
        render_field_list(&row.fields),
        flag_label(has_restriction(row.filters.as_ref())).to_owned(),
        flag_label(has_restriction(row.checks.as_ref())).to_owned(),
    ]
}

async fn handle_view(
    finder: &db::Resources,
    json: bool,
    resource: &str,
    role: &str,
    action: &str,
) -> std::io::Result<()> {
    let (resource_row, target) = require_permission(finder, resource, role, action).await?;

    if json {
        return crate::json::print(&target);
    }
    crate::table::key_values(&identity(&target, &resource_row.name))
}

async fn handle_create(
    registry: &registry::Permissions,
    json: bool,
    resource: db::ResourceRow,
    input: types::CreatePermissionInput,
) -> std::io::Result<()> {
    let row = registry
        .create(input)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource.name)))?;

    note(
        json,
        format_args!(
            "Created permission for role `{}` to `{}` on resource `{}`. {CACHE_NOTE}",
            row.role, row.action, resource.name,
        ),
    )?;
    if json {
        crate::json::print(&row)
    } else {
        crate::table::record_or_id(&identity(&row, &resource.name), &row.id.to_string())
    }
}

async fn handle_update(
    registry: &registry::Permissions,
    json: bool,
    resource_row: db::ResourceRow,
    target: db::PermissionRow,
    input: types::UpdatePermissionInput,
) -> std::io::Result<()> {
    let updated = registry
        .update(target.id, input)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource_row.name)))?
        .ok_or_else(|| {
            std::io::Error::other(format!(
                "permission for role `{}` to `{}` on resource `{}` was deleted by something \
                 else while this command ran",
                target.role, target.action, resource_row.name
            ))
        })?;

    note(
        json,
        format_args!(
            "Updated permission for role `{}` to `{}` on resource `{}`. {CACHE_NOTE}",
            target.role, target.action, resource_row.name,
        ),
    )?;
    if json {
        crate::json::print(&updated)?;
    } else {
        crate::table::record_if_tty(&identity(&updated, &resource_row.name))?;
    }
    Ok(())
}

async fn handle_delete(
    registry: &registry::Permissions,
    json: bool,
    resource_row: db::ResourceRow,
    target: db::PermissionRow,
) -> std::io::Result<()> {
    let deleted = registry
        .delete(target.id)
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource_row.name)))?;
    if !deleted {
        return Err(std::io::Error::other(format!(
            "permission for role `{}` to `{}` on resource `{}` was deleted by something else \
             while this command ran",
            target.role, target.action, resource_row.name
        )));
    }

    // One query against `permissions` alone — cheaper than re-`find`ing,
    // which would re-read the resource and its fields too.
    let remaining = registry
        .list(db::PermissionsFilter {
            resource_id: Some(resource_row.id),
            role: None,
        })
        .await
        .map_err(|e| errors::render_registry_error(e, Some(&resource_row.name)))?;
    let lockout = remaining.is_empty();

    note(
        json,
        format_args!(
            "Deleted permission for role `{}` to `{}` from resource `{}`. {CACHE_NOTE}",
            target.role, target.action, resource_row.name,
        ),
    )?;
    // Always on stderr, `--json` included: `note` is the only thing gated
    // on `--json`, so stdout stays pure JSON while this warning still
    // reaches an operator or agent piping the command.
    if lockout {
        output::warn(format_args!(
            "warning: resource `{}` now has no permissions — every role will get 403 on every \
             action (there is no admin bypass) until a new permission is created.",
            resource_row.name
        ))?;
    }
    if json {
        crate::json::print(&json::PermissionDeleted {
            id: target.id,
            resource: &resource_row.name,
            role: &target.role,
            action: &target.action,
            lockout,
        })?;
    }
    Ok(())
}

/// Resolve `name` (a UUID or a resource name) to its row, turning "no match"
/// into a clear CLI error rather than a silent no-op. Mirrors
/// `fields/mod.rs`'s `require_resource`.
async fn require_resource(finder: &db::Resources, name: &str) -> std::io::Result<db::ResourceRow> {
    finder
        .find(name)
        .await
        .map_err(std::io::Error::other)?
        .map(|found| found.resource)
        .ok_or_else(|| std::io::Error::other(format!("no resource named `{name}`")))
}

/// Resolve `resource` and then the permission granted to `role` for
/// `action` within it, in one `finder.find` call — it already returns the
/// resource's permissions alongside it. The `role`/`action` match mirrors
/// the predicate `pick_permission` uses at request time.
async fn require_permission(
    finder: &db::Resources,
    resource: &str,
    role: &str,
    action: &str,
) -> std::io::Result<(db::ResourceRow, db::PermissionRow)> {
    let found = finder
        .find(resource)
        .await
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other(format!("no resource named `{resource}`")))?;

    let matched = found
        .permissions
        .into_iter()
        .find(|p| p.role == role && p.action == action)
        .ok_or_else(|| {
            std::io::Error::other(format!(
                "resource `{resource}` has no permission for role `{role}` to `{action}`"
            ))
        })?;

    Ok((found.resource, matched))
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> std::io::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}

/// Unwrap a `--filters`/`--checks` value into the element list the input
/// type wants. `crate::flags::json_array` already rejected anything that
/// isn't an array, so a non-array here can only mean the flag was absent.
fn array_items(value: Option<&Value>) -> Option<Vec<Value>> {
    value.and_then(Value::as_array).cloned()
}

/// Collapse a `--x`/`--clear-x` JSON-array flag pair into a
/// `Patch<Vec<Value>>`.
fn patch_array(value: Option<&Value>, clear: bool) -> Patch<Vec<Value>> {
    if clear {
        Patch::Clear
    } else if let Some(items) = array_items(value) {
        Patch::Set(items)
    } else {
        Patch::Unchanged
    }
}

/// Whether a `filters`/`checks` column restricts anything. `None` and
/// `Some([])` are equivalent "no restriction" states —
/// `row_matches_filters` (`crates/server/src/services/resource/filters.rs`)
/// treats them identically — so only a non-empty array counts.
fn has_restriction(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty())
}

/// `resources` labels its flags with a category and a value (`state:
/// enabled`), but every flag here is already a predicate, so repeating it
/// would read `filters: filters`. A plain yes/no also keeps the table
/// narrow.
const fn flag_label(set: bool) -> &'static str {
    if set { "yes" } else { "no" }
}

/// Render a permission's `fields` column the way `--fields` was typed in —
/// comma-joined — when it's a JSON array of plain strings, which is the
/// only shape this CLI ever produces. `(none)` makes the grants-nothing
/// state visible at a glance rather than reading as a blank cell. Anything
/// else falls back to compact JSON rather than losing information, mirroring
/// `fields/mod.rs`'s `render_enum_values`.
fn render_field_list(value: &Value) -> String {
    value.as_array().map_or_else(
        || value.to_string(),
        |items| {
            items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .map_or_else(
                    || value.to_string(),
                    |strings| {
                        if strings.is_empty() {
                            "(none)".to_owned()
                        } else {
                            strings.join(",")
                        }
                    },
                )
        },
    )
}

/// The label/value pairs describing a permission, shared by every
/// subcommand that renders one. `resource_name` is the caller's
/// already-resolved resource name, shown in place of the row's raw
/// `resource_id` uuid.
fn identity(row: &db::PermissionRow, resource_name: &str) -> Vec<(&'static str, String)> {
    let mut pairs = vec![
        ("id", row.id.to_string()),
        ("resource", resource_name.to_owned()),
        ("role", row.role.clone()),
        ("action", row.action.clone()),
        ("fields", render_field_list(&row.fields)),
    ];
    if let Some(v) = &row.filters {
        pairs.push(("filters", v.to_string()));
    }
    if let Some(v) = &row.checks {
        pairs.push(("checks", v.to_string()));
    }
    pairs
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;

    /// Standalone parser to exercise flag defaults without the whole
    /// `charter` command tree in the way.
    #[derive(clap::Parser, Debug)]
    struct OnlyPermissions {
        #[command(flatten)]
        args: PermissionsArgs,
    }

    fn parse(argv: &[&str]) -> PermissionsArgs {
        OnlyPermissions::try_parse_from(argv).expect("parse").args
    }

    #[test]
    fn the_derive_is_well_formed() {
        <PermissionsArgs as clap::Args>::augment_args(clap::Command::new("permissions"))
            .debug_assert();
    }

    #[test]
    fn json_flag_parses_before_the_subcommand() {
        assert!(parse(&["permissions", "--json", "list"]).json);
    }

    #[test]
    fn json_flag_parses_after_the_subcommand() {
        assert!(parse(&["permissions", "list", "--json"]).json);
    }

    #[test]
    fn show_alias_resolves_to_view() {
        let args = parse(&["permissions", "show", "posts", "editor", "read"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::View { resource, role, action }
                if resource == "posts" && role == "editor" && action == "read"
        ));
    }

    #[test]
    fn grant_alias_resolves_to_create() {
        let args = parse(&[
            "permissions",
            "grant",
            "posts",
            "editor",
            "read",
            "--fields",
            "title",
        ]);
        assert!(matches!(
            args.command,
            PermissionsCommand::Create { resource, role, action, .. }
                if resource == "posts" && role == "editor" && action == "read"
        ));
    }

    #[test]
    fn revoke_alias_resolves_to_delete() {
        let args = parse(&["permissions", "revoke", "posts", "editor", "read"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::Delete { resource, role, action, .. }
                if resource == "posts" && role == "editor" && action == "read"
        ));
    }

    #[test]
    fn create_without_fields_is_missing_required_argument() {
        let err =
            OnlyPermissions::try_parse_from(["permissions", "create", "posts", "editor", "read"])
                .expect_err("--fields is required on create");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn create_requires_resource_role_and_action() {
        let err = OnlyPermissions::try_parse_from(["permissions", "create"])
            .expect_err("resource, role, and action are required");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn fields_accepts_comma_separated_and_repeated_forms_together() {
        let args = parse(&[
            "permissions",
            "create",
            "posts",
            "editor",
            "read",
            "--fields",
            "title,body",
            "--fields",
            "slug",
        ]);
        let PermissionsCommand::Create { fields, .. } = args.command else {
            panic!("expected Create");
        };
        assert_eq!(
            fields,
            vec!["title".to_owned(), "body".to_owned(), "slug".to_owned()]
        );
    }

    #[test]
    fn update_does_not_require_fields() {
        let args = parse(&["permissions", "update", "posts", "editor", "read"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::Update { fields, .. } if fields.is_empty()
        ));
    }

    #[test]
    fn filters_and_clear_filters_conflict() {
        let err = OnlyPermissions::try_parse_from([
            "permissions",
            "update",
            "posts",
            "editor",
            "read",
            "--filters",
            "[]",
            "--clear-filters",
        ])
        .expect_err("--filters and --clear-filters conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn clear_filters_and_filters_conflict_in_either_order() {
        let err = OnlyPermissions::try_parse_from([
            "permissions",
            "update",
            "posts",
            "editor",
            "read",
            "--clear-filters",
            "--filters",
            "[]",
        ])
        .expect_err("--clear-filters and --filters conflict regardless of order");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn checks_and_clear_checks_conflict() {
        let err = OnlyPermissions::try_parse_from([
            "permissions",
            "update",
            "posts",
            "editor",
            "read",
            "--checks",
            "[]",
            "--clear-checks",
        ])
        .expect_err("--checks and --clear-checks conflict");
        assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
    }

    #[test]
    fn filters_rejects_a_well_formed_json_object() {
        let err = OnlyPermissions::try_parse_from([
            "permissions",
            "create",
            "posts",
            "editor",
            "read",
            "--fields",
            "title",
            "--filters",
            r#"{"a":1}"#,
        ])
        .expect_err("a JSON object is not a top-level array");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn filters_rejects_malformed_json() {
        let err = OnlyPermissions::try_parse_from([
            "permissions",
            "create",
            "posts",
            "editor",
            "read",
            "--fields",
            "title",
            "--filters",
            "{not json}",
        ])
        .expect_err("malformed JSON is rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
    }

    #[test]
    fn filters_parses_a_json_array_into_its_elements() {
        // A `Vec<Value>` clap field would panic on downcast when read, so
        // this test must actually reach the parsed value, not just assert
        // that malformed input is rejected — that exact bug shipped in
        // `fields`' `--validations` and was caught only in live smoke
        // testing.
        let args = parse(&[
            "permissions",
            "update",
            "posts",
            "editor",
            "read",
            "--filters",
            r#"[{"field":"author_id","op":"eq","value":"$user.id"}]"#,
        ]);

        let PermissionsCommand::Update { filters, .. } = args.command else {
            panic!("expected an update command");
        };
        assert_eq!(
            array_items(filters.as_ref()),
            Some(vec![
                serde_json::json!({"field": "author_id", "op": "eq", "value": "$user.id"})
            ])
        );
    }

    #[test]
    fn list_parses_with_the_optional_resource_positional() {
        let args = parse(&["permissions", "list", "posts"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::List { resource: Some(r), .. } if r == "posts"
        ));
    }

    #[test]
    fn list_parses_without_the_optional_resource_positional() {
        let args = parse(&["permissions", "list"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::List { resource: None, .. }
        ));
    }

    #[test]
    fn list_parses_with_role() {
        let args = parse(&["permissions", "list", "--role", "editor"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::List { role: Some(r), .. } if r == "editor"
        ));
    }

    #[test]
    fn delete_without_yes_still_parses() {
        let args = parse(&["permissions", "delete", "posts", "editor", "read"]);
        assert!(matches!(
            args.command,
            PermissionsCommand::Delete { yes: false, .. }
        ));
    }

    // Built via `from_value` rather than a struct literal with a `chrono`
    // value: this crate has no direct `chrono` dependency (only `db` does),
    // and `PermissionRow` already derives `Deserialize`, so a JSON fixture
    // round-trips through the real type. Mirrors `fields/mod.rs`'s test
    // module.
    const TIMESTAMP: &str = "2026-08-12T03:04:05Z";
    const NIL_ID: &str = "00000000-0000-0000-0000-000000000000";

    fn sample_permission(extra: &Value) -> db::PermissionRow {
        let mut base = serde_json::json!({
            "id": NIL_ID,
            "resource_id": NIL_ID,
            "role": "editor",
            "action": "read",
            "fields": ["title", "body"],
            "filters": null,
            "checks": null,
            "created_at": TIMESTAMP,
            "updated_at": TIMESTAMP,
        });
        base.as_object_mut()
            .expect("object")
            .extend(extra.as_object().expect("object").clone());
        serde_json::from_value(base).expect("deserializes")
    }

    #[test]
    fn identity_orders_pairs_with_fields_always_present() {
        let row = sample_permission(&serde_json::json!({}));

        let pairs = identity(&row, "posts");

        let labels: Vec<&str> = pairs.iter().map(|(label, _)| *label).collect();
        assert_eq!(labels, ["id", "resource", "role", "action", "fields"]);
    }

    #[test]
    fn identity_omits_filters_and_checks_when_absent() {
        let row = sample_permission(&serde_json::json!({}));

        let pairs = identity(&row, "posts");

        for optional in ["filters", "checks"] {
            assert!(
                !pairs.iter().any(|(label, _)| *label == optional),
                "expected {optional} to be absent: {pairs:?}"
            );
        }
    }

    #[test]
    fn identity_includes_filters_and_checks_when_present() {
        let row = sample_permission(&serde_json::json!({
            "filters": [{"field": "author_id", "op": "eq", "value": "$user.id"}],
            "checks": [{"field": "published", "op": "eq", "value": true}],
        }));

        let pairs = identity(&row, "posts");
        let by_label: HashMap<&str, &String> =
            pairs.iter().map(|(label, value)| (*label, value)).collect();

        assert_eq!(
            by_label["filters"],
            r#"[{"field":"author_id","op":"eq","value":"$user.id"}]"#
        );
        assert_eq!(
            by_label["checks"],
            r#"[{"field":"published","op":"eq","value":true}]"#
        );
    }

    #[test]
    fn identity_renders_filters_as_compact_json() {
        let row = sample_permission(&serde_json::json!({
            "filters": [{"field": "author_id", "op": "eq", "value": "$user.id"}],
        }));

        let pairs = identity(&row, "posts");
        let (_, value) = pairs
            .iter()
            .find(|(label, _)| *label == "filters")
            .expect("filters present");

        assert!(!value.contains('\n'), "expected compact JSON: {value}");
        assert!(value.starts_with('[') && value.ends_with(']'), "{value}");
    }

    #[test]
    fn render_field_list_joins_plain_strings_with_commas() {
        let value = serde_json::json!(["title", "body"]);
        assert_eq!(render_field_list(&value), "title,body");
    }

    #[test]
    fn render_field_list_is_none_marker_when_empty() {
        let value = serde_json::json!([]);
        assert_eq!(render_field_list(&value), "(none)");
    }

    #[test]
    fn render_field_list_falls_back_to_json_for_a_non_string_array() {
        let value = serde_json::json!([1, 2, 3]);
        assert_eq!(render_field_list(&value), "[1,2,3]");
    }

    #[test]
    fn render_field_list_falls_back_to_json_for_a_non_array() {
        let value = serde_json::json!("not an array");
        assert_eq!(render_field_list(&value), "\"not an array\"");
    }

    #[test]
    fn has_restriction_is_false_for_none() {
        assert!(!has_restriction(None));
    }

    #[test]
    fn has_restriction_is_false_for_an_empty_array() {
        let value = serde_json::json!([]);
        assert!(!has_restriction(Some(&value)));
    }

    #[test]
    fn has_restriction_is_true_for_a_non_empty_array() {
        let value = serde_json::json!([{"field": "author_id", "op": "eq", "value": "$user.id"}]);
        assert!(has_restriction(Some(&value)));
    }

    #[test]
    fn array_items_is_none_when_the_flag_was_absent() {
        assert_eq!(array_items(None), None);
    }

    #[test]
    fn array_items_extracts_the_elements_of_an_array_value() {
        let value = serde_json::json!(["a", "b"]);
        assert_eq!(
            array_items(Some(&value)),
            Some(vec![serde_json::json!("a"), serde_json::json!("b")])
        );
    }

    #[test]
    fn patch_array_clear_wins_over_a_value() {
        let value = serde_json::json!([1]);
        assert_eq!(patch_array(Some(&value), true), Patch::Clear);
    }

    #[test]
    fn patch_array_set_when_value_present() {
        let value = serde_json::json!([1, 2]);
        assert_eq!(
            patch_array(Some(&value), false),
            Patch::Set(vec![serde_json::json!(1), serde_json::json!(2)])
        );
    }

    #[test]
    fn patch_array_unchanged_when_neither() {
        assert_eq!(patch_array(None, false), Patch::Unchanged);
    }

    #[test]
    fn flag_label_reads_as_a_plain_answer_to_its_column() {
        assert_eq!(flag_label(true), "yes");
        assert_eq!(flag_label(false), "no");
    }
}
