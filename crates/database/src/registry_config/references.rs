//! Bindings and permissions that name something the same file does not declare.

use std::collections::HashSet;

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
    let declared_resources: HashSet<&str> = cfg.resources.iter().map(|r| r.name.as_str()).collect();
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
        .collect();

    if orphans.is_empty() {
        Ok(())
    } else {
        Err(UndeclaredReferences {
            details: orphans.join("\n"),
        })
    }
}
