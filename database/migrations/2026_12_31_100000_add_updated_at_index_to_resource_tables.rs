use laravel::db::{AssertSqlSafe, Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    if tx.driver() != Driver::Postgres {
        return Ok(());
    }

    let statements = tx
        .query(
            "SELECT format('CREATE INDEX ON %s (updated_at DESC NULLS LAST, id) WHERE deleted_at IS NULL', \
             c.oid::regclass) \
             FROM _resources r \
             JOIN pg_class c ON c.oid = to_regclass(quote_ident(r.name)) \
             WHERE r.deleted_at IS NULL AND c.relkind IN ('r', 'p') \
             AND (SELECT count(*) FROM pg_attribute a WHERE a.attrelid = c.oid AND NOT a.attisdropped \
             AND a.attname IN ('id', 'data', 'updated_at', 'deleted_at')) = 4 \
             AND NOT EXISTS (SELECT 1 FROM pg_index i WHERE i.indrelid = c.oid \
             AND pg_get_indexdef(i.indexrelid) LIKE '%(updated_at DESC NULLS LAST, id)%')",
        )
        .select_as::<String>()
        .await?;

    for statement in statements {
        tx.query(AssertSqlSafe(statement)).statement().await?;
    }

    Ok(())
}
