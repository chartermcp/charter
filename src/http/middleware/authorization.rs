use std::sync::Arc;

use laravel::http::{Next, middleware};
use laravel::prelude::*;
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::support::api::authorized::{Authorized, Plan};
use crate::support::api::query::{self, ListQuery};
use crate::support::api::write::{Mode, Writer};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::{Action, Claims, ResolvedPermission};
use crate::support::registry::{Registry, ResourceDef};
use crate::support::tokens::{self, Principal};

/// Authenticates the caller, then checks role, action, fields, filters and body against the
/// resource's permissions, so a handler only ever sees a request that is already allowed.
#[middleware]
pub async fn authorize_resource(mut request: Request, next: Next) -> laravel::Result<Response> {
    match authorize(&mut request).await {
        Ok(authorized) => {
            request.extensions_mut().insert(authorized);
            Ok(next.run(request).await)
        }
        Err(Failure::Api(errors)) => Ok(errors.into_response()),
        Err(Failure::Server(error)) => Err(error),
    }
}

enum Failure {
    Api(ApiErrors),
    Server(laravel::Error),
}

impl From<ApiError> for Failure {
    fn from(error: ApiError) -> Self {
        Self::Api(error.into())
    }
}

impl From<ApiErrors> for Failure {
    fn from(errors: ApiErrors) -> Self {
        Self::Api(errors)
    }
}

impl From<laravel::Error> for Failure {
    fn from(error: laravel::Error) -> Self {
        Self::Server(error)
    }
}

/// The caller as far as authorization is concerned: who, and which roles.
struct Caller {
    role_ids: Vec<Uuid>,
    claims: Claims,
}

async fn authorize(request: &mut Request) -> Result<Authorized, Failure> {
    let (name, raw_id) = target(request.path()).ok_or_else(|| ApiError::not_found("no such endpoint"))?;
    let action = action_of(request.method().as_str());

    let principal = match request.bearer_token() {
        Some(raw) => Some(
            tokens::authenticate(raw)
                .await?
                .ok_or_else(|| ApiError::unauthenticated("token is invalid, expired or revoked"))?,
        ),
        None => None,
    };

    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resource = snapshot.resource(name).filter(|resource| resource.enabled);

    let (resource, caller) = match (principal, resource) {
        (Some(principal), Some(resource)) => (resource, caller_of(&principal)),
        (Some(_), None) => return Err(ApiError::not_found("resource does not exist").into()),
        (None, Some(resource)) if resource.allow_anonymous_access => {
            let caller = Caller {
                role_ids: snapshot.public_role().into_iter().collect(),
                claims: Claims::default(),
            };
            (resource, caller)
        }
        (None, _) => {
            return Err(ApiError::unauthenticated("send a credential as `Authorization: Bearer <token>`").into());
        }
    };

    let id = raw_id
        .map(|raw| {
            raw.parse::<Uuid>()
                .map_err(|_| ApiError::not_found(format!("No {} record matched that id", resource.name)))
        })
        .transpose()?;

    if action != Action::Read && resource.read_only {
        return Err(ApiError::forbidden(format!("{} is read-only", resource.name)).into());
    }

    let Some(permission) = resource.grant(action, &caller.role_ids) else {
        return Err(ApiError::forbidden(denied(&resource.name, action, id.is_some())).into());
    };

    let read = if action == Action::Read {
        Arc::clone(&permission)
    } else {
        resource
            .grant(Action::Read, &caller.role_ids)
            .unwrap_or_else(|| Arc::new(no_permission()))
    };

    let plan = match (action, id) {
        (Action::Read, None) => Plan::List(ListQuery::parse(request.uri().query(), &resource, &read.fields)?),
        (Action::Read, Some(id)) => Plan::Show {
            id,
            fields: show_fields(request.uri().query(), &resource, &read.fields)?,
        },
        (Action::Delete, Some(id)) => Plan::Delete { id },
        (Action::Create | Action::Update, id) => {
            let attributes = parse_body(request, &resource, action, id, &permission, &caller).await?;

            match (action, id, request.method().as_str()) {
                (Action::Create, ..) => Plan::Create { attributes },
                (_, Some(id), "PUT") => Plan::Replace { id, attributes },
                (_, Some(id), _) => Plan::Update { id, attributes },
                (_, None, _) => return Err(ApiError::not_found("no such endpoint").into()),
            }
        }
        (Action::Delete, None) => return Err(ApiError::not_found("no such endpoint").into()),
    };

    Ok(Authorized {
        resource,
        claims: caller.claims,
        permission,
        read,
        plan,
    })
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

fn caller_of(principal: &Principal) -> Caller {
    Caller {
        role_ids: principal.role_ids(),
        claims: principal.claims(),
    }
}

/// `/v1/{resource}` or `/v1/{resource}/{id}`, borrowed from the path.
fn target(path: &str) -> Option<(&str, Option<&str>)> {
    let mut segments = path.strip_prefix("/v1/")?.trim_end_matches('/').split('/');
    let resource = segments.next().filter(|name| !name.is_empty())?;
    let id = segments.next();

    segments.next().is_none().then_some((resource, id))
}

fn action_of(method: &str) -> Action {
    match method {
        "POST" => Action::Create,
        "PUT" | "PATCH" => Action::Update,
        "DELETE" => Action::Delete,
        _ => Action::Read,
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

/// A single record accepts `fields` and nothing else.
fn show_fields(raw: Option<&str>, resource: &ResourceDef, readable: &[String]) -> Result<Vec<String>, ApiErrors> {
    let mut errors = Vec::new();
    let mut fields = None;

    for (key, value) in form_urlencoded::parse(raw.unwrap_or_default().as_bytes()) {
        if key == "fields" {
            fields = Some(value.into_owned());
        } else {
            errors.push(ApiError::invalid_query_param(
                &key,
                format!("`{key}` is only supported when listing; a single record accepts `fields`"),
            ));
        }
    }

    let projection = query::projection(fields.as_deref(), resource, readable, &mut errors);

    ApiErrors::check(errors).map(|()| projection)
}

async fn parse_body(
    request: &mut Request,
    resource: &ResourceDef,
    action: Action,
    id: Option<Uuid>,
    permission: &ResolvedPermission,
    caller: &Caller,
) -> Result<Map<String, Value>, Failure> {
    if let Err(error) = request.load_input().await {
        return Err(if error.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Failure::Server(error)
        } else {
            ApiError::invalid_json(error.to_string()).into()
        });
    }

    let mode = match (action, request.method().as_str()) {
        (Action::Create, _) => Mode::Create,
        (_, "PUT") => Mode::Replace,
        _ => Mode::Patch,
    };

    let writer = Writer {
        resource,
        writable: &permission.fields,
        checks: &permission.checks,
        claims: &caller.claims,
    };

    Ok(writer
        .parse(mode, id, request.content().map(|body| body.as_ref()))
        .await?)
}
