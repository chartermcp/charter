use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .alter("_tokens", |table| {
            table.index("expires_at");
        })
        .await?;

    tx.schema()
        .alter("_role_user", |table| {
            table.index("role_id");
        })
        .await
}
