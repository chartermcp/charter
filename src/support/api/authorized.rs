//! Deciding what a caller may do with a resource, and what the authorization middleware hands to
//! the handler: the caller, what they may do and the request already parsed and validated.
//!
//! The REST API and the MCP record tools both go through [`Grant`], so they enforce the same
//! permissions, filters, checks and field projections.

use std::sync::Arc;

use laravel::str::Uuid;
use serde_json::{Map, Value};

use laravel::prelude::Request;

use super::error::{ApiError, ApiErrors};
use super::query::{self, ListQuery, ListQueryBuilder};
use super::sql::{self, Sql, Write};
use super::write::{Mode, WriteFailure, Writer};
use crate::models::User;
use crate::support::authz::{Action, Claims, Filter, ResolvedPermission};
use crate::support::registry::{ResourceDef, Snapshot};
use crate::support::sensitive;
use crate::support::tokens::Principal;

/// The caller as far as authorization is concerned: which roles, and the claims checks compare with.
#[derive(Clone)]
pub struct Caller {
    pub role_ids: Vec<Uuid>,
    pub claims: Claims,
}

impl Caller {
    pub fn of(principal: &Principal) -> Self {
        Self {
            role_ids: principal.role_ids(),
            claims: principal.claims(),
        }
    }

    /// A signed-in user with the roles they hold. The roles are remembered for the rest of the
    /// request, so this is meant for request paths that don't change them.
    pub async fn for_user(user: &User) -> laravel::Result<Self> {
        let mut role_ids = user
            .live_roles_once()
            .await?
            .into_iter()
            .map(|role| role.id)
            .collect::<Vec<_>>();
        role_ids.sort_unstable();
        role_ids.dedup();

        Ok(Self {
            role_ids,
            claims: Claims::for_user(user),
        })
    }

    /// A request without credentials, which holds the `public` role when there is one.
    pub fn anonymous(snapshot: &Snapshot) -> Self {
        Self {
            role_ids: snapshot.public_role().into_iter().collect(),
            claims: Claims::default(),
        }
    }
}

/// What a caller may do with one action on a resource, before the request itself is read.
pub struct Grant {
    resource: Arc<ResourceDef>,
    claims: Claims,
    permission: Arc<ResolvedPermission>,
    read: Arc<ResolvedPermission>,
}

impl Grant {
    /// The caller's merged permission for `action`, or why they hold none. `single` only words
    /// the refusal, for a request about one record rather than the collection.
    pub fn check(resource: Arc<ResourceDef>, action: Action, caller: Caller, single: bool) -> Result<Self, ApiError> {
        if action != Action::Read && resource.read_only {
            return Err(ApiError::forbidden(format!("{} is read-only", resource.name)));
        }

        let Some(permission) = resource.grant(action, &caller.role_ids) else {
            return Err(ApiError::forbidden(denied(&resource.name, action, single)));
        };

        let read = if action == Action::Read {
            Arc::clone(&permission)
        } else {
            resource
                .grant(Action::Read, &caller.role_ids)
                .unwrap_or_else(|| Arc::new(no_permission()))
        };

        Ok(Self {
            resource,
            claims: caller.claims,
            permission,
            read,
        })
    }

    /// A list, from a `GET /v1/{resource}` query string.
    pub fn list(self, query: Option<&str>) -> Result<Authorized, ApiErrors> {
        let list = ListQuery::parse(query, &self.resource, &self.read.fields)?;
        let reveal = list.reveal;

        Ok(self.plan(Plan::List(list), reveal))
    }

    /// A list, from typed arguments as the MCP and assistant tools and the console pass them.
    pub fn list_with(self, query: ListQueryBuilder) -> Result<Authorized, ApiErrors> {
        let list = query.build(&self.resource, &self.read.fields)?;
        let reveal = list.reveal;

        Ok(self.plan(Plan::List(list), reveal))
    }

    /// How many live records the caller's row filters admit.
    pub fn count(&self) -> Sql {
        sql::count(&self.resource, &self.permission.filters, &self.claims)
    }

