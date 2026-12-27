//! Diff a config file against the live registry and apply the difference.

use std::collections::HashSet;

use laravel::db;
use laravel::model::{create, joined, update};

use super::document::{BindingEntry, ConfigFile, FieldEntry, PermissionEntry, ResourceEntry, WebhookEntry};
use crate::actions::fields;
use crate::actions::webhooks::{self, NewWebhook, WebhookChanges};
use crate::events::{
    FieldCreated, FieldDeleted, FieldUpdated, ResourceCreated, ResourceDeleted, ResourceDisabled, ResourceEnabled,
};
use crate::models::{Field, Permission, Resource, ResourceField, Role, Webhook, WebhookHeader};
use crate::support::authz::Action;
use crate::support::ledger::{self, Link};
use crate::support::sensitive;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Create,
    Update,
    Delete,
}

impl Op {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Field(String),
    Role(String),
    Resource(String),
    Binding {
        resource: String,
        field: String,
    },
    Permission {
        resource: String,
        role: String,
        action: Action,
    },
    Webhook(String),
}

impl Subject {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Field(_) => "field",
            Self::Role(_) => "role",
            Self::Resource(_) => "resource",
            Self::Binding { .. } => "binding",
            Self::Permission { .. } => "permission",
            Self::Webhook(_) => "webhook",
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Field(name) | Self::Role(name) | Self::Resource(name) => name.clone(),
            Self::Binding { resource, field } => format!("{resource}.{field}"),
            Self::Permission { resource, role, action } => format!("{resource} / {role} / {action}"),
            Self::Webhook(name) => name.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Change {
    pub subject: Subject,
    pub op: Op,
}

/// Ordered changes: creates and updates parents-first, then (when pruning) deletes children-first.
#[derive(Debug, Default)]
pub struct Plan {
    pub changes: Vec<Change>,
    pub unchanged: usize,
}

impl Plan {
    fn push(&mut self, subject: Subject, op: Op) {
        self.changes.push(Change { subject, op });
    }

