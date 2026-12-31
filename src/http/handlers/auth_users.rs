//! Token-authenticated user list for docs relation pickers. `auth_users` is not a `/v1` resource.

use laravel::prelude::*;
use serde_json::json;

use crate::models::User;

const JSON_API: &str = "application/vnd.api+json";
const DEFAULT_LIMIT: i64 = 100;

#[laravel::query]
pub struct AuthUsersQuery {
    #[serde(rename = "_limit", default)]
    pub limit: Option<i64>,
}

pub async fn index(Query(query): Query<AuthUsersQuery>) -> laravel::Result<Response> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, DEFAULT_LIMIT) as u64;
    let users = User::query().order_by(User::name).limit(limit).get().await?;
    let data = users
        .into_iter()
        .map(|user| {
            json!({
                "type": "auth_users",
                "id": user.id,
                "attributes": {
                    "name": user.name,
                    "email": user.email,
                }
            })
        })
        .collect::<Vec<_>>();

    Ok(Json(json!({ "data": data }))
        .into_response()
        .with_header("content-type", JSON_API))
}
