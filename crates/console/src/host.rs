//! What the console asks the server to do.
//!
//! Pages never touch the database. The server implements [`ConsoleHost`] with
//! the same session cookie, record authorization, and operator check as the
//! HTTP API.

use std::net::IpAddr;

use async_trait::async_trait;
use http::HeaderMap;

/// Someone signed in, and whether they are a control-plane operator.
#[derive(Debug, Clone)]
pub struct Viewer {
    pub name: String,
    pub email: String,
    pub role: Option<String>,
    pub operator: bool,
}

/// A resource the caller can read, or every registry resource when they operate it.
#[derive(Debug, Clone)]
pub struct ResourceSummary {
    pub name: String,
    pub description: Option<String>,
    pub enabled: bool,
    /// Whether this session may create records.
    pub can_create: bool,
    /// Actions this session's role has, such as `read` and `create`.
    pub actions: Vec<String>,
}

/// One column in a record table.
#[derive(Debug, Clone)]
pub struct Column {
    pub name: String,
    pub label: String,
}

/// One row in a record table. `cells` lines up with [`RecordList::columns`].
#[derive(Debug, Clone)]
pub struct RecordRow {
    pub id: String,
    pub cells: Vec<String>,
}

/// A page of records.
#[derive(Debug, Clone)]
pub struct RecordList {
    pub resource: String,
    pub columns: Vec<Column>,
    pub rows: Vec<RecordRow>,
    pub offset: i64,
    pub limit: i64,
    pub total: i64,
    pub can_create: bool,
}

/// How a form control edits a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputKind {
    /// Single-line text, including numbers, dates, and ids.
    Line,
    /// Multi-line text.
    Paragraph,
    /// One of [`FormField::options`]. The option value is what gets saved.
    Choice,
    /// Shown, not submitted.
    ReadOnly,
}

/// One field on a create or edit form.
#[derive(Debug, Clone)]
pub struct FormField {
    pub name: String,
    pub label: String,
    pub kind: InputKind,
    pub required: bool,
    pub value: String,
    pub options: Vec<Choice>,
    pub error: Option<String>,
}

/// A labeled choice. `value` is submitted; `label` is shown.
#[derive(Debug, Clone)]
pub struct Choice {
    pub value: String,
    pub label: String,
}

/// The create or edit form for one record.
#[derive(Debug, Clone)]
pub struct RecordForm {
    pub resource: String,
    pub id: Option<String>,
    pub fields: Vec<FormField>,
    pub can_save: bool,
    pub can_delete: bool,
}

/// A resource definition an operator can edit.
#[derive(Debug, Clone)]
pub struct SchemaResource {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous: bool,
    pub fields: Vec<SchemaField>,
}

/// How a field behaves on one resource.
#[derive(Debug, Clone, Copy)]
#[expect(clippy::struct_excessive_bools)] // each flag is an independent binding rule
pub struct FieldFlags {
    pub required: bool,
    pub sortable: bool,
    pub searchable: bool,
    pub unique: bool,
}

/// One field attached to a [`SchemaResource`].
#[derive(Debug, Clone)]
pub struct SchemaField {
    pub name: String,
    pub label: String,
    pub field_type: String,
    /// Comma-separated values when [`Self::field_type`] is `enum`.
    pub enum_values: String,
    pub flags: FieldFlags,
}

/// Create a resource. An empty description is stored as none.
#[derive(Debug, Clone)]
pub struct NewResource {
    pub name: String,
    pub description: String,
    pub enabled: bool,
}

/// Replace the settings an operator can change on an existing resource.
#[derive(Debug, Clone)]
pub struct ResourceSettings {
    pub description: String,
    pub enabled: bool,
    pub read_only: bool,
    pub allow_anonymous: bool,
}

/// Define a field and attach it to a resource in one step.
#[derive(Debug, Clone)]
pub struct NewField {
    pub name: String,
    pub label: String,
    pub field_type: String,
    /// Used when [`Self::field_type`] is `enum`.
    pub enum_values: Vec<String>,
    pub flags: FieldFlags,
}

/// Label, enum values, and binding flags for a field already on a resource.
///
/// The field's type stays as it is. `enum_values` is applied only for `enum` fields.
#[derive(Debug, Clone)]
pub struct FieldSettings {
    pub label: String,
    pub enum_values: Vec<String>,
    pub flags: FieldFlags,
}