    fn compare<T: PartialEq>(&mut self, subject: Subject, desired: &T, current: Option<&T>) {
        match current {
            None => self.push(subject, Op::Create),
            Some(current) if current != desired => self.push(subject, Op::Update),
            Some(_) => self.unchanged += 1,
        }
    }
}

/// Compare the desired file with what the database holds now. Without `prune`, rows missing from the file are left alone.
pub async fn plan(desired: &ConfigFile, current: &ConfigFile, prune: bool) -> laravel::Result<Plan> {
    let mut plan = Plan::default();

    for field in &desired.fields {
        let existing = current.fields.iter().find(|existing| existing.name == field.name);
        plan.compare(Subject::Field(field.name.clone()), field, existing);
    }

    let live_roles = Role::all_live()
        .await?
        .into_iter()
        .map(|role| role.name)
        .collect::<HashSet<_>>();
    let mut new_roles = HashSet::new();
    for permission in &desired.permissions {
        if !live_roles.contains(&permission.role) && new_roles.insert(permission.role.as_str()) {
            plan.push(Subject::Role(permission.role.clone()), Op::Create);
        }
    }

    for resource in &desired.resources {
        let existing = current.resources.iter().find(|existing| existing.name == resource.name);
        let desired_properties = properties(resource);
        let current_properties = existing.map(properties);
        plan.compare(
            Subject::Resource(resource.name.clone()),
            &desired_properties,
            current_properties.as_ref(),
        );
    }

    for resource in &desired.resources {
        let existing = current.resources.iter().find(|existing| existing.name == resource.name);

        for binding in &resource.fields {
            let current_binding = existing.and_then(|existing| {
                existing
                    .fields
                    .iter()
                    .find(|candidate| candidate.field == binding.field)
            });
            plan.compare(
                binding_subject(&resource.name, &binding.field),
                binding,
                current_binding,
            );
        }
    }

    for permission in &desired.permissions {
        let existing = current
            .permissions
            .iter()
            .find(|existing| existing.key() == permission.key());
        plan.compare(permission_subject(permission), permission, existing);
    }

    for webhook in &desired.webhooks {
        let existing = current.webhooks.iter().find(|existing| existing.name == webhook.name);
        plan.compare(Subject::Webhook(webhook.name.clone()), webhook, existing);
    }

    if prune {
        plan_prune(&mut plan, desired, current);
    }

    Ok(plan)
}

fn plan_prune(plan: &mut Plan, desired: &ConfigFile, current: &ConfigFile) {
    for permission in &current.permissions {
        if !desired
            .permissions
            .iter()
            .any(|candidate| candidate.key() == permission.key())
        {
            plan.push(permission_subject(permission), Op::Delete);
        }
    }

    for resource in &current.resources {
        let Some(wanted) = desired
            .resources
            .iter()
            .find(|candidate| candidate.name == resource.name)
        else {
            continue;
        };

        for binding in &resource.fields {
            if !wanted.fields.iter().any(|candidate| candidate.field == binding.field) {
                plan.push(binding_subject(&resource.name, &binding.field), Op::Delete);
            }
        }
    }

    for resource in &current.resources {
        if !desired
            .resources
            .iter()
            .any(|candidate| candidate.name == resource.name)
        {
            plan.push(Subject::Resource(resource.name.clone()), Op::Delete);
        }
    }

    for field in &current.fields {
        if !desired.fields.iter().any(|candidate| candidate.name == field.name) {
            plan.push(Subject::Field(field.name.clone()), Op::Delete);
        }
    }

    for webhook in &current.webhooks {
        if !desired.webhooks.iter().any(|candidate| candidate.name == webhook.name) {
            plan.push(Subject::Webhook(webhook.name.clone()), Op::Delete);
        }
    }
}

fn properties(resource: &ResourceEntry) -> ResourceEntry {
    ResourceEntry {
        fields: Vec::new(),
        ..resource.clone()
    }
}

fn binding_subject(resource: &str, field: &str) -> Subject {
    Subject::Binding {
        resource: resource.to_string(),
        field: field.to_string(),
    }
}

fn permission_subject(permission: &PermissionEntry) -> Subject {
    Subject::Permission {
        resource: permission.resource_name.clone(),
        role: permission.role.clone(),
        action: permission.action,
    }
}

/// Events raised by an apply. They are dispatched only after the transaction commits, so listeners never see rolled-back rows.
enum Pending {
    FieldCreated(Field),
    FieldUpdated(Field),
    FieldDeleted(Field),
    ResourceCreated(Resource),
    ResourceDeleted(Resource),
    ResourceEnabled(Resource),
    ResourceDisabled(Resource),
}

impl Pending {
    async fn dispatch(self) -> laravel::Result<()> {
        match self {
            Self::FieldCreated(field) => FieldCreated { field }.dispatch().await,
            Self::FieldUpdated(field) => FieldUpdated { field }.dispatch().await,
            Self::FieldDeleted(field) => FieldDeleted { field }.dispatch().await,
            Self::ResourceCreated(resource) => ResourceCreated { resource }.dispatch().await,
            Self::ResourceDeleted(resource) => ResourceDeleted { resource }.dispatch().await,
            Self::ResourceEnabled(resource) => ResourceEnabled { resource }.dispatch().await,
            Self::ResourceDisabled(resource) => ResourceDisabled { resource }.dispatch().await,
        }?;

        Ok(())
    }
}

/// Write the plan in one transaction, then dispatch the resulting events.
pub async fn apply(desired: &ConfigFile, plan: &Plan) -> laravel::Result<()> {
    let events = db::transaction(async |_| apply_changes(desired, plan).await).await?;

    for event in events {
        event.dispatch().await?;
    }

    Ok(())
}

async fn apply_changes(desired: &ConfigFile, plan: &Plan) -> laravel::Result<Vec<Pending>> {
    let mut events = Vec::new();

    for change in &plan.changes {
        match (&change.subject, change.op) {
            (Subject::Field(name), Op::Delete) => delete_field(name, &mut events).await?,
            (Subject::Field(name), op) => {
                upsert_field(entry(&desired.fields, name, |f| &f.name), op, &mut events).await?;
            }
            (Subject::Role(name), _) => {
                ensure_role(name).await?;
            }
            (Subject::Resource(name), Op::Delete) => delete_resource(name, &mut events).await?,
            (Subject::Resource(name), op) => {
                upsert_resource(entry(&desired.resources, name, |r| &r.name), op, &mut events).await?;
            }
            (Subject::Binding { resource, field }, Op::Delete) => detach_field(resource, field).await?,
            (Subject::Binding { resource, field }, op) => {
                let wanted = entry(&desired.resources, resource, |r| &r.name);
                let binding = wanted
                    .fields
                    .iter()
                    .find(|binding| &binding.field == field)
                    .expect("BUG: planned binding is in the desired file");
                upsert_binding(resource, binding, op).await?;
            }
            (Subject::Permission { resource, role, action }, Op::Delete) => {
                revoke_permission(resource, role, *action).await?;
            }
            (Subject::Permission { resource, role, action }, op) => {
                let permission = desired
                    .permissions
                    .iter()
                    .find(|permission| permission.key() == (resource.as_str(), role.as_str(), *action))
                    .expect("BUG: planned permission is in the desired file");
                upsert_permission(permission, op).await?;
            }
            (Subject::Webhook(name), Op::Delete) => delete_webhook(name).await?,
            (Subject::Webhook(name), op) => {
                upsert_webhook(entry(&desired.webhooks, name, |webhook| &webhook.name), op).await?;
            }
        }
    }

    Ok(events)
}

fn entry<'a, T>(entries: &'a [T], name: &str, key: impl Fn(&T) -> &str) -> &'a T {
    entries
        .iter()
        .find(|entry| key(entry) == name)
        .expect("BUG: planned entry is in the desired file")
}

