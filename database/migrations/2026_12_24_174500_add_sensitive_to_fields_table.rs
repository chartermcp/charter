use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_fields", |table| {
            table.boolean("sensitive").default(false);
        })
        .await
}
