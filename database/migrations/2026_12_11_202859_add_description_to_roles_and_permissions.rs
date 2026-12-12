use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_roles", |table| {
            table.string("description").length(500).nullable();
        })
        .await?;

    tx.schema()
        .alter("_permissions", |table| {
            table.string("description").length(500).nullable();
        })
        .await
}
