use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

use super::fields::AssignedField;
use super::{Charter, listing, lookup, message, to_json};
use crate::actions::resources::{self, NewResource};
use crate::models::Resource;

#[derive(Deserialize, JsonSchema)]
struct CreateResource {
    /// Letters, digits and underscores, starting with a letter. Becomes the data table name.
    name: String,
    /// What the resource holds, up to 500 characters.
    description: Option<String>,
    /// Whether the resource is served. Defaults to true.
    enabled: Option<bool>,
    /// Refuse writes to the resource. Defaults to false.
    read_only: Option<bool>,
    /// Let requests without credentials reach the resource. Defaults to false.
    allow_anonymous_access: Option<bool>,
    /// Fields to create or reuse and attach in this call, including each field's binding rules.
    /// An existing field is attached when its type agrees.
    fields: Option<Vec<AssignedField>>,
}

#[derive(Deserialize, JsonSchema)]
struct ResourceRef {
    /// The resource id or name.
    resource: String,
}

#[tool_router(router = resources_router, vis = "pub(super)")]
impl Charter {
    #[tool(description = "List every resource.", annotations(read_only_hint = true))]
    async fn resources_list(&self) -> CallToolResult {
        self.run(async {
            let mut resources = Resource::all_live().await?;
            resources.sort_by(|a, b| a.name.cmp(&b.name));

            listing("resources", &resources)
        })
        .await
    }

    #[tool(
        description = "Show a resource with the fields attached to it and each field's binding rules.",
        annotations(read_only_hint = true)
    )]
    async fn resources_view(&self, Parameters(ResourceRef { resource }): Parameters<ResourceRef>) -> CallToolResult {
        self.run(async {
            let resource = lookup::resource(&resource).await?;
            let mut fields = resource.fields().joined().get().await?;
            fields.sort_by(|left, right| {
                (left.join.position.is_none(), left.join.position, &left.name).cmp(&(
                    right.join.position.is_none(),
                    right.join.position,
                    &right.name,
                ))
            });

            Ok(json!({ "resource": to_json(&resource)?, "fields": to_json(&fields)? }))
        })
        .await
    }

    #[tool(
        description = "Create a resource and, when you pass fields, create or reuse those fields and attach them with their binding rules. Its data table is created in the background.",
        annotations(destructive_hint = false)
    )]
    async fn resources_create(&self, Parameters(input): Parameters<CreateResource>) -> CallToolResult {
        self.run(async {
            let prepared = match input.fields {
                Some(fields) => {
                    resources::validate_name(&input.name)
                        .await
                        .map_err(laravel::Error::msg)?;

                    Some(super::fields::prepare_fields(&input.name, fields).await?)
                }
                None => None,
            };

            let resource = resources::create(NewResource {
                name: input.name,
                enabled: input.enabled.unwrap_or(true),
                description: input.description,
                read_only: input.read_only.unwrap_or(false),
                allow_anonymous_access: input.allow_anonymous_access.unwrap_or(false),
            })
            .await?;

            if let Some(prepared) = prepared {
                super::fields::attach_prepared(&resource, prepared).await?;
                let fields = resource.fields().joined().get().await?;

                return Ok(json!({ "resource": to_json(&resource)?, "fields": to_json(&fields)? }));
            }

            Ok(json!({ "resource": to_json(&resource)? }))
        })
        .await
    }

    #[tool(
        description = "Enable a resource so it is served.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn resources_enable(&self, Parameters(ResourceRef { resource }): Parameters<ResourceRef>) -> CallToolResult {
        self.set_enabled(&resource, true).await
    }

    #[tool(
        description = "Disable a resource so it is no longer served. Its data is kept.",
        annotations(destructive_hint = false, idempotent_hint = true)
    )]
    async fn resources_disable(&self, Parameters(ResourceRef { resource }): Parameters<ResourceRef>) -> CallToolResult {
        self.set_enabled(&resource, false).await
    }

    #[tool(
        description = "Delete a resource and drop its data table. Its data is lost. Ask the person you are helping before calling this.",
        annotations(destructive_hint = true)
    )]
    async fn resources_delete(&self, Parameters(ResourceRef { resource }): Parameters<ResourceRef>) -> CallToolResult {
        self.run(async {
            let resource = lookup::resource(&resource).await?;
            let deleted = resources::delete(resource.id).await?;

            message(format!("Deleted resource `{}`.", deleted.name))
        })
        .await
    }
}

impl Charter {
    async fn set_enabled(&self, resource: &str, enabled: bool) -> CallToolResult {
        self.run(async {
            let resource = lookup::resource(resource).await?;
            let state = if enabled { "enabled" } else { "disabled" };

            match resources::set_enabled(resource.id, enabled).await? {
                Some(resource) => Ok(json!({ "resource": to_json(&resource)? })),
                None => message(format!("Resource `{}` is already {state}.", resource.name)),
            }
        })
        .await
    }
}
