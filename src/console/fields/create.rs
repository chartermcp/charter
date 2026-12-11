use laravel::{
    console::{Console, command},
    model::{create, joined},
};

use crate::events::FieldCreated;
use crate::models::{Field, Resource, ResourceField};
use crate::support::names;

use super::{binding, content_type};

pub struct CreatedFieldInput {
    pub name: String,
    pub field_type: String,
    pub display_name: Option<String>,
    pub description: Option<String>,
    pub content_type: Option<String>,
    pub enum_values: Option<serde_json::Value>,
    pub relations: Option<serde_json::Value>,
}

/// Create a new field.
#[command("fields:create")]
pub async fn create_field(
    #[arg(required = false)] name: Option<String>,
    #[arg(required = false)] content_type: Option<String>,
    #[arg(required = false)] display_name: Option<String>,
    #[arg(required = false)] description: Option<String>,
    console: &mut Console,
) -> laravel::Result<()> {
    let taken_names = Field::live_names().await?;

    let name = match name {
        Some(name) => {
            names::validate_identifier(&name).map_err(laravel::Error::msg)?;
            if taken_names.iter().any(|taken| taken == &name) {
                return Err(laravel::Error::msg(format!("A field named `{name}` already exists")));
            }
            name
        }
        None => {
            console
                .ask("Name of the field")
                .required(true)
                .validate({
                    let taken_names = taken_names.clone();
                    move |name: &String| {
                        names::validate_identifier(name)?;
                        if taken_names.iter().any(|taken| taken == name) {
                            return Err(format!("A field named `{name}` already exists"));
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

    let field_type = content_type.clone().unwrap_or_else(|| String::from("string"));

    let input = CreatedFieldInput {
        name: name.clone(),
        field_type: field_type.clone(),
        display_name: if display_name.is_empty() {
            None
        } else {
            Some(display_name.clone())
        },
        description: if description.is_empty() {
            None
        } else {
            Some(description.clone())
        },
        content_type: content_type.clone(),
        enum_values: enum_values.clone(),
        relations: relations.clone(),
    };

    console.note("Review", "Please review the field details before creating it.");

    console.table(
        [
            "Name",
            "Field Type",
            "Content Type",
            "Display Name",
            "Description",
            "Enum Values",
            "Relations",
        ],
        [[
            input.name,
            input.field_type,
            input.content_type.unwrap_or_default(),
            input.display_name.unwrap_or_default(),
            input.description.unwrap_or_default(),
            input.enum_values.map(|values| values.to_string()).unwrap_or_default(),
            input.relations.map(|values| values.to_string()).unwrap_or_default(),
        ]],
    );

    if !console.confirm("Should the field be created?").default(true).await? {
        return Ok(());
    }

    let field = create!(Field {
        name: name.clone(),
        field_type: field_type,
        display_name: if display_name.is_empty() {
            None
        } else {
            Some(display_name)
        },
        description: if description.is_empty() {
            None
        } else {
            Some(description)
        },
        content_type: content_type,
        enum_values: enum_values,
        relations: relations,
    })
    .await?;

    console.success(format!("Field {name} created successfully"));

    FieldCreated { field: field.clone() }.dispatch().await?;

    maybe_assign_to_resource(&field, console).await?;

    Ok(())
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

    let options: Vec<(laravel::str::Uuid, String, String)> = resources
        .into_iter()
        .map(|resource| {
            let label = format!("{} - {}", resource.name, resource.id);
            (resource.id, resource.name, label)
        })
        .collect();

    let labels: Vec<String> = options.iter().map(|(_, _, label)| label.clone()).collect();

    let choice = console
        .ask("Which resource should this field be assigned to?")
        .required(true)
        .autocomplete({
            let options = options.clone();
            move |input: &str| {
                let input = input.to_lowercase();
                options
                    .iter()
                    .filter(|(_, name, _)| name.to_lowercase().contains(&input))
                    .map(|(_, _, label)| label.clone())
                    .collect()
            }
        })
        .validate({
            let labels = labels.clone();
            move |answer: &String| {
                if labels.iter().any(|label| label == answer) {
                    Ok(())
                } else {
                    Err(String::from("Select a resource from the list."))
                }
            }
        })
        .await?;

    let resource_id = options
        .into_iter()
        .find(|(_, _, label)| label == &choice)
        .map(|(id, _, _)| id)
        .expect("choice was validated against options");

    let resource = Resource::find_live_or_fail(resource_id).await?;
    let binding = binding::ask(console, field, &resource).await?;
    let rule_count = binding.rule_count();

    field
        .resources()
        .attach((
            &resource,
            joined!(ResourceField {
                required: binding.required,
                sortable: binding.sortable,
                searchable: binding.searchable,
                unique: binding.unique,
                default_value: binding.default_value,
                validations: binding.validations,
                generated_from: binding.generated_from,
            }),
        ))
        .await?;

    console.success(format!(
        "Field assigned to resource successfully ({} validation rule{}).",
        rule_count,
        if rule_count == 1 { "" } else { "s" }
    ));

    Ok(())
}
