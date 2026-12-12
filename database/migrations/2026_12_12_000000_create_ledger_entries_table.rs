use laravel::db::{Driver, Transaction};

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_ledger_entries", |table| {
            table.uuid("id").primary();
            table.string("action").length(100);
            table.jsonb("subject").nullable();
            table.jsonb("object").nullable();
            table.jsonb("scope").nullable();
            table.jsonb("data").default("{}");
            table.jsonb("context").default("{}");
            table.string("idempotency_key").nullable().unique();
            table.timestamp("occurred_at");
            table.timestamp("created_at");

            table.index(["action", "occurred_at"]);
            table.index("occurred_at");
        })
        .await?;

    if tx.driver() != Driver::Postgres {
        return Ok(());
    }

    tx.query("CREATE INDEX _ledger_entries_subject_gin ON _ledger_entries USING gin (subject)")
        .statement()
        .await?;

    tx.query("CREATE INDEX _ledger_entries_object_gin ON _ledger_entries USING gin (object)")
        .statement()
        .await?;

    tx.query("CREATE INDEX _ledger_entries_scope_gin ON _ledger_entries USING gin (scope)")
        .statement()
        .await?;

    tx.query(
        "CREATE FUNCTION _ledger_entries_append_only() RETURNS trigger AS $$ \
         BEGIN RAISE EXCEPTION 'the ledger is append-only'; END; $$ LANGUAGE plpgsql",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE TRIGGER _ledger_entries_no_change BEFORE UPDATE OR DELETE ON _ledger_entries \
         FOR EACH ROW EXECUTE FUNCTION _ledger_entries_append_only()",
    )
    .statement()
    .await?;

    tx.query(
        "CREATE TRIGGER _ledger_entries_no_truncate BEFORE TRUNCATE ON _ledger_entries \
         FOR EACH STATEMENT EXECUTE FUNCTION _ledger_entries_append_only()",
    )
    .statement()
    .await?;

    Ok(())
}
