use laravel::model::{BelongsToMany, Joined, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::{Resource, ResourceField};
use crate::support::ledger::{self, Ledgered, Link};
use crate::support::names;
use crate::support::registry;

#[model(table = "_fields")]
pub struct Field {
    pub id: Uuid,
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<Value>,
    pub relations: Option<Value>,
    #[default]
    pub sensitive: bool,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub deleted_at: Option<Timestamp>,

    #[belongs_to_many]
    pub resources: BelongsToMany<Resource, ResourceField>,
}

impl Field {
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

    /// Live resources this field is bound to, in display order.
    pub async fn bound_resources(&self) -> laravel::Result<Vec<Joined<Resource, ResourceField>>> {
        self.resources()
            .joined()
            .query(|resources| {
                resources
                    .filter(Resource::deleted_at.is_null())
                    .order_by(ResourceField::position)
                    .order_by(Resource::name)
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

    pub async fn detach_from(&self, resource: &Resource) -> laravel::Result<()> {
        self.resources().detach(resource).await?;
        registry::invalidate().await?;
        ledger::record_link(Link::Detached, self, resource).await
    }

    pub async fn detach_all(&self) -> laravel::Result<()> {
        let resources = self.resources().query().get().await?;

        self.resources().sync(&Vec::<Uuid>::new()).await?;
        registry::invalidate().await?;

        for resource in &resources {
            ledger::record_link(Link::Detached, self, resource).await?;
        }

        Ok(())
    }

    /// Live field names, for sync uniqueness checks in console prompts.
    pub async fn live_names() -> laravel::Result<Vec<String>> {
        Self::query().filter(Self::deleted_at.is_null()).pluck(Self::name).await
    }
}

impl Ledgered for Field {
    const TYPE: &'static str = "field";

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.name.clone()
    }
}

#[factory(Field)]
pub struct FieldFactory;

impl FieldFactory {
    fn definition(fake: &mut laravel::model::Faker) -> impl laravel::model::IntoCreate<Field> {
        laravel::model::create!(Field {
            name: names::normalize_identifier(&fake.name()),
            field_type: "string".to_string(),
            display_name: Some(fake.name()),
            description: Some(fake.sentence()),
            content_type: None,
            enum_values: None,
            relations: None,
            sensitive: false,
            created_at: laravel::now(),
            updated_at: laravel::now(),
            deleted_at: None,
        })
    }
}
