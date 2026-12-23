//! Personal Assistant keys owned by the signed-in user.

use laravel::auth::Authenticated;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::{Sometimes, invalid};

use crate::ai::keys::{self, KeyChanges, KeyFailure, NewKey, Owner};
use crate::models::User;

const SETTINGS: &str = "/console/assistant/settings";

#[laravel::input]
#[validate(authenticated)]
pub struct StoreKeyInput {
    #[validate(required, max_length(100))]
    pub name: String,
    #[validate(required)]
    pub provider: String,
    pub key: Option<String>,
    pub enabled: Option<bool>,
    pub is_default: Option<bool>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct UpdateKeyInput {
    pub name: Sometimes<String>,
    pub provider: Sometimes<String>,
    pub key: Sometimes<Option<String>>,
    pub enabled: Sometimes<bool>,
    pub is_default: Sometimes<bool>,
}

pub fn failure(failure: KeyFailure) -> laravel::Result<Redirect> {
    match failure {
        KeyFailure::Invalid(error) => invalid!(error.field => error.message),
        KeyFailure::Other(error) => Err(error),
    }
}

pub async fn create(user: &User, owner: Owner, input: StoreKeyInput) -> laravel::Result<Redirect> {
    let result = keys::create_key(
        owner,
        user,
        NewKey {
            name: input.name,
            provider: input.provider,
            key: input.key.unwrap_or_default(),
            enabled: input.enabled.unwrap_or(true),
            is_default: input.is_default.unwrap_or(false),
        },
    )
    .await;

    if let Err(error) = result {
        return failure(error);
    }

    inertia_status("Key saved.")?;

    Ok(Redirect::to(SETTINGS))
}

pub async fn change(id: Uuid, owner: Owner, input: UpdateKeyInput) -> laravel::Result<Redirect> {
    let key = keys::find_owned(id, owner).await?.ok_or_else(|| laravel::abort(404))?;

    let result = keys::update_key(
        key,
        owner,
        KeyChanges {
            name: input.name,
            provider: input.provider,
            key: input.key,
            enabled: input.enabled,
            is_default: input.is_default,
        },
    )
    .await;

    if let Err(error) = result {
        return failure(error);
    }

    inertia_status("Key saved.")?;

    Ok(Redirect::to(SETTINGS))
}

pub async fn remove(id: Uuid, owner: Owner) -> laravel::Result<Redirect> {
    let key = keys::find_owned(id, owner).await?.ok_or_else(|| laravel::abort(404))?;

    keys::delete_key(key).await?;
    inertia_status("Key deleted.")?;

    Ok(Redirect::to(SETTINGS))
}

fn inertia_status(message: &str) -> laravel::Result<()> {
    laravel::inertia::flash("status", message)
}

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<StoreKeyInput>,
) -> laravel::Result<Redirect> {
    create(&user, Owner::User(user.id), input).await
}

pub async fn update(
    Authenticated(user): Authenticated<User>,
    Params(id): Params<Uuid>,
    Valid(input): Valid<UpdateKeyInput>,
) -> laravel::Result<Redirect> {
    change(id, Owner::User(user.id), input).await
}

pub async fn destroy(Authenticated(user): Authenticated<User>, Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    remove(id, Owner::User(user.id)).await
}
