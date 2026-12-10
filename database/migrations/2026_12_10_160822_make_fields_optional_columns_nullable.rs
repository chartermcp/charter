use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_fields", |table| {
            table.string("display_name").nullable().change();
            table.string("description").nullable().change();
            table.string("content_type").nullable().change();
            table.json("enum_values").nullable().change();
            table.json("relations").nullable().change();
        })
        .await
}
