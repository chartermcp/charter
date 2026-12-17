use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::Charter;
use crate::actions::config::{self, Import, Op};

#[derive(Deserialize, JsonSchema)]
struct ImportConfig {
    /// The TOML text of a Charter config file, as produced by `config_export`.
    toml: String,
    /// Write the changes. Without it nothing is written and the result only previews them.
    apply: Option<bool>,
    /// Also delete resources, fields, bindings and permissions that are missing from the file, and drop
    /// the data tables of deleted resources. Needs `confirm_prune` when applying.
    prune: Option<bool>,
    /// Confirm that `prune` may delete data. Ignored unless `apply` and `prune` are set.
    confirm_prune: Option<bool>,
}

#[tool_router(router = config_router, vis = "pub(super)")]
impl Charter {
    #[tool(
        description = "Export every resource, field, binding and permission as TOML config text.",
        annotations(read_only_hint = true)
    )]
    async fn config_export(&self) -> CallToolResult {
        self.run(async { Ok(json!({ "toml": config::export().await? })) }).await
    }

    #[tool(
        description = "Import TOML config text. By default this only previews the changes; set apply to write them. Pruning deletes data, so ask the person you are helping before applying with prune.",
        annotations(destructive_hint = true)
    )]
    async fn config_import(&self, Parameters(input): Parameters<ImportConfig>) -> CallToolResult {
        self.run(Box::pin(async {
            let apply = input.apply.unwrap_or(false);
            let prune = input.prune.unwrap_or(false);

            if apply && prune && !input.confirm_prune.unwrap_or(false) {
                return Err(laravel::Error::msg(
                    "prune deletes rows and drops their data tables. Set confirm_prune to true to confirm",
                ));
            }

            let import = Import::prepare(&input.toml, "the config text", prune).await?;
            let changes = import
                .plan
                .changes
                .iter()
                .map(|change| {
                    json!({
                        "type": change.subject.kind(),
                        "name": change.subject.label(),
                        "change": change.op.label(),
                    })
                })
                .collect::<Vec<_>>();
            let deletes = import.plan.changes.iter().any(|change| change.op == Op::Delete);

            let applied = apply && !changes.is_empty();

            if applied {
                import.apply().await?;
            }

            Ok(json!({
                "applied": applied,
                "changes": changes,
                "unchanged": import.plan.unchanged,
                "restart_needed": applied && deletes,
            }))
        }))
        .await
    }
}
