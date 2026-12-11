use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_resources", |table| {
            table.drop_unique(["name"]);
            table.drop_unique(["name", "deleted_at"]);
            table.drop_index(["name"]);

            table.boolean("enabled").default(true).change();
            table.string("description").length(500).nullable().change();
        })
        .await?;

    let resources_name_unique = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => {
            "CREATE UNIQUE INDEX _resources_name_unique ON _resources (name) WHERE deleted_at IS NULL"
        }
        Driver::MySql | Driver::MariaDb => "CREATE UNIQUE INDEX _resources_name_unique ON _resources (name)",
    };
    tx.query(resources_name_unique).statement().await?;

    let resources_enabled_live = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => {
            "CREATE INDEX _resources_enabled_live_index ON _resources (enabled) WHERE deleted_at IS NULL"
        }
        Driver::MySql | Driver::MariaDb => {
            "CREATE INDEX _resources_enabled_live_index ON _resources (enabled)"
        }
    };
    tx.query(resources_enabled_live).statement().await?;

    tx.schema()
        .alter("_fields", |table| {
            table.timestamp("deleted_at").nullable();
            table.string("name").length(100).change();
            table.index("field_type");
        })
        .await?;

    let fields_name_unique = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => {
            "CREATE UNIQUE INDEX _fields_name_unique ON _fields (name) WHERE deleted_at IS NULL"
        }
        Driver::MySql | Driver::MariaDb => "CREATE UNIQUE INDEX _fields_name_unique ON _fields (name)",
    };
    tx.query(fields_name_unique).statement().await?;

    tx.schema()
        .alter("_resource_field", |table| {
            table.boolean("required").default(false);
            table.boolean("sortable").default(false);
            table.boolean("searchable").default(false);
            table.boolean("unique").default(false);
            table.jsonb("default_value").nullable();
            table.jsonb("validations").nullable();
            table.jsonb("generated_from").nullable();
            table.index("field_id");
        })
        .await?;

    Ok(())
}