    /// One record. Its query string accepts `fields`, `reveal` and `reveal_sensitive`.
    pub fn show(self, id: Uuid, query: Option<&str>) -> Result<Authorized, ApiErrors> {
        let (fields, reveal) = show_fields(query, &self.resource, &self.read.fields)?;

        Ok(self.plan(Plan::Show { id, fields }, reveal))
    }

    pub fn delete(self, id: Uuid) -> Authorized {
        self.plan(Plan::Delete { id }, false)
    }

    /// A create, replace or update, from its JSON:API document.
    pub async fn write(self, mode: Mode, id: Option<Uuid>, body: Option<&[u8]>) -> Result<Authorized, WriteFailure> {
        let replaced = replaced_fields(&self.resource, &self.permission, &self.read);
        let writer = Writer {
            resource: &self.resource,
            writable: &self.permission.fields,
            replaced: &replaced,
            checks: &self.permission.checks,
            claims: &self.claims,
        };
        let mut attributes = writer.parse(mode, id, body).await?;
        sensitive::encrypt_writes(&self.resource, &mut attributes)?;

        let plan = match (mode, id) {
            (Mode::Create, _) => Plan::Create { attributes },
            (Mode::Replace, Some(id)) => Plan::Replace { id, attributes },
            (Mode::Patch, Some(id)) => Plan::Update { id, attributes },
            (_, None) => return Err(ApiError::not_found("no such endpoint").into()),
        };

        Ok(self.plan(plan, false))
    }

    fn plan(self, plan: Plan, reveal: bool) -> Authorized {
        Authorized {
            resource: self.resource,
            claims: self.claims,
            permission: self.permission,
            read: self.read,
            plan,
            reveal: sensitive::reveal_allowed(reveal),
        }
    }
}

/// A record id from a path or tool argument. One that is not a UUID matches no record.
pub fn record_id(resource: &ResourceDef, raw: &str) -> Result<Uuid, ApiError> {
    raw.parse::<Uuid>()
        .map_err(|_| ApiError::not_found(format!("No {} record matched that id", resource.name)))
}

/// The fields a replace resets when they are left out. One the caller cannot read keeps its value,
/// because they had no way to know it was there to send back.
fn replaced_fields(resource: &ResourceDef, permission: &ResolvedPermission, read: &ResolvedPermission) -> Vec<String> {
    permission
        .fields
        .iter()
        .filter(|field| read.fields.contains(field))
        .filter(|name| resource.field(name).is_none_or(|field| !field.sensitive))
        .cloned()
        .collect()
}

/// What a caller who holds no read permission may read.
fn no_permission() -> ResolvedPermission {
    ResolvedPermission {
        fields: Vec::new(),
        filters: Vec::new(),
        checks: Vec::new(),
        permission_ids: Vec::new(),
    }
}

fn denied(resource: &str, action: Action, single: bool) -> String {
    match (action, single) {
        (Action::Read, false) => format!("listing {resource} is not allowed for your role"),
        (Action::Read, true) => format!("reading {resource} records is not allowed for your role"),
        (Action::Create, _) => format!("creating {resource} records is not allowed for your role"),
        (Action::Update, _) => format!("updating {resource} records is not allowed for your role"),
        (Action::Delete, _) => format!("deleting {resource} records is not allowed for your role"),
    }
}

fn show_fields(
    raw: Option<&str>,
    resource: &ResourceDef,
    readable: &[String],
) -> Result<(Vec<String>, bool), ApiErrors> {
    let mut errors = Vec::new();
    let mut fields = None;
    let mut reveal = false;

    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if key == "fields" {
            fields = Some(value.into_owned());
        } else if key == "reveal" || key == "reveal_sensitive" {
            reveal |= sensitive::requested(Some(value.as_ref()));
        } else {
            errors.push(ApiError::invalid_query_param(
                &key,
                format!("`{key}` is only supported when listing; a single record accepts `fields`, `reveal` and `reveal_sensitive`"),
            ));
        }
    }

    let projection = query::projection(fields.as_deref(), resource, readable, &mut errors);

    ApiErrors::check(errors).map(|()| (projection, reveal))
}

