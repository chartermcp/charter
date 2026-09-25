//! Shared rendering helpers for `charter resources attach`/`update-field`/
//! `detach`.
//!
//! Provisioning itself happens inside `kernel::db::ResourceFields`
//! (`crates/db/src/resource_fields.rs`), which creates, reconciles, or drops
//! a binding's physical jsonb data-key index as part of the same call — this
//! module only describes, for the command's own output, what changed.

use kernel::types::Patch;
use serde_json::Value;

/// What a binding's physical jsonb index looked like before an update versus
/// after. `kernel::db::ResourceFields::update` already reconciled the index itself;
/// this only distinguishes the three outcomes worth telling the operator
/// about.
pub(super) enum IndexChange {
    /// No DDL ran. Carries the index the binding already had, if any, so
    /// `--json` keeps reporting what actually exists rather than `null`.
    Unchanged(Option<String>),
    Dropped,
    Provisioned(String),
}

impl IndexChange {
    /// Classify the transition from `before` to `after`, each a `(needs an
    /// index, is unique)` pair for the binding's old and new shape.
    pub(super) fn compute(
        resource: &str,
        field: &str,
        before: (bool, bool),
        after: (bool, bool),
    ) -> Self {
        let name = kernel::db::Manager::data_key_index_name(resource, field);
        if before == after {
            return Self::Unchanged(after.0.then_some(name));
        }
        if after.0 {
            Self::Provisioned(name)
        } else {
            Self::Dropped
        }
    }

    /// The index this binding has now, which is `None` after a drop.
    pub(super) fn name(&self) -> Option<&str> {
        match self {
            Self::Unchanged(existing) => existing.as_deref(),
            Self::Provisioned(name) => Some(name),
            Self::Dropped => None,
        }
    }

    pub(super) fn note(&self) -> String {
        match self {
            Self::Unchanged(_) => String::new(),
            Self::Dropped => " and dropped its data index".to_owned(),
            Self::Provisioned(name) => format!(" and provisioned data index `{name}`"),
        }
    }
}

/// Prose fragment naming the index `attach` provisioned, or nothing when the
/// binding didn't need one.
pub(super) fn index_note(index: Option<&str>) -> String {
    index.map_or_else(String::new, |name| {
        format!(" and provisioned data index `{name}`")
    })
}

/// Whether a binding needs a physical per-field jsonb index. Mirrors
/// `kernel::registry_config::sync`'s `needs_jsonb_key_index` rule, which provisions the same
/// index during `charter import config`.
pub(super) const fn needs_index(sortable: bool, unique: bool, field_type: &str) -> bool {
    kernel::db::needs_data_key_index(sortable, unique, field_type)
}

/// Collapse a `--x`/`--not-x` (or `--x`/`--optional`) flag pair: `no` wins if
/// both are somehow true, `yes` if only it's set, `None` if neither is.
pub(super) const fn optional_bool(yes: bool, no: bool) -> Option<bool> {
    if no {
        Some(false)
    } else if yes {
        Some(true)
    } else {
        None
    }
}

/// Collapse a `--x`/`--clear-x` JSON flag pair into a [`Patch`].
pub(super) fn patch_value(value: Option<Value>, clear: bool) -> Patch<Value> {
    if clear {
        Patch::Clear
    } else if let Some(v) = value {
        Patch::Set(v)
    } else {
        Patch::Unchanged
    }
}

