//! System Assistant keys, managed by operators.

use laravel::auth::Authenticated;
use laravel::prelude::*;
use laravel::str::Uuid;

use super::keys::{StoreKeyInput, UpdateKeyInput, change, create, remove};
use crate::ai::keys::Owner;
use crate::models::User;

pub async fn store(
    Authenticated(user): Authenticated<User>,
    Valid(input): Valid<StoreKeyInput>,
) -> laravel::Result<Redirect> {
    create(&user, Owner::System, input).await
}

pub async fn update(Params(id): Params<Uuid>, Valid(input): Valid<UpdateKeyInput>) -> laravel::Result<Redirect> {
    change(id, Owner::System, input).await
}

pub async fn destroy(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    remove(id, Owner::System).await
}