#[derive(Clone, Debug)]
pub enum Plan {
    List(ListQuery),
    Show { id: Uuid, fields: Vec<String> },
    Create { attributes: Map<String, Value> },
    Replace { id: Uuid, attributes: Map<String, Value> },
    Update { id: Uuid, attributes: Map<String, Value> },
    Delete { id: Uuid },
}

#[derive(Clone, Debug)]
pub struct Authorized {
    pub resource: Arc<ResourceDef>,
    pub claims: Claims,
    /// The merged permission for the request's action: its fields are what the caller may write
    /// and its filters limit the rows the request can touch.
    pub permission: Arc<ResolvedPermission>,
    /// The merged read permission, which also limits what a write responds with.
    pub read: Arc<ResolvedPermission>,
    pub plan: Plan,
    /// Whether this read may return plaintext for sensitive fields.
    pub reveal: bool,
}

impl Authorized {
    /// What the authorization middleware decided about this request.
    pub fn of(request: &Request) -> laravel::Result<&Self> {
        request
            .extension::<Self>()
            .ok_or_else(|| laravel::Error::msg("the authorization middleware did not run"))
    }

    /// The attributes a response carries after a write.
    pub fn response_fields(&self) -> Vec<String> {
        query::bound(&self.resource, &self.read.fields)
    }

    /// Row filters for this request. Updates and deletes also apply the read grant, so a row
    /// `GET` hides is missing here too.
    #[must_use]
    pub fn row_filters(&self) -> Vec<Filter> {
        match &self.plan {
            Plan::Replace { .. } | Plan::Update { .. } | Plan::Delete { .. } => {
                touched_rows(&self.permission, &self.read)
            }
            Plan::List(_) | Plan::Show { .. } | Plan::Create { .. } => self.permission.filters.clone(),
        }
    }

    pub fn list(&self) -> laravel::Result<(Sql, &ListQuery)> {
        match &self.plan {
            Plan::List(query) => Ok((
                sql::list(&self.resource, query, &self.row_filters(), &self.claims),
                query,
            )),
            _ => Err(wrong_plan()),
        }
    }

    pub fn show(&self) -> laravel::Result<Sql> {
        match &self.plan {
            Plan::Show { id, fields } => Ok(sql::show(
                &self.resource,
                *id,
                fields,
                &self.row_filters(),
                &self.claims,
            )),
            _ => Err(wrong_plan()),
        }
    }

    /// The insert and the attributes it writes.
    pub fn insert(&self) -> laravel::Result<(Sql, &Map<String, Value>)> {
        match &self.plan {
            Plan::Create { attributes } => Ok((
                sql::insert(&self.resource, attributes, &self.response_fields()),
                attributes,
            )),
            _ => Err(wrong_plan()),
        }
    }

    /// The update (a replace for `PUT`, a merge for `PATCH`) and the attributes it writes.
    pub fn update(&self) -> laravel::Result<(Sql, &Map<String, Value>)> {
        let replaced = replaced_fields(&self.resource, &self.permission, &self.read);
        let (id, attributes, write) = match &self.plan {
            Plan::Replace { id, attributes } => (*id, attributes, Write::Replace { replaced: &replaced }),
            Plan::Update { id, attributes } => (*id, attributes, Write::Patch),
            _ => return Err(wrong_plan()),
        };

        let statement = sql::update(
            &self.resource,
            id,
            attributes,
            &write,
            &self.response_fields(),
            &self.row_filters(),
            &self.claims,
        );

        Ok((statement, attributes))
    }

    pub fn delete(&self) -> laravel::Result<Sql> {
        match &self.plan {
            Plan::Delete { id } => Ok(sql::delete(&self.resource, *id, &self.row_filters(), &self.claims)),
            _ => Err(wrong_plan()),
        }
    }
}

fn touched_rows(permission: &ResolvedPermission, read: &ResolvedPermission) -> Vec<Filter> {
    if read.permission_ids.is_empty() {
        return vec![
            Filter::IsNull {
                field: String::from("id"),
            },
            Filter::IsNotNull {
                field: String::from("id"),
            },
        ];
    }

    let mut filters = permission.filters.clone();
    filters.extend(read.filters.iter().cloned());
    filters
}

fn wrong_plan() -> laravel::Error {
    laravel::Error::msg("the authorized plan does not match the handler")
}
