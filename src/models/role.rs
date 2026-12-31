use laravel::db::Condition;
use laravel::model::{BelongsToMany, Changes, Draft, Faker, HasMany, Hooks, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::{Permission, Resource, RoleUser, User};
use crate::support::authz::Action;
use crate::support::ledger::Ledgered;
use crate::support::names;

#[model(table = "_roles", hooks)]
pub struct Role {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,

    #[belongs_to_many]
    pub users: BelongsToMany<User, RoleUser>,

    #[has_many]
    pub permissions: HasMany<Permission>,
}

impl Role {
    #[must_use]
    pub fn live() -> Condition {
        Self::deleted_at.is_null()
    }

    pub async fn all_live() -> laravel::Result<Vec<Self>> {
        Self::query().filter(Self::live()).order_by(Self::name).get().await
    }

    pub async fn find_live_or_fail(id: Uuid) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::id.eq(id))
            .first_or_fail()
            .await
    }

    pub async fn find_live_by_name(name: &str) -> laravel::Result<Option<Self>> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::name.eq(name))
            .first()
            .await
    }

    pub async fn soft_delete(&mut self) -> laravel::Result<()> {
        laravel::model::update!(self {
            deleted_at: Some(laravel::now())
        })
        .await?;
        Ok(())
    }

    pub async fn give_permission_to(
        &self,
        resource: &Resource,
        action: Action,
        fields: Vec<String>,
        filters: Option<Value>,
        checks: Option<Value>,
        description: Option<String>,
    ) -> laravel::Result<Permission> {
        let fields = Value::Array(fields.into_iter().map(Value::String).collect());
        Permission::validate_payload(&fields, filters.as_ref(), checks.as_ref())
            .map_err(|error| laravel::Error::msg(error.to_string()))?;
        Permission::refuse_sensitive_rules(resource, filters.as_ref(), checks.as_ref()).await?;

        create!(Permission {
            role_id: self.id,
            resource_id: resource.id,
            action: action,
            fields: fields,
            filters: filters,
            checks: checks,
            description: description,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
        .await
    }

    pub async fn revoke_permission_to(&self, resource_id: Uuid, action: Action) -> laravel::Result<bool> {
        let Some(permission) = Permission::find_for(self.id, resource_id, action).await? else {
            return Ok(false);
        };

        permission.delete().await?;

        Ok(true)
    }

    pub async fn has_permission_to(&self, resource_id: Uuid, action: Action) -> laravel::Result<bool> {
        Ok(Permission::find_for(self.id, resource_id, action).await?.is_some())
    }
}

impl Ledgered for Role {
    const TYPE: &'static str = "role";

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }
}

impl Hooks for Role {
    async fn creating(role: &mut Draft<Self>) -> laravel::Result<()> {
        if let Some(name) = role.get(Role::name).map(|name| names::normalize_identifier(name)) {
            validate_role_name(&name).map_err(laravel::Error::msg)?;
            role.set(Role::name, name);
        }

        Ok(())
    }

    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if changes.has(Role::name) {
            self.name = names::normalize_identifier(&self.name);
            validate_role_name(&self.name).map_err(laravel::Error::msg)?;
        }

        Ok(())
    }
}

/// Role names use the same identifier slug rules as resources and fields.
pub fn validate_role_name(name: &str) -> Result<(), String> {
    names::validate_identifier(name)
}

#[factory(Role)]
pub struct RoleFactory;

impl RoleFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Role> {
        create!(Role {
            name: names::normalize_identifier(&fake.unique().word()),
            description: None,
            created_at: laravel::now(),
            updated_at: laravel::now(),
            deleted_at: None,
        })
    }
}
