//! `?include=` path parser for JSON:API sideloading.
//!
//! Each path is a dot-separated chain of relation field names rooted at the
//! request's resource. The parser validates only the **top-level** name
//! against the caller's allowed relation fields and rejects anything deeper
//! than [`MAX_DEPTH`]; deeper names are resolved by the BFS in
//! `crate::services::resource`'s sideloader, since the relation target's own
//! field set isn't known until then.

use std::collections::{BTreeMap, HashMap};

use kernel::db::ResourceField;
use kernel::validation::ParamError;
use kernel::validation::codes;

/// Tree of include paths. An empty child map marks a leaf. Newtype wrapper
/// because Rust forbids recursive type aliases.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct IncludeTree(pub(crate) BTreeMap<String, Self>);

impl IncludeTree {
    pub(crate) const fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> std::collections::btree_map::Iter<'_, String, Self> {
        self.0.iter()
    }

    /// Look up a direct child by segment name; `None` when absent, never a
    /// panic. Real callers (`sideload.rs`) use [`Self::iter`] instead — this
    /// exists for tests that check a specific path landed where expected.
    #[cfg(test)]
    pub(crate) fn get(&self, key: &str) -> Option<&Self> {
        self.0.get(key)
    }

    fn entry(&mut self, key: String) -> &mut Self {
        self.0.entry(key).or_default()
    }
}

/// Hardcoded for v1; raise when there's a real driver. JSON:API itself
/// doesn't mandate a limit, but unbounded recursion is a `DoS` shape we
/// don't want to enable by default.
pub(crate) const MAX_DEPTH: usize = 3;

pub(crate) fn parse_include(
    value: &str,
    allowed: &HashMap<&str, &ResourceField>,
    resource: &str,
) -> Result<IncludeTree, Vec<ParamError>> {
    let mut errors = Vec::new();
    let mut tree = IncludeTree::new();

    for raw_path in value.split(',') {
        let path = raw_path.trim();
        if path.is_empty() {
            continue;
        }

        let segments: Vec<&str> = path.split('.').collect();
        if segments.iter().any(|s| s.is_empty()) {
            errors.push(err(format!(
                "include path {path:?} contains an empty segment"
            )));
            continue;
        }
        if segments.len() > MAX_DEPTH {
            errors.push(err(format!(
                "include path {path:?} exceeds the maximum depth of {MAX_DEPTH}"
            )));
            continue;
        }

        // Top-level segment must be a relation field the caller can read,
        // addressed by field name or `relations.name` alias. The tree stores
        // the field name so sideload can look it up.
        let top = segments[0];
        let Some(field) = resolve_relation(allowed, top) else {
            errors.push(err(format!(
                "include {top:?} is not a readable relation of {resource:?}"
            )));
            continue;
        };

        let mut cursor = &mut tree;
        for (i, seg) in segments.iter().enumerate() {
            let key = if i == 0 { field.name.as_str() } else { seg };
            cursor = cursor.entry(key.to_owned());
        }
    }

    if errors.is_empty() {
        Ok(tree)
    } else {
        Err(errors)
    }
}

fn err(detail: String) -> ParamError {
    ParamError {
        parameter: "include".to_owned(),
        code: codes::INVALID_INCLUDE,
        detail,
    }
}

fn resolve_relation<'a>(
    allowed: &HashMap<&str, &'a ResourceField>,
    name: &str,
) -> Option<&'a ResourceField> {
    if let Some(field) = allowed.get(name).copied() {
        return (field.field_type == "relation").then_some(field);
    }
    allowed.values().copied().find(|field| {
        field.field_type == "relation"
            && field.relation().and_then(|rel| rel.name).as_deref() == Some(name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use serde_json::json;
    use uuid::Uuid;

    fn relation_field(name: &str) -> ResourceField {
        ResourceField {
            id: Uuid::nil(),
            resource_id: Uuid::nil(),
            field_id: Uuid::nil(),
            name: name.to_owned(),
            field_type: "relation".to_owned(),
            required: false,
            sortable: false,
            searchable: false,
            is_unique: false,
            display_name: None,
            description: None,
            content_type: None,
            default_value: None,
            enum_values: None,
            validations: None,
            generated_from: None,
            relations: Some(json!({
                "resource": "users", "field": "id", "type": "many-to-one"
            })),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn scalar_field(name: &str) -> ResourceField {
        let mut f = relation_field(name);
        f.field_type = "string".to_owned();
        f.relations = None;
        f
    }

    #[test]
    fn parses_single_top_level() {
        let listed_by = relation_field("listed_by");
        let allowed = HashMap::from([("listed_by", &listed_by)]);
        let tree = parse_include("listed_by", &allowed, "properties").expect("parses");
        assert!(tree.0.contains_key("listed_by"));
        assert!(
            tree.get("listed_by").expect("listed_by present").is_empty(),
            "leaf"
        );
    }

    #[test]
    fn parses_nested_path() {
        let property_id = relation_field("property_id");
        let allowed = HashMap::from([("property_id", &property_id)]);
        let tree = parse_include("property_id.listed_by", &allowed, "favorites").expect("parses");
        assert!(
            tree.get("property_id")
                .expect("property_id present")
                .0
                .contains_key("listed_by")
        );
    }

    #[test]
    fn merges_duplicate_paths() {
        let listed_by = relation_field("listed_by");
        let allowed = HashMap::from([("listed_by", &listed_by)]);
        let a = parse_include("listed_by", &allowed, "p").unwrap();
        let b = parse_include("listed_by,listed_by", &allowed, "p").unwrap();
        assert_eq!(a, b, "duplicates collapse");
    }

    #[test]
    fn unknown_top_level_errors() {
        let allowed: HashMap<&str, &ResourceField> = HashMap::new();
        let errs = parse_include("ghost", &allowed, "properties").expect_err("rejects");
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].code, codes::INVALID_INCLUDE);
    }

    #[test]
    fn non_relation_top_level_errors() {
        let title = scalar_field("title");
        let allowed = HashMap::from([("title", &title)]);
        let errs = parse_include("title", &allowed, "properties").expect_err("rejects");
        assert_eq!(errs[0].code, codes::INVALID_INCLUDE);
    }

    #[test]
    fn depth_cap_errors() {
        let listed_by = relation_field("listed_by");
        let allowed = HashMap::from([("listed_by", &listed_by)]);
        let errs = parse_include("a.b.c.d", &allowed, "properties").expect_err("rejects");
        assert!(errs.iter().any(|e| e.detail.contains("maximum depth")));
    }

    #[test]
    fn empty_segment_errors() {
        let listed_by = relation_field("listed_by");
        let allowed = HashMap::from([("listed_by", &listed_by)]);
        let errs = parse_include("listed_by.", &allowed, "properties").expect_err("rejects");
        assert!(errs.iter().any(|e| e.detail.contains("empty segment")));
    }

    #[test]
    fn include_alias_stores_the_field_name() {
        let mut author_id = relation_field("author_id");
        author_id.relations = Some(json!({
            "resource": "users", "field": "id", "type": "many-to-one", "name": "author"
        }));
        let allowed = HashMap::from([("author_id", &author_id)]);
        let tree = parse_include("author", &allowed, "posts").expect("parses alias");
        assert!(tree.0.contains_key("author_id"));
        assert!(!tree.0.contains_key("author"));
    }
}
