use laravel::event::Event;

use crate::models::Resource;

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
