use laravel::model::join_row;
use serde_json::Value;

/// Join row for resource ↔ field bindings.
#[join_row(table = "_resource_field")]
pub struct ResourceField {
    #[default]
    pub required: bool,
    #[default]
    pub sortable: bool,
    #[default]
    pub searchable: bool,
    #[default]
    pub unique: bool,
    pub default_value: Option<Value>,
    pub validations: Option<Value>,
    pub generated_from: Option<Value>,
    pub section: Option<String>,
    pub position: Option<i32>,
}
