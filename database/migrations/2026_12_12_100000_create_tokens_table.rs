use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_tokens", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("user_id")
                .references("users")
                .cascade_on_delete();
            table.string("name");
            table.timestamp("expires_at");
            table.timestamp("revoked_at").nullable();
            table.timestamps();

            table.index("user_id");
        })
        .await
}