/// Render `enum_values` the way it was typed in — comma-joined — when it's a
/// JSON array of plain strings, which is the only shape `--enum-values` ever
/// produces. Anything else (hand-edited via the HTTP API, say) falls back to
/// compact JSON rather than losing information.
pub(super) fn render_enum_values(value: &Value) -> String {
    value.as_array().map_or_else(
        || value.to_string(),
        |items| {
            items
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .map_or_else(|| value.to_string(), |strings| strings.join(","))
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_index_reads_differently_from_an_untouched_one() {
        assert_eq!(IndexChange::Unchanged(None).note(), "");
        assert_eq!(IndexChange::Dropped.note(), " and dropped its data index");
        assert_eq!(
            IndexChange::Provisioned("idx_posts_data_slug".to_owned()).note(),
            " and provisioned data index `idx_posts_data_slug`"
        );
    }

    #[test]
    fn an_untouched_index_is_still_reported_by_name() {
        // `Unchanged` means no DDL ran, not that the binding has no index —
        // reporting `None` there would tell a `--json` caller the index was
        // gone when it is still on the table.
        assert_eq!(IndexChange::Unchanged(None).name(), None);
        assert_eq!(
            IndexChange::Unchanged(Some("idx_posts_data_slug".to_owned())).name(),
            Some("idx_posts_data_slug")
        );
        assert_eq!(IndexChange::Dropped.name(), None);
        assert_eq!(
            IndexChange::Provisioned("idx_posts_data_slug".to_owned()).name(),
            Some("idx_posts_data_slug")
        );
    }

    #[test]
    fn compute_reports_unchanged_when_the_shape_did_not_change() {
        let change = IndexChange::compute("posts", "slug", (true, false), (true, false));
        assert!(matches!(change, IndexChange::Unchanged(Some(_))));
    }

    #[test]
    fn compute_reports_provisioned_when_an_index_is_newly_needed() {
        let change = IndexChange::compute("posts", "slug", (false, false), (true, false));
        assert!(matches!(change, IndexChange::Provisioned(_)));
    }

    #[test]
    fn compute_reports_dropped_when_an_index_is_no_longer_needed() {
        let change = IndexChange::compute("posts", "slug", (true, false), (false, false));
        assert!(matches!(change, IndexChange::Dropped));
    }

    #[test]
    fn index_note_is_empty_when_nothing_was_provisioned() {
        assert_eq!(index_note(None), "");
        assert_eq!(
            index_note(Some("idx_posts_data_slug")),
            " and provisioned data index `idx_posts_data_slug`"
        );
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_unique() {
        assert!(needs_index(false, true, "string"));
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_sortable() {
        assert!(needs_index(true, false, "string"));
    }

    #[test]
    fn needs_index_matches_config_sync_rule_for_relation() {
        assert!(needs_index(false, false, "relation"));
    }

    #[test]
    fn needs_index_is_false_for_a_plain_field() {
        assert!(!needs_index(false, false, "string"));
    }

    #[test]
    fn optional_bool_prefers_no_over_yes() {
        assert_eq!(optional_bool(true, true), Some(false));
    }

    #[test]
    fn optional_bool_yes_only() {
        assert_eq!(optional_bool(true, false), Some(true));
    }

    #[test]
    fn optional_bool_no_only() {
        assert_eq!(optional_bool(false, true), Some(false));
    }

    #[test]
    fn optional_bool_neither() {
        assert_eq!(optional_bool(false, false), None);
    }

    #[test]
    fn patch_value_clear_wins_over_a_value() {
        assert_eq!(patch_value(Some(serde_json::json!(1)), true), Patch::Clear);
    }

    #[test]
    fn patch_value_set_when_value_present() {
        assert_eq!(
            patch_value(Some(serde_json::json!(1)), false),
            Patch::Set(serde_json::json!(1))
        );
    }

    #[test]
    fn patch_value_unchanged_when_neither() {
        assert_eq!(patch_value(None, false), Patch::Unchanged);
    }

    #[test]
    fn render_enum_values_joins_plain_strings_with_commas() {
        let value = serde_json::json!(["a", "b", "c"]);
        assert_eq!(render_enum_values(&value), "a,b,c");
    }

    #[test]
    fn render_enum_values_falls_back_to_json_for_a_non_string_array() {
        let value = serde_json::json!([1, 2, 3]);
        assert_eq!(render_enum_values(&value), "[1,2,3]");
    }

    #[test]
    fn render_enum_values_falls_back_to_json_for_a_non_array() {
        let value = serde_json::json!("not an array");
        assert_eq!(render_enum_values(&value), "\"not an array\"");
    }
}
