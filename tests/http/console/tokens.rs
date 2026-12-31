use app::models::{AccessToken, User};
use laravel::testing::prelude::*;
use laravel::time::{Dates, Timestamp, ToSpan};

use super::create_admin;

async fn token(
    user: &User,
    name: &str,
    created_at: Timestamp,
    expires_at: Timestamp,
    revoked_at: Option<Timestamp>,
) -> laravel::Result<AccessToken> {
    let (user_id, name) = (user.id, name.to_string());
    AccessToken::factory()
        .state(move |token, _| {
            token
                .user_id(user_id)
                .name(name.clone())
                .created_at(created_at)
                .expires_at(expires_at)
                .revoked_at(revoked_at)
        })
        .create()
        .await
}

async fn active(user: &User, name: &str, minutes_ago: i64) -> laravel::Result<AccessToken> {
    let now = laravel::now().timestamp();
    token(user, name, now.minus(minutes_ago.minutes()), now.plus(1.day()), None).await
}

#[laravel::test]
async fn tokens_are_paginated_newest_first(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    for minutes_ago in 0..5 {
        active(&admin, &format!("token-{minutes_ago}"), minutes_ago).await?;
    }

    app.get("/console/tokens?per_page=2&page=2")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("tokens", 2)
        .equals("tokens.0.name", "token-2")
        .equals("tokens.1.name", "token-3")
        .equals(
            "pagination",
            json!({ "page": 2, "perPage": 2, "total": 5, "lastPage": 3 }),
        );

    app.get("/console/tokens?per_page=2&page=99")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("pagination.page", 3)
        .has_count("tokens", 1)
        .equals("tokens.0.name", "token-4");

    Ok(())
}

#[laravel::test]
async fn tokens_created_together_keep_a_stable_order(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let now = laravel::now().timestamp();
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(
            token(&admin, "same", now, now.plus(1.day()), None)
                .await?
                .id
                .to_string(),
        );
    }
    ids.sort_unstable_by(|left, right| right.cmp(left));

    for (index, id) in ids.iter().enumerate() {
        app.get(format!("/console/tokens?per_page=1&page={}", index + 1))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .equals("tokens.0.id", id.as_str());
    }

    Ok(())
}

#[laravel::test]
async fn status_tabs_filter_and_count_every_token(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let now = laravel::now().timestamp();
    active(&admin, "live", 0).await?;
    token(&admin, "revoked", now.minus(1.hour()), now.plus(1.day()), Some(now)).await?;
    token(&admin, "expired", now.minus(2.hours()), now.minus(1.hour()), None).await?;

    app.get("/console/tokens")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("filters.status", "active")
        .has_count("tokens", 1)
        .equals("tokens.0.name", "live")
        .equals("counts", json!({ "active": 1, "revoked": 2, "all": 3 }));

    app.get("/console/tokens?status=revoked")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("tokens", 2)
        .equals("tokens.0.status", "revoked")
        .equals("tokens.1.status", "expired");

    app.get("/console/tokens?status=all&per_page=1")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .equals("pagination.total", 3)
        .equals("counts.all", 3);

    Ok(())
}

#[laravel::test]
async fn search_matches_token_and_owner_across_pages(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let grace = User::factory()
        .state(|user, _| user.name("Grace Hopper").email("gh@navy.test"))
        .create()
        .await?;
    active(&admin, "deploy-bot", 0).await?;
    active(&grace, "compiler", 10).await?;

    for search in ["COMPIL", "hopper", "navy.test"] {
        app.get(format!("/console/tokens?per_page=1&search={search}"))
            .acting_as(&admin)
            .await
            .assert_ok()
            .assert_inertia()
            .has_count("tokens", 1)
            .equals("tokens.0.name", "compiler")
            .equals("tokens.0.userName", "Grace Hopper")
            .equals("counts.active", 2);
    }

    app.get("/console/tokens?search=deploy_bot")
        .acting_as(&admin)
        .await
        .assert_ok()
        .assert_inertia()
        .has_count("tokens", 0);

    Ok(())
}

#[laravel::test]
async fn revoking_returns_to_the_same_view(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;
    let first = active(&admin, "first", 0).await?;
    let second = active(&admin, "second", 1).await?;

    app.delete(format!("/console/tokens/{}?status=all&search=fir&page=2", first.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/tokens?status=all&search=fir&page=2");
    assert!(!AccessToken::find_or_fail(first.id).await?.is_live());

    app.delete(format!("/console/tokens/{}", second.id))
        .acting_as(&admin)
        .await
        .assert_redirect_to("/console/tokens");

    Ok(())
}

#[laravel::test]
async fn console_falls_back_to_the_default_lifetime(app: Application) -> laravel::Result<()> {
    let (admin, _) = create_admin().await?;

    app.post("/console/tokens")
        .acting_as(&admin)
        .json(json!({ "user_id": admin.id, "name": "fallback", "ttl_seconds": 0 }))
        .await
        .assert_redirect_to("/console/tokens");

    assert!(AccessToken::query().filter(AccessToken::active()).exists().await?);

    Ok(())
}
