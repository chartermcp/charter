//! Build a [`ResourceContext`] from a loaded resource and an [`Actor`].
//!
//! Shared by the HTTP `/v1` middleware and the Resource MCP surface so role,
//! field projection, and row-scope rules cannot drift between them.

use crate::db::ResourceWithRelations;
use crate::v1::actor::Actor;
use crate::v1::context::{Action, ResourceContext, RowScope};
use crate::v1::resource::{DbFilterOutcome, filters_to_db, pick_permission, project_fields};

/// Why [`authorize_for_actor`] refused access.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthorizeError {
    /// Resource missing or disabled (callers should not distinguish).
    NotFound,
    /// Resource is read-only and the action is not [`Action::Read`].
    ReadOnly,
    /// Authenticated identity has no role.
    NoRole,
    /// Role has no permission for this action.
    NoPermission { role: String },
}

/// Authorize `actor` for `action` on an already-loaded resource.
///
/// Disabled resources are [`AuthorizeError::NotFound`]. Anonymous access is
/// not modeled here — callers that allow it must synthesize an actor (or a
/// separate path) before calling.
pub fn authorize_for_actor(
    loaded: &ResourceWithRelations,
    actor: &Actor,
    action: Action,
) -> Result<ResourceContext, AuthorizeError> {
    if !loaded.resource.enabled {
        return Err(AuthorizeError::NotFound);
    }

    if loaded.resource.read_only && action != Action::Read {
        return Err(AuthorizeError::ReadOnly);
    }

    let Some(role) = actor.role.as_deref().map(str::trim).filter(|role| !role.is_empty()) else {
        return Err(AuthorizeError::NoRole);
    };
    let role = role.to_owned();

    let Some(permission) = pick_permission(&loaded.permissions, &role, action) else {
        // Signed-in callers may always read their own auth_users row with the
        // safe default attributes, even when no Read permission is configured.
        if action == Action::Read
            && let Some(ctx) = auth_users_self_read_context(loaded, actor.user_id, &role)
        {
            return Ok(ctx);
        }
        return Err(AuthorizeError::NoPermission { role });
    };

    let allowed_fields = project_fields(&loaded.fields, &permission.fields);
    let row_scope = match filters_to_db(permission.filters.as_ref(), Some(actor), &loaded.fields) {
        DbFilterOutcome::AllowAll => RowScope::AllowAll,
        DbFilterOutcome::MatchNone => RowScope::MatchNone,
        DbFilterOutcome::Filters(filters) => RowScope::Filters(filters),
    };

    Ok(ResourceContext {
        resource: loaded.resource.clone(),
        action,
        role,
        allowed_fields,
        row_scope,
        checks: permission.checks.clone(),
    })
}

/// Self-only Read on `auth_users` when the role has no permission row.
///
/// Used by direct authorize, HTTP grant, and `?include=` planning so the
/// fallback cannot drift. Returns `None` when `loaded` is not `auth_users`.
#[must_use]
pub fn auth_users_self_read_context(
    loaded: &ResourceWithRelations,
    user_id: uuid::Uuid,
    role: &str,
) -> Option<ResourceContext> {
    if !crate::registry::auth_users::is_auth_users(&loaded.resource.name) {
        return None;
    }
    let allowed_fields = project_fields(&loaded.fields, &crate::registry::auth_users::default_self_fields());
    Some(ResourceContext {
        resource: loaded.resource.clone(),
        action: Action::Read,
        role: role.to_owned(),
        allowed_fields,
        row_scope: RowScope::Filters(vec![crate::registry::auth_users::self_row_filter(user_id)]),
        checks: None,
    })
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    use super::{AuthorizeError, authorize_for_actor};
    use crate::db::{PermissionRow, ResourceField, ResourceRow, ResourceWithRelations};
    use crate::v1::Action;
    use crate::v1::Actor;

    fn resource(enabled: bool, read_only: bool) -> ResourceWithRelations {
        let now = Utc::now();
        let id = Uuid::new_v4();
        ResourceWithRelations {
            resource: ResourceRow {
                id,
                name: "widgets".to_owned(),
                description: None,
                enabled,
                read_only,
                allow_anonymous_access: false,
                created_at: now,
                updated_at: now,
            },
            fields: vec![ResourceField {
                id: Uuid::new_v4(),
                field_id: Uuid::new_v4(),
                resource_id: id,
                name: "title".to_owned(),
                field_type: "string".to_owned(),
                required: false,
                sortable: false,
                searchable: false,
                is_unique: false,
                display_name: None,
                description: None,
                content_type: None,
                default_value: None,
                enum_values: None,
                validations: None,
                generated_from: None,
                relations: None,
                created_at: now,
                updated_at: now,
            }],
            permissions: vec![PermissionRow {
                id: Uuid::new_v4(),
                resource_id: id,
                role: "user".to_owned(),
                action: "read".to_owned(),
                fields: json!(["title"]),
                filters: None,
                checks: None,
                created_at: now,
                updated_at: now,
            }],
        }
    }

    fn actor(role: Option<&str>) -> Actor {
        Actor {
            user_id: Uuid::new_v4(),
            role: role.map(str::to_owned),
            label: "test".to_owned(),
        }
    }

    #[test]
    fn grants_when_role_has_permission() {
        let loaded = resource(true, false);
        let ctx = authorize_for_actor(&loaded, &actor(Some("user")), Action::Read).unwrap();
        assert_eq!(ctx.role, "user");
        assert_eq!(ctx.allowed_fields.len(), 1);
    }

    #[test]
    fn disabled_resource_is_not_found() {
        let loaded = resource(false, false);
        assert!(matches!(
            authorize_for_actor(&loaded, &actor(Some("user")), Action::Read),
            Err(AuthorizeError::NotFound)
        ));
    }

    #[test]
    fn read_only_blocks_writes() {
        let loaded = resource(true, true);
        assert!(matches!(
            authorize_for_actor(&loaded, &actor(Some("user")), Action::Create),
            Err(AuthorizeError::ReadOnly)
        ));
    }

    #[test]
    fn missing_role_is_rejected() {
        let loaded = resource(true, false);
        assert!(matches!(
            authorize_for_actor(&loaded, &actor(None), Action::Read),
            Err(AuthorizeError::NoRole)
        ));
    }

    #[test]
    fn missing_permission_is_rejected() {
        let loaded = resource(true, false);
        assert!(matches!(
            authorize_for_actor(&loaded, &actor(Some("viewer")), Action::Read),
            Err(AuthorizeError::NoPermission { role }) if role == "viewer"
        ));
    }
}
