use laravel::http::{Next, middleware};
use laravel::prelude::*;

use crate::support::api::authorized::{Authorized, Caller, Grant, record_id};
use crate::support::api::write::{Mode, WriteFailure};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::authz::Action;
use crate::support::registry::Registry;
use crate::support::sensitive;
use crate::support::tokens;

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

impl From<WriteFailure> for Failure {
    fn from(failure: WriteFailure) -> Self {
        match failure {
            WriteFailure::Api(errors) => Self::Api(errors),
            WriteFailure::Server(error) => Self::Server(error),
        }
    }
}

async fn authorize(request: &mut Request) -> Result<Authorized, Failure> {
    let (name, raw_id) = target(request.path())
        .map(|(name, raw_id)| (name.to_owned(), raw_id.map(str::to_owned)))
        .ok_or_else(|| ApiError::not_found("no such endpoint"))?;
    let action = action_of(request.method().as_str());

    let principal = match request.bearer_token() {
        Some(raw) => Some(
            tokens::authenticate(raw)
                .await?
                .ok_or_else(|| ApiError::unauthenticated("token is invalid, expired or revoked"))?,
        ),
        None => None,
    };
    if let Some(principal) = principal.clone() {
        request.extensions_mut().insert(principal);
    }

    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let resource = snapshot.resource(&name).filter(|resource| resource.enabled);

    let (resource, caller) = match (principal, resource) {
        (Some(principal), Some(resource)) => (resource, Caller::of(&principal)),
        (Some(_), None) => return Err(ApiError::not_found("resource does not exist").into()),
        (None, Some(resource)) if resource.allow_anonymous_access => (resource, Caller::anonymous(&snapshot)),
        (None, _) => {
            return Err(ApiError::unauthenticated("send a credential as `Authorization: Bearer <token>`").into());
        }
    };

    let id = raw_id.as_deref().map(|raw| record_id(&resource, raw)).transpose()?;
    let grant = Grant::check(resource, action, caller, id.is_some())?;

    let mut authorized = match (action, id) {
        (Action::Read, None) => grant.list(request.uri().query())?,
        (Action::Read, Some(id)) => grant.show(id, request.uri().query())?,
        (Action::Delete, Some(id)) => grant.delete(id),
        (Action::Delete, None) => return Err(ApiError::not_found("no such endpoint").into()),
        (Action::Create | Action::Update, id) => {
            load_body(request).await?;

            let mode = match (action, request.method().as_str()) {
                (Action::Create, _) => Mode::Create,
                (_, "PUT") => Mode::Replace,
                _ => Mode::Patch,
            };

            grant
                .write(mode, id, request.content().map(|body| body.as_ref()))
                .await?
        }
    };

    if action == Action::Read {
        let header = sensitive::requested(request.header("X-Reveal-Secrets"));
        authorized.reveal = sensitive::reveal_allowed(authorized.reveal || header);
    }

    Ok(authorized)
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

async fn load_body(request: &mut Request) -> Result<(), Failure> {
    if !is_jsonapi_content_type(request.header("content-type")) {
        return Err(ApiError::unsupported_media_type("writes require Content-Type: application/vnd.api+json").into());
    }

    match request.load_input().await {
        Ok(_) => Ok(()),
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => Err(Failure::Server(error)),
        Err(error) => Err(ApiError::invalid_json(error.to_string()).into()),
    }
}

fn is_jsonapi_content_type(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let media = value.split(';').next().unwrap_or("").trim();

    media.eq_ignore_ascii_case("application/vnd.api+json")
}
