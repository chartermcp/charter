use fastrand::Rng;
use laravel::db;
use laravel::db::seeder;
use laravel::hash::{self, PasswordHash};
use laravel::model::create;
use laravel::prelude::*;
use laravel::str::Uuid;

use crate::models::{Role, User};

const USER_COUNT: u64 = 182;
const VERIFIED_COUNT: u64 = 152;
const HISTORY_SECONDS: u32 = 90 * 24 * 3600;
const PASSWORD: &str = "password123";

pub(super) const ADMIN_EMAIL: &str = "alex@chartermcp.com";
const ADMIN_NAME: &str = "Alex Rivera";

const FIRST_NAMES: [&str; 16] = [
    "Aisha", "Amara", "Ava", "Kenji", "Liam", "Lucas", "Mateo", "Noor", "Omar", "Priya", "Sofia", "Elena", "Jonah",
    "Mina", "Theo", "Yara",
];
const LAST_NAMES: [&str; 16] = [
    "Brooks", "Haddad", "Kaur", "Ndiaye", "Petrov", "Rivera", "Bauer", "Bergman", "Chen", "Garcia", "Khan", "Larsen",
    "Murphy", "Nguyen", "Okafor", "Silva",
];
const DOMAINS: [&str; 6] = [
    "harborlabs.co",
    "northstar.app",
    "veridian.app",
    "fieldwork.co",
    "solstice.dev",
    "chartermcp.com",
];
const ROLE_CYCLE: [&str; 8] = ["user", "user", "editor", "viewer", "user", "editor", "viewer", "admin"];

/// Fill the directory to 182 users: 152 verified and 30 invited, created across the last 90 days.
#[seeder]
pub async fn users() -> laravel::Result<()> {
    super::roles().await?;

    let password = hash::make(PASSWORD).await?;

    ensure_admin(&password).await?;

    let mut rng = Rng::with_seed(182);
    let mut index = 0;

    while User::query().count().await? < USER_COUNT {
        let verified = verified_count().await? < VERIFIED_COUNT;
        let user = create_person(index, verified, &password, &mut rng).await?;
        let role = role_named(ROLE_CYCLE[index % ROLE_CYCLE.len()]).await?;
        user.roles().attach(&role).await?;
        backdate(user.id, age_seconds(&mut rng)).await?;
        index += 1;
    }

    backdate_fresh(&mut rng).await
}

async fn ensure_admin(password: &PasswordHash) -> laravel::Result<User> {
    if let Some(user) = User::query().filter(User::email.eq(ADMIN_EMAIL)).first().await? {
        attach_admin(&user).await?;
        return Ok(user);
    }

    let age = age_seconds(&mut Rng::with_seed(7));

    let user = create!(User {
        name: ADMIN_NAME,
        email: ADMIN_EMAIL,
        email_verified_at: laravel::now(),
        password,
        provider: None::<laravel::auth::social::Provider>,
        provider_id: None::<String>,
    })
    .await?;

    attach_admin(&user).await?;
    backdate(user.id, age).await?;

    Ok(user)
}

async fn attach_admin(user: &User) -> laravel::Result<()> {
    let admin = role_named("admin").await?;

    if !user.has_role("admin").await? {
        user.roles().attach(&admin).await?;
    }

    Ok(())
}

async fn create_person(index: usize, verified: bool, password: &PasswordHash, rng: &mut Rng) -> laravel::Result<User> {
    let first = FIRST_NAMES[index % FIRST_NAMES.len()];
    let last = LAST_NAMES[(index / FIRST_NAMES.len() + index) % LAST_NAMES.len()];
    let domain = DOMAINS[rng.usize(..DOMAINS.len())];
    let email = format!("{}.{}{index}@{domain}", first.to_lowercase(), last.to_lowercase());

    create!(User {
        name: format!("{first} {last}"),
        email,
        email_verified_at: verified.then(laravel::now),
        password,
        provider: None::<laravel::auth::social::Provider>,
        provider_id: None::<String>,
    })
    .await
}

async fn verified_count() -> laravel::Result<u64> {
    User::query()
        .filter(User::email_verified_at.is_not_null())
        .count()
        .await
}

async fn role_named(name: &str) -> laravel::Result<Role> {
    Role::find_live_by_name(name)
        .await?
        .ok_or_else(|| laravel::Error::msg(format!("role `{name}` was not seeded")))
}

fn age_seconds(rng: &mut Rng) -> u32 {
    rng.u32(1..=HISTORY_SECONDS)
}

async fn backdate_fresh(rng: &mut Rng) -> laravel::Result<()> {
    let cutoff = laravel::now().minus(5.seconds()).timestamp();
    let fresh = User::query().filter(User::created_at.gt(cutoff)).get().await?;

    for user in fresh {
        backdate(user.id, age_seconds(rng)).await?;
    }

    Ok(())
}

async fn backdate(id: Uuid, age_seconds: u32) -> laravel::Result<()> {
    db::default_connection()?
        .query(
            "UPDATE users SET created_at = now() - make_interval(secs => $2), \
             updated_at = now() - make_interval(secs => $2) WHERE id = $1",
        )
        .bind(id)
        .bind(f64::from(age_seconds))
        .update()
        .await?;

    Ok(())
}
