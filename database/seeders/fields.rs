use laravel::db::seeder;
use laravel::model::create;
use serde_json::{Value, json};

use crate::models::Field;

struct Seed {
    name: &'static str,
    field_type: &'static str,
    display_name: &'static str,
    description: &'static str,
    enum_values: Option<Value>,
    relations: Option<Value>,
}

impl Seed {
    fn new(
        name: &'static str,
        field_type: &'static str,
        display_name: &'static str,
        description: &'static str,
    ) -> Self {
        Self {
            name,
            field_type,
            display_name,
            description,
            enum_values: None,
            relations: None,
        }
    }
}

#[seeder]
pub async fn fields() -> laravel::Result<()> {
    let seeds = [
        Seed::new("title", "string", "Title", "Short headline"),
        Seed::new("body", "text", "Body", "Long form content"),
        Seed {
            enum_values: Some(json!(["draft", "published", "archived"])),
            ..Seed::new("status", "enum", "Status", "Publication state")
        },
        Seed::new("published", "boolean", "Published", "Whether the record is public"),
        Seed::new(
            "published_at",
            "datetime",
            "Published at",
            "When the record went public",
        ),
        Seed {
            relations: Some(json!({ "resource": "auth_users", "type": "many-to-one", "name": "author" })),
            ..Seed::new("author_id", "relation", "Author", "The user who wrote the record")
        },
    ];

    let existing = Field::live_names().await?;

    for seed in seeds {
        if existing.iter().any(|name| name == seed.name) {
            continue;
        }

        create!(Field {
            name: seed.name.to_string(),
            field_type: seed.field_type.to_string(),
            display_name: Some(seed.display_name.to_string()),
            description: Some(seed.description.to_string()),
            content_type: Some(seed.field_type.to_string()),
            enum_values: seed.enum_values,
            relations: seed.relations,
        })
        .await?;
    }

    Ok(())
}
