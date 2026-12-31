use laravel::model::{BelongsToMany, Changes, Draft, Faker, Hooks, IntoCreate, Joined, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Field, ResourceField};
use crate::support::ledger::Ledgered;
use crate::support::names;

#[model(table = "_resources", hooks)]
pub struct Resource {
    pub id: Uuid,
    pub name: String,
    pub description: Option<String>,
    #[default]
    pub enabled: bool,
    #[default]
    pub read_only: bool,
    #[default]
    pub allow_anonymous_access: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,

    #[belongs_to_many]
    pub fields: BelongsToMany<Field, ResourceField>,
}

impl Resource {
    pub async fn all_live() -> laravel::Result<Vec<Self>> {
        Self::query()
            .filter(Self::deleted_at.is_null())
            .order_by(Self::name)
            .get()
            .await
    }

    pub async fn find_live_or_fail(id: Uuid) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::id.eq(id))
            .first_or_fail()
            .await
    }

    pub async fn find_live_by_name_or_fail(name: &str) -> laravel::Result<Self> {
        Self::query()
            .filter(Self::deleted_at.is_null() & Self::name.eq(name))
            .first_or_fail()
            .await
    }

    /// Live fields bound to this resource, in display order.
    pub async fn bound_fields(&self) -> laravel::Result<Vec<Joined<Field, ResourceField>>> {
        self.fields()
            .joined()
            .query(|fields| {
                fields
                    .filter(Field::deleted_at.is_null())
                    .order_by(ResourceField::position)
                    .order_by(Field::name)
            })
            .get()
            .await
    }

    pub async fn soft_delete(&mut self) -> laravel::Result<()> {
        laravel::model::update!(self {
            deleted_at: Some(laravel::now())
        })
        .await?;
        Ok(())
    }
}

impl Ledgered for Resource {
    const TYPE: &'static str = "resource";

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }
}

impl Hooks for Resource {
    async fn creating(resource: &mut Draft<Self>) -> laravel::Result<()> {
        if let Some(name) = resource
            .get(Resource::name)
            .map(|name| names::normalize_identifier(name))
        {
            resource.set(Resource::name, name);
        }

        Ok(())
    }

    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if changes.has(Resource::name) {
            self.name = names::normalize_identifier(&self.name);
        }

        Ok(())
    }
}

#[factory(Resource)]
pub struct ResourceFactory;

impl ResourceFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Resource> {
        create!(Resource {
            name: names::normalize_identifier(&fake.name()),
            description: fake.sentence(),
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            created_at: laravel::now(),
            updated_at: laravel::now(),
            deleted_at: None,
        })
    }

    pub fn enabled(self) -> Self {
        self.state(|resource, _| resource.enabled(true))
    }

    pub fn disabled(self) -> Self {
        self.state(|resource, _| resource.enabled(false))
    }

    pub fn read_only(self) -> Self {
        self.state(|resource, _| resource.read_only(true))
    }
}
