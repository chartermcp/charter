//! Naming and storage helpers for relation cardinalities beyond many-to-one.
//! Junction tables and inverse FK field names are derived so config authors
//! never choose storage details.

use uuid::Uuid;

use crate::db::{Cardinality, RELATION_JUNCTION_PREFIX, safe_table_name};

/// Default inverse FK attribute name on the child of a one-to-many.
#[must_use]
pub fn inverse_fk_field(parent_resource: &str) -> String {
    format!("{parent_resource}_id")
}

/// Stable, order-independent junction table for a many-to-many pair.
#[must_use]
pub fn junction_table_name(left_resource: &str, right_resource: &str) -> String {
    let (a, b) = ordered_pair(left_resource, right_resource);
    safe_table_name(&format!("{RELATION_JUNCTION_PREFIX}{a}__{b}"))
}

/// JSON keys stored on a junction row for the two endpoint ids.
///
/// Distinct resources use `{name}_id`. A self-relation uses `a_id` / `b_id`
/// so the two ends do not collide.
#[must_use]
pub fn junction_fk_keys(left_resource: &str, right_resource: &str) -> (String, String) {
    if left_resource == right_resource {
        return ("a_id".to_owned(), "b_id".to_owned());
    }
    let (a, b) = ordered_pair(left_resource, right_resource);
    (format!("{a}_id"), format!("{b}_id"))
}

/// Junction JSON key for the source (writing / reading) endpoint.
///
/// For a self-relation the edge is undirected: use [`self_edge_ordered_ids`]
/// when writing and look up either `a_id` or `b_id` when reading. These helpers
/// still return `a_id` / `b_id` for callers that need the key names.
#[must_use]
pub fn junction_source_key(source_resource: &str, target_resource: &str) -> String {
    let (a, b) = junction_fk_keys(source_resource, target_resource);
    if source_resource == target_resource {
        return a;
    }
    if source_resource <= target_resource {
        a
    } else {
        b
    }
}

/// Junction JSON key for the related endpoint opposite [`junction_source_key`].
#[must_use]
pub fn junction_target_key(source_resource: &str, target_resource: &str) -> String {
    let (a, b) = junction_fk_keys(source_resource, target_resource);
    if source_resource == target_resource {
        return b;
    }
    if source_resource <= target_resource {
        b
    } else {
        a
    }
}

/// Canonical `(a_id, b_id)` values for an undirected self many-to-many edge.
#[must_use]
pub fn self_edge_ordered_ids(left: Uuid, right: Uuid) -> (Uuid, Uuid) {
    if left <= right {
        (left, right)
    } else {
        (right, left)
    }
}

fn ordered_pair<'a>(left: &'a str, right: &'a str) -> (&'a str, &'a str) {
    if left <= right {
        (left, right)
    } else {
        (right, left)
    }
}

/// Whether a relation binding should get a btree on `data->>'field'`.
#[must_use]
pub const fn relation_needs_data_key_index(cardinality: &Cardinality) -> bool {
    cardinality.stores_local_fk()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junction_name_is_order_independent() {
        assert_eq!(
            junction_table_name("posts", "tags"),
            junction_table_name("tags", "posts")
        );
        assert!(junction_table_name("posts", "tags").starts_with("rel_"));
    }

    #[test]
    fn junction_keys_follow_sorted_resources() {
        let (a, b) = junction_fk_keys("tags", "posts");
        assert_eq!(a, "posts_id");
        assert_eq!(b, "tags_id");
    }

    #[test]
    fn self_relation_uses_distinct_keys() {
        let (a, b) = junction_fk_keys("users", "users");
        assert_eq!(a, "a_id");
        assert_eq!(b, "b_id");
        assert_eq!(junction_source_key("users", "users"), "a_id");
        assert_eq!(junction_target_key("users", "users"), "b_id");
    }

    #[test]
    fn self_edge_ids_are_order_independent() {
        let left = Uuid::from_u128(1);
        let right = Uuid::from_u128(2);
        assert_eq!(
            self_edge_ordered_ids(left, right),
            self_edge_ordered_ids(right, left)
        );
        assert_eq!(self_edge_ordered_ids(left, right), (left, right));
    }

    #[test]
    fn inverse_fk_uses_parent_resource_name() {
        assert_eq!(inverse_fk_field("users"), "users_id");
    }
}
