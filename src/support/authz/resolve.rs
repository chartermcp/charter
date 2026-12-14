use std::collections::BTreeSet;

use laravel::str::Uuid;
use serde_json::Value;

use crate::models::{Field, Permission, Resource, Role, User};

use super::error::AuthzError;
use super::parse::{grants_all_fields, parse_checks, parse_fields, parse_filters};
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

    let resolved = merge_permissions(&permissions).map_err(|error| laravel::Error::msg(error.to_string()))?;

    Ok(Some(expand_all_fields(resolved, resource_id).await?))
}

/// Turn an all-fields grant into the resource's current field names.
async fn expand_all_fields(mut resolved: ResolvedPermission, resource_id: Uuid) -> laravel::Result<ResolvedPermission> {
    if !grants_all_fields(&resolved.fields) {
        return Ok(resolved);
    }

    let resource = Resource::query()
        .filter(Resource::id.eq(resource_id))
        .first_or_fail()
        .await?;

    resolved.fields = resource
        .fields()
        .query()
        .filter(Field::deleted_at.is_null())
        .order_by(Field::name)
        .get()
        .await?
        .into_iter()
        .map(|field| field.name)
        .collect();

    Ok(resolved)
}

fn merge_permissions(permissions: &[Permission]) -> Result<ResolvedPermission, AuthzError> {
    let parsed = permissions
        .iter()
        .map(ParsedPermission::parse)
        .collect::<Result<Vec<_>, _>>()?;

    Ok(merge(&parsed.iter().collect::<Vec<_>>()))
}

/// A permission row with its JSON already parsed, ready to be merged on every request.
#[derive(Clone, Debug, PartialEq)]
pub struct ParsedPermission {
    pub id: Uuid,
    pub role_id: Uuid,
    pub fields: Vec<String>,
    pub filters: Vec<Filter>,
    pub checks: Vec<Check>,
}

impl ParsedPermission {
    pub fn parse(permission: &Permission) -> Result<Self, AuthzError> {
        Ok(Self {
            id: permission.id,
            role_id: permission.role_id,
            fields: parse_fields(&permission.fields)?,
            filters: match &permission.filters {
                Some(raw) => parse_filters(raw)?,
                None => Vec::new(),
            },
            checks: match &permission.checks {
                Some(raw) => parse_checks(raw)?,
                None => Vec::new(),
            },
        })
    }
}

/// Merge the permissions of every role the caller holds for one resource action.
pub fn merge(permissions: &[&ParsedPermission]) -> ResolvedPermission {
    let mut fields = BTreeSet::new();
    let mut checks = Vec::new();
    let mut permission_ids = Vec::with_capacity(permissions.len());
    let mut filter_arms = Vec::with_capacity(permissions.len());
    let mut unrestricted = false;

    for permission in permissions {
        permission_ids.push(permission.id);
        fields.extend(permission.fields.iter().cloned());
        checks.extend(permission.checks.iter().cloned());

        match permission.filters.as_slice() {
            [] => unrestricted = true,
            [only] => filter_arms.push(only.clone()),
            many => filter_arms.push(Filter::And(many.to_vec())),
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

    ResolvedPermission {
        fields: fields.into_iter().collect(),
        filters,
        checks,
        permission_ids,
    }
}
