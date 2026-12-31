use fastrand::Rng;
use laravel::db;
use laravel::db::seeder;
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::{AccessToken, User};

const TOKEN_COUNT: u64 = 14;
const HISTORY_SECONDS: u32 = 90 * 24 * 3600;

struct Seed {
    name: &'static str,
    expires_in_days: i64,
    revoked: bool,
}

/// Nine live tokens, two of them expiring within a week, plus three revoked and two expired.
const TOKENS: [Seed; 14] = [
    Seed {
        name: "Console",
        expires_in_days: 30,
        revoked: false,
    },
    Seed {
        name: "CI",
        expires_in_days: 45,
        revoked: false,
    },
    Seed {
        name: "Docs preview",
        expires_in_days: 60,
        revoked: false,
    },
    Seed {
        name: "Staging",
        expires_in_days: 21,
        revoked: false,
    },
    Seed {
        name: "MCP inspector",
        expires_in_days: 90,
        revoked: false,
    },
    Seed {
        name: "Local scripts",
        expires_in_days: 14,
        revoked: false,
    },
    Seed {
        name: "Partner sync",
        expires_in_days: 40,
        revoked: false,
    },
    Seed {
        name: "Nightly export",
        expires_in_days: 3,
        revoked: false,
    },
    Seed {
        name: "Support desk",
        expires_in_days: 6,
        revoked: false,
    },
    Seed {
        name: "Old laptop",
        expires_in_days: 20,
        revoked: true,
    },
    Seed {
        name: "Rotated key",
        expires_in_days: 25,
        revoked: true,
    },
    Seed {
        name: "Contractor",
        expires_in_days: 10,
        revoked: true,
    },
    Seed {
        name: "Expired trial",
        expires_in_days: -12,
        revoked: false,
    },
    Seed {
        name: "Retired bot",
        // Inside the default 30-day retention, or `serve` would prune it on startup...
        expires_in_days: -20,
        revoked: false,
    },
];

/// Seed the API token rows the console lists. The signed token string is never stored.
#[seeder]
pub async fn tokens() -> laravel::Result<()> {
    super::users().await?;

    if AccessToken::query().count().await? >= TOKEN_COUNT {
        return Ok(());
    }

    let admin = User::query()
        .filter(User::email.eq(super::users::ADMIN_EMAIL))
        .first_or_fail()
        .await?;
    let others = User::query()
        .filter(User::email.ne(super::users::ADMIN_EMAIL))
        .get()
        .await?;
    if others.is_empty() {
        return Err(laravel::Error::msg("users must be seeded before tokens"));
    }

    let mut rng = Rng::with_seed(14);

    for (index, seed) in TOKENS.iter().enumerate() {
        let user = if index < 3 {
            &admin
        } else {
            &others[index % others.len()]
        };
        let expires_at = laravel::now().timestamp().plus(seed.expires_in_days.days());
        let revoked_at = seed.revoked.then(|| laravel::now().timestamp().minus(2.days()));

        let token = create!(AccessToken {
            user_id: user.id,
            name: seed.name,
            expires_at: expires_at,
            revoked_at: revoked_at,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
        .await?;

        backdate(token.id, rng.u32(1..=HISTORY_SECONDS)).await?;
    }

    Ok(())
}

async fn backdate(id: Uuid, age_seconds: u32) -> laravel::Result<()> {
    db::default_connection()?
        .query(
            "UPDATE _tokens SET created_at = now() - make_interval(secs => $2), \
             updated_at = now() - make_interval(secs => $2) WHERE id = $1",
        )
        .bind(id)
        .bind(f64::from(age_seconds))
        .update()
        .await?;

    Ok(())
}
