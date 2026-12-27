use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_webhooks", |table| {
            table.uuid("id").primary();
            table.string("name").unique().index();
            table.string("url");
            table.boolean("enabled").default(true);
            table.jsonb("events").default("[]");
            table.string("secret_env").nullable();
            table.jsonb("headers").default("[]");
            table.timestamps();
            table.soft_deletes();

            table.unique(["name", "deleted_at"]);
        })
        .await?;

    tx.schema()
        .create("_webhook_deliveries", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("webhook_id")
                .references("_webhooks")
                .cascade_on_delete();
            table.uuid("event_id").nullable();
            table.string("event").length(100);
            table.jsonb("payload");
            table.string("status").length(20).default("pending");
            table.integer("attempts").default(0);
            table.integer("last_status_code").nullable();
            table.text("last_error").nullable();
            table.timestamps();

            table.index(["webhook_id", "created_at"]);
            table.index("status");
        })
        .await?;

    tx.schema()
        .create("_webhook_delivery_attempts", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("delivery_id")
                .references("_webhook_deliveries")
                .cascade_on_delete();
            table.integer("attempt");
            table.integer("status_code").nullable();
            table.text("error").nullable();
            table.integer("duration_ms");
            table.timestamps();

            table.index(["delivery_id", "attempt"]);
        })
        .await
}
