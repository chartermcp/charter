use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::db::{Database, DatabaseError, DatabaseExt, Result};

/// A session row. Serializes as Better-Auth's camelCase wire format but
/// deserializes from the port's `snake_case` `to_jsonb(row)` projection via
/// `#[serde(alias = ...)]` on each renamed field.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionRow {
    pub id: Uuid,
    #[serde(rename = "expiresAt", alias = "expires_at")]
    pub expires_at: DateTime<Utc>,
    /// Opaque session credential. Stored for lookup; skipped on serialize so a
    /// response body that includes a session row cannot leak the cookie value.
    #[serde(skip_serializing)]
    pub token: String,
    #[serde(rename = "createdAt", alias = "created_at")]
    pub created_at: DateTime<Utc>,
    #[serde(rename = "updatedAt", alias = "updated_at")]
    pub updated_at: DateTime<Utc>,
    #[serde(rename = "ipAddress", alias = "ip_address")]
    pub ip_address: Option<String>,
    #[serde(rename = "userAgent", alias = "user_agent")]
    pub user_agent: Option<String>,
    #[serde(rename = "userId", alias = "user_id")]
    pub user_id: Uuid,
    #[serde(rename = "impersonatedBy", alias = "impersonated_by")]
    pub impersonated_by: Option<String>,
}

/// Insert input for [`Sessions::create`].
#[derive(Debug, Clone)]
pub struct CreateSession {
    pub user_id: Uuid,
    pub token: String,
    pub expires_at: DateTime<Utc>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
}

/// Query builder over the `sessions` table.
#[derive(Clone)]
pub struct Sessions {
    db: Arc<dyn Database>,
}

impl Sessions {
    pub const fn new(db: Arc<dyn Database>) -> Self {
        Self { db }
    }

    pub async fn get(&self, id: Uuid) -> Result<Option<SessionRow>> {
        let rows = self
            .db
            .query_as::<SessionRow>(
                "SELECT to_jsonb(s) FROM metadata_sessions s WHERE s.id = $1::uuid",
                &[json!(id)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn find_by_token(&self, token: &str) -> Result<Option<SessionRow>> {
        let rows = self
            .db
            .query_as::<SessionRow>(
                "SELECT to_jsonb(s) FROM metadata_sessions s WHERE s.token = $1",
                &[json!(token)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn list_for_user(&self, user_id: Uuid) -> Result<Vec<SessionRow>> {
        let rows = self
            .db
            .query_as::<SessionRow>(
                "SELECT to_jsonb(s) FROM metadata_sessions s \
                 WHERE s.user_id = $1::uuid ORDER BY s.created_at DESC",
                &[json!(user_id)],
            )
            .await?;
        Ok(rows)
    }

    pub async fn create(&self, input: CreateSession) -> Result<SessionRow> {
        let id = Uuid::new_v4();
        let rows = self
            .db
            .query_as::<SessionRow>(
                "WITH inserted AS (
                     INSERT INTO metadata_sessions (id, token, expires_at, user_id, ip_address, user_agent)
                     VALUES ($1::uuid, $2, $3::timestamptz, $4::uuid, $5, $6)
                     RETURNING *
                 )
                 SELECT to_jsonb(inserted) FROM inserted",
                &[
                    json!(id),
                    json!(input.token),
                    json!(input.expires_at),
                    json!(input.user_id),
                    json!(input.ip_address),
                    json!(input.user_agent),
                ],
            )
            .await?;
        rows.into_iter()
            .next()
            .ok_or_else(|| DatabaseError::Internal("INSERT ... RETURNING produced no row".to_owned()).into())
    }

    pub async fn extend(&self, id: Uuid, expires_at: DateTime<Utc>) -> Result<Option<SessionRow>> {
        let rows = self
            .db
            .query_as::<SessionRow>(
                "WITH updated AS (
                     UPDATE metadata_sessions SET expires_at = $2::timestamptz, updated_at = now()
                     WHERE id = $1::uuid
                     RETURNING *
                 )
                 SELECT to_jsonb(updated) FROM updated",
                &[json!(id), json!(expires_at)],
            )
            .await?;
        Ok(rows.into_iter().next())
    }

    pub async fn delete(&self, id: Uuid) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_sessions WHERE id = $1::uuid RETURNING to_jsonb(id)",
                &[json!(id)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    pub async fn delete_by_token(&self, token: &str) -> Result<bool> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_sessions WHERE token = $1 RETURNING to_jsonb(id)",
                &[json!(token)],
            )
            .await?;
        Ok(!deleted.is_empty())
    }

    /// Remove every session whose `expires_at` is in the past. Safe to run on a timer.
    pub async fn purge_expired(&self) -> Result<u64> {
        let deleted = self
            .db
            .execute(
                "DELETE FROM metadata_sessions WHERE expires_at < now() RETURNING to_jsonb(id)",
                &[],
            )
            .await?;
        Ok(u64::try_from(deleted.len()).unwrap_or(u64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::SessionRow;

    fn fixture() -> SessionRow {
        SessionRow {
            id: "9f7f6f1e-9c7b-4a3a-9e3a-1f8f6f1e9c7b".parse().unwrap(),
            expires_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            token: "tok_123".to_owned(),
            created_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            updated_at: "2026-01-01T00:00:00Z".parse().unwrap(),
            ip_address: Some("127.0.0.1".to_owned()),
            user_agent: Some("test-agent".to_owned()),
            user_id: "1a2b3c4d-5e6f-4a3a-9e3a-1f8f6f1e9c7b".parse().unwrap(),
            impersonated_by: None,
        }
    }

    #[test]
    fn serializes_camel_case_for_the_better_auth_wire_format() {
        let value = serde_json::to_value(fixture()).unwrap();
        let obj = value.as_object().unwrap();
        assert!(obj.contains_key("expiresAt"));
        assert!(obj.contains_key("createdAt"));
        assert!(obj.contains_key("updatedAt"));
        assert!(obj.contains_key("ipAddress"));
        assert!(obj.contains_key("userAgent"));
        assert!(obj.contains_key("userId"));
        assert!(obj.contains_key("impersonatedBy"));
        assert!(!obj.contains_key("expires_at"));
        assert!(!obj.contains_key("user_id"));
    }

    /// A session token is a credential; it must never ride out in a serialized row.
    #[test]
    fn the_session_token_is_never_serialized() {
        let value = serde_json::to_value(fixture()).unwrap();
        assert!(
            value.get("token").is_none(),
            "the token must not appear in a serialized session, got: {value}"
        );
        let raw = value.to_string();
        assert!(
            !raw.contains("tok_123"),
            "the token value must not leak anywhere in the serialized session, got: {raw}"
        );
    }

    #[test]
    fn deserializes_from_the_ports_snake_case_projection() {
        let projected = json!({
            "id": "9f7f6f1e-9c7b-4a3a-9e3a-1f8f6f1e9c7b",
            "expires_at": "2026-01-01T00:00:00Z",
            "token": "tok_123",
            "created_at": "2026-01-01T00:00:00Z",
            "updated_at": "2026-01-01T00:00:00Z",
            "ip_address": "127.0.0.1",
            "user_agent": "test-agent",
            "user_id": "1a2b3c4d-5e6f-4a3a-9e3a-1f8f6f1e9c7b",
            "impersonated_by": null,
        });
        let row: SessionRow = serde_json::from_value(projected).unwrap();
        assert_eq!(row.token, "tok_123");
        assert_eq!(row.ip_address.as_deref(), Some("127.0.0.1"));
        assert_eq!(row.impersonated_by, None);
    }
}
