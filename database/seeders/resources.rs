use fastrand::Rng;
use laravel::db::seeder;
use laravel::model::create;

use super::bindings;
use crate::actions::fields::attach;
use crate::jobs::create_table;
use crate::models::{Field, Resource};

struct Seed {
    name: &'static str,
    description: &'static str,
    read_only: bool,
    fields: [&'static str; 8],
}

/// A field that `generated_from` reads must come before the field that uses it.
const RESOURCES: [Seed; 5] = [
    Seed {
        name: "articles",
        description: "Blog posts and news",
        read_only: false,
        fields: [
            "title",
            "slug",
            "body",
            "status",
            "published",
            "published_at",
            "author_id",
            "view_count",
        ],
    },
    Seed {
        name: "products",
        description: "Items in the catalog",
        read_only: false,
        fields: [
            "name", "sku", "summary", "price", "stock", "category", "active", "metadata",
        ],
    },
    Seed {
        name: "customers",
        description: "People and companies that buy",
        read_only: false,
        fields: [
            "full_name",
            "email",
            "phone",
            "website",
            "country_code",
            "tier",
            "marketing_opt_in",
            "account_manager_id",
        ],
    },
    Seed {
        name: "orders",
        description: "Placed orders, which are never edited",
        read_only: true,
        fields: [
            "reference",
            "customer_id",
            "order_status",
            "total",
            "discount_percent",
            "placed_at",
            "paid",
            "notes",
        ],
    },
    Seed {
        name: "tickets",
        description: "Support requests",
        read_only: false,
        fields: [
            "subject",
            "details",
            "priority",
            "assignee_id",
            "due_at",
            "estimate_hours",
            "tags",
            "resolved",
        ],
    },
];

/// Names of the seeded resources, in an order where relations only point at earlier ones.
pub(super) fn names() -> impl Iterator<Item = &'static str> {
    RESOURCES.iter().map(|seed| seed.name)
}

/// Create the sample resources with their data tables, and bind each one's fields with random flags,
/// defaults, and validation rules.
#[seeder]
pub async fn resources() -> laravel::Result<()> {
    crate::support::ledger::mute();
    super::fields().await?;

    let mut rng = Rng::new();

    for seed in RESOURCES {
        let resource = match Resource::query()
            .filter(Resource::deleted_at.is_null() & Resource::name.eq(seed.name))
            .first()
            .await?
        {
            Some(resource) => resource,
            None => {
                create!(Resource {
                    name: seed.name.to_string(),
                    description: Some(seed.description.to_string()),
                    enabled: true,
                    read_only: seed.read_only,
                    allow_anonymous_access: false,
                })
                .await?
            }
        };

        create_table(&resource.name).await?;

        let mut bound = resource
            .fields()
            .query()
            .get()
            .await?
            .into_iter()
            .map(|field| field.name)
            .collect::<Vec<_>>();

        for name in seed.fields {
            if bound.iter().any(|bound| bound == name) {
                continue;
            }

            let field = Field::find_live_by_name_or_fail(name).await?;

            attach(&field, &resource, bindings::binding(&field, &bound, &mut rng)).await?;
            bound.push(field.name);
        }
    }

    Ok(())
}
