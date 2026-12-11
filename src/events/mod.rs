use laravel::event::Event;

use crate::models::{Field, Resource};

#[derive(Event)]
pub struct ResourceCreated {
    pub resource: Resource,
}

#[derive(Event)]
pub struct ResourceDeleted {
    pub resource: Resource,
}

#[derive(Event)]
pub struct ResourceEnabled {
    pub resource: Resource,
}

#[derive(Event)]
pub struct ResourceDisabled {
    pub resource: Resource,
}

#[derive(Event)]
pub struct FieldCreated {
    pub field: Field,
}

#[derive(Event)]
pub struct FieldUpdated {
    pub field: Field,
}

#[derive(Event)]
pub struct FieldDeleted {
    pub field: Field,
}
