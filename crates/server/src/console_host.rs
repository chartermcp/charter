//! [`console::ConsoleHost`] backed by the same session and record checks as `/v1`.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use console::{
    ApiKeyItem, AuditItem, Choice, Column, ConsoleError, ConsoleHost, CreatedKey, FieldFlags,
    FieldIssue, FieldSettings, FormField, ImportRun, InputKind, McpPage, McpTool, NamedId,
    NewField, NewResource, OrgDetail, OrgInvitationItem, OrgItem, OrgMemberItem, OrgSsoDraft,
    OrgSsoItem, PermissionDraft, PermissionItem, PermissionsPage, RecordForm, RecordList,
    RecordRow, ResourceSettings, ResourceSummary, RoleItem, SchemaField, SchemaResource,
    SessionUpdate, SettingItem, UserItem, Viewer, WebhookItem,
};
use kernel::db::DatabaseExt;
use kernel::db::auth::{Accounts, CreateAccount, CreateApiKey, CreateUser, UserRow, Users};
use kernel::db::{
    CreateInvitation, CreateMember, CreateOrganization, CreateSsoProvider, CsvImportStatus,
    Invitations, Members, OrgRole, Organizations, PermissionRow, PermissionsFilter, ResourceField,
    ResourceRow, ResourceWithRelations, Resources, SsoProviders, Webhooks,
};
use kernel::ledger::{LedgerFilter, LedgerRecord};
use kernel::registry::Permissions;
use kernel::registry::{
    Fields as FieldRegistry, ResourceFields as BindingRegistry, Resources as ResourceRegistry,
};
use kernel::types::{
    AttachFieldInput, CreateFieldInput, CreatePermissionInput, CreateResourceInput, Patch,
    UpdateFieldInput, UpdatePermissionInput, UpdateResourceFieldInput, UpdateResourceInput,
};
use kernel::v1::{Action, ListOptions, ResourceService, ServiceError, WriteEnvelope};

use crate::handlers::records::RecordsState;
use serde::Deserialize;
use serde_json::{Map, Value};
use uuid::Uuid;

use crate::handlers::auth::principal::Principal;
use crate::handlers::auth::principal::principal_from_headers;
use crate::handlers::auth::sign_out::{end, jar_from_headers, set_cookie_values};
use crate::handlers::orgs::{hash_token, new_invite_token, slugify};
use crate::middleware::resource_context::{GrantError, GrantKind, authorize};
use crate::pro_features::ProFeatures;
use crate::services::auth::error::AuthError;
use crate::services::auth::password;
use crate::services::auth::sign_in::{PasswordSignIn, establish};
use crate::services::auth::tokens;
use crate::services::mail::OrganizationInvite;
use crate::state::AppState;

const PAGE: i64 = 25;
const LIST_LIMIT: i64 = 100;
const INVITE_TTL_DAYS: i64 = 7;

/// The pro console's view of [`AppState`].
pub(crate) struct ConsoleService {
    state: AppState,
    features: ProFeatures,
    mcp: crate::McpSettings,
    mcp_enabled: bool,
}

impl ConsoleService {
    pub(crate) const fn new(
        state: AppState,
        features: ProFeatures,
        mcp: crate::McpSettings,
        mcp_enabled: bool,
    ) -> Self {
        Self {
            state,
            features,
            mcp,
            mcp_enabled,
        }
    }

    fn service(&self) -> ResourceService {
        self.state.resource_service()
    }

    fn activity(&self, principal: &Principal) -> kernel::ledger::Activity {
        crate::audit::for_principal(&self.state, principal, "console")
    }

    async fn require_operator(&self, headers: &HeaderMap) -> Result<Principal, ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        if principal.user().is_admin() {
            Ok(principal)
        } else {
            Err(ConsoleError::Forbidden)
        }
    }

    fn mcp_page(&self) -> McpPage {
        McpPage {
            enabled: self.mcp_enabled,
            strict: self.mcp.strict,
            role: self.mcp.role.clone(),
            tools: mcp_server::tools()
                .into_iter()
                .map(|tool| McpTool {
                    group: match tool.group {
                        mcp_server::ToolGroup::Schema => "Schema".to_owned(),
                        mcp_server::ToolGroup::Data => "Data".to_owned(),
                        mcp_server::ToolGroup::Admin => "Admin".to_owned(),
                    },
                    name: tool.name,
                })
                .collect(),
        }
    }

    async fn find_resource(&self, name: &str) -> Result<ResourceWithRelations, ConsoleError> {
        Resources::new(self.state.db())
            .find(name)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console schema lookup failed");
                ConsoleError::Unavailable
            })?
            .ok_or(ConsoleError::NotFound)
    }
}

#[async_trait]
impl ConsoleHost for ConsoleService {
    async fn viewer(&self, headers: &HeaderMap) -> Result<Option<Viewer>, ConsoleError> {
        match principal_from_headers(&self.state, headers).await {
            Ok(principal) => Ok(Some(viewer_of(&principal))),
            Err(
                AuthError::Unauthenticated
                | AuthError::InvalidCredentials
                | AuthError::SessionExpired,
            ) => Ok(None),
            Err(AuthError::Forbidden) => Err(ConsoleError::Forbidden),
            Err(err) => {
                tracing::error!(error = %err, "console session lookup failed");
                Err(ConsoleError::Unavailable)
            }
        }
    }

    async fn sign_in(
        &self,
        email: &str,
        password: &str,
        peer: Option<IpAddr>,
    ) -> Result<SessionUpdate, ConsoleError> {
        if !self.state.auth().config().email_password_enabled {
            return Err(ConsoleError::Invalid(
                "Password sign-in is turned off.".to_owned(),
            ));
        }
        let headers = HeaderMap::new();
        let jar = jar_from_headers(&self.state, &headers);
        match establish(
            &self.state,
            jar,
            PasswordSignIn {
                headers: &headers,
                peer,
                email,
                password,
                remember_me: None,
            },
        )
        .await
        {
            Ok(established) => Ok(SessionUpdate {
                set_cookie: set_cookie_values(established.jar),
            }),
            Err(AuthError::InvalidCredentials) => Err(ConsoleError::Invalid(
                "The email or password is wrong.".to_owned(),
            )),
            Err(AuthError::RateLimited { retry_after_secs }) => Err(ConsoleError::Invalid(
                format!("Too many attempts. Try again in {retry_after_secs} seconds."),
            )),
            Err(AuthError::Forbidden) => Err(ConsoleError::Forbidden),
            Err(err) => {
                tracing::error!(error = %err, "console sign-in failed");
                Err(ConsoleError::Unavailable)
            }
        }
    }

    async fn sign_out(&self, headers: &HeaderMap) -> Result<SessionUpdate, ConsoleError> {
        let jar = jar_from_headers(&self.state, headers);
        let jar = end(&self.state, jar).await.map_err(|err| {
            tracing::error!(error = %err, "console sign-out failed");
            ConsoleError::Unavailable
        })?;
        Ok(SessionUpdate {
            set_cookie: set_cookie_values(jar),
        })
    }

