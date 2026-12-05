//! Typed catalog for record lifecycle events (`{resource}.{verb}`).
//!
//! Ledger `action` strings and webhook `event` fields use the same wire form
//! via [`LifecycleEvent::as_str`]; matching globs (`*.created`, `posts.*`) stay
//! string-based on the delivery side.

use std::fmt;

/// Verb half of a record lifecycle event name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordVerb {
    Created,
    Replaced,
    Updated,
    Deleted,
}

impl RecordVerb {
    /// Lowercase wire form (`created`, `replaced`, `updated`, `deleted`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Replaced => "replaced",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
        }
    }
}

impl fmt::Display for RecordVerb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// `{resource}.{verb}` event emitted after a successful data-plane mutation.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LifecycleEvent {
    pub resource: String,
    pub verb: RecordVerb,
}

impl LifecycleEvent {
    #[must_use]
    pub fn new(resource: impl Into<String>, verb: RecordVerb) -> Self {
        Self {
            resource: resource.into(),
            verb,
        }
    }

    /// Wire form used by the ledger and webhook dispatch (`posts.created`).
    #[must_use]
    pub fn as_str(&self) -> String {
        format!("{}.{}", self.resource, self.verb.as_str())
    }
}

impl fmt::Display for LifecycleEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.resource, self.verb)
    }
}

#[cfg(test)]
mod tests {
    use super::{LifecycleEvent, RecordVerb};

    #[test]
    fn verbs_round_trip_to_wire() {
        assert_eq!(RecordVerb::Created.as_str(), "created");
        assert_eq!(RecordVerb::Replaced.as_str(), "replaced");
        assert_eq!(RecordVerb::Updated.as_str(), "updated");
        assert_eq!(RecordVerb::Deleted.as_str(), "deleted");
    }

    #[test]
    fn lifecycle_event_formats_resource_dot_verb() {
        let event = LifecycleEvent::new("posts", RecordVerb::Created);
        assert_eq!(event.as_str(), "posts.created");
        assert_eq!(event.to_string(), "posts.created");
    }
}
