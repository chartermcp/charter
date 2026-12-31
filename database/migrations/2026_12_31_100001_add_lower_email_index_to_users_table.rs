use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    // Not unique, so emails stored before normalization that differ only by case don't block it...
    tx.query("CREATE INDEX users_lower_email_index ON users (lower(email))")
        .statement()
        .await?;

    Ok(())
}
