use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("ai_settings", |table| {
            table.integer("id").primary();
            table.boolean("enabled").default(true);
            table.timestamps();
        })
        .await?;

    tx.query("INSERT INTO ai_settings (id, enabled, created_at, updated_at) VALUES (1, TRUE, CURRENT_TIMESTAMP, CURRENT_TIMESTAMP)")
        .statement()
        .await?;

    tx.query("ALTER TABLE ai_settings ADD CONSTRAINT ai_settings_singleton CHECK (id = 1)")
        .statement()
        .await?;

    Ok(())
}
