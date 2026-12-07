//! Bindings and permissions that name something the same file does not declare.

use std::collections::HashSet;

use serde_json::Value;

use crate::registry_config::types::Config;

/// A config file points at a resource or field it never declares.
///
/// `details` is one line per offender. Import resolves those names against
/// the file alone, so this fails before any database write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndeclaredReferences {
    /// Newline-separated list of bindings and permissions that do not resolve.
    pub details: String,
}

impl std::fmt::Display for UndeclaredReferences {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the file does not declare every resource it references:\n{}",
            self.details
        )
    }
}

impl std::error::Error for UndeclaredReferences {}

/// Every permission's resource and every binding's field must appear in this
/// file. Returns every offender at once.
///
/// # Errors
///
/// [`UndeclaredReferences`] when a binding or permission names something the
/// file does not declare.
pub fn check_resource_references(cfg: &Config) -> Result<(), UndeclaredReferences> {
    let mut declared_resources: HashSet<&str> = cfg.resources.iter().map(|r| r.name.as_str()).collect();
    // Built-in signed-up accounts resource — always addressable for permissions.
    declared_resources.insert(crate::registry::auth_users::RESOURCE_NAME);
    let declared_fields: HashSet<&str> = cfg.fields.iter().map(|f| f.name.as_str()).collect();

    let orphans: Vec<String> = cfg
        .resources
        .iter()
        .flat_map(|r| {
            r.fields
                .iter()
                .filter(|b| !declared_fields.contains(b.field.as_str()))
                .map(move |b| format!("resource `{}` binds undeclared field `{}`", r.name, b.field))
        })
        .chain(
            cfg.permissions
                .iter()
                .filter(|p| !declared_resources.contains(p.resource_name.as_str()))
                .map(|p| {
                    format!(
                        "permission `{}` for role `{}` needs resource `{}`",
                        p.action.as_str(),
                        p.role,
                        p.resource_name
                    )
                }),
        )
        .chain(cfg.permissions.iter().flat_map(|p| {
            collect_ref_table_tables(&p.filters)
                .into_iter()
                .filter(|table| !declared_resources.contains(table.as_str()))
                .map(move |table| {
                    format!(
                        "permission `{} {} {}` refTable needs resource `{}`",
                        p.resource_name,
                        p.role,
                        p.action.as_str(),
                        table
                    )
                })
        }))
        .collect();

    if orphans.is_empty() {
        Ok(())
    } else {
        Err(UndeclaredReferences {
            details: orphans.join("\n"),
        })
    }
}

fn collect_ref_table_tables(filters: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for entry in filters {
        collect_ref_table_tables_in(entry, &mut out);
    }
    out
}

fn collect_ref_table_tables_in(entry: &Value, out: &mut Vec<String>) {
    let Some(obj) = entry.as_object() else {
        return;
    };
    if let Some(rt) = obj
        .get("refTable")
        .or_else(|| obj.get("ref_table"))
        .and_then(Value::as_object)
        && let Some(table) = rt.get("table").and_then(Value::as_str)
    {
        out.push(table.to_owned());
    }
    if let Some(nested) = obj.get("filters").and_then(Value::as_array) {
        for child in nested {
            collect_ref_table_tables_in(child, out);
        }
    }
}
