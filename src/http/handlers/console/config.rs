use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::Serialize;

use crate::actions::config::{self, Import};

#[laravel::input]
#[validate(authenticated)]
pub struct ConfigTomlInput {
    #[validate(required)]
    pub toml: String,
    #[serde(default)]
    pub prune: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PlanChangeDto {
    op: &'static str,
    kind: &'static str,
    label: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ValidationPlanDto {
    changes: Vec<PlanChangeDto>,
    unchanged: usize,
    prune: bool,
}

pub async fn show() -> laravel::Result<Page> {
    let toml = config::export().await?;

    Ok(inertia::render("console/config/Show", props! { toml }))
}

pub async fn export() -> laravel::Result<Response> {
    let toml = config::export().await?;

    Ok((StatusCode::OK, toml)
        .into_response()
        .with_header("content-type", "application/toml; charset=utf-8")
        .with_header("content-disposition", "attachment; filename=\"charter.toml\""))
}

pub async fn validate(Valid(input): Valid<ConfigTomlInput>) -> laravel::Result<Redirect> {
    let prepared = match Import::prepare(&input.toml, "charter.toml", input.prune).await {
        Ok(prepared) => prepared,
        Err(error) => invalid!(toml => error.to_string()),
    };

    let plan = ValidationPlanDto {
        changes: prepared
            .plan
            .changes
            .iter()
            .map(|change| PlanChangeDto {
                op: change.op.label(),
                kind: change.subject.kind(),
                label: change.subject.label(),
            })
            .collect(),
        unchanged: prepared.plan.unchanged,
        prune: input.prune,
    };

    let count = plan.changes.len();
    inertia::flash("configPlan", plan)?;
    inertia::flash(
        "toast",
        if count == 0 {
            String::from("Config is valid — no changes needed.")
        } else {
            format!("Config is valid — {count} planned change(s).")
        },
    )?;

    Ok(Redirect::to("/console/config"))
}

pub async fn import(Valid(input): Valid<ConfigTomlInput>) -> laravel::Result<Redirect> {
    let prepared = match Import::prepare(&input.toml, "charter.toml", input.prune).await {
        Ok(prepared) => prepared,
        Err(error) => invalid!(toml => error.to_string()),
    };

    let count = prepared.plan.changes.len();
    prepared.apply().await?;

    inertia::flash(
        "toast",
        if count == 0 {
            String::from("Applied charter.toml — registry was already up to date.")
        } else {
            format!("Applied {count} change(s) from charter.toml.")
        },
    )?;

    Ok(Redirect::to("/console/config"))
}
