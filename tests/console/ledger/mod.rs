mod history;
mod list;
mod summary;
mod view;

use app::models::LedgerEntry;
use serde_json::{Value, json};

pub async fn entry(action: &str, object: &str, subject: Option<Value>) -> laravel::Result<LedgerEntry> {
    let (kind, label) = object.split_once(':').expect("object is `type:label`");
    let (action, kind, label) = (action.to_string(), kind.to_string(), label.to_string());

    LedgerEntry::factory()
        .state(move |entry, _| {
            entry
                .action(action.clone())
                .subject(subject.clone())
                .object(Some(
                    json!({ "type": kind.clone(), "id": label.clone(), "label": label.clone() }),
                ))
                .scope(Some(json!({ format!("{kind}_id"): label })))
        })
        .create()
        .await
}

pub fn actor(email: &str, roles: &[&str]) -> Option<Value> {
    Some(json!({ "type": "user", "id": "7", "email": email, "roles": roles }))
}
