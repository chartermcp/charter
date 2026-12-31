//! Encrypt, decrypt, mask and rewrite values of fields marked `sensitive`.
//!
//! Ciphertext is a Laravel crypt string stored under the same key in the resource `data` JSON.
//! `null` stays `null`. Default reads return [`MASK`] unless the caller asked to reveal and
//! `CHARTER_REVEAL_SECRETS` is on.

use laravel::crypt;
use laravel::db::{self, AssertSqlSafe, SqlSafeStr};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::config::charter::Charter;
use crate::models::{Field, Resource};
use crate::support::names;
use crate::support::registry::ResourceDef;

/// Placeholder returned for a stored sensitive value when the read is not revealed.
pub const MASK: &str = "••••••••";

const REWRITE_BATCH_SIZE: usize = 500;

/// Whether this request may return plaintext for sensitive fields.
#[must_use]
pub fn reveal_allowed(requested: bool) -> bool {
    requested && laravel::config().section::<Charter>().reveal_secrets
}

/// Whether a query or header value asks to reveal secrets.
#[must_use]
pub fn requested(raw: Option<&str>) -> bool {
    matches!(raw.map(str::trim), Some("true" | "1"))
}

/// Whether `value` is the mask a client might echo back from a previous read.
#[must_use]
pub fn is_mask(value: &Value) -> bool {
    value.as_str() == Some(MASK)
}

/// Encrypt sensitive keys in a write map. `null` is left unchanged.
pub fn encrypt_writes(resource: &ResourceDef, attributes: &mut Map<String, Value>) -> laravel::Result<()> {
    for field in &resource.fields {
        if !field.sensitive {
            continue;
        }

        let Some(value) = attributes.get_mut(&field.name) else {
            continue;
        };

        if value.is_null() {
            continue;
        }

        if is_mask(value) {
            return Err(laravel::Error::msg(format!(
                "`{}` cannot be written as the masked placeholder",
                field.name
            )));
        }

        *value = Value::String(encrypt_value(value)?);
    }

    Ok(())
}

/// Decrypt sensitive keys in place. Missing keys and `null` stay as they are.
pub fn decrypt_attributes(resource: &ResourceDef, attributes: &mut Map<String, Value>) -> laravel::Result<()> {
    for field in &resource.fields {
        if !field.sensitive {
            continue;
        }

        let Some(value) = attributes.get_mut(&field.name) else {
            continue;
        };

        decrypt_in_place(value)?;
    }

    Ok(())
}

/// Whether two stored sensitive values hold the same plaintext. Ciphertext differs on every
/// write, so this compares in memory; a value that cannot be decrypted counts as different.
#[must_use]
pub(crate) fn is_same_value(left: &Value, right: &Value) -> bool {
    if left == right {
        return true;
    }

    match (left.as_str(), right.as_str()) {
        (Some(left), Some(right)) => matches!(
            (decrypt_value(left), decrypt_value(right)),
            (Ok(left), Ok(right)) if left == right
        ),
        _ => false,
    }
}

/// Decrypt sensitive keys, then mask them unless `reveal` is true.
pub fn present(resource: &ResourceDef, attributes: &mut Map<String, Value>, reveal: bool) -> laravel::Result<()> {
    decrypt_attributes(resource, attributes)?;

    if reveal {
        return Ok(());
    }

    for field in &resource.fields {
        if !field.sensitive {
            continue;
        }

        let Some(value) = attributes.get_mut(&field.name) else {
            continue;
        };

        if !value.is_null() {
            *value = Value::String(MASK.to_string());
        }
    }

    Ok(())
}

/// Rewrite stored values of `field` in every bound resource table after `sensitive` flips.
/// Call it inside the transaction that saves the flag, which holds the row locks until both commit.
pub async fn rewrite_stored(field: &Field, was_sensitive: bool) -> laravel::Result<()> {
    if was_sensitive == field.sensitive {
        return Ok(());
    }

    let resources = field.resources().query().order_by(Resource::name).get().await?;

    for resource in resources {
        rewrite_resource(&resource, &field.name, field.sensitive).await?;
    }

    Ok(())
}

fn encrypt_value(value: &Value) -> laravel::Result<String> {
    crypt::encrypt(value).map_err(|error| {
        laravel::Error::msg(format!(
            "cannot encrypt a sensitive field: {error}; set APP_KEY before writing secrets"
        ))
    })
}

fn decrypt_value(payload: &str) -> laravel::Result<Value> {
    crypt::decrypt(payload).map_err(|error| laravel::Error::msg(format!("cannot decrypt a sensitive field: {error}")))
}

fn decrypt_in_place(value: &mut Value) -> laravel::Result<()> {
    if value.is_null() {
        return Ok(());
    }

    let Some(payload) = value.as_str() else {
        return Err(laravel::Error::msg("a sensitive field is stored as ciphertext"));
    };

    *value = decrypt_value(payload)?;
    Ok(())
}

async fn rewrite_resource(resource: &Resource, field: &str, encrypt: bool) -> laravel::Result<()> {
    names::validate_identifier(&resource.name).map_err(laravel::Error::msg)?;
    names::validate_identifier(field).map_err(laravel::Error::msg)?;

    let connection = db::default_connection()?;

    if !connection.schema().has_table(&resource.name).await? {
        return Ok(());
    }

    let table = quote_ident(&resource.name);
    // Soft-deleted rows are rewritten too, so restoring one never mixes plaintext and ciphertext...
    let select = format!(
        "SELECT id, data -> $1::text AS value FROM {table} \
         WHERE ($2::uuid IS NULL OR id > $2::uuid) AND data -> $1::text <> 'null'::jsonb \
         ORDER BY id LIMIT {REWRITE_BATCH_SIZE} FOR UPDATE"
    );
    let select = AssertSqlSafe(select).into_sql_str();
    let update = format!(
        "UPDATE {table} AS target \
         SET data = jsonb_set(target.data, ARRAY[$1::text], batch.value) \
         FROM jsonb_each($2::jsonb) AS batch \
         WHERE target.id = batch.key::uuid"
    );
    let update = AssertSqlSafe(update).into_sql_str();

    let mut after = None::<Uuid>;
    loop {
        let rows = connection
            .query(select.clone())
            .bind(field)
            .bind(after)
            .select()
            .await?;

        if rows.is_empty() {
            return Ok(());
        }

        let mut batch = Map::with_capacity(rows.len());
        for row in &rows {
            let id = row.try_get::<Uuid>("id")?;
            let mut value = row.try_get::<Value>("value")?;

            if encrypt {
                value = Value::String(encrypt_value(&value)?);
            } else {
                decrypt_in_place(&mut value)?;
            }

            batch.insert(id.to_string(), value);
            after = Some(id);
        }

        connection
            .query(update.clone())
            .bind(field)
            .bind(Value::Object(batch))
            .update()
            .await?;

        if rows.len() < REWRITE_BATCH_SIZE {
            return Ok(());
        }
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', ""))
}
