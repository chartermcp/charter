mod resource;
mod send_webhook;

pub use self::resource::{ProcessResource, ProcessResourceDeleted, create_table};
pub use self::send_webhook::SendWebhook;
