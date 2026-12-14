use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::{Resource, Role};
use crate::support::authz::{self, Action};
use crate::support::ledger::Ledgered;

#[model(table = "_permissions")]
pub struct Permission {
    pub id: Uuid,
    pub role_id: Uuid,
    pub resource_id: Uuid,
    pub action: Action,
    #[default]
    pub fields: Value,
    pub filters: Option<Value>,
    pub checks: Option<Value>,
    pub description: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to]
    pub role: BelongsTo<Role>,
    #[belongs_to]
    pub resource: BelongsTo<Resource>,
}

impl Permission {
    pub async fn find_for(role_id: Uuid, resource_id: Uuid, action: Action) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::role_id.eq(role_id) & Self::resource_id.eq(resource_id) & Self::action.eq(action))
            .first()
            .await
    }

    pub fn field_names(&self) -> Result<Vec<String>, authz::AuthzError> {
        authz::parse_fields(&self.fields)
    }

    /// Fields as `title, body` for console tables; falls back to raw JSON if unparsable.
    pub fn fields_label(&self) -> String {
        match self.field_names() {
            Ok(names) if names.is_empty() => String::from("(none)"),
            Ok(names) if authz::grants_all_fields(&names) => String::from("all"),
            Ok(names) => names.join(", "),
            Err(_) => self.fields.to_string(),
        }
    }

    pub fn validate_payload(
        fields: &Value,
        filters: Option<&Value>,
        checks: Option<&Value>,
    ) -> Result<(), authz::AuthzError> {
        authz::parse_fields(fields)?;

        if let Some(filters) = filters {
            authz::parse_filters(filters)?;
        }

        if let Some(checks) = checks {
            authz::parse_checks(checks)?;
        }

        Ok(())
    }
}

impl Ledgered for Permission {
    const TYPE: &'static str = "permission";

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        format!("{} {}", self.action, self.id)
    }

    fn ledger_related(&self) -> Vec<(&'static str, String)> {
        vec![
            ("role_id", self.role_id.to_string()),
            ("resource_id", self.resource_id.to_string()),
        ]
    }
}

#[factory(Permission)]
pub struct PermissionFactory;

impl PermissionFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Permission> {
        create!(Permission {
            role_id: Uuid::nil(),
            resource_id: Uuid::nil(),
            action: Action::Read,
            fields: Value::Array(vec![Value::String(fake.word())]),
            filters: None,
            checks: None,
            description: None,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
    }

    pub fn for_role(self, role: &Role) -> Self {
        let role_id = role.id;
        self.state(move |permission, _| permission.role_id(role_id))
    }

    pub fn for_resource(self, resource: &Resource) -> Self {
        let resource_id = resource.id;
        self.state(move |permission, _| permission.resource_id(resource_id))
    }

    pub fn action(self, action: Action) -> Self {
        self.state(move |permission, _| permission.action(action))
    }
}
