//! Compare a config file to the live registry.
//!
//! [`diff`] is pure: it does not touch a database. Preview and prune both
//! call it after an export so the CLI can report created / updated /
//! unchanged / would-remain without inventing a second comparison.

use crate::registry_config::types::{Config, Field, FieldBinding, Permission, Resource, Webhook};

/// What would happen to one registry row if the file were applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Present in the file, absent from the database.
    Created,
    /// Present in both, and the file's values differ.
    Updated,
    /// Present in both with the same values.
    Unchanged,
    /// Present in the database, absent from the file. `--apply` leaves it
    /// live; `--apply --prune` deletes it.
    WouldRemain,
}

impl Change {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Unchanged => "unchanged",
            Self::WouldRemain => "would-remain",
        }
    }
}

/// Counts of [`Change`] for one kind, or across every kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub would_remain: usize,
}

impl Counts {
    const fn record(&mut self, change: Change) {
        match change {
            Change::Created => self.created += 1,
            Change::Updated => self.updated += 1,
            Change::Unchanged => self.unchanged += 1,
            Change::WouldRemain => self.would_remain += 1,
        }
    }

    const fn add(&mut self, other: Self) {
        self.created += other.created;
        self.updated += other.updated;
        self.unchanged += other.unchanged;
        self.would_remain += other.would_remain;
    }
}

/// Created / updated / unchanged totals from an upsert.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OutcomeCounts {
    pub created: usize,
    pub updated: usize,
    pub unchanged: usize,
}

impl OutcomeCounts {
    #[must_use]
    pub const fn add(&self, other: Self) -> Self {
        Self {
            created: self.created + other.created,
            updated: self.updated + other.updated,
            unchanged: self.unchanged + other.unchanged,
        }
    }
}

/// What [`crate::registry_config::Store::import`] actually wrote.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub resources: OutcomeCounts,
    pub fields: OutcomeCounts,
    pub bindings: OutcomeCounts,
    pub permissions: OutcomeCounts,
    pub webhooks: OutcomeCounts,
}

impl ImportReport {
    #[must_use]
    pub const fn totals(&self) -> OutcomeCounts {
        self.resources
            .add(self.fields)
            .add(self.bindings)
            .add(self.permissions)
            .add(self.webhooks)
    }
}

/// Rows [`crate::registry_config::Store::prune`] deleted (including bindings/permissions that
/// cascade off a deleted resource). Field *definitions* are never pruned.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub resources: usize,
    pub bindings: usize,
    pub permissions: usize,
    pub webhooks: usize,
}

/// What [`crate::registry_config::Store::reconcile`] wrote.
///
/// `fields_removed` counts field definitions deleted because the file no
/// longer names them. [`PruneReport`] does not include those.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    pub import: ImportReport,
    pub prune: PruneReport,
    pub fields_removed: usize,
}

impl PruneReport {
    #[must_use]
    pub const fn total(&self) -> usize {
        self.resources + self.bindings + self.permissions + self.webhooks
    }
}

/// A resource or webhook in a [`Diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub change: Change,
    pub name: String,
}

/// A resource↔field binding in a [`Diff`], keyed by `(resource_name, field)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingEntry {
    pub change: Change,
    pub resource_name: String,
    pub field: String,
}

impl BindingEntry {
    #[must_use]
    pub fn label(&self) -> String {
        format!("{}.{}", self.resource_name, self.field)
    }
}

/// A permission in a [`Diff`], keyed by `(resource_name, role, action)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionEntry {
    pub change: Change,
    pub resource_name: String,
    pub role: String,
    pub action: String,
}

impl PermissionEntry {
    #[must_use]
    pub fn label(&self) -> String {
        format!("{} {} {}", self.resource_name, self.role, self.action)
    }
}

/// Live diff of a file against the database.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub resources: Vec<Entry>,
    pub fields: Vec<Entry>,
    pub bindings: Vec<BindingEntry>,
    pub permissions: Vec<PermissionEntry>,
    pub webhooks: Vec<Entry>,
}

