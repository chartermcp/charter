use laravel::model::{BelongsToMany, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;
use serde_json::Value;

use crate::models::Resource;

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
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to_many(table = "_resource_field")]
    pub resources: BelongsToMany<Resource>,
}

#[factory(Field)]
pub struct FieldFactory;

impl FieldFactory {
    fn definition(fake: &mut laravel::model::Faker) -> impl laravel::model::IntoCreate<Field> {
        laravel::model::create!(Field {
            name: fake.name(),
            field_type: "string".to_string(),
            display_name: Some(fake.name()),
            description: Some(fake.sentence()),
            content_type: None,
            enum_values: None,
            relations: None,
            created_at: laravel::now(),
            updated_at: laravel::now(),
        })
    }
}
