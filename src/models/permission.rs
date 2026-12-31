use laravel::db::Condition;
use laravel::model::Relation;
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
    /// Permissions whose role and resource are both live.
    #[must_use]
    pub fn live() -> Condition {
        Self::role.exists_where(Role::live()) & Self::resource.exists_where(Resource::deleted_at.is_null())
    }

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

    /// Permission filters and checks cannot name a sensitive field: ciphertext cannot be compared.
    pub async fn refuse_sensitive_rules(
        resource: &Resource,
        filters: Option<&Value>,
        checks: Option<&Value>,
    ) -> laravel::Result<()> {
        let sensitive = resource
            .fields()
            .joined()
            .get()
            .await?
            .into_iter()
            .filter(|field| field.sensitive)
            .map(|field| field.name.clone())
            .collect::<std::collections::HashSet<_>>();

        if sensitive.is_empty() {
            return Ok(());
        }

        if let Some(filters) = filters {
            for name in
                filter_fields(&authz::parse_filters(filters).map_err(|error| laravel::Error::msg(error.to_string()))?)
            {
                if sensitive.contains(&name) {
                    return Err(laravel::Error::msg(format!(
                        "filters cannot name sensitive field `{name}`"
                    )));
                }
            }
        }

        if let Some(checks) = checks {
            for check in authz::parse_checks(checks).map_err(|error| laravel::Error::msg(error.to_string()))? {
                let name = match check {
                    authz::Check::Eq { field, .. } | authz::Check::In { field, .. } => field,
                };
                if sensitive.contains(&name) {
                    return Err(laravel::Error::msg(format!(
                        "checks cannot name sensitive field `{name}`"
                    )));
                }
            }
        }

        Ok(())
    }
}

fn filter_fields(filters: &[authz::Filter]) -> Vec<String> {
    let mut names = Vec::new();

    for filter in filters {
        match filter {
            authz::Filter::And(children) | authz::Filter::Or(children) => names.extend(filter_fields(children)),
            authz::Filter::Compare { field, .. }
            | authz::Filter::In { field, .. }
            | authz::Filter::Nin { field, .. }
            | authz::Filter::InRef { field, .. }
            | authz::Filter::NinRef { field, .. }
            | authz::Filter::IsNull { field }
            | authz::Filter::IsNotNull { field } => names.push(field.clone()),
        }
    }

    names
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