async fn upsert_field(entry: &FieldEntry, op: Op, events: &mut Vec<Pending>) -> laravel::Result<()> {
    if op == Op::Create {
        let field = create!(Field {
            name: entry.name.clone(),
            field_type: entry.field_type.clone(),
            display_name: entry.display_name.clone(),
            description: entry.description.clone(),
            content_type: Some(entry.field_type.clone()),
            enum_values: entry.enum_values.clone(),
            relations: entry.relations.clone(),
            sensitive: entry.sensitive,
        })
        .await?;
        events.push(Pending::FieldCreated(field));
        return Ok(());
    }

    let mut field = Field::find_live_by_name_or_fail(&entry.name).await?;
    let was_sensitive = field.sensitive;
    if entry.sensitive {
        fields::refuse_sensitive_bindings(&field).await?;
    }
    update!(field {
        field_type: entry.field_type.clone(),
        display_name: entry.display_name.clone(),
        description: entry.description.clone(),
        content_type: Some(entry.field_type.clone()),
        enum_values: entry.enum_values.clone(),
        relations: entry.relations.clone(),
        sensitive: entry.sensitive,
    })
    .await?;
    sensitive::rewrite_stored(&field, was_sensitive).await?;
    events.push(Pending::FieldUpdated(field));

    Ok(())
}

async fn delete_field(name: &str, events: &mut Vec<Pending>) -> laravel::Result<()> {
    let mut field = Field::find_live_by_name_or_fail(name).await?;

    field.detach_all().await?;
    field.soft_delete().await?;
    events.push(Pending::FieldDeleted(field));

    Ok(())
}

async fn upsert_resource(entry: &ResourceEntry, op: Op, events: &mut Vec<Pending>) -> laravel::Result<()> {
    if op == Op::Create {
        let resource = create!(Resource {
            name: entry.name.clone(),
            description: entry.description.clone(),
            enabled: entry.enabled,
            read_only: entry.read_only,
            allow_anonymous_access: entry.allow_anonymous_access,
        })
        .await?;
        events.push(Pending::ResourceCreated(resource));
        return Ok(());
    }

    let mut resource = Resource::find_live_by_name_or_fail(&entry.name).await?;
    let was_enabled = resource.enabled;

    update!(resource {
        description: entry.description.clone(),
        enabled: entry.enabled,
        read_only: entry.read_only,
        allow_anonymous_access: entry.allow_anonymous_access,
    })
    .await?;

    if was_enabled != entry.enabled {
        events.push(if entry.enabled {
            Pending::ResourceEnabled(resource)
        } else {
            Pending::ResourceDisabled(resource)
        });
    }

    Ok(())
}

