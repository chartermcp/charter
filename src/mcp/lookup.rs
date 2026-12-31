//! Finding records by the id, name or email a tool caller gives.

use laravel::str::Uuid;

use crate::models::{Field, Resource, Role, User};
use crate::support::names;

pub async fn resource(ident: &str) -> laravel::Result<Resource> {
    let ident = ident.trim();
    let live = Resource::deleted_at.is_null();

    let found = match ident.parse::<Uuid>() {
        Ok(id) => Resource::query().filter(live & Resource::id.eq(id)).first().await?,
        Err(_) => {
            Resource::query()
                .filter(live & Resource::name.eq(names::normalize_identifier(ident)))
                .first()
                .await?
        }
    };

    found.ok_or_else(|| laravel::Error::msg(format!("no resource `{ident}`")))
}

pub async fn field(ident: &str) -> laravel::Result<Field> {
    let ident = ident.trim();
    let live = Field::deleted_at.is_null();

    let found = match ident.parse::<Uuid>() {
        Ok(id) => Field::query().filter(live & Field::id.eq(id)).first().await?,
        Err(_) => Field::query().filter(live & Field::name.eq(ident)).first().await?,
    };

    found.ok_or_else(|| laravel::Error::msg(format!("no field `{ident}`")))
}

pub async fn role(ident: &str) -> laravel::Result<Role> {
    let ident = ident.trim();
    let live = Role::deleted_at.is_null();

    let found = match ident.parse::<Uuid>() {
        Ok(id) => Role::query().filter(live & Role::id.eq(id)).first().await?,
        Err(_) => Role::find_live_by_name(&names::normalize_identifier(ident)).await?,
    };

    found.ok_or_else(|| laravel::Error::msg(format!("no role `{ident}`")))
}

pub async fn user(ident: &str) -> laravel::Result<User> {
    let ident = ident.trim();

    let found = match ident.parse::<Uuid>() {
        Ok(id) => User::query().filter(User::id.eq(id)).first().await?,
        Err(_) => {
            User::query()
                .filter(User::email.eq(ident.to_lowercase()))
                .first()
                .await?
        }
    };

    found.ok_or_else(|| laravel::Error::msg(format!("no user `{ident}`")))
}
