//! The `/v1` collection root. Resource routes stay behind `authorize_resource`; this handler
//! authenticates the same way and lists the enabled resources the caller may read.

use laravel::prelude::*;

use crate::http::middleware::{bearer_principal, challenge, missing_token};
use crate::support::api::authorized::Caller;
use crate::support::api::document;
use crate::support::authz::Action;
use crate::support::registry::{Registry, ResourceDef};

pub async fn index(request: Request) -> laravel::Result<Response> {
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;

    let (caller, anonymous) = match bearer_principal(&request).await? {
        Err(error) => return Ok(challenge(error)),
        Ok(Some(principal)) => (Caller::of(&principal), false),
        Ok(None) => {
            let allows_anonymous = snapshot
                .resources()
                .any(|resource| resource.enabled && resource.allow_anonymous_access);

            if !allows_anonymous {
                return Ok(challenge(missing_token()));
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
