//! Searchable relation picker options for the console record editor.

use laravel::prelude::*;
use serde_json::json;

use super::records::search_relation_options;
use super::resources::find_resource_or_404;
use crate::models::User;
use crate::support::api::authorized::Caller;
use crate::support::registry::Registry;

#[laravel::query]
pub struct RelationOptionsQuery {
    pub target: String,
    #[serde(default)]
    pub q: Option<String>,
}

pub async fn index(
    Authenticated(user): Authenticated<User>,
    Params(name): Params<String>,
    Query(query): Query<RelationOptionsQuery>,
) -> laravel::Result<Response> {
    let resource_model = find_resource_or_404(&name).await?;
    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let Some(resource) = snapshot.resource(&resource_model.name) else {
        return Err(laravel::abort(404));
    };

    let known = resource.fields.iter().any(|field| {
        field
            .relation
            .as_ref()
            .is_some_and(|relation| relation.resource == query.target)
    });
    if !known {
        return Err(laravel::abort(404));
    }

    let caller = Caller::for_user(&user).await?;
    let search = query.q.as_deref().map(str::trim).filter(|term| !term.is_empty());
    let options = search_relation_options(&resource, &snapshot, &caller, &query.target, search, None).await?;

    Ok(Json(json!({
        "options": options.into_iter().map(|option| json!({
            "id": option.id,
            "label": option.label,
        })).collect::<Vec<_>>(),
    }))
    .into_response())
}
