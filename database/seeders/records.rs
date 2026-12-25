use std::collections::HashMap;

use fastrand::Rng;
use laravel::db::seeder;
use laravel::db::{self, AssertSqlSafe};
use laravel::str::{Uuid, uuid7};
use serde_json::{Map, Value, json};

use super::samples::{self, Setting};
use crate::models::User;
use crate::support::registry::{self, Registry, ResourceDef};
use crate::support::sensitive;

const TEST_USER_EMAIL: &str = "test@example.com";
const SHOWCASE_SKU: &str = "ELC-1080";
const PHANTOM_USERS: usize = 4;
const HISTORY_SECONDS: u32 = 90 * 24 * 3600;

/// Live record counts that fill the console charts across a 90-day window.
const RECORD_COUNTS: [(&str, usize); 5] = [
    ("articles", 624),
    ("products", 501),
    ("customers", 705),
    ("orders", 972),
    ("tickets", 840),
];

/// Fill each seeded resource with random records that satisfy its field validations.
///
/// About two in five records belong to the test user. The rest belong to other seeded users,
/// or to a few user ids that do not exist when the records seeder runs on its own.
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
    let people = User::query()
        .get()
        .await?
        .into_iter()
        .map(|user| user.id)
        .filter(|id| Some(*id) != test_user)
        .collect::<Vec<_>>();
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

        let count = record_count(name)?;
        let mut ids = Vec::with_capacity(count);

        for index in 0..count {
            let owner = owner(test_user, &people, &phantoms, &mut rng);
            let setting = Setting {
                resource: name,
                owner,
                related: &related,
                index,
            };
            let mut attributes = samples::record(&resource, &setting, &mut rng).await?;

            if name == "products" && index == 0 {
                showcase_product(&resource, &mut attributes);
            }

            sensitive::encrypt_writes(&resource, &mut attributes)?;

            ids.push(insert(name, attributes.into(), age_seconds(&mut rng)).await?);
        }

        related.insert(name.to_string(), ids);
    }

    Ok(())
}

fn record_count(name: &str) -> laravel::Result<usize> {
    RECORD_COUNTS
        .iter()
        .find(|(resource, _)| *resource == name)
        .map(|(_, count)| *count)
        .ok_or_else(|| laravel::Error::msg(format!("no record count for `{name}`")))
}

fn owner(test_user: Option<Uuid>, people: &[Uuid], phantoms: &[Uuid], rng: &mut Rng) -> Uuid {
    if let Some(user) = test_user
        && rng.u8(..10) < 4
    {
        return user;
    }

    if !people.is_empty() {
        return people[rng.usize(..people.len())];
    }

    phantoms[rng.usize(..phantoms.len())]
}

/// The product the docs screenshots open. Numeric metadata stays JSON numbers.
fn showcase_product(resource: &ResourceDef, attributes: &mut Map<String, Value>) {
    attributes.insert("name".into(), json!("Mechanical Keyboard Compact"));
    attributes.insert("sku".into(), json!(SHOWCASE_SKU));
    attributes.insert(
        "summary".into(),
        json!(
            "Mechanical Keyboard Compact engineered for daily reliability with precision materials and fast shipping."
        ),
    );
    attributes.insert("active".into(), json!(true));
    attributes.insert(
        "metadata".into(),
        json!({ "color": "sand", "weight_kg": 0.9, "warranty_months": 24 }),
    );

    if let Some(field) = resource.field("category") {
        let allowed = field
            .validations
            .get("one_of")
            .and_then(Value::as_array)
            .map(|values| values.iter().filter_map(Value::as_str).collect::<Vec<_>>())
            .unwrap_or_else(|| field.enum_values.iter().map(String::as_str).collect());
        let category = allowed
            .iter()
            .copied()
            .find(|value| *value == "electronics")
            .or_else(|| allowed.first().copied())
            .unwrap_or("electronics");
        attributes.insert("category".into(), json!(category));
    }
}

fn age_seconds(rng: &mut Rng) -> u32 {
    rng.u32(1..=HISTORY_SECONDS)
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
