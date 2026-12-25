//! Encrypt, decrypt, mask and rewrite values of fields marked `sensitive`.
//!
//! Ciphertext is a Laravel crypt string stored under the same key in the resource `data` JSON.
//! `null` stays `null`. Default reads return [`MASK`] unless the caller asked to reveal and
//! `CHARTER_REVEAL_SECRETS` is on.

use laravel::crypt;
use laravel::db::{self, AssertSqlSafe};
use laravel::str::Uuid;
use serde_json::{Map, Value};

use crate::config::charter::Charter;
use crate::models::{Field, Resource};
use crate::support::names;
use crate::support::registry::ResourceDef;

/// Placeholder returned for a stored sensitive value when the read is not revealed.
pub const MASK: &str = "••••••••";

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
pub async fn rewrite_stored(field: &Field, was_sensitive: bool) -> laravel::Result<()> {
    if was_sensitive == field.sensitive {
        return Ok(());
    }

    let resources = field.resources().query().get().await?;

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
    let select = format!("SELECT id, data FROM {table}");
    let rows = connection.query(AssertSqlSafe(select)).select().await?;

    for row in rows {
        let id = row.try_get::<Uuid>("id")?;
        let mut data = row.try_get::<Value>("data")?;
        let Some(object) = data.as_object_mut() else {
            continue;
        };
        let Some(value) = object.get_mut(field) else {
            continue;
        };

        if value.is_null() {
            continue;
        }

        if encrypt {
            *value = Value::String(encrypt_value(value)?);
        } else {
            decrypt_in_place(value)?;
        }

        let update = format!("UPDATE {table} SET data = $1::jsonb WHERE id = $2::uuid");
        connection
            .query(AssertSqlSafe(update))
            .bind(data)
            .bind(id)
            .update()
            .await?;
    }

    Ok(())
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', ""))
}
