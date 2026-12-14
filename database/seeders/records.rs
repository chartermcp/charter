use std::collections::HashMap;

use fastrand::Rng;
use laravel::db::seeder;
use laravel::db::{self, AssertSqlSafe};
use laravel::str::{Uuid, uuid7};
use serde_json::Value;

use super::samples::{self, Setting};
use crate::models::User;
use crate::support::registry::{self, Registry};

const TEST_USER_EMAIL: &str = "test@example.com";
const RECORDS_PER_RESOURCE: std::ops::RangeInclusive<usize> = 20..=30;
const PHANTOM_USERS: usize = 4;

/// Fill each seeded resource with random records that satisfy its field validations.
///
/// About two in five records belong to the test user. The rest belong to a few user ids that do
/// not exist, so ownership filters have both kinds to tell apart.
#[seeder]
pub async fn records() -> laravel::Result<()> {
    super::resources().await?;
    registry::invalidate().await?;

    let snapshot = laravel::resolve::<Registry>().await?.snapshot().await?;
    let test_user = User::query()
        .filter(User::email.eq(TEST_USER_EMAIL))
        .first()
        .await?
        .map(|user| user.id);
    let phantoms = (0..PHANTOM_USERS).map(|_| uuid7()).collect::<Vec<_>>();

    let mut rng = Rng::new();
    let mut related: HashMap<String, Vec<Uuid>> = HashMap::new();

    for name in super::resources::names() {
        let resource = snapshot
            .resource(name)
            .ok_or_else(|| laravel::Error::msg(format!("resource `{name}` was not seeded")))?;

        if db::table(name).count().await? > 0 {
            related.insert(name.to_string(), db::table(name).pluck("id").await?);
            continue;
        }

        let mut ids = Vec::new();

        for index in 0..rng.usize(RECORDS_PER_RESOURCE) {
            let owner = match test_user {
                Some(user) if rng.u8(..10) < 4 => user,
                _ => phantoms[rng.usize(..phantoms.len())],
            };
            let setting = Setting {
                owner,
                related: &related,
                index,
            };
            let attributes = samples::record(&resource, &setting, &mut rng).await?;

            ids.push(insert(name, attributes.into(), rng.u32(..90 * 24 * 3600)).await?);
        }

        related.insert(name.to_string(), ids);
    }

    Ok(())
}

/// Insert one row, created `age_seconds` ago.
async fn insert(table: &str, data: Value, age_seconds: u32) -> laravel::Result<Uuid> {
    let id = uuid7();
    let sql = format!(
        "INSERT INTO \"{}\" (id, data, created_at, updated_at) \
         VALUES ($1, $2, now() - make_interval(secs => $3), now() - make_interval(secs => $3))",
        table.replace('"', "")
    );

    db::default_connection()?
        .query(AssertSqlSafe(sql))
        .bind(id)
        .bind(data)
        .bind(f64::from(age_seconds))
        .insert()
        .await?;

    Ok(id)
}