impl Diff {
    #[must_use]
    pub fn resource_counts(&self) -> Counts {
        count(self.resources.iter().map(|e| e.change))
    }

    #[must_use]
    pub fn field_counts(&self) -> Counts {
        count(self.fields.iter().map(|e| e.change))
    }

    #[must_use]
    pub fn binding_counts(&self) -> Counts {
        count(self.bindings.iter().map(|e| e.change))
    }

    #[must_use]
    pub fn permission_counts(&self) -> Counts {
        count(self.permissions.iter().map(|e| e.change))
    }

    #[must_use]
    pub fn webhook_counts(&self) -> Counts {
        count(self.webhooks.iter().map(|e| e.change))
    }

    /// Sum across every registry kind.
    #[must_use]
    pub fn totals(&self) -> Counts {
        let mut totals = self.resource_counts();
        totals.add(self.field_counts());
        totals.add(self.binding_counts());
        totals.add(self.permission_counts());
        totals.add(self.webhook_counts());
        totals
    }
}

fn count(changes: impl Iterator<Item = Change>) -> Counts {
    let mut counts = Counts::default();
    for change in changes {
        counts.record(change);
    }
    counts
}

/// True when applying `file` would not create, update, or leave any live row.
#[must_use]
pub fn configs_equivalent(file: &Config, live: &Config) -> bool {
    let totals = diff(file, live).totals();
    totals.created == 0 && totals.updated == 0 && totals.would_remain == 0
}

/// Classify every row in `file` against `live`.
///
/// Rows only in `file` are created; rows in both are updated or unchanged
/// by [`PartialEq`]; rows only in `live` are would-remain. Duplicate names
/// in `file` keep the last classification.
#[must_use]
pub fn diff(file: &Config, live: &Config) -> Diff {
    Diff {
        resources: diff_named(
            &file.resources,
            &live.resources,
            |r: &Resource| r.name.as_str(),
            Resource::attrs_eq,
        ),
        fields: diff_named(
            &file.fields,
            &live.fields,
            |f: &Field| f.name.as_str(),
            PartialEq::eq,
        ),
        bindings: diff_bindings(&file.resources, &live.resources),
        permissions: diff_permissions(&file.permissions, &live.permissions),
        webhooks: diff_named(
            &file.webhooks,
            &live.webhooks,
            |w: &Webhook| w.name.as_str(),
            PartialEq::eq,
        ),
    }
}

/// Diff two lists by a string key, using `eq` to tell created/unchanged/
/// updated apart. `eq` is a parameter rather than a `T: PartialEq` bound so
/// [`Resource`] can compare only its own attributes, leaving its nested
/// bindings to [`diff_bindings`].
fn diff_named<T>(
    file: &[T],
    live: &[T],
    name: impl for<'a> Fn(&'a T) -> &'a str,
    eq: impl Fn(&T, &T) -> bool,
) -> Vec<Entry> {
    use std::collections::{HashMap, HashSet};

    let live_by_name: HashMap<&str, &T> = live.iter().map(|item| (name(item), item)).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for item in file {
        let k = name(item);
        seen.insert(k);
        let change = match live_by_name.get(&k) {
            None => Change::Created,
            Some(existing) if eq(existing, item) => Change::Unchanged,
            Some(_) => Change::Updated,
        };
        out.push(Entry {
            change,
            name: k.to_owned(),
        });
    }

    for item in live {
        let k = name(item);
        if !seen.contains(&k) {
            out.push(Entry {
                change: Change::WouldRemain,
                name: k.to_owned(),
            });
        }
    }
    out
}

