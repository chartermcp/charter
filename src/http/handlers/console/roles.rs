use laravel::inertia;
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;

use crate::actions::roles;

#[laravel::input]
#[validate(authenticated)]
pub struct SaveRoleInput {
    #[validate(required)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
}

pub async fn store(Valid(input): Valid<SaveRoleInput>) -> laravel::Result<Redirect> {
    let role = match roles::create(&input.name, input.description.map(|value| value.trim().to_string())).await {
        Ok(role) => role,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash("toast", format!("Created role `{}`.", role.name))?;

    Ok(Redirect::to(format!("/console/permissions?role={}", role.name)))
}

pub async fn update(Params(id): Params<Uuid>, Valid(input): Valid<SaveRoleInput>) -> laravel::Result<Redirect> {
    let role = match roles::update(id, &input.name, input.description.map(|value| value.trim().to_string())).await {
        Ok(role) => role,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash("toast", format!("Updated role `{}`.", role.name))?;

    Ok(Redirect::to(format!("/console/permissions?role={}", role.name)))
}

pub async fn destroy(Params(id): Params<Uuid>) -> laravel::Result<Redirect> {
    let deleted = roles::delete(id).await?;
    inertia::flash("toast", format!("Soft-deleted role `{}`.", deleted.name))?;

    Ok(Redirect::to("/console/permissions"))
}
