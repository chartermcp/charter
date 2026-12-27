//! The `charter.toml` document: its shape, how it is built from the database, and how it is read back.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::models::{Field, Permission, Resource, Role, Webhook, WebhookHeader};
use crate::support::authz::Action;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<ResourceEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<PermissionEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub webhooks: Vec<WebhookEntry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ResourceEntry {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub allow_anonymous_access: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<BindingEntry>,
}

fn enabled_by_default() -> bool {
    true
}

/// A field attached to a resource, with its per-resource rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BindingEntry {
    pub field: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub sortable: bool,
    #[serde(default)]
    pub searchable: bool,
    #[serde(default)]
    pub unique: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub validations: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generated_from: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<i32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FieldEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub field_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enum_values: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Value>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub sensitive: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PermissionEntry {
    pub resource_name: String,
    pub role: String,
    pub action: Action,
    #[serde(default)]
    pub fields: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checks: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookHeaderEntry {
    pub name: String,
    pub value_env: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WebhookEntry {
    pub name: String,
    pub url: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub events: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_env: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<WebhookHeaderEntry>,
}

impl From<&WebhookHeader> for WebhookHeaderEntry {
    fn from(header: &WebhookHeader) -> Self {
        Self {
            name: header.name.clone(),
            value_env: header.value_env.clone(),
        }
    }
}

impl PermissionEntry {
    pub fn key(&self) -> (&str, &str, Action) {
        (&self.resource_name, &self.role, self.action)
    }

    pub fn fields_json(&self) -> Value {
        Value::Array(self.fields.iter().cloned().map(Value::String).collect())
    }
}

impl ConfigFile {
    /// Parse TOML text into a normalized document.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        config.normalize();
        Ok(config)
    }

    pub fn to_toml(&self) -> Result<String, String> {
        toml::to_string_pretty(self).map_err(|error| error.to_string())
    }

    /// Snapshot of the live registry. Resources, fields and permissions are sorted so exports diff cleanly.
    pub async fn from_database() -> laravel::Result<Self> {
        let mut fields = Field::all_live().await?;
        fields.sort_by(|a, b| a.name.cmp(&b.name));

        let mut resources = Resource::all_live().await?;
        resources.sort_by(|a, b| a.name.cmp(&b.name));

        let mut config = Self {
            fields: fields
                .iter()
                .map(|field| FieldEntry {
                    name: field.name.clone(),
                    field_type: field.field_type.clone(),
                    display_name: field.display_name.clone(),
                    description: field.description.clone(),
                    enum_values: field.enum_values.clone(),
                    relations: field.relations.clone(),
                    sensitive: field.sensitive,
                })
                .collect(),
            ..Self::default()
        };

        for resource in &resources {
            let mut bindings = Vec::new();

            for bound in resource.fields().joined().get().await? {
                if bound.deleted_at.is_some() {
                    continue;
                }

                bindings.push(BindingEntry {
                    field: bound.name.clone(),
                    required: bound.join.required,
                    sortable: bound.join.sortable,
                    searchable: bound.join.searchable,
                    unique: bound.join.unique,
                    default_value: bound.join.default_value.clone(),
                    validations: bound.join.validations.clone(),
                    generated_from: bound.join.generated_from.clone(),
                    section: bound.join.section.clone(),
                    position: bound.join.position,
                });
            }

            bindings.sort_by(|a, b| {
                (a.position.is_none(), a.position, &a.field).cmp(&(b.position.is_none(), b.position, &b.field))
            });

            config.resources.push(ResourceEntry {
                name: resource.name.clone(),
                description: resource.description.clone(),
                enabled: resource.enabled,
                read_only: resource.read_only,
                allow_anonymous_access: resource.allow_anonymous_access,
                fields: bindings,
            });
        }

        let role_names = Role::all_live()
            .await?
            .into_iter()
            .map(|role| (role.id, role.name))
            .collect::<HashMap<_, _>>();
        let resource_names = resources
            .iter()
            .map(|resource| (resource.id, resource.name.as_str()))
            .collect::<HashMap<_, _>>();

        for permission in Permission::query().get().await? {
            let (Some(role), Some(resource)) = (
                role_names.get(&permission.role_id),
                resource_names.get(&permission.resource_id),
            ) else {
                continue;
            };

            config.permissions.push(PermissionEntry {
                resource_name: (*resource).to_string(),
                role: role.clone(),
                action: permission.action,
                fields: permission.field_names().unwrap_or_default(),
                filters: permission.filters.clone(),
                checks: permission.checks.clone(),
                description: permission.description.clone(),
            });
        }

        config.permissions.sort_by(|a, b| {
            (&a.resource_name, &a.role, a.action.as_str()).cmp(&(&b.resource_name, &b.role, b.action.as_str()))
        });

        let mut webhooks = Webhook::all_live().await?;
        webhooks.sort_by(|a, b| a.name.cmp(&b.name));
        config.webhooks = webhooks
            .into_iter()
            .map(|webhook| WebhookEntry {
                name: webhook.name.clone(),
                url: webhook.url.clone(),
                enabled: webhook.enabled,
                events: webhook.event_list(),
                secret_env: webhook.secret_env.clone(),
                headers: webhook.header_list().iter().map(WebhookHeaderEntry::from).collect(),
            })
            .collect();

        config.normalize();

        Ok(config)
    }

    /// TOML has no null, so drop nulls from free-form blobs, and let the last of any duplicate permission row win.
    fn normalize(&mut self) {
        for resource in &mut self.resources {
            for binding in &mut resource.fields {
                binding.default_value = strip_nulls(binding.default_value.take());
                binding.validations = strip_nulls(binding.validations.take());
                binding.generated_from = strip_nulls(binding.generated_from.take());
                binding.section = binding
                    .section
                    .take()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty());
            }
        }

        for field in &mut self.fields {
            field.enum_values = strip_nulls(field.enum_values.take());
            field.relations = strip_nulls(field.relations.take());
        }

        for permission in &mut self.permissions {
            permission.filters = strip_nulls(permission.filters.take());
            permission.checks = strip_nulls(permission.checks.take());
        }

        let mut deduped: Vec<PermissionEntry> = Vec::with_capacity(self.permissions.len());
        for permission in std::mem::take(&mut self.permissions) {
            match deduped.iter_mut().find(|existing| existing.key() == permission.key()) {
                Some(existing) => *existing = permission,
                None => deduped.push(permission),
            }
        }
        self.permissions = deduped;

        for webhook in &mut self.webhooks {
            webhook.secret_env = webhook
                .secret_env
                .take()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty());
        }
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn strip_nulls(value: Option<Value>) -> Option<Value> {
    match value? {
        Value::Null => None,
        Value::Array(items) => Some(Value::Array(
            items.into_iter().filter_map(|item| strip_nulls(Some(item))).collect(),
        )),
        Value::Object(map) => Some(Value::Object(
            map.into_iter()
                .filter_map(|(key, item)| strip_nulls(Some(item)).map(|item| (key, item)))
                .collect(),
        )),
        other => Some(other),
    }
}