    async fn resources(&self, headers: &HeaderMap) -> Result<Vec<ResourceSummary>, ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        let operator = principal.user().is_admin();
        let rows = Resources::new(self.state.db())
            .list()
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console resource list failed");
                ConsoleError::Unavailable
            })?;
        let mut summaries = Vec::new();
        for row in rows {
            if !row.enabled && !operator {
                continue;
            }
            let mut actions = Vec::new();
            for action in [
                Action::Read,
                Action::Create,
                Action::Update,
                Action::Delete,
                Action::Import,
            ] {
                if signed(authorize(&self.state, headers, &row.name, action).await).is_ok() {
                    actions.push(action.as_str().to_owned());
                }
            }
            let can_read = actions.iter().any(|action| action == "read");
            if !operator && !can_read {
                continue;
            }
            summaries.push(ResourceSummary {
                name: row.name,
                description: row.description,
                enabled: row.enabled,
                can_create: actions.iter().any(|action| action == "create"),
                actions,
            });
        }
        Ok(summaries)
    }

    async fn record_list(
        &self,
        headers: &HeaderMap,
        resource: &str,
        offset: i64,
    ) -> Result<RecordList, ConsoleError> {
        let authorized = signed(authorize(&self.state, headers, resource, Action::Read).await)?;
        let can_create =
            signed(authorize(&self.state, headers, resource, Action::Create).await).is_ok();
        let options = ListOptions::page(PAGE, offset.max(0));
        let listed = self
            .service()
            .index(&authorized.ctx, authorized.actor.as_ref(), &options)
            .await
            .map_err(map_service)?;
        let columns = scalar_columns(&authorized.ctx.allowed_fields);
        let rows = listed
            .data
            .iter()
            .filter_map(|record| record_row(record, &columns))
            .collect();
        Ok(RecordList {
            resource: authorized.ctx.resource.name,
            columns,
            rows,
            offset: listed.offset,
            limit: listed.limit,
            total: listed.total,
            can_create,
        })
    }

    async fn record_form(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: Option<&str>,
    ) -> Result<RecordForm, ConsoleError> {
        let read = signed(authorize(&self.state, headers, resource, Action::Read).await)?;
        let write_action = if id.is_some() {
            Action::Update
        } else {
            Action::Create
        };
        let write = signed(authorize(&self.state, headers, resource, write_action).await).ok();
        let can_delete = id.is_some()
            && signed(authorize(&self.state, headers, resource, Action::Delete).await).is_ok();
        let attributes = match id {
            Some(id) => {
                let id = parse_id(id)?;
                let shown = self
                    .service()
                    .show(&read.ctx, read.actor.as_ref(), &empty_list(), id)
                    .await
                    .map_err(map_service)?;
                record_attributes(&shown.data)
            }
            None => Map::new(),
        };
        let writable = write
            .as_ref()
            .map(|authorized| authorized.ctx.allowed_fields.clone())
            .unwrap_or_default();
        let fields = form_fields(&read.ctx.allowed_fields, &writable, &attributes);
        Ok(RecordForm {
            resource: read.ctx.resource.name,
            id: id.map(str::to_owned),
            fields,
            can_save: write.is_some(),
            can_delete,
        })
    }

    async fn save_record(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: Option<&str>,
        fields: Vec<(String, String)>,
    ) -> Result<String, ConsoleError> {
        let action = if id.is_some() {
            Action::Update
        } else {
            Action::Create
        };
        let authorized = signed(authorize(&self.state, headers, resource, action).await)?;
        let attributes = submitted_attributes(&authorized.ctx.allowed_fields, &fields);
        let envelope = WriteEnvelope {
            type_name: Some(authorized.ctx.resource.name.clone()),
            attributes,
            envelope_extras: Map::new(),
        };
        let saved = match id {
            Some(id) => {
                let id = parse_id(id)?;
                self.service()
                    .update(&authorized.ctx, authorized.actor.as_ref(), id, envelope)
                    .await
            }
            None => {
                self.service()
                    .create(&authorized.ctx, authorized.actor.as_ref(), envelope)
                    .await
            }
        }
        .map_err(map_service)?;
        saved
            .data
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or(ConsoleError::Unavailable)
    }

    async fn delete_record(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: &str,
    ) -> Result<(), ConsoleError> {
        let authorized = signed(authorize(&self.state, headers, resource, Action::Delete).await)?;
        let id = parse_id(id)?;
        self.service()
            .destroy(&authorized.ctx, authorized.actor.as_ref(), id)
            .await
            .map_err(map_service)
    }

    async fn schema(
        &self,
        headers: &HeaderMap,
        name: &str,
    ) -> Result<SchemaResource, ConsoleError> {
        self.require_operator(headers).await?;
        let found = self.find_resource(name).await?;
        Ok(schema_of(found))
    }

    async fn create_resource(
        &self,
        headers: &HeaderMap,
        draft: NewResource,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let description = blank_to_none(draft.description);
        ResourceRegistry::new(self.state.db())
            .with_activity(self.activity(&operator))
            .create(CreateResourceInput {
                name: draft.name,
                description,
                enabled: Some(draft.enabled),
                read_only: None,
                allow_anonymous_access: None,
            })
            .await
            .map_err(map_schema)?;
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn update_resource(
        &self,
        headers: &HeaderMap,
        name: &str,
        settings: ResourceSettings,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let found = self.find_resource(name).await?;
        let description = if settings.description.is_empty() {
            Patch::Clear
        } else {
            Patch::Set(settings.description)
        };
        let updated = ResourceRegistry::new(self.state.db())
            .with_activity(self.activity(&operator))
            .update(
                found.resource.id,
                UpdateResourceInput {
                    description,
                    enabled: Some(settings.enabled),
                    read_only: Some(settings.read_only),
                    allow_anonymous_access: Some(settings.allow_anonymous),
                },
            )
            .await
            .map_err(map_schema)?;
        if updated.is_none() {
            return Err(ConsoleError::NotFound);
        }
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn delete_resource(&self, headers: &HeaderMap, name: &str) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let found = self.find_resource(name).await?;
        let deleted = ResourceRegistry::new(self.state.db())
            .with_activity(self.activity(&operator))
            .delete(found.resource.id)
            .await
            .map_err(map_schema)?;
        if !deleted {
            return Err(ConsoleError::NotFound);
        }
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn add_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: NewField,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let activity = self.activity(&operator);
        if field.field_type == "relation" {
            return Err(ConsoleError::Invalid(
                "Relation fields aren't created from the console.".to_owned(),
            ));
        }
        let enum_values = (field.field_type == "enum").then_some(field.enum_values);
        let created = FieldRegistry::new(self.state.db())
            .with_activity(activity.clone())
            .create(CreateFieldInput {
                name: field.name,
                field_type: field.field_type,
                display_name: blank_to_none(field.label),
                description: None,
                content_type: None,
                enum_values,
                relations: None,
            })
            .await
            .map_err(map_schema)?;
        let attached = BindingRegistry::new(self.state.db())
            .with_activity(activity.clone())
            .attach(
                resource,
                AttachFieldInput {
                    field: created.id.to_string(),
                    required: Some(field.flags.required),
                    sortable: Some(field.flags.sortable),
                    searchable: Some(field.flags.searchable),
                    unique: Some(field.flags.unique),
                    default_value: None,
                    validations: None,
                    generated_from: None,
                },
            )
            .await;
        if let Err(err) = attached {
            if let Err(cleanup) = FieldRegistry::new(self.state.db())
                .with_activity(activity)
                .delete(created.id)
                .await
            {
                tracing::error!(error = %cleanup, "console field cleanup failed");
            }
            return Err(map_schema(err));
        }
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn update_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: &str,
        settings: FieldSettings,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let activity = self.activity(&operator);
        let existing = BindingRegistry::new(self.state.db())
            .get(resource, field)
            .await
            .map_err(map_schema)?
            .ok_or(ConsoleError::NotFound)?;
        let enum_values = (existing.field_type == "enum").then_some(settings.enum_values);
        let display_name = if settings.label.is_empty() {
            Patch::Clear
        } else {
            Patch::Set(settings.label)
        };
        let updated = FieldRegistry::new(self.state.db())
            .with_activity(activity.clone())
            .update(
                existing.field_id,
                UpdateFieldInput {
                    field_type: None,
                    display_name,
                    description: Patch::Unchanged,
                    content_type: Patch::Unchanged,
                    enum_values,
                    relations: Patch::Unchanged,
                },
            )
            .await
            .map_err(map_schema)?;
        if updated.is_none() {
            return Err(ConsoleError::NotFound);
        }
        let bound = BindingRegistry::new(self.state.db())
            .with_activity(activity)
            .update(
                resource,
                field,
                UpdateResourceFieldInput {
                    required: Some(settings.flags.required),
                    sortable: Some(settings.flags.sortable),
                    searchable: Some(settings.flags.searchable),
                    unique: Some(settings.flags.unique),
                    default_value: None,
                    validations: None,
                    generated_from: Patch::Unchanged,
                },
            )
            .await
            .map_err(map_schema)?;
        if bound.is_none() {
            return Err(ConsoleError::NotFound);
        }
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn detach_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: &str,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let removed = BindingRegistry::new(self.state.db())
            .with_activity(self.activity(&operator))
            .detach(resource, field)
            .await
            .map_err(map_schema)?;
        if !removed {
            return Err(ConsoleError::NotFound);
        }
        self.state.resource_cache().invalidate_all();
        Ok(())
    }

    async fn api_keys(&self, headers: &HeaderMap) -> Result<Vec<ApiKeyItem>, ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        let rows = self
            .state
            .auth()
            .api_keys()
            .list_for_user(principal.user_id())
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console api key list failed");
                ConsoleError::Unavailable
            })?;
        Ok(rows.into_iter().map(key_item).collect())
    }

    async fn create_api_key(
        &self,
        headers: &HeaderMap,
        name: Option<String>,
    ) -> Result<CreatedKey, ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        let plaintext = tokens::random_api_key(tokens::DEFAULT_API_KEY_PREFIX);
        let row = self
            .state
            .auth()
            .api_keys()
            .create(CreateApiKey {
                user_id: principal.user_id(),
                name,
                token_prefix: tokens::key_prefix_hint(&plaintext, 6),
                token_hash: tokens::hash_api_key(&plaintext),
                expires_at: None,
            })
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console api key create failed");
                ConsoleError::Unavailable
            })?;
        self.activity(&principal)
            .record(
                "api_key.created",
                kernel::ledger::Entity {
                    kind: "api_key".to_owned(),
                    id: row.id.to_string(),
                    label: row.name.clone(),
                },
                serde_json::json!({
                    "after": {
                        "id": row.id,
                        "name": row.name,
                        "tokenPrefix": row.token_prefix,
                        "userId": row.user_id,
                    }
                }),
            )
            .await;
        let keys = self.api_keys(headers).await?;
        Ok(CreatedKey {
            keys,
            secret: plaintext,
        })
    }

    async fn revoke_api_key(&self, headers: &HeaderMap, id: &str) -> Result<(), ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        let id = parse_id(id)?;
        let auth = self.state.auth();
        let key = auth
            .api_keys()
            .get(id)
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console api key lookup failed");
                ConsoleError::Unavailable
            })?
            .ok_or(ConsoleError::Forbidden)?;
        if key.user_id != principal.user_id() {
            return Err(ConsoleError::Forbidden);
        }
        let deleted = auth.api_keys().delete(id).await.map_err(|err| {
            tracing::error!(error = %err, "console api key revoke failed");
            ConsoleError::Unavailable
        })?;
        if deleted {
            auth.cache.invalidate_by_key_id(id).await;
            self.activity(&principal)
                .record(
                    "api_key.deleted",
                    kernel::ledger::Entity {
                        kind: "api_key".to_owned(),
                        id: key.id.to_string(),
                        label: key.name.clone(),
                    },
                    serde_json::json!({
                        "before": {
                            "id": key.id,
                            "name": key.name,
                            "tokenPrefix": key.token_prefix,
                            "userId": key.user_id,
                        }
                    }),
                )
                .await;
        }
        Ok(())
    }

    async fn permissions(&self, headers: &HeaderMap) -> Result<PermissionsPage, ConsoleError> {
        let principal = require_principal(&self.state, headers).await?;
        if !principal.user().is_admin() {
            return Err(ConsoleError::Forbidden);
        }
        let permissions = Permissions::new(self.state.db());
        let rows = permissions
            .list(PermissionsFilter::default())
            .await
            .map_err(map_registry)?;
        let resources = Resources::new(self.state.db())
            .list()
            .await
            .map_err(|err| {
                tracing::error!(error = %err, "console permission resources failed");
                ConsoleError::Unavailable
            })?;
        let names: Vec<NamedId> = resources
            .iter()
            .map(|resource| NamedId {
                id: resource.id.to_string(),
                name: resource.name.clone(),
            })
            .collect();
        let items = rows
            .into_iter()
            .map(|row| {
                let resource_name = resources
                    .iter()
                    .find(|resource| resource.id == row.resource_id)
                    .map_or_else(
                        || row.resource_id.to_string(),
                        |resource| resource.name.clone(),
                    );
                PermissionItem {
                    id: row.id.to_string(),
                    resource_name,
                    role: row.role,
                    action: row.action,
                    fields: field_list(&row.fields),
                }
            })
            .collect();
        Ok(PermissionsPage {
            rows: items,
            resources: names,
        })
    }

    async fn save_permission(
        &self,
        headers: &HeaderMap,
        draft: PermissionDraft,
    ) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let activity = self.activity(&operator);
        if !matches!(
            draft.action.as_str(),
            "read" | "create" | "update" | "delete"
        ) {
            return Err(ConsoleError::Invalid(
                "That action can't be saved from the console.".to_owned(),
            ));
        }
        let fields = split_fields(&draft.fields);
        let permissions = Permissions::new(self.state.db()).with_activity(activity);
        if let Some(id) = draft.id.as_deref() {
            let id = parse_id(id)?;
            let updated = permissions
                .update(
                    id,
                    UpdatePermissionInput {
                        role: Some(draft.role),
                        action: Some(draft.action),
                        fields: Some(fields),
                        filters: Patch::Unchanged,
                        checks: Patch::Unchanged,
                    },
                )
                .await
                .map_err(map_registry)?;
            if updated.is_none() {
                return Err(ConsoleError::NotFound);
            }
        } else {
            let resource_id = parse_id(&draft.resource_id)?;
            permissions
                .create(CreatePermissionInput {
                    resource_id,
                    role: draft.role,
                    action: draft.action,
                    fields,
                    filters: None,
                    checks: None,
                })
                .await
                .map_err(map_registry)?;
        }
        Ok(())
    }

    async fn delete_permission(&self, headers: &HeaderMap, id: &str) -> Result<(), ConsoleError> {
        let operator = self.require_operator(headers).await?;
        let id = parse_id(id)?;
        let deleted = Permissions::new(self.state.db())
            .with_activity(self.activity(&operator))
            .delete(id)
            .await
            .map_err(map_registry)?;
        if deleted {
            Ok(())
        } else {
            Err(ConsoleError::NotFound)
        }
    }

    async fn mcp(&self, headers: &HeaderMap) -> Result<McpPage, ConsoleError> {
        self.require_operator(headers).await?;
        Ok(self.mcp_page())
    }

    async fn imports(&self, headers: &HeaderMap) -> Result<Vec<ImportRun>, ConsoleError> {
        self.require_operator(headers).await?;
        let rows = self
            .state
            .db()
            .query_as::<ImportRow>(IMPORTS_SQL, &[serde_json::json!(LIST_LIMIT)])
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(rows
            .into_iter()
            .map(|row| ImportRun {
                id: row.id.to_string(),
                resource: row.resource,
                status: row.status.as_str().to_owned(),
                rows: row.total_rows,
                created: row.created_at.format("%Y-%m-%d").to_string(),
            })
            .collect())
    }

    async fn webhooks(&self, headers: &HeaderMap) -> Result<Vec<WebhookItem>, ConsoleError> {
        self.require_operator(headers).await?;
        let rows = Webhooks::new(self.state.db())
            .list()
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(rows
            .into_iter()
            .map(|row| WebhookItem {
                name: row.name,
                url: row.url,
                event_pattern: row.event_pattern,
                enabled: row.enabled,
            })
            .collect())
    }

    async fn roles(&self, headers: &HeaderMap) -> Result<Vec<RoleItem>, ConsoleError> {
        self.require_operator(headers).await?;
        let users = self
            .state
            .auth()
            .users()
            .list(LIST_LIMIT, 0)
            .await
            .map_err(|err| query_failed(&err))?;
        let permissions = Permissions::new(self.state.db())
            .list(PermissionsFilter::default())
            .await
            .map_err(map_registry)?;
        let resources = Resources::new(self.state.db())
            .list()
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(role_items(&users, &permissions, &resources))
    }

    async fn users(&self, headers: &HeaderMap) -> Result<Vec<UserItem>, ConsoleError> {
        self.require_operator(headers).await?;
        let rows = self
            .state
            .auth()
            .users()
            .list(LIST_LIMIT, 0)
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(rows
            .into_iter()
            .map(|row| {
                let operator = row.is_admin();
                let banned = row.is_actively_banned();
                UserItem {
                    name: row.name,
                    email: row.email,
                    roles: row.role.unwrap_or_default(),
                    operator,
                    banned,
                }
            })
            .collect())
    }

    async fn audit(&self, headers: &HeaderMap) -> Result<Vec<AuditItem>, ConsoleError> {
        self.require_operator(headers).await?;
        let rows = self
            .state
            .ledger()
            .list(&LedgerFilter::default(), LIST_LIMIT, 0)
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(rows.iter().map(audit_item).collect())
    }

    async fn settings(&self, headers: &HeaderMap) -> Result<Vec<SettingItem>, ConsoleError> {
        self.require_operator(headers).await?;
        Ok(settings_of(
            self.state.auth().config(),
            &self.mcp,
            self.mcp_enabled,
        ))
    }

    async fn organizations(&self, headers: &HeaderMap) -> Result<Vec<OrgItem>, ConsoleError> {
        if !self.features.organizations {
            return Err(ConsoleError::Forbidden);
        }
        let principal = require_principal(&self.state, headers).await?;
        if principal.user().is_admin() {
            let rows = Organizations::new(self.state.db())
                .list(LIST_LIMIT, 0)
                .await
                .map_err(|err| query_failed(&err))?;
            return Ok(rows.into_iter().map(org_item).collect());
        }
        let memberships = Members::new(self.state.db())
            .list_for_user(principal.user().id)
            .await
            .map_err(|err| query_failed(&err))?;
        let orgs = Organizations::new(self.state.db());
        let mut items = Vec::with_capacity(memberships.len());
        for membership in memberships {
            if let Some(org) = orgs
                .get(membership.org_id)
                .await
                .map_err(|err| query_failed(&err))?
            {
                items.push(org_item(org));
            }
        }
        Ok(items)
    }

    async fn create_organization(
        &self,
        headers: &HeaderMap,
        name: &str,
        slug: Option<&str>,
    ) -> Result<OrgItem, ConsoleError> {
        if !self.features.organizations {
            return Err(ConsoleError::Forbidden);
        }
        let principal = self.require_operator(headers).await?;
        let name = name.trim();
        if name.is_empty() {
            return Err(ConsoleError::Invalid("Name is required.".to_owned()));
        }
        let slug = slug
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map_or_else(|| slugify(name), str::to_owned);
        let org = Organizations::new(self.state.db())
            .create(CreateOrganization {
                name: name.to_owned(),
                slug,
            })
            .await
            .map_err(|err| query_failed(&err))?;
        if let Err(err) = Members::new(self.state.db())
            .create(CreateMember {
                org_id: org.id,
                user_id: principal.user().id,
                org_role: OrgRole::Owner,
            })
            .await
        {
            tracing::warn!(error = %err, "failed to add creator as org owner");
        }
        Ok(org_item(org))
    }

    async fn organization(
        &self,
        headers: &HeaderMap,
        org_id: &str,
    ) -> Result<OrgDetail, ConsoleError> {
        if !self.features.organizations {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        let principal = require_org_access(&self.state, headers, org_id, false).await?;
        let org = Organizations::new(self.state.db())
            .get(org_id)
            .await
            .map_err(|err| query_failed(&err))?
            .ok_or(ConsoleError::NotFound)?;
        let can_manage = if principal.user().is_admin() {
            true
        } else {
            Members::new(self.state.db())
                .get(org_id, principal.user().id)
                .await
                .map_err(|err| query_failed(&err))?
                .and_then(|member| member.role())
                .is_some_and(OrgRole::can_manage)
        };
        let member_rows = Members::new(self.state.db())
            .list_for_org(org_id)
            .await
            .map_err(|err| query_failed(&err))?;
        let users = Users::new(self.state.db());
        let mut members = Vec::with_capacity(member_rows.len());
        for row in member_rows {
            let user = users
                .get(row.user_id)
                .await
                .map_err(|err| query_failed(&err))?;
            let (name, email) = match user {
                Some(user) => (user.name, user.email),
                None => ("Unknown".to_owned(), String::new()),
            };
            members.push(OrgMemberItem {
                user_id: row.user_id.to_string(),
                name,
                email,
                role: row.org_role,
            });
        }
        let invitations = if can_manage && self.features.invitations {
            Invitations::new(self.state.db())
                .list_pending_for_org(org_id)
                .await
                .map_err(|err| query_failed(&err))?
                .into_iter()
                .map(|invite| OrgInvitationItem {
                    id: invite.id.to_string(),
                    email: invite.email,
                    role: invite.org_role,
                    expires: invite.expires_at.format("%Y-%m-%d").to_string(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let sso = if can_manage && self.features.sso {
            SsoProviders::new(self.state.db())
                .get_for_org(org_id)
                .await
                .map_err(|err| query_failed(&err))?
                .map(|row| OrgSsoItem {
                    issuer: row.issuer,
                    client_id: row.client_id,
                    domains: row.domains.join(", "),
                    enabled: row.enabled,
                })
        } else {
            None
        };
        Ok(OrgDetail {
            org: org_item(org),
            members,
            invitations,
            sso,
            can_manage,
            can_invite: can_manage && self.features.invitations,
            can_sso: can_manage && self.features.sso,
        })
    }

    async fn invite_to_organization(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        email: &str,
        role: &str,
    ) -> Result<(), ConsoleError> {
        if !self.features.organizations || !self.features.invitations {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        let principal = require_org_access(&self.state, headers, org_id, true).await?;
        let email = email.trim().to_ascii_lowercase();
        if email.is_empty() || !email.contains('@') {
            return Err(ConsoleError::Invalid(
                "A valid email is required.".to_owned(),
            ));
        }
        let role = match role.trim() {
            "" => OrgRole::Member,
            raw => match OrgRole::parse(raw) {
                Some(OrgRole::Owner) => {
                    return Err(ConsoleError::Invalid("Cannot invite as owner.".to_owned()));
                }
                Some(role) => role,
                None => {
                    return Err(ConsoleError::Invalid(
                        "Role must be admin or member.".to_owned(),
                    ));
                }
            },
        };
        let org = Organizations::new(self.state.db())
            .get(org_id)
            .await
            .map_err(|err| query_failed(&err))?
            .ok_or(ConsoleError::NotFound)?;
        let token = new_invite_token();
        let token_hash = hash_token(&token);
        let expires_at = Utc::now() + chrono::Duration::days(INVITE_TTL_DAYS);
        let invite = Invitations::new(self.state.db())
            .create(CreateInvitation {
                org_id,
                email: email.clone(),
                org_role: role,
                token_hash,
                invited_by: Some(principal.user().id),
                expires_at,
            })
            .await
            .map_err(|err| query_failed(&err))?;
        queue_invite_email(
            &self.state,
            &org.name,
            &invite.email,
            role.as_str(),
            &token,
            expires_at,
        )
        .await?;
        Ok(())
    }

    async fn resend_invitation(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        invitation_id: &str,
    ) -> Result<(), ConsoleError> {
        if !self.features.organizations || !self.features.invitations {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        let invitation_id = parse_uuid(invitation_id)?;
        require_org_access(&self.state, headers, org_id, true).await?;
        let invites = Invitations::new(self.state.db());
        let invite = invites
            .get(invitation_id)
            .await
            .map_err(|err| query_failed(&err))?
            .filter(|row| row.org_id == org_id)
            .ok_or(ConsoleError::NotFound)?;
        if !invite.is_pending(Utc::now()) {
            return Err(ConsoleError::Invalid(
                "Invitation is not pending.".to_owned(),
            ));
        }
        let org = Organizations::new(self.state.db())
            .get(org_id)
            .await
            .map_err(|err| query_failed(&err))?
            .ok_or(ConsoleError::NotFound)?;
        let token = new_invite_token();
        let token_hash = hash_token(&token);
        let expires_at = Utc::now() + chrono::Duration::days(INVITE_TTL_DAYS);
        if invites
            .update_token(invitation_id, &token_hash, expires_at)
            .await
            .map_err(|err| query_failed(&err))?
            .is_none()
        {
            return Err(ConsoleError::Invalid(
                "Invitation is not pending.".to_owned(),
            ));
        }
        queue_invite_email(
            &self.state,
            &org.name,
            &invite.email,
            &invite.org_role,
            &token,
            expires_at,
        )
        .await?;
        Ok(())
    }

    async fn revoke_invitation(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        invitation_id: &str,
    ) -> Result<(), ConsoleError> {
        if !self.features.organizations || !self.features.invitations {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        let invitation_id = parse_uuid(invitation_id)?;
        require_org_access(&self.state, headers, org_id, true).await?;
        match Invitations::new(self.state.db())
            .revoke(invitation_id)
            .await
            .map_err(|err| query_failed(&err))?
        {
            Some(row) if row.org_id == org_id => Ok(()),
            _ => Err(ConsoleError::NotFound),
        }
    }

    async fn save_organization_sso(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        draft: OrgSsoDraft,
    ) -> Result<(), ConsoleError> {
        if !self.features.organizations || !self.features.sso {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        require_org_access(&self.state, headers, org_id, true).await?;
        let issuer = draft.issuer.trim().to_owned();
        let client_id = draft.client_id.trim().to_owned();
        let client_secret = draft.client_secret.trim().to_owned();
        if issuer.is_empty() || client_id.is_empty() || client_secret.is_empty() {
            return Err(ConsoleError::Invalid(
                "Issuer, client ID, and client secret are required.".to_owned(),
            ));
        }
        let domains: Vec<String> = draft
            .domains
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_ascii_lowercase)
            .collect();
        if draft.enabled && domains.is_empty() {
            return Err(ConsoleError::Invalid(
                "Add at least one email domain before enabling SSO.".to_owned(),
            ));
        }
        SsoProviders::new(self.state.db())
            .upsert(CreateSsoProvider {
                org_id,
                issuer,
                client_id,
                client_secret,
                domains,
                enabled: draft.enabled,
            })
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(())
    }

    async fn delete_organization_sso(
        &self,
        headers: &HeaderMap,
        org_id: &str,
    ) -> Result<(), ConsoleError> {
        if !self.features.organizations || !self.features.sso {
            return Err(ConsoleError::Forbidden);
        }
        let org_id = parse_uuid(org_id)?;
        require_org_access(&self.state, headers, org_id, true).await?;
        if SsoProviders::new(self.state.db())
            .delete_for_org(org_id)
            .await
            .map_err(|err| query_failed(&err))?
        {
            Ok(())
        } else {
            Err(ConsoleError::NotFound)
        }
    }

    async fn accept_invitation(
        &self,
        token: &str,
        name: Option<&str>,
        password: Option<&str>,
    ) -> Result<(), ConsoleError> {
        if !self.features.invitations {
            return Err(ConsoleError::Forbidden);
        }
        let token = token.trim();
        if token.is_empty() {
            return Err(ConsoleError::Invalid("Token is required.".to_owned()));
        }
        let token_hash = hash_token(token);
        let invites = Invitations::new(self.state.db());
        let invite = invites
            .find_by_token_hash(&token_hash)
            .await
            .map_err(|err| query_failed(&err))?
            .ok_or(ConsoleError::NotFound)?;
        if !invite.is_pending(Utc::now()) {
            return Err(ConsoleError::Invalid(
                "Invitation is expired, revoked, or already accepted.".to_owned(),
            ));
        }
        let role = invite.role().unwrap_or(OrgRole::Member);
        let users = Users::new(self.state.db());
        let existing = users
            .find_by_email(&invite.email)
            .await
            .map_err(|err| query_failed(&err))?;
        let user = if let Some(user) = existing {
            user
        } else {
            let wants_password = password
                .map(str::trim)
                .is_some_and(|value| !value.is_empty());
            if wants_password && !self.state.auth().config().password_policy.signup_enabled {
                return Err(ConsoleError::Invalid(
                    "Password signup is disabled.".to_owned(),
                ));
            }
            let name = name
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map_or_else(
                    || invite.email.split('@').next().unwrap_or("user").to_owned(),
                    str::to_owned,
                );
            let created = users
                .create(CreateUser {
                    name,
                    email: invite.email.clone(),
                    email_verified: Some(true),
                    image: None,
                    role: Some(self.state.auth().config().default_role.clone()),
                })
                .await
                .map_err(|err| query_failed(&err))?;
            if let Some(pwd) = password.map(str::trim).filter(|value| !value.is_empty()) {
                let hash =
                    password::hash(pwd).map_err(|err| ConsoleError::Invalid(err.to_string()))?;
                Accounts::new(self.state.db())
                    .create(CreateAccount {
                        user_id: created.id,
                        account_id: created.id.to_string(),
                        provider_id: "credential".to_owned(),
                        password: Some(hash),
                        access_token: None,
                        refresh_token: None,
                        id_token: None,
                        access_token_expires_at: None,
                        refresh_token_expires_at: None,
                        scope: None,
                    })
                    .await
                    .map_err(|err| query_failed(&err))?;
            }
            created
        };
        if Members::new(self.state.db())
            .get(invite.org_id, user.id)
            .await
            .map_err(|err| query_failed(&err))?
            .is_none()
        {
            Members::new(self.state.db())
                .create(CreateMember {
                    org_id: invite.org_id,
                    user_id: user.id,
                    org_role: role,
                })
                .await
                .map_err(|err| query_failed(&err))?;
        }
        invites
            .mark_accepted(invite.id)
            .await
            .map_err(|err| query_failed(&err))?;
        Ok(())
    }
}

/// Build the console router for `state`.
pub fn console_router(
    state: AppState,
    display_name: String,
    version: &'static str,
    features: ProFeatures,
    mcp: crate::McpSettings,
    mcp_enabled: bool,
) -> axum::Router {
    console::router(
        Arc::new(ConsoleService::new(state, features, mcp, mcp_enabled)),
        display_name,
        version,
        console::OrgFeatures {
            organizations: features.organizations,
            invitations: features.invitations,
            sso: features.sso,
        },
    )
}

/// Whether `CHARTER_DISABLE_CONSOLE` asks for the console to stay unmounted.
#[must_use]
pub fn console_disabled_from_env() -> bool {
    console::disabled_from_env()
}

const IMPORTS_SQL: &str = "\
SELECT to_jsonb(listed) FROM (
    SELECT i.id, r.name AS resource, i.status, i.total_rows, i.created_at
    FROM metadata_csv_imports i
    INNER JOIN metadata_resources r ON r.id = i.resource_id
    ORDER BY i.created_at DESC, i.id DESC
    LIMIT $1
) listed";

#[derive(Deserialize)]
struct ImportRow {
    id: Uuid,
    resource: String,
    status: CsvImportStatus,
    total_rows: i32,
    created_at: DateTime<Utc>,
}

fn role_items(
    users: &[UserRow],
    permissions: &[PermissionRow],
    resources: &[ResourceRow],
) -> Vec<RoleItem> {
    let resource_names: HashMap<Uuid, &str> = resources
        .iter()
        .map(|row| (row.id, row.name.as_str()))
        .collect();
    let mut counts: BTreeMap<String, i64> = BTreeMap::new();
    for user in users {
        let mut seen = BTreeSet::new();
        for role in split_roles(user.role.as_deref()) {
            if seen.insert(role.clone()) {
                *counts.entry(role).or_default() += 1;
            }
        }
    }
    let mut grants: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for permission in permissions {
        let resource = resource_names
            .get(&permission.resource_id)
            .copied()
            .unwrap_or("unknown");
        let grant = format!("{resource} · {}", permission.action);
        let role = permission.role.clone();
        grants.entry(role.clone()).or_default().insert(grant);
        // A permission can name a role that no account currently has.
        counts.entry(role).or_default();
    }
    counts
        .into_iter()
        .map(|(name, users)| RoleItem {
            grants: grants
                .remove(&name)
                .map(|set| set.into_iter().collect())
                .unwrap_or_default(),
            users,
            name,
        })
        .collect()
}

fn split_roles(role: Option<&str>) -> Vec<String> {
    role.map(|raw| {
        raw.split(',')
            .map(str::trim)
            .filter(|role| !role.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

fn audit_item(row: &LedgerRecord) -> AuditItem {
    AuditItem {
        action: row.action.clone(),
        subject: party(row.subject.as_ref()),
        object: party(row.object.as_ref()),
        at: row.at.format("%Y-%m-%d %H:%M UTC").to_string(),
    }
}

fn party(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return "—".to_owned();
    };
    let kind = text_at(value, "type");
    let id = text_at(value, "id");
    let label = text_at(value, "label");
    let name = if label.is_empty() { id } else { label };
    match (kind.is_empty(), name.is_empty()) {
        (true, true) => "—".to_owned(),
        (false, true) => kind.to_owned(),
        (true, false) => name.to_owned(),
        (false, false) => format!("{kind} {name}"),
    }
}

fn text_at<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn settings_of(
    config: &crate::services::auth::config::AuthConfig,
    mcp: &crate::McpSettings,
    mcp_enabled: bool,
) -> Vec<SettingItem> {
    let policy = &config.password_policy;
    let mcp_role = mcp.role.clone().unwrap_or_else(|| "Not set".to_owned());
    let protocol = if mcp.strict {
        "2026-07-28 only"
    } else {
        "Current and older versions"
    };
    vec![
        setting("Base URL", config.base_url.clone()),
        setting("Default role", config.default_role.clone()),
        setting(
            "Email and password sign-in",
            on_off(config.email_password_enabled),
        ),
        setting("Password sign-up", on_off(policy.signup_enabled)),
        setting(
            "Email verification",
            if config.require_email_verification {
                "Required"
            } else {
                "Not required"
            },
        ),
        setting("Session length", session_length(config.session_ttl)),
        setting("Secure cookies", on_off(config.cookie_secure)),
        setting("Minimum password length", policy.min_length.to_string()),
        setting("Extra password rules", password_rules(policy)),
        setting("OAuth", oauth_providers(&config.providers)),
        setting("MCP server", on_off(mcp_enabled)),
        setting("MCP protocol", protocol),
        setting("MCP data role", mcp_role),
    ]
}

fn setting(label: &str, value: impl Into<String>) -> SettingItem {
    SettingItem {
        label: label.to_owned(),
        value: value.into(),
    }
}

const fn on_off(value: bool) -> &'static str {
    if value { "On" } else { "Off" }
}

fn session_length(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let days = seconds / 86_400;
    if days > 0 && seconds % 86_400 == 0 {
        return if days == 1 {
            "1 day".to_owned()
        } else {
            format!("{days} days")
        };
    }
    let hours = seconds / 3_600;
    if hours > 0 && seconds % 3_600 == 0 {
        return if hours == 1 {
            "1 hour".to_owned()
        } else {
            format!("{hours} hours")
        };
    }
    format!("{seconds} seconds")
}

fn password_rules(policy: &crate::services::auth::PasswordPolicy) -> String {
    let mut rules = Vec::new();
    if policy.require_uppercase {
        rules.push("uppercase");
    }
    if policy.require_lowercase {
        rules.push("lowercase");
    }
    if policy.require_number {
        rules.push("a number");
    }
    if policy.require_special {
        rules.push("a symbol");
    }
    if rules.is_empty() {
        "Length only".to_owned()
    } else {
        rules.join(", ")
    }
}

fn oauth_providers(providers: &crate::services::auth::oauth::OAuthProviders) -> String {
    let mut names = Vec::new();
    if providers.google.is_some() {
        names.push("Google");
    }
    if providers.github.is_some() {
        names.push("GitHub");
    }
    if names.is_empty() {
        "None".to_owned()
    } else {
        names.join(", ")
    }
}

fn query_failed(err: &dyn std::fmt::Display) -> ConsoleError {
    tracing::error!(error = %err, "console query failed");
    ConsoleError::Unavailable
}

fn parse_uuid(raw: &str) -> Result<Uuid, ConsoleError> {
    Uuid::parse_str(raw.trim()).map_err(|_| ConsoleError::NotFound)
}

fn org_item(org: kernel::db::OrganizationRow) -> OrgItem {
    OrgItem {
        id: org.id.to_string(),
        name: org.name,
        slug: org.slug,
    }
}

async fn require_org_access(
    state: &AppState,
    headers: &HeaderMap,
    org_id: Uuid,
    manage: bool,
) -> Result<Principal, ConsoleError> {
    let principal = require_principal(state, headers).await?;
    if principal.user().is_admin() {
        return Ok(principal);
    }
    let member = Members::new(state.db())
        .get(org_id, principal.user().id)
        .await
        .map_err(|err| query_failed(&err))?
        .ok_or(ConsoleError::Forbidden)?;
    let role = member.role().ok_or(ConsoleError::Forbidden)?;
    if manage && !role.can_manage() {
        return Err(ConsoleError::Forbidden);
    }
    Ok(principal)
}

async fn queue_invite_email(
    state: &AppState,
    org_name: &str,
    email: &str,
    role: &str,
    token: &str,
    expires_at: DateTime<Utc>,
) -> Result<(), ConsoleError> {
    let accept_url = format!(
        "{}/console/invitations/accept?token={token}",
        state.auth().config().base_url.trim_end_matches('/')
    );
    let mailable = OrganizationInvite {
        to_email: email.to_owned(),
        org_name: org_name.to_owned(),
        org_role: role.to_owned(),
        accept_url,
        expires_at: expires_at.to_rfc3339(),
    };
    state.mailer().queue(&mailable).await.map_err(|err| {
        tracing::error!(error = %err, "failed to queue invite email");
        ConsoleError::Unavailable
    })
}

fn viewer_of(principal: &Principal) -> Viewer {
    Viewer {
        name: principal.label().to_owned(),
        email: principal.user().email.clone(),
        role: principal.role().map(str::to_owned),
        operator: principal.user().is_admin(),
    }
}

async fn require_principal(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Principal, ConsoleError> {
    match principal_from_headers(state, headers).await {
        Ok(principal) => Ok(principal),
        Err(
            AuthError::Unauthenticated | AuthError::InvalidCredentials | AuthError::SessionExpired,
        ) => Err(ConsoleError::Unauthenticated),
        Err(AuthError::Forbidden) => Err(ConsoleError::Forbidden),
        Err(err) => {
            tracing::error!(error = %err, "console session lookup failed");
            Err(ConsoleError::Unavailable)
        }
    }
}

fn signed(
    result: Result<crate::middleware::resource_context::Authorized, GrantError>,
) -> Result<crate::middleware::resource_context::Authorized, ConsoleError> {
    let authorized = result.map_err(map_grant)?;
    if authorized.actor.is_none() {
        Err(ConsoleError::Unauthenticated)
    } else {
        Ok(authorized)
    }
}

fn map_grant(err: GrantError) -> ConsoleError {
    match err.kind {
        GrantKind::NotFound => ConsoleError::NotFound,
        GrantKind::ReadOnly | GrantKind::NoRole | GrantKind::NoPermission { .. } => {
            ConsoleError::Forbidden
        }
        GrantKind::Unauthenticated
        | GrantKind::Credential(
            AuthError::Unauthenticated | AuthError::InvalidCredentials | AuthError::SessionExpired,
        ) => ConsoleError::Unauthenticated,
        GrantKind::Credential(AuthError::Forbidden) => ConsoleError::Forbidden,
        GrantKind::Credential(err) => {
            tracing::error!(error = %err, "console authorization failed");
            ConsoleError::Unavailable
        }
        GrantKind::Internal => ConsoleError::Unavailable,
    }
}

fn map_service(err: ServiceError) -> ConsoleError {
    match err {
        ServiceError::NotFound => ConsoleError::NotFound,
        ServiceError::Validation(errors) => ConsoleError::Fields(
            errors
                .errors
                .into_iter()
                .map(|error| FieldIssue {
                    field: field_name(&error.field),
                    message: error.message,
                })
                .collect(),
        ),
        ServiceError::BadParams(errors) => {
            let message = errors
                .iter()
                .map(|error| error.detail.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            ConsoleError::Invalid(if message.is_empty() {
                "The request was rejected.".to_owned()
            } else {
                message
            })
        }
        ServiceError::TypeMismatch { resource } => {
            ConsoleError::Invalid(format!("`data.type` must be `{resource}`"))
        }
        ServiceError::Db(_) => ConsoleError::Invalid(
            "That value conflicts with a record that already exists.".to_owned(),
        ),
        ServiceError::RowValidation(_) | ServiceError::EmptyCsv | ServiceError::TooManyRows => {
            ConsoleError::Unavailable
        }
        ServiceError::Internal { detail } => {
            tracing::error!(detail, "console record request failed");
            ConsoleError::Unavailable
        }
    }
}

fn map_schema(err: kernel::registry::RegistryError) -> ConsoleError {
    use kernel::registry::RegistryError;
    match err {
        RegistryError::Database(kernel::db::Error::UniqueViolation { .. }) => {
            ConsoleError::Invalid("That name is already in use.".to_owned())
        }
        RegistryError::Bound { count } => ConsoleError::Invalid(format!(
            "Detach it from the other {count} resource(s) first."
        )),
        RegistryError::NotFound
        | RegistryError::Validation(_)
        | RegistryError::Database(_)
        | RegistryError::Json(_) => map_registry(err),
    }
}

fn blank_to_none(value: String) -> Option<String> {
    if value.is_empty() { None } else { Some(value) }
}

fn schema_of(found: ResourceWithRelations) -> SchemaResource {
    SchemaResource {
        name: found.resource.name,
        description: found.resource.description.unwrap_or_default(),
        enabled: found.resource.enabled,
        read_only: found.resource.read_only,
        allow_anonymous: found.resource.allow_anonymous_access,
        fields: found.fields.into_iter().map(schema_field).collect(),
    }
}

fn schema_field(field: ResourceField) -> SchemaField {
    let enum_values = field
        .enum_values
        .as_ref()
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    SchemaField {
        label: field_label(&field),
        name: field.name,
        field_type: field.field_type,
        enum_values,
        flags: FieldFlags {
            required: field.required,
            sortable: field.sortable,
            searchable: field.searchable,
            unique: field.is_unique,
        },
    }
}

fn map_registry(err: kernel::registry::RegistryError) -> ConsoleError {
    match err {
        kernel::registry::RegistryError::NotFound => ConsoleError::NotFound,
        kernel::registry::RegistryError::Validation(errors) => ConsoleError::Fields(
            errors
                .errors
                .into_iter()
                .map(|error| FieldIssue {
                    field: field_name(&error.field),
                    message: error.message,
                })
                .collect(),
        ),
        kernel::registry::RegistryError::Bound { .. }
        | kernel::registry::RegistryError::Database(_)
        | kernel::registry::RegistryError::Json(_) => {
            tracing::error!(error = %err, "console registry request failed");
            ConsoleError::Unavailable
        }
    }
}

fn field_name(raw: &str) -> String {
    let trimmed = raw
        .strip_prefix("/data/attributes/")
        .or_else(|| raw.strip_prefix('/'))
        .unwrap_or(raw);
    trimmed
        .split(['/', '.'])
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(raw)
        .to_owned()
}

const fn empty_list() -> ListOptions {
    ListOptions::page(1, 0)
}

fn scalar_columns(fields: &[ResourceField]) -> Vec<Column> {
    fields
        .iter()
        .filter(|field| is_scalar(&field.field_type))
        .map(|field| Column {
            name: field.name.clone(),
            label: field_label(field),
        })
        .collect()
}

fn is_scalar(field_type: &str) -> bool {
    matches!(
        field_type,
        "string" | "number" | "boolean" | "datetime" | "timestamp" | "uuid" | "text" | "enum"
    )
}

fn field_label(field: &ResourceField) -> String {
    field
        .display_name
        .clone()
        .filter(|label| !label.is_empty())
        .unwrap_or_else(|| field.name.clone())
}

fn record_row(record: &Value, columns: &[Column]) -> Option<RecordRow> {
    let id = record.get("id")?.as_str()?.to_owned();
    let attributes = record
        .get("attributes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let cells = columns
        .iter()
        .map(|column| display_value(attributes.get(&column.name)))
        .collect();
    Some(RecordRow { id, cells })
}

fn record_attributes(record: &Value) -> Map<String, Value> {
    record
        .get("attributes")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default()
}

fn display_value(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::Number(number)) => number.to_string(),
        Some(other) => other.to_string(),
    }
}

fn form_fields(
    readable: &[ResourceField],
    writable: &[ResourceField],
    attributes: &Map<String, Value>,
) -> Vec<FormField> {
    let mut fields: Vec<&ResourceField> = readable.iter().collect();
    for field in writable {
        if !fields.iter().any(|existing| existing.name == field.name) {
            fields.push(field);
        }
    }
    fields
        .into_iter()
        .map(|field| {
            let writable = writable
                .iter()
                .any(|candidate| candidate.name == field.name)
                && field.generated_from.is_none()
                && is_scalar(&field.field_type);
            let kind = if writable {
                input_kind(&field.field_type)
            } else {
                InputKind::ReadOnly
            };
            FormField {
                name: field.name.clone(),
                label: field_label(field),
                kind,
                required: field.required,
                value: form_value(attributes.get(&field.name), &field.field_type),
                options: if kind == InputKind::Choice {
                    choices(field)
                } else {
                    Vec::new()
                },
                error: None,
            }
        })
        .collect()
}

fn input_kind(field_type: &str) -> InputKind {
    match field_type {
        "text" => InputKind::Paragraph,
        "boolean" | "enum" => InputKind::Choice,
        "string" | "number" | "datetime" | "timestamp" | "uuid" => InputKind::Line,
        _ => InputKind::ReadOnly,
    }
}

fn choices(field: &ResourceField) -> Vec<Choice> {
    if field.field_type == "boolean" {
        return vec![
            Choice {
                value: "true".to_owned(),
                label: "Yes".to_owned(),
            },
            Choice {
                value: "false".to_owned(),
                label: "No".to_owned(),
            },
        ];
    }
    field
        .enum_values
        .as_ref()
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(|text| Choice {
                    value: text.to_owned(),
                    label: text.to_owned(),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn form_value(value: Option<&Value>, field_type: &str) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::Bool(flag)) => flag.to_string(),
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(_) if field_type == "json" || field_type == "relation" => display_value(value),
        Some(other) => other.to_string(),
    }
}

fn submitted_attributes(
    fields: &[ResourceField],
    posted: &[(String, String)],
) -> Map<String, Value> {
    let mut attributes = Map::new();
    for field in fields {
        if field.generated_from.is_some() || !is_scalar(&field.field_type) {
            continue;
        }
        let Some((_, raw)) = posted.iter().find(|(name, _)| name == &field.name) else {
            continue;
        };
        attributes.insert(field.name.clone(), submitted_value(&field.field_type, raw));
    }
    attributes
}

fn submitted_value(field_type: &str, raw: &str) -> Value {
    if raw.is_empty() {
        return Value::Null;
    }
    match field_type {
        "number" => raw
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| {
                raw.parse::<f64>().map(|number| {
                    serde_json::Number::from_f64(number)
                        .map_or_else(|| Value::String(raw.to_owned()), Value::Number)
                })
            })
            .unwrap_or_else(|_| Value::String(raw.to_owned())),
        "boolean" => Value::Bool(raw == "true"),
        _ => Value::String(raw.to_owned()),
    }
}

fn key_item(row: kernel::db::auth::ApiKeyRow) -> ApiKeyItem {
    ApiKeyItem {
        id: row.id.to_string(),
        name: row.name.unwrap_or_else(|| "Untitled".to_owned()),
        prefix: row.token_prefix,
        created: row.created_at.format("%Y-%m-%d").to_string(),
    }
}

fn field_list(value: &Value) -> String {
    value
        .as_array()
        .map(|fields| {
            fields
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default()
}

fn split_fields(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|field| !field.is_empty())
        .map(str::to_owned)
        .collect()
}

fn parse_id(raw: &str) -> Result<Uuid, ConsoleError> {
    Uuid::parse_str(raw).map_err(|_| ConsoleError::NotFound)
}
