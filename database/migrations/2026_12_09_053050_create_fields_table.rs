use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_fields", |table| {
            table.uuid("id").primary();
            table.string("name");
            table.string("field_type");
            table.string("display_name").nullable();
            table.string("description").nullable();
            table.string("content_type").nullable();
            table.json("enum_values").nullable();
            table.json("relations").nullable();
            table.timestamps();
        })
        .await?;

    // many-to-many relationship between resources and fields
    tx.schema()
        .create("_resource_field", |table| {
            table.uuid("resource_id");
            table.uuid("field_id");
            table.primary(["resource_id", "field_id"]);
            table.foreign("resource_id").references("_resources", ["id"]);
            table.foreign("field_id").references("_fields", ["id"]);
        })
        .await
}
