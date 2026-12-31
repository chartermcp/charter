use std::collections::HashMap;

use laravel::db::Condition;
use laravel::inertia::{self, Page, props};
use laravel::prelude::*;
use laravel::str::Uuid;
use laravel::validation::invalid;
use serde::Serialize;
use serde_json::json;

use crate::models::{AccessToken, User};
use crate::support::{auth_gates, tokens};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TokenRow {
    id: Uuid,
    name: String,
    user_id: Uuid,
    user_name: String,
    user_email: String,
    expires_at: String,
    revoked_at: Option<String>,
    created_at: String,
    status: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct UserOption {
    id: Uuid,
    name: String,
    email: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct IssueTokenInput {
    #[validate(required)]
    pub user_id: Uuid,
    #[validate(required)]
    pub name: String,
    #[serde(default)]
    pub ttl_seconds: Option<i64>,
}

#[laravel::query]
#[derive(Serialize)]
pub struct TokensQuery {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub search: Option<String>,
    #[serde(default)]
    pub page: Option<u64>,
    #[serde(default)]
    pub per_page: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum StatusFilter {
    Active,
    /// Revoked and expired tokens.
    Revoked,
    All,
}

impl StatusFilter {
    fn parse(raw: Option<&str>) -> Self {
        match raw {
            Some("revoked") => Self::Revoked,
            Some("all") => Self::All,
            _ => Self::Active,
        }
    }

    fn condition(self) -> Option<Condition> {
        match self {
            Self::Active => Some(AccessToken::active()),
            Self::Revoked => Some(AccessToken::inactive()),
            Self::All => None,
        }
    }
}

fn matching(search: &str) -> Condition {
    AccessToken::name.contains(search)
        | AccessToken::user.exists_where(User::name.contains(search) | User::email.contains(search))
}

pub async fn index(Query(query): Query<TokensQuery>) -> laravel::Result<Page> {
    let status = StatusFilter::parse(query.status.as_deref());
    let search = query.search.as_deref().map(str::trim).unwrap_or_default();
    let per_page = query.per_page.unwrap_or(25).clamp(1, 100);

    let filtered = AccessToken::query()
        .filter(status.condition())
        .filter((!search.is_empty()).then(|| matching(search)))
        .order_by(AccessToken::created_at.desc())
        .order_by(AccessToken::id.desc());

    let (all_users, mut tokens, total, active) = tokio::try_join!(
        User::query().order_by(User::name).get(),
        filtered.paginate(per_page),
        AccessToken::query().count(),
        AccessToken::query().filter(AccessToken::active()).count(),
    )?;

    // Revoking the last token on the final page leaves that page empty...
    if tokens.current_page() > tokens.last_page() {
        tokens = filtered.paginate(per_page).page(tokens.last_page()).await?;
    }
    let pagination = json!({
        "page": tokens.current_page(),
        "perPage": tokens.per_page(),
        "total": tokens.total(),
        "lastPage": tokens.last_page(),
    });

    let mut user_map: HashMap<Uuid, (&str, &str)> = HashMap::with_capacity(all_users.len());
    for user in &all_users {
        user_map.insert(user.id, (user.name.as_str(), user.email.as_str()));
    }

    let rows = tokens
        .into_items()
        .into_iter()
        .map(|token| {
            let (user_name, user_email) = user_map
                .get(&token.user_id)
                .map(|(name, email)| (String::from(*name), String::from(*email)))
                .unwrap_or_else(|| (String::from("Unknown"), String::from("—")));

            let status = token.status().as_str();

            TokenRow {
                id: token.id,
                name: token.name,
                user_id: token.user_id,
                user_name,
                user_email,
                expires_at: token.expires_at.to_string(),
                revoked_at: token.revoked_at.map(|ts| ts.to_string()),
                created_at: token.created_at.to_string(),
                status,
            }
        })
        .collect::<Vec<_>>();

    let user_options = all_users
        .into_iter()
        .map(|user| UserOption {
            id: user.id,
            name: user.name,
            email: user.email,
        })
        .collect::<Vec<_>>();

    let default_ttl = auth_gates::charter().token_ttl;

    Ok(inertia::render(
        "console/tokens/Index",
        props! {
            tokens => rows,
            pagination => pagination,
            filters => json!({ "status": status, "search": search }),
            counts => json!({ "active": active, "revoked": total.saturating_sub(active), "all": total }),
            users => user_options,
            defaultTtl => default_ttl,
        },
    ))
}

pub async fn store(Valid(input): Valid<IssueTokenInput>) -> laravel::Result<Redirect> {
    let Some(user) = User::query().filter(User::id.eq(input.user_id)).first().await? else {
        invalid!(user_id => "Selected user does not exist.");
    };

    let ttl = input.ttl_seconds.filter(|seconds| *seconds > 0);

    let issued = match tokens::issue(&user, &input.name, ttl).await {
        Ok(issued) => issued,
        Err(error) => invalid!(name => error.to_string()),
    };

    inertia::flash(
        "toast",
        format!("Issued API token `{}` for {}.", issued.record.name, user.email),
    )?;
    inertia::flash("issuedToken", issued.token)?;

    Ok(Redirect::to("/console/tokens"))
}

pub async fn destroy(Params(id): Params<Uuid>, Query(query): Query<TokensQuery>) -> laravel::Result<Redirect> {
    let revoked = tokens::revoke(id).await?;
    inertia::flash("toast", format!("Revoked API token `{}`.", revoked.name))?;

    Ok(Redirect::to("/console/tokens").with_query(query))
}
