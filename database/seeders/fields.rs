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
    sensitive: bool,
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
            sensitive: false,
        }
    }

    fn sensitive(mut self) -> Self {
        self.sensitive = true;
        self
    }

    fn choice(name: &'static str, display_name: &'static str, description: &'static str, values: Value) -> Self {
        Self {
            enum_values: Some(values),
            ..Self::new(name, "enum", display_name, description)
        }
    }

    fn relation(
        name: &'static str,
        display_name: &'static str,
        description: &'static str,
        resource: &'static str,
        relation_name: &'static str,
    ) -> Self {
        Self {
            relations: Some(json!({ "resource": resource, "type": "many-to-one", "name": relation_name })),
            ..Self::new(name, "relation", display_name, description)
        }
    }
}

/// Every field the seeded resources draw from. Bindings to resources live in `resources.rs`.
#[seeder]
pub async fn fields() -> laravel::Result<()> {
    let seeds = [
        // Articles
        Seed::new("title", "string", "Title", "Short headline"),
        Seed::new("slug", "string", "Slug", "URL-safe identifier"),
        Seed::new("body", "text", "Body", "Long form content"),
        Seed::choice(
            "status",
            "Status",
            "Publication state",
            json!(["draft", "published", "archived"]),
        ),
        Seed::new("published", "boolean", "Published", "Whether the record is public"),
        Seed::new(
            "published_at",
            "datetime",
            "Published at",
            "When the record went public",
        ),
        Seed::relation(
            "author_id",
            "Author",
            "The user who wrote the record",
            "auth_users",
            "author",
        ),
        Seed::new("view_count", "number", "Views", "How many times the record was read"),
        // Products
        Seed::new("name", "string", "Name", "Display name"),
        Seed::new("sku", "string", "SKU", "Stock keeping unit"),
        Seed::new("summary", "text", "Summary", "Short marketing copy"),
        Seed::new("price", "number", "Price", "Unit price in dollars"),
        Seed::new("stock", "number", "Stock", "Units on hand"),
        Seed::choice(
            "category",
            "Category",
            "Catalog section",
            json!(["electronics", "apparel", "home", "toys", "books"]),
        ),
        Seed::new("active", "boolean", "Active", "Whether the product is on sale"),
        Seed::new("metadata", "json", "Metadata", "Free-form attributes"),
        // Customers
        Seed::new("full_name", "string", "Full name", "Customer's legal name"),
        Seed::new("email", "string", "Email", "Contact email address"),
        Seed::new("phone", "string", "Phone", "Contact phone number").sensitive(),
        Seed::new("website", "string", "Website", "Company website"),
        Seed::new("country_code", "string", "Country", "ISO 3166 alpha-2 code"),
        Seed::choice(
            "tier",
            "Tier",
            "Support tier",
            json!(["bronze", "silver", "gold", "platinum"]),
        ),
        Seed::new(
            "marketing_opt_in",
            "boolean",
            "Marketing opt-in",
            "Whether the customer accepts marketing email",
        ),
        Seed::relation(
            "account_manager_id",
            "Account manager",
            "The user who owns the account",
            "auth_users",
            "account_manager",
        ),
        // Orders
        Seed::new("reference", "string", "Reference", "Order reference code"),
        Seed::relation(
            "customer_id",
            "Customer",
            "The customer who placed the order",
            "customers",
            "customer",
        ),
        Seed::choice(
            "order_status",
            "Order status",
            "Fulfilment state",
            json!(["pending", "paid", "shipped", "delivered", "cancelled"]),
        ),
        Seed::new("total", "number", "Total", "Order total in dollars"),
        Seed::new(
            "discount_percent",
            "number",
            "Discount",
            "Percentage taken off the total",
        ),
        Seed::new("placed_at", "datetime", "Placed at", "When the order was placed"),
        Seed::new("paid", "boolean", "Paid", "Whether payment cleared"),
        Seed::new("notes", "text", "Notes", "Internal remarks"),
        // Tickets
        Seed::new("subject", "string", "Subject", "What the ticket is about"),
        Seed::new("details", "text", "Details", "Full problem description"),
        Seed::choice(
            "priority",
            "Priority",
            "How urgent the ticket is",
            json!(["low", "medium", "high", "urgent"]),
        ),
        Seed::relation(
            "assignee_id",
            "Assignee",
            "The user working the ticket",
            "auth_users",
            "assignee",
        ),
        Seed::new("due_at", "datetime", "Due at", "When a response is owed"),
        Seed::new("estimate_hours", "number", "Estimate", "Expected effort in hours"),
        Seed::new("tags", "json", "Tags", "Labels attached to the ticket"),
        Seed::new("resolved", "boolean", "Resolved", "Whether the ticket is closed"),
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
            sensitive: seed.sensitive,
        })
        .await?;
    }

    Ok(())
}
