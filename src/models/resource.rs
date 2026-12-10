use laravel::model::{BelongsToMany, Changes, Draft, Faker, Hooks, IntoCreate, create, factory, model};
use laravel::str::{Str, Uuid};
use laravel::time::Timestamp;

use crate::models::Field;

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

    #[belongs_to_many(table = "_resource_field")]
    pub fields: BelongsToMany<Field>,
}

impl Hooks for Resource {
    async fn creating(resource: &mut Draft<Self>) -> laravel::Result<()> {
        if let Some(name) = resource.get(Resource::name).map(|name| name.ascii().slug()) {
            resource.set(Resource::name, name);
        }

        Ok(())
    }

    async fn updating(&mut self, changes: &Changes<Self>) -> laravel::Result<()> {
        if changes.has(Resource::name) {
            self.name = self.name.ascii().slug();
        }

        Ok(())
    }
}

#[factory(Resource)]
pub struct ResourceFactory;

impl ResourceFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Resource> {
        create!(Resource {
            name: fake.name(),
            description: fake.sentence(),
            enabled: true,
            read_only: false,
            allow_anonymous_access: false,
            created_at: laravel::now(),
            updated_at: laravel::now(),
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