async fn delete_resource(name: &str, events: &mut Vec<Pending>) -> laravel::Result<()> {
    let mut resource = Resource::find_live_by_name_or_fail(name).await?;

    resource.soft_delete().await?;
    events.push(Pending::ResourceDeleted(resource));

    Ok(())
}

async fn upsert_binding(resource: &str, binding: &BindingEntry, op: Op) -> laravel::Result<()> {
    let resource = Resource::find_live_by_name_or_fail(resource).await?;
    let field = Field::find_live_by_name_or_fail(&binding.field).await?;

    let columns = joined!(ResourceField {
        required: binding.required,
        sortable: binding.sortable,
        searchable: binding.searchable,
        unique: binding.unique,
        default_value: binding.default_value.clone(),
        validations: binding.validations.clone(),
        generated_from: binding.generated_from.clone(),
        section: binding.section.clone(),
        position: binding.position,
    });

    if op == Op::Create {
        field.resources().attach((&resource, columns)).await?;
        ledger::record_link(Link::Attached, &field, &resource).await?;
    } else {
        field.resources().update_join_row(&resource, columns).await?;
        ledger::record_link(Link::BindingUpdated, &field, &resource).await?;
    }

    Ok(())
}

async fn detach_field(resource: &str, field: &str) -> laravel::Result<()> {
    let resource = Resource::find_live_by_name_or_fail(resource).await?;
    let field = Field::find_live_by_name_or_fail(field).await?;

    field.detach_from(&resource).await?;

    Ok(())
}

async fn ensure_role(name: &str) -> laravel::Result<Role> {
    if let Some(role) = Role::find_live_by_name(name).await? {
        return Ok(role);
    }

    create!(Role {
        name: name.to_string(),
        description: None,
        created_at: laravel::now(),
        updated_at: laravel::now(),
        deleted_at: None,
    })
    .await
}

async fn upsert_permission(entry: &PermissionEntry, op: Op) -> laravel::Result<()> {
    let role = ensure_role(&entry.role).await?;
    let resource = Resource::find_live_by_name_or_fail(&entry.resource_name).await?;

    if op == Op::Create {
        role.give_permission_to(
            &resource,
            entry.action,
            entry.fields.clone(),
            entry.filters.clone(),
            entry.checks.clone(),
            entry.description.clone(),
        )
        .await?;
        return Ok(());
    }

    let mut permission = Permission::find_for(role.id, resource.id, entry.action)
        .await?
        .ok_or_else(|| laravel::Error::msg("planned permission no longer exists"))?;

    update!(permission {
        fields: entry.fields_json(),
        filters: entry.filters.clone(),
        checks: entry.checks.clone(),
        description: entry.description.clone(),
        updated_at: laravel::now(),
    })
    .await?;

    Ok(())
}

async fn revoke_permission(resource: &str, role: &str, action: Action) -> laravel::Result<()> {
    let resource = Resource::find_live_by_name_or_fail(resource).await?;

    if let Some(role) = Role::find_live_by_name(role).await? {
        role.revoke_permission_to(resource.id, action).await?;
    }

    Ok(())
}

async fn upsert_webhook(entry: &WebhookEntry, op: Op) -> laravel::Result<()> {
    let headers = entry
        .headers
        .iter()
        .map(|header| WebhookHeader {
            name: header.name.clone(),
            value_env: header.value_env.clone(),
        })
        .collect();

    if op == Op::Create {
        webhooks::create_webhook(NewWebhook {
            name: entry.name.clone(),
            url: entry.url.clone(),
            enabled: entry.enabled,
            events: entry.events.clone(),
            secret_env: entry.secret_env.clone(),
            headers,
        })
        .await?;
        return Ok(());
    }

    let webhook = Webhook::find_live_by_name_or_fail(&entry.name).await?;
    webhooks::update_webhook(
        webhook,
        WebhookChanges {
            url: Some(entry.url.clone()),
            enabled: Some(entry.enabled),
            events: Some(entry.events.clone()),
            secret_env: Some(entry.secret_env.clone()),
            headers: Some(headers),
            ..WebhookChanges::default()
        },
    )
    .await?;

    Ok(())
}

async fn delete_webhook(name: &str) -> laravel::Result<()> {
    let webhook = Webhook::find_live_by_name_or_fail(name).await?;
    webhooks::delete_webhook(webhook).await
}
