//! The `/v1` collection root. Resource routes stay behind `authorize_resource`; this handler
//! authenticates the same way and lists the enabled resources the caller may read.

use laravel::prelude::*;

use crate::support::api::ApiError;
use crate::support::api::authorized::Caller;
use crate::support::api::document;
use crate::support::authz::Action;
use crate::support::registry::{Registry, ResourceDef};
use crate::support::tokens;

pub async fn index(request: Request) -> laravel::Result<Response> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;

    let (caller, anonymous) = match request.bearer_token() {
        Some(raw) => {
            let Some(principal) = tokens::authenticate(raw).await? else {
                return Ok(ApiError::unauthenticated("token is invalid, expired or revoked").into_response());
            };

            (Caller::of(&principal), false)
        }
        None => {
            let allows_anonymous = snapshot
                .resources()
                .any(|resource| resource.enabled && resource.allow_anonymous_access);

            if !allows_anonymous {
                return Ok(
                    ApiError::unauthenticated("send a credential as `Authorization: Bearer <token>`").into_response(),
                );
            }

            (Caller::anonymous(&snapshot), true)
        }
    };

    let mut resources = snapshot
        .resources()
        .filter(|resource| resource.enabled)
        .filter(|resource| !anonymous || resource.allow_anonymous_access)
        .filter(|resource| resource.grant(Action::Read, &caller.role_ids).is_some())
        .map(|resource| resource.as_ref())
        .collect::<Vec<&ResourceDef>>();
    resources.sort_by(|left, right| left.name.cmp(&right.name));

    Ok(document::index(&resources))
}
