//! What the authorization middleware hands to the handler: the caller, what they may do and the
//! request already parsed and validated.

use std::sync::Arc;

use laravel::str::Uuid;
use serde_json::{Map, Value};

use laravel::prelude::Request;

use super::query::{self, ListQuery};
use super::sql::{self, Sql, Write};
use crate::support::authz::{Claims, ResolvedPermission};
use crate::support::registry::ResourceDef;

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

    pub fn list(&self) -> laravel::Result<(Sql, &ListQuery)> {
        match &self.plan {
            Plan::List(query) => Ok((
                sql::list(&self.resource, query, &self.permission.filters, &self.claims),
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
                &self.permission.filters,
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
        let (id, attributes, write) = match &self.plan {
            Plan::Replace { id, attributes } => (
                *id,
                attributes,
                Write::Replace {
                    writable: &self.permission.fields,
                },
            ),
            Plan::Update { id, attributes } => (*id, attributes, Write::Patch),
            _ => return Err(wrong_plan()),
        };

        let statement = sql::update(
            &self.resource,
            id,
            attributes,
            &write,
            &self.response_fields(),
            &self.permission.filters,
            &self.claims,
        );

        Ok((statement, attributes))
    }

    pub fn delete(&self) -> laravel::Result<Sql> {
        match &self.plan {
            Plan::Delete { id } => Ok(sql::delete(&self.resource, *id, &self.permission.filters, &self.claims)),
            _ => Err(wrong_plan()),
        }
    }
}

fn wrong_plan() -> laravel::Error {
    laravel::Error::msg("the authorized plan does not match the handler")
}
