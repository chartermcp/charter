//! Shared shape validation for config dry-run and apply.
//!
//! Dry-run must reject the same unusable permissions apply rejects, so a file
//! that looks restricted never previews as a successful import of a weaker
//! predicate.

use crate::registry_config::convert::{binding_input, field_input, permission_input};
use crate::registry_config::types::Config;
use crate::registry_config::{Error, Result};
use uuid::Uuid;

/// Run the same `validate_shape` / `validate_shape_with_fields` checks apply
/// uses, without touching the database. Call this from dry-run preview and
/// before upsert so both paths share one allow-list.
pub fn validate_config_shapes(cfg: &Config) -> Result<()> {
    for r in &cfg.resources {
        let input = kernel::types::CreateResourceInput::from(r);
        crate::registry::Resources::validate_shape(&input).map_err(|e| Error::validation("resource", &r.name, e))?;

        let sibling_names: Vec<&str> = r.fields.iter().map(|b| b.field.as_str()).collect();
        for b in &r.fields {
            let siblings: Vec<&str> = sibling_names.iter().copied().filter(|name| *name != b.field).collect();
            let input = binding_input(b);
            crate::registry::ResourceFields::validate_shape(&input, &siblings)
                .map_err(|e| Error::validation("binding", format!("{}.{}", r.name, b.field), e))?;
        }
    }
    for f in &cfg.fields {
        let input = field_input(f);
        crate::registry::Fields::validate_shape(&input).map_err(|e| Error::validation("field", &f.name, e))?;
    }
    for p in &cfg.permissions {
        let input = permission_input(p, Uuid::nil());
        let known: Vec<&str> = cfg
            .resources
            .iter()
            .find(|r| r.name == p.resource_name)
            .map(|r| r.fields.iter().map(|b| b.field.as_str()).collect())
            .unwrap_or_default();
        crate::registry::Permissions::validate_shape_with_fields(&input, &known).map_err(|e| {
            Error::validation(
                "permission",
                format!("{} {} {}", p.resource_name, p.role, p.action.as_str()),
                e,
            )
        })?;
    }
    cfg.validate_webhooks()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate_config_shapes;
    use crate::registry_config::from_toml;

    #[test]
    fn rejects_unsupported_filter_operator_the_same_way_apply_does() {
        let cfg = from_toml(
            r#"
[[resources]]
name = "messages"
fields = [{ field = "channel_id" }]

[[fields]]
name = "channel_id"
type = "uuid"

[[permissions]]
resourceName = "messages"
role = "user"
action = "read"
fields = ["channel_id"]
filters = [{ operator = "exists", field = "channel_id" }]
"#,
        )
        .expect("parse");
        let err = validate_config_shapes(&cfg).expect_err("exists must fail dry-run validation");
        let message = err.to_string();
        assert!(message.contains("exists") || message.contains("operator"), "{message}");
    }

    #[test]
    fn accepts_ref_table_membership_filter() {
        let cfg = from_toml(
            r#"
[[resources]]
name = "messages"
fields = [{ field = "channel_id" }]

[[resources]]
name = "memberships"
fields = [{ field = "channel_id" }, { field = "user_id" }]

[[fields]]
name = "channel_id"
type = "uuid"

[[fields]]
name = "user_id"
type = "uuid"

[[permissions]]
resourceName = "messages"
role = "user"
action = "read"
fields = ["channel_id"]
filters = [{ field = "channel_id", operator = "in", claim = "id", refTable = { table = "memberships", field = "channel_id", claimField = "user_id" } }]
"#,
        )
        .expect("parse");
        validate_config_shapes(&cfg).expect("refTable membership filter is valid");
    }

    #[test]
    fn accepts_or_group_with_owner_or_member() {
        let cfg = from_toml(
            r#"
[[resources]]
name = "lists"
fields = [{ field = "owner_id" }]

[[resources]]
name = "memberships"
fields = [{ field = "list_id" }, { field = "user_id" }]

[[fields]]
name = "owner_id"
type = "uuid"

[[fields]]
name = "list_id"
type = "uuid"

[[fields]]
name = "user_id"
type = "uuid"

[[permissions]]
resourceName = "lists"
role = "user"
action = "read"
fields = ["owner_id"]
filters = [{
  operator = "_or",
  filters = [
    { field = "owner_id", operator = "eq", claim = "id" },
    { field = "id", operator = "in", claim = "id", refTable = { table = "memberships", field = "list_id", claimField = "user_id" } }
  ]
}]
"#,
        )
        .expect("parse");
        validate_config_shapes(&cfg).expect("_or with refTable is valid");
    }
}
