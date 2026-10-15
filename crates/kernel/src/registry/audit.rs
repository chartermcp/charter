//! Ledger appends for a successful registry mutation. Absent activity means
//! the caller is a test or a read, and nothing is written.

use std::fmt;

use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::ledger::{Activity, Entity};

/// Typed catalog of registry control-plane ledger actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegistryAction {
    ResourceCreated,
    ResourceUpdated,
    ResourceDeleted,
    FieldCreated,
    FieldUpdated,
    FieldDeleted,
    PermissionCreated,
    PermissionUpdated,
    PermissionDeleted,
    BindingCreated,
    BindingUpdated,
    BindingDeleted,
}

impl RegistryAction {
    /// Wire form stored on the ledger (`resource.created`, …).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ResourceCreated => "resource.created",
            Self::ResourceUpdated => "resource.updated",
            Self::ResourceDeleted => "resource.deleted",
            Self::FieldCreated => "field.created",
            Self::FieldUpdated => "field.updated",
            Self::FieldDeleted => "field.deleted",
            Self::PermissionCreated => "permission.created",
            Self::PermissionUpdated => "permission.updated",
            Self::PermissionDeleted => "permission.deleted",
            Self::BindingCreated => "binding.created",
            Self::BindingUpdated => "binding.updated",
            Self::BindingDeleted => "binding.deleted",
        }
    }

    /// Object `kind` stamped on the ledger entity (`resource`, `field`, …).
    pub const fn object_kind(self) -> &'static str {
        match self {
            Self::ResourceCreated | Self::ResourceUpdated | Self::ResourceDeleted => "resource",
            Self::FieldCreated | Self::FieldUpdated | Self::FieldDeleted => "field",
            Self::PermissionCreated | Self::PermissionUpdated | Self::PermissionDeleted => {
                "permission"
            }
            Self::BindingCreated | Self::BindingUpdated | Self::BindingDeleted => "binding",
        }
    }
}

impl fmt::Display for RegistryAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub(super) async fn wrote(
    activity: Option<&Activity>,
    action: RegistryAction,
    id: Uuid,
    label: Option<String>,
    data: Value,
) {
    let Some(activity) = activity else {
        return;
    };
    activity
        .record(
            action.as_str(),
            Entity {
                kind: action.object_kind().to_owned(),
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

#[cfg(test)]
mod tests {
    use super::RegistryAction;

    #[test]
    fn wire_forms_match_historical_ledger_actions() {
        assert_eq!(RegistryAction::ResourceCreated.as_str(), "resource.created");
        assert_eq!(RegistryAction::BindingDeleted.as_str(), "binding.deleted");
        assert_eq!(
            RegistryAction::PermissionUpdated.object_kind(),
            "permission"
        );
    }
}
