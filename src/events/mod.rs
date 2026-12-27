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

#[derive(Event)]
pub struct WebhookDispatching {
    pub delivery_id: laravel::str::Uuid,
    pub webhook_id: laravel::str::Uuid,
    pub event: String,
}

#[derive(Event)]
pub struct WebhookSucceeded {
    pub delivery_id: laravel::str::Uuid,
    pub webhook_id: laravel::str::Uuid,
    pub status: u16,
}

#[derive(Event)]
pub struct WebhookFailed {
    pub delivery_id: laravel::str::Uuid,
    pub webhook_id: laravel::str::Uuid,
    pub attempt: i32,
    pub error: String,
}

#[derive(Event)]
pub struct WebhookFinalFailure {
    pub delivery_id: laravel::str::Uuid,
    pub webhook_id: laravel::str::Uuid,
    pub error: String,
}
