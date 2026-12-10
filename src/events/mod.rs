use laravel::{event::Event, str::Uuid};

#[derive(Event)]
pub struct ResourceCreated {
    pub id: Uuid,
}

#[derive(Event)]
pub struct ResourceDeleted {
    pub id: Uuid,
}
