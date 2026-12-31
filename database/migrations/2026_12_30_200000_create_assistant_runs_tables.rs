use laravel::db::Transaction;

pub async fn migrate(tx: &mut Transaction<'_>) -> laravel::Result<()> {
    tx.schema()
        .create("_assistant_runs", |table| {
            table.uuid("id").primary();
            // No foreign keys, so totals survive deleted conversations and users...
            table.string("conversation_id").nullable();
            table.uuid("user_id").nullable();
            table.string("provider");
            table.text("model").nullable();

            table.string("status").length(20).default("running");
            table.boolean("stop_requested").default(false);
            table.string("failure_kind").length(30).nullable();
            table.integer("failure_status").nullable();
            table.string("stopped_by").length(30).nullable();
            table.string("finish_reason").length(30).nullable();

            for column in [
                "model_calls",
                "tool_calls",
                "input_tokens",
                "output_tokens",
                "prompt_chars",
                "output_chars",
            ] {
                table.big_integer(column).default(0);
            }
            for column in [
                "cache_read_tokens",
                "cache_write_tokens",
                "reasoning_tokens",
                "duration_ms",
                "time_to_first_token_ms",
            ] {
                table.big_integer(column).nullable();
            }
            table.timestamps();

            table.index("conversation_id");
            table.index("user_id");
            table.index("created_at");
        })
        .await?;

    tx.schema()
        .create("_assistant_tool_calls", |table| {
            table.uuid("id").primary();
            table
                .foreign_uuid("run_id")
                .references("_assistant_runs")
                .cascade_on_delete();
            table.string("tool").length(50);
            table.string("status").length(20);
            table.big_integer("duration_ms").nullable();
            table.timestamps();

            table.index("run_id");
        })
        .await
}
