//! Ledger appends for a successful registry mutation. Absent activity means
//! the caller is a test or a read, and nothing is written.

use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ledger::{Activity, Entity};

pub(super) async fn wrote(
    activity: Option<&Activity>,
    action: &str,
    kind: &str,
    id: Uuid,
    label: Option<String>,
    data: Value,
) {
    let Some(activity) = activity else {
        return;
    };
    activity
        .record(
            action,
            Entity {
                kind: kind.to_owned(),
                id: id.to_string(),
                label,
            },
            data,
        )
        .await;
}

pub(super) fn after<T: Serialize>(row: &T) -> Value {
    json!({ "after": serde_json::to_value(row).unwrap_or(Value::Null) })
}

pub(super) fn before<T: Serialize>(row: &T) -> Value {
    json!({ "before": serde_json::to_value(row).unwrap_or(Value::Null) })
}
