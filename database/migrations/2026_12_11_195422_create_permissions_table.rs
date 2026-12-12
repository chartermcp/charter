use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_permissions", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("role_id")
                .references("_roles")
                .cascade_on_delete();
            table
                .foreign_uuid("resource_id")
                .references("_resources")
                .cascade_on_delete();
            table.string("action").length(16);
            table.jsonb("fields").default("[]");
            table.jsonb("filters").nullable();
            table.jsonb("checks").nullable();
            table.timestamps();

            table.unique(["role_id", "resource_id", "action"]);
            table.index("resource_id");
            table.index("role_id");
        })
        .await
}