/// An API key without its secret.
#[derive(Debug, Clone)]
pub struct ApiKeyItem {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub created: String,
}

/// A key that was just created. `secret` is shown once.
#[derive(Debug, Clone)]
pub struct CreatedKey {
    pub keys: Vec<ApiKeyItem>,
    pub secret: String,
}

/// A resource the operator can attach a permission to.
#[derive(Debug, Clone)]
pub struct NamedId {
    pub id: String,
    pub name: String,
}

/// One permission row.
#[derive(Debug, Clone)]
pub struct PermissionItem {
    pub id: String,
    pub resource_name: String,
    pub role: String,
    pub action: String,
    pub fields: String,
}

/// The operator's permission editor.
#[derive(Debug, Clone)]
pub struct PermissionsPage {
    pub rows: Vec<PermissionItem>,
    pub resources: Vec<NamedId>,
}

/// Create or update a permission. `id` is set when updating.
#[derive(Debug, Clone)]
pub struct PermissionDraft {
    pub id: Option<String>,
    pub resource_id: String,
    pub role: String,
    pub action: String,
    pub fields: String,
}

/// One MCP tool this binary can serve.
#[derive(Debug, Clone)]
pub struct McpTool {
    pub name: String,
    /// Display group, such as Schema, Data, or Admin.
    pub group: String,
}

/// How `/mcp` is configured, plus the tools the binary registers.
#[derive(Debug, Clone)]
pub struct McpPage {
    /// Whether the environment has left the MCP server on.
    pub enabled: bool,
    /// Whether only protocol `2026-07-28` is accepted.
    pub strict: bool,
    /// Role record reads use. `None` when those tools refuse.
    pub role: Option<String>,
    pub tools: Vec<McpTool>,
}

/// A CSV import run stored for one resource.
#[derive(Debug, Clone)]
pub struct ImportRun {
    pub id: String,
    pub resource: String,
    pub status: String,
    pub rows: i32,
    pub created: String,
}

/// A webhook. The signing secret is never included.
#[derive(Debug, Clone)]
pub struct WebhookItem {
    pub name: String,
    pub url: String,
    pub event_pattern: String,
    pub enabled: bool,
}

/// A role named on an account or a permission row.
#[derive(Debug, Clone)]
pub struct RoleItem {
    pub name: String,
    /// How many accounts include this role.
    pub users: i64,
    /// `resource · action` grants from the permission table.
    pub grants: Vec<String>,
}

/// An account. `roles` is the stored role string, or empty.
#[derive(Debug, Clone)]
pub struct UserItem {
    pub name: String,
    pub email: String,
    pub roles: String,
    pub operator: bool,
    pub banned: bool,
}

/// One ledger row.
#[derive(Debug, Clone)]
pub struct AuditItem {
    pub action: String,
    pub subject: String,
    pub object: String,
    pub at: String,
}

/// A process setting. The value never includes a secret.
#[derive(Debug, Clone)]
pub struct SettingItem {
    pub label: String,
    pub value: String,
}

/// Which Pro organization features the console may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OrgFeatures {
    pub organizations: bool,
    pub invitations: bool,
    pub sso: bool,
}

/// One organization in the console list.
#[derive(Debug, Clone)]
pub struct OrgItem {
    pub id: String,
    pub name: String,
    pub slug: String,
}

/// One membership row on an org detail page.
#[derive(Debug, Clone)]
pub struct OrgMemberItem {
    pub user_id: String,
    pub name: String,
    pub email: String,
    pub role: String,
}

/// A pending invitation.
#[derive(Debug, Clone)]
pub struct OrgInvitationItem {
    pub id: String,
    pub email: String,
    pub role: String,
    pub expires: String,
}

/// Org-scoped OIDC settings (secret never included).
#[derive(Debug, Clone)]
pub struct OrgSsoItem {
    pub issuer: String,
    pub client_id: String,
    pub domains: String,
    pub enabled: bool,
}

/// Full org detail for the console.
#[derive(Debug, Clone)]
pub struct OrgDetail {
    pub org: OrgItem,
    pub members: Vec<OrgMemberItem>,
    pub invitations: Vec<OrgInvitationItem>,
    pub sso: Option<OrgSsoItem>,
    pub can_manage: bool,
    pub can_invite: bool,
    pub can_sso: bool,
}

