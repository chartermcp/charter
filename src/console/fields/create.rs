use std::sync::Arc;

use laravel::console::{Console, command};

use crate::actions::fields::{self, FieldInput};
use crate::models::{Field, Resource};
use crate::support::names;

use super::{binding, content_type};
use crate::console::resources::pick_resource_id;

use crate::console::error::{self, CliError, Code};

/// Create a new field.
#[command("fields:create")]
pub async fn create_field(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] content_type: Option<String>,
    #[arg(required = false)] display_name: Option<String>,
    #[arg(required = false)] description: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let taken_names = Arc::new(Field::live_names().await?);

        let name = match name {
            Some(name) => {
                names::validate_identifier(&name).map_err(laravel::Error::msg)?;
                if taken_names.iter().any(|taken| taken == &name) {
                    return Err(
                        CliError::new(Code::DbConflict, format!("a field named `{name}` already exists"))
                            .next_step("Choose another name, or view the existing record.")
                            .into(),
                    );
                }
                name
            }
            None => {
                console
                    .ask("Name of the field")
                    .required(true)
                    .validate({
                        let taken_names = Arc::clone(&taken_names);
                        move |name: &String| {
                            names::validate_identifier(name)?;
                            if taken_names.iter().any(|taken| taken == name) {
                                return Err(format!("a field named `{name}` already exists"));
                            }
                            Ok(())
                        }
                    })
                    .await?
            }
        };

        let content_type = match content_type {
            Some(value) => content_type::parse_arg(Some(value))?,
            None => content_type::ask(console, None).await?,
        };

        let display_name = match display_name {
            Some(display_name) => display_name,
            None => {
                console
                    .ask("Display name")
                    .required(false)
                    .default(name.clone())
                    .await?
            }
        };

        let description = match description {
            Some(description) => description,
            None => console.ask("Description of the field").required(false).await?,
        };

        let enum_values = if content_type.as_deref() == Some("enum") {
            Some(content_type::ask_enum_values(console, None).await?)
        } else {
            None
        };

        let relations = if content_type.as_deref() == Some("relation") {
            Some(content_type::ask_relations(console, None).await?)
        } else {
            None
        };

        let sensitive = super::ask_sensitive(console, content_type.as_deref(), false).await?;

        let field_type = content_type.clone().unwrap_or_else(|| String::from("string"));
        let display_name = if display_name.is_empty() {
            None
        } else {
            Some(display_name)
        };
        let description = if description.is_empty() {
            None
        } else {
            Some(description)
        };

        console.note("Review", "Please review the field details before creating it.");

        let enum_values_display = enum_values.as_ref().map_or_default(std::string::ToString::to_string);
        let relations_display = relations.as_ref().map_or_default(std::string::ToString::to_string);

        console.table(
            [
                "Name",
                "Field Type",
                "Content Type",
                "Display Name",
                "Description",
                "Enum Values",
                "Relations",
                "Sensitive",
            ],
            [[
                name.as_str(),
                field_type.as_str(),
                content_type.as_deref().unwrap_or(""),
                display_name.as_deref().unwrap_or(""),
                description.as_deref().unwrap_or(""),
                enum_values_display.as_str(),
                relations_display.as_str(),
                super::yes_no(sensitive),
            ]],
        );

        if !console.confirm("Should the field be created?").default(true).await? {
            return Ok(());
        }

        let field = fields::create(FieldInput {
            name,
            content_type,
            display_name,
            description,
            enum_values,
            relations,
            sensitive,
        })
        .await?;

        console.success(format!("Field {} created successfully", field.name));

        maybe_assign_to_resource(&field, console).await?;

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

async fn maybe_assign_to_resource(field: &Field, console: &mut Console) -> laravel::Result<()> {
    let resources = Resource::all_live().await?;

    if resources.is_empty() {
        return Ok(());
    }

    if !console
        .confirm("Assign this field to a resource?")
        .default(false)
        .await?
    {
        return Ok(());
    }

    let resource_id = pick_resource_id(console, "Which resource should this field be assigned to?", resources).await?;
    let resource = Resource::find_live_or_fail(resource_id).await?;
    let binding = binding::ask(console, field, &resource).await?;
    let rule_count = binding.rule_count();

    fields::attach(field, &resource, binding).await?;

    console.success(format!(
        "Field assigned to resource successfully ({} validation rule{}).",
        rule_count,
        if rule_count == 1 { "" } else { "s" }
    ));

    Ok(())
}
