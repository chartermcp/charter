use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("ai_provider_keys", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("user_id")
                .nullable()
                .references("users")
                .cascade_on_delete();
            table.string("name");
            table.string("provider");
            table.text("encrypted_key").nullable();
            table.string("key_prefix").nullable();
            table.boolean("enabled").default(true);
            table.boolean("is_default").default(false);
            table
                .foreign_uuid("created_by")
                .nullable()
                .references("users")
                .null_on_delete();
            table.timestamps();

            table.index("user_id");
        })
        .await?;

    let indexes = match tx.driver() {
        Driver::Postgres | Driver::Sqlite => [
            "CREATE UNIQUE INDEX ai_provider_keys_user_name_unique ON ai_provider_keys (user_id, name) WHERE user_id IS NOT NULL",
            "CREATE UNIQUE INDEX ai_provider_keys_system_name_unique ON ai_provider_keys (name) WHERE user_id IS NULL",
            "CREATE UNIQUE INDEX ai_provider_keys_user_default_unique ON ai_provider_keys (user_id, provider) WHERE user_id IS NOT NULL AND is_default = TRUE AND enabled = TRUE",
            "CREATE UNIQUE INDEX ai_provider_keys_system_default_unique ON ai_provider_keys (provider) WHERE user_id IS NULL AND is_default = TRUE AND enabled = TRUE",
        ],
        Driver::MySql | Driver::MariaDb => [
            "CREATE UNIQUE INDEX ai_provider_keys_user_name_unique ON ai_provider_keys (user_id, name)",
            "CREATE INDEX ai_provider_keys_system_name_index ON ai_provider_keys (name)",
            "CREATE INDEX ai_provider_keys_user_default_index ON ai_provider_keys (user_id, provider)",
            "CREATE INDEX ai_provider_keys_system_default_index ON ai_provider_keys (provider)",
        ],
    };

    for index in indexes {
        tx.query(index).statement().await?;
    }

    Ok(())
}