/// Fields to create or replace an org SSO provider.
#[derive(Debug, Clone)]
pub struct OrgSsoDraft {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    pub domains: String,
    pub enabled: bool,
}

/// `Set-Cookie` header values from sign-in or sign-out.
#[derive(Debug, Clone)]
pub struct SessionUpdate {
    pub set_cookie: Vec<String>,
}

/// A field the record service rejected.
#[derive(Debug, Clone)]
pub struct FieldIssue {
    pub field: String,
    pub message: String,
}

/// Why a console action failed.
#[derive(Debug, thiserror::Error)]
pub enum ConsoleError {
    /// No usable session cookie.
    #[error("Sign in to continue.")]
    Unauthenticated,
    /// The caller's role or operator status does not allow this.
    #[error("You don't have access to that.")]
    Forbidden,
    /// Missing record, resource, or key.
    #[error("That doesn't exist.")]
    NotFound,
    /// A problem with the submitted form that isn't tied to one field.
    #[error("{0}")]
    Invalid(String),
    /// Per-field problems from the record or permission service.
    #[error("Some fields need attention.")]
    Fields(Vec<FieldIssue>),
    /// The server couldn't finish the request.
    #[error("Something went wrong. Try again.")]
    Unavailable,
}

/// The server behind the console pages.
#[async_trait]
pub trait ConsoleHost: Send + Sync + 'static {
    /// The signed-in user, or `None` when the cookie is missing or unusable.
    async fn viewer(&self, headers: &HeaderMap) -> Result<Option<Viewer>, ConsoleError>;

    /// Check the password and return the session cookie headers.
    async fn sign_in(
        &self,
        email: &str,
        password: &str,
        peer: Option<IpAddr>,
    ) -> Result<SessionUpdate, ConsoleError>;

    /// Drop the session and return the cookie-clearing headers.
    async fn sign_out(&self, headers: &HeaderMap) -> Result<SessionUpdate, ConsoleError>;

    /// Resources this session can read. Operators also see the rest of the registry.
    async fn resources(&self, headers: &HeaderMap) -> Result<Vec<ResourceSummary>, ConsoleError>;

    /// One page of records. `offset` is the number of rows to skip.
    async fn record_list(
        &self,
        headers: &HeaderMap,
        resource: &str,
        offset: i64,
    ) -> Result<RecordList, ConsoleError>;

    /// The create form (`id` is `None`) or the edit form.
    async fn record_form(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: Option<&str>,
    ) -> Result<RecordForm, ConsoleError>;

    /// Create or update. Returns the record id.
    async fn save_record(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: Option<&str>,
        fields: Vec<(String, String)>,
    ) -> Result<String, ConsoleError>;

    /// Delete one record.
    async fn delete_record(
        &self,
        headers: &HeaderMap,
        resource: &str,
        id: &str,
    ) -> Result<(), ConsoleError>;

    /// One resource definition. Operators only.
    async fn schema(&self, headers: &HeaderMap, name: &str)
    -> Result<SchemaResource, ConsoleError>;

    /// Create a resource. Operators only.
    async fn create_resource(
        &self,
        headers: &HeaderMap,
        draft: NewResource,
    ) -> Result<(), ConsoleError>;

    /// Replace a resource's settings. Operators only.
    async fn update_resource(
        &self,
        headers: &HeaderMap,
        name: &str,
        settings: ResourceSettings,
    ) -> Result<(), ConsoleError>;

    /// Delete a resource and its records. Operators only.
    async fn delete_resource(&self, headers: &HeaderMap, name: &str) -> Result<(), ConsoleError>;

    /// Define a field and attach it to `resource`. Operators only.
    async fn add_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: NewField,
    ) -> Result<(), ConsoleError>;

    /// Update a field's label and binding flags. Operators only.
    async fn update_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: &str,
        settings: FieldSettings,
    ) -> Result<(), ConsoleError>;

    /// Remove a field from a resource. The field definition stays. Operators only.
    async fn detach_field(
        &self,
        headers: &HeaderMap,
        resource: &str,
        field: &str,
    ) -> Result<(), ConsoleError>;

    /// The signed-in user's keys.
    async fn api_keys(&self, headers: &HeaderMap) -> Result<Vec<ApiKeyItem>, ConsoleError>;

    /// Create a key. The secret is only in this result.
    async fn create_api_key(
        &self,
        headers: &HeaderMap,
        name: Option<String>,
    ) -> Result<CreatedKey, ConsoleError>;

    /// Revoke one of the signed-in user's keys.
    async fn revoke_api_key(&self, headers: &HeaderMap, id: &str) -> Result<(), ConsoleError>;

    /// Permission rows. Operators only.
    async fn permissions(&self, headers: &HeaderMap) -> Result<PermissionsPage, ConsoleError>;

    /// Create or update a permission row. Operators only.
    async fn save_permission(
        &self,
        headers: &HeaderMap,
        draft: PermissionDraft,
    ) -> Result<(), ConsoleError>;

    /// Delete a permission row. Operators only.
    async fn delete_permission(&self, headers: &HeaderMap, id: &str) -> Result<(), ConsoleError>;

    /// MCP tools and the environment flags for `/mcp`. Operators only.
    async fn mcp(&self, headers: &HeaderMap) -> Result<McpPage, ConsoleError>;

    /// Recent CSV import runs. Operators only.
    async fn imports(&self, headers: &HeaderMap) -> Result<Vec<ImportRun>, ConsoleError>;

    /// Registered webhooks, without signing secrets. Operators only.
    async fn webhooks(&self, headers: &HeaderMap) -> Result<Vec<WebhookItem>, ConsoleError>;

    /// Roles named on accounts and permission rows. Operators only.
    async fn roles(&self, headers: &HeaderMap) -> Result<Vec<RoleItem>, ConsoleError>;

    /// Accounts on this server. Operators only.
    async fn users(&self, headers: &HeaderMap) -> Result<Vec<UserItem>, ConsoleError>;

    /// Recent ledger rows. Operators only.
    async fn audit(&self, headers: &HeaderMap) -> Result<Vec<AuditItem>, ConsoleError>;

    /// Process settings, with secrets left out. Operators only.
    async fn settings(&self, headers: &HeaderMap) -> Result<Vec<SettingItem>, ConsoleError>;

    /// Organizations the caller can see (all for operators; memberships otherwise).
    async fn organizations(&self, headers: &HeaderMap) -> Result<Vec<OrgItem>, ConsoleError>;

    /// Create an organization. Operators only.
    async fn create_organization(
        &self,
        headers: &HeaderMap,
        name: &str,
        slug: Option<&str>,
    ) -> Result<OrgItem, ConsoleError>;

    /// Org detail with members, invitations, and SSO when enabled.
    async fn organization(
        &self,
        headers: &HeaderMap,
        org_id: &str,
    ) -> Result<OrgDetail, ConsoleError>;

    /// Invite by email. Managers only when invitations are on.
    async fn invite_to_organization(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        email: &str,
        role: &str,
    ) -> Result<(), ConsoleError>;

    /// Resend a pending invitation email.
    async fn resend_invitation(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        invitation_id: &str,
    ) -> Result<(), ConsoleError>;

    /// Revoke a pending invitation.
    async fn revoke_invitation(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        invitation_id: &str,
    ) -> Result<(), ConsoleError>;

    /// Save org SSO settings.
    async fn save_organization_sso(
        &self,
        headers: &HeaderMap,
        org_id: &str,
        draft: OrgSsoDraft,
    ) -> Result<(), ConsoleError>;

    /// Remove org SSO settings.
    async fn delete_organization_sso(
        &self,
        headers: &HeaderMap,
        org_id: &str,
    ) -> Result<(), ConsoleError>;

    /// Accept an invitation token (creates/links the user when needed).
    async fn accept_invitation(
        &self,
        token: &str,
        name: Option<&str>,
        password: Option<&str>,
    ) -> Result<(), ConsoleError>;
}

/// Whether `value` asks for the console to be left unmounted.
/// Accepts `1`, `true`, `on`, or `yes`.
#[must_use]
pub fn disables(value: Option<&str>) -> bool {
    value.is_some_and(|raw| {
        matches!(
            raw.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::disables;

    #[test]
    fn disables_accepts_the_truthy_spellings() {
        assert!(disables(Some("1")));
        assert!(disables(Some(" TRUE ")));
        assert!(disables(Some("on")));
        assert!(disables(Some("yes")));
    }

    #[test]
    fn disables_rejects_anything_else() {
        assert!(!disables(None));
        assert!(!disables(Some("")));
        assert!(!disables(Some("false")));
        assert!(!disables(Some("0")));
    }
}