/// Diff bindings flattened out of `resources[].fields`, keyed by
/// `(resource_name, field)`.
fn diff_bindings(file: &[Resource], live: &[Resource]) -> Vec<BindingEntry> {
    use std::collections::{HashMap, HashSet};

    let live_by_key: HashMap<(&str, &str), &FieldBinding> = live
        .iter()
        .flat_map(|r| {
            r.fields
                .iter()
                .map(move |b| ((r.name.as_str(), b.field.as_str()), b))
        })
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for r in file {
        for b in &r.fields {
            let k = (r.name.as_str(), b.field.as_str());
            seen.insert(k);
            let change = match live_by_key.get(&k) {
                None => Change::Created,
                Some(existing) if *existing == b => Change::Unchanged,
                Some(_) => Change::Updated,
            };
            out.push(BindingEntry {
                change,
                resource_name: r.name.clone(),
                field: b.field.clone(),
            });
        }
    }

    for r in live {
        for b in &r.fields {
            let k = (r.name.as_str(), b.field.as_str());
            if !seen.contains(&k) {
                out.push(BindingEntry {
                    change: Change::WouldRemain,
                    resource_name: r.name.clone(),
                    field: b.field.clone(),
                });
            }
        }
    }
    out
}

fn diff_permissions(file: &[Permission], live: &[Permission]) -> Vec<PermissionEntry> {
    use std::collections::{HashMap, HashSet};

    let live_by_key: HashMap<(&str, &str, &str), &Permission> = live
        .iter()
        .map(|p| {
            (
                (p.resource_name.as_str(), p.role.as_str(), p.action.as_str()),
                p,
            )
        })
        .collect();
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for item in file {
        let k = (
            item.resource_name.as_str(),
            item.role.as_str(),
            item.action.as_str(),
        );
        seen.insert(k);
        let change = match live_by_key.get(&k) {
            None => Change::Created,
            Some(existing) if *existing == item => Change::Unchanged,
            Some(_) => Change::Updated,
        };
        out.push(PermissionEntry {
            change,
            resource_name: item.resource_name.clone(),
            role: item.role.clone(),
            action: item.action.as_str().to_owned(),
        });
    }

    for item in live {
        let k = (
            item.resource_name.as_str(),
            item.role.as_str(),
            item.action.as_str(),
        );
        if !seen.contains(&k) {
            out.push(PermissionEntry {
                change: Change::WouldRemain,
                resource_name: item.resource_name.clone(),
                role: item.role.clone(),
                action: item.action.as_str().to_owned(),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry_config::from_toml;

    fn resource(name: &str, description: &str) -> String {
        format!("[[resources]]\nname = \"{name}\"\ndescription = \"{description}\"\n")
    }

    #[test]
    fn an_empty_database_creates_everything_in_the_file() {
        let file = from_toml(&resource("posts", "Blog posts")).unwrap();
        let plan = diff(&file, &Config::default());

        assert_eq!(plan.resource_counts().created, 1);
        assert_eq!(plan.totals().would_remain, 0);
        assert_eq!(plan.resources[0].change, Change::Created);
        assert_eq!(plan.resources[0].name, "posts");
    }

    #[test]
    fn equivalent_configs_have_no_creates_updates_or_orphans() {
        let cfg = from_toml(&resource("posts", "Blog posts")).unwrap();
        assert!(configs_equivalent(&cfg, &cfg));

        let live = from_toml(
            "[[resources]]\nname = \"posts\"\ndescription = \"Blog posts\"\n\n[[resources]]\nname = \"drafts\"\n",
        )
        .unwrap();
        assert!(!configs_equivalent(&cfg, &live));
    }

    #[test]
    fn matching_rows_are_unchanged() {
        let cfg = from_toml(&resource("posts", "Blog posts")).unwrap();
        let plan = diff(&cfg, &cfg);

        assert_eq!(plan.resource_counts().unchanged, 1);
        assert_eq!(plan.totals().created, 0);
        assert_eq!(plan.totals().updated, 0);
        assert_eq!(plan.totals().would_remain, 0);
    }

    #[test]
    fn a_changed_description_is_updated() {
        let file = from_toml(&resource("posts", "New copy")).unwrap();
        let live = from_toml(&resource("posts", "Old copy")).unwrap();
        let plan = diff(&file, &live);

        assert_eq!(plan.resource_counts().updated, 1);
        assert_eq!(plan.resources[0].change, Change::Updated);
    }

    #[test]
    fn a_live_row_missing_from_the_file_would_remain() {
        let file = from_toml(&resource("posts", "Blog posts")).unwrap();
        let live = from_toml(
            "[[resources]]\nname = \"posts\"\ndescription = \"Blog posts\"\n\n[[resources]]\nname = \"drafts\"\n",
        )
        .unwrap();
        let plan = diff(&file, &live);

        assert_eq!(plan.resource_counts().unchanged, 1);
        assert_eq!(plan.resource_counts().would_remain, 1);
        let orphan = plan
            .resources
            .iter()
            .find(|e| e.change == Change::WouldRemain)
            .expect("drafts is an orphan");
        assert_eq!(orphan.name, "drafts");
    }

    #[test]
    fn field_definitions_diff_by_name() {
        let file = from_toml(
            "[[fields]]\nname = \"title\"\ntype = \"string\"\n\n[[fields]]\nname = \"body\"\ntype = \"text\"\n",
        )
        .unwrap();
        let live = from_toml(
            "[[fields]]\nname = \"title\"\ntype = \"string\"\n\n[[fields]]\nname = \"slug\"\ntype = \"string\"\n",
        )
        .unwrap();
        let plan = diff(&file, &live);

        assert_eq!(plan.field_counts().unchanged, 1, "title");
        assert_eq!(plan.field_counts().created, 1, "body");
        assert_eq!(plan.field_counts().would_remain, 1, "slug");
    }

    #[test]
    fn bindings_and_permissions_diff_by_composite_key() {
        let file = from_toml(
            "[[resources]]\nname = \"posts\"\nfields = [{ field = \"title\" }, { field = \"body\" }]\n\n[[permissions]]\nresourceName = \"posts\"\nrole = \"public\"\naction = \"read\"\n",
        )
        .unwrap();
        let live = from_toml(
            "[[resources]]\nname = \"posts\"\nfields = [{ field = \"title\", required = true }, { field = \"slug\" }]\n\n[[permissions]]\nresourceName = \"posts\"\nrole = \"public\"\naction = \"read\"\n\n[[permissions]]\nresourceName = \"posts\"\nrole = \"admin\"\naction = \"delete\"\n",
        )
        .unwrap();
        let plan = diff(&file, &live);

        assert_eq!(plan.binding_counts().created, 1, "body");
        assert_eq!(plan.binding_counts().updated, 1, "title required");
        assert_eq!(plan.binding_counts().would_remain, 1, "slug");
        assert_eq!(plan.permission_counts().unchanged, 1);
        assert_eq!(plan.permission_counts().would_remain, 1, "admin delete");
        assert_eq!(
            plan.resource_counts().unchanged,
            1,
            "posts attrs unaffected by its bindings"
        );
        assert_eq!(plan.totals().created, 1);
        assert_eq!(plan.totals().updated, 1);
        assert_eq!(plan.totals().unchanged, 2); // resource + public read
        assert_eq!(plan.totals().would_remain, 2); // slug + admin delete
    }

    #[test]
    fn webhooks_diff_by_name() {
        let file = from_toml(
            "[[webhooks]]\nname = \"posts-to-slack\"\nurl = \"https://hooks.example/a\"\n\
             eventPattern = \"posts.*\"\n",
        )
        .unwrap();
        let live = from_toml(
            "[[webhooks]]\nname = \"posts-to-slack\"\nurl = \"https://hooks.example/a\"\n\
             eventPattern = \"posts.*\"\n\n[[webhooks]]\nname = \"audit\"\nurl = \
             \"https://hooks.example/b\"\neventPattern = \"*\"\n",
        )
        .unwrap();
        let plan = diff(&file, &live);

        assert_eq!(plan.webhook_counts().unchanged, 1);
        assert_eq!(plan.webhook_counts().would_remain, 1);
        assert_eq!(
            plan.webhooks
                .iter()
                .find(|e| e.change == Change::WouldRemain)
                .map(|e| e.name.as_str()),
            Some("audit")
        );
    }

    #[test]
    fn change_as_str_is_the_cli_label() {
        assert_eq!(Change::Created.as_str(), "created");
        assert_eq!(Change::Updated.as_str(), "updated");
        assert_eq!(Change::Unchanged.as_str(), "unchanged");
        assert_eq!(Change::WouldRemain.as_str(), "would-remain");
    }
}
