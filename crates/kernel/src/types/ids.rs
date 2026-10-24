//! Typed identifiers for the Registry bounded context.
//!
//! Wire DTOs and HTTP paths still speak plain strings/UUIDs; convert at the
//! port boundary with [`From`]/[`Into`].

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

/// Identity of a registry resource (aggregate root).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ResourceId(Uuid);

impl ResourceId {
    #[must_use]
    pub const fn new(id: Uuid) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl From<Uuid> for ResourceId {
    fn from(id: Uuid) -> Self {
        Self(id)
    }
}

impl From<ResourceId> for Uuid {
    fn from(id: ResourceId) -> Self {
        id.0
    }
}

impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Identity of a field definition in the shared catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FieldId(Uuid);

impl FieldId {
    #[must_use]
    pub const fn new(id: Uuid) -> Self {
        Self(id)
    }

    #[must_use]
    pub const fn as_uuid(self) -> Uuid {
        self.0
    }
}

impl From<Uuid> for FieldId {
    fn from(id: Uuid) -> Self {
        Self(id)
    }
}

impl From<FieldId> for Uuid {
    fn from(id: FieldId) -> Self {
        id.0
    }
}

impl fmt::Display for FieldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::{FieldId, ResourceId};
    use uuid::Uuid;

    #[test]
    fn resource_id_round_trips_uuid() {
        let raw = Uuid::nil();
        assert_eq!(ResourceId::new(raw).as_uuid(), raw);
        assert_eq!(Uuid::from(ResourceId::from(raw)), raw);
    }

    #[test]
    fn field_id_round_trips_uuid() {
        let raw = Uuid::nil();
        assert_eq!(FieldId::new(raw).as_uuid(), raw);
        assert_eq!(Uuid::from(FieldId::from(raw)), raw);
    }
}
