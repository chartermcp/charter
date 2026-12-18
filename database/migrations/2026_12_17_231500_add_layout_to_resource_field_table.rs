use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_resource_field", |table| {
            table.string("section").length(64).nullable();
            table.integer("position").nullable();
        })
        .await
}
