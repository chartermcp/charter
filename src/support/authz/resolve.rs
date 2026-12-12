use std::collections::BTreeSet;

use laravel::str::Uuid;
use serde_json::Value;

use crate::models::{Permission, Role, User};

use super::error::AuthzError;
use super::parse::{parse_checks, parse_fields, parse_filters};
use super::types::{Action, Check, Filter};

/// Claim bag resolved for filters and checks. Today only `id` is supported.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Claims {
    pub id: Option<String>,
}

impl Claims {
    pub fn for_user(user: &User) -> Self {
        Self {
            id: Some(user.id.to_string()),
        }
    }

    pub fn resolve(&self, claim: &str) -> Option<Value> {
        match claim {
            "id" => self.id.clone().map(Value::String),
            _ => None,
        }
    }
}

/// Merged permission effective for one resource action after multi-role resolve.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedPermission {
    pub fields: Vec<String>,
    pub filters: Vec<Filter>,
    pub checks: Vec<Check>,
    pub permission_ids: Vec<Uuid>,
}

/// Resolve the caller's effective permission for a resource action.
///
/// Across the user's roles: fields are unioned, filters are OR'd when more than
/// one permission matches, and checks are concatenated.
pub async fn resolve_for_user(
    user: &User,
    resource_id: Uuid,
    action: Action,
) -> laravel::Result<Option<ResolvedPermission>> {
    let roles = user.roles().query().filter(Role::deleted_at.is_null()).get().await?;

    if roles.is_empty() {
        return Ok(None);
    }

    let role_ids = roles.iter().map(|role| role.id).collect::<Vec<_>>();

    let permissions = Permission::query()
        .filter(
            Permission::resource_id.eq(resource_id)
                & Permission::action.eq(action)
                & Permission::role_id.is_in(role_ids),
        )
        .get()
        .await?;

    if permissions.is_empty() {
        return Ok(None);
    }

    merge_permissions(&permissions)
        .map(Some)
        .map_err(|error| laravel::Error::msg(error.to_string()))
}

fn merge_permissions(permissions: &[Permission]) -> Result<ResolvedPermission, AuthzError> {
    let mut fields = BTreeSet::new();
    let mut checks = Vec::new();
    let mut permission_ids = Vec::with_capacity(permissions.len());
    let mut filter_arms = Vec::with_capacity(permissions.len());
    let mut unrestricted = false;

    for permission in permissions {
        permission_ids.push(permission.id);

        for field in parse_fields(&permission.fields)? {
            fields.insert(field);
        }

        if let Some(raw_checks) = &permission.checks {
            checks.extend(parse_checks(raw_checks)?);
        }

        match &permission.filters {
            None => unrestricted = true,
            Some(raw) => {
                let parsed = parse_filters(raw)?;
                if parsed.is_empty() {
                    unrestricted = true;
                } else if let [only] = parsed.as_slice() {
                    filter_arms.push(only.clone());
                } else {
                    filter_arms.push(Filter::And(parsed));
                }
            }
        }
    }

    let filters = if unrestricted {
        Vec::new()
    } else if let [only] = filter_arms.as_slice() {
        match only {
            Filter::And(group) => group.clone(),
            other => vec![other.clone()],
        }
    } else {
        vec![Filter::Or(filter_arms)]
    };

    Ok(ResolvedPermission {
        fields: fields.into_iter().collect(),
        filters,
        checks,
        permission_ids,
    })
}
