use std::borrow::Cow;

use laravel::console::{Console, command};

use crate::models::Resource;

use super::yes_no;

/// List resources.
#[command("resources:list")]
pub async fn list_resources(console: &mut Console) -> laravel::Result<()> {
    let resources = Resource::all_live().await?;

    console.table(
        [
            "Name",
            "Enabled",
            "Description",
            "Read Only",
            "Allow Anonymous Access",
            "ID",
        ],
        resources.into_iter().map(|resource| {
            [
                Cow::Owned(resource.name),
                Cow::Borrowed(yes_no(resource.enabled)),
                match resource.description {
                    Some(description) => Cow::Owned(description),
                    None => Cow::Borrowed(""),
                },
                Cow::Borrowed(yes_no(resource.read_only)),
                Cow::Borrowed(yes_no(resource.allow_anonymous_access)),
                Cow::Owned(resource.id.to_string()),
            ]
        }),
    );

    Ok(())
}
