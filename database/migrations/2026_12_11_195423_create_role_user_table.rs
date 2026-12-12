use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_role_user", |table| {
            table
                .foreign_uuid("user_id")
                .references("users")
                .cascade_on_delete();
            table
                .foreign_uuid("role_id")
                .references("_roles")
                .cascade_on_delete();
            table.primary(["user_id", "role_id"]);
        })
        .await
}
