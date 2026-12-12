//! Autocomplete picker shared by every command that asks the user to select a record.

use std::fmt::Display;
use std::sync::Arc;

use laravel::console::Console;

/// One selectable record: the value to return, the text typed input matches, and the text shown.
pub(super) struct Entry<T> {
    value: T,
    search: String,
    label: String,
}

impl<T> Entry<T> {
    /// Shown as `name - id`, matched by `name`.
    pub(super) fn named(value: T, name: impl Into<String>, id: impl Display) -> Self {
        let name = name.into();
        let label = format!("{name} - {id}");

        Self {
            value,
            search: name.to_lowercase(),
            label,
        }
    }

    /// Shown and matched by `label` as a whole.
    pub(super) fn labeled(value: T, label: impl Into<String>) -> Self {
        let label = label.into();

        Self {
            value,
            search: label.to_lowercase(),
            label,
        }
    }
}

impl<T: Copy + Display> Entry<T> {
    /// A record whose value is its id, shown as `name - id`.
    pub(super) fn identified(id: T, name: impl Into<String>) -> Self {
        Self::named(id, name, id)
    }
}

pub(super) async fn pick<T>(
    console: &mut Console,
    prompt: &str,
    noun: &str,
    entries: impl IntoIterator<Item = Entry<T>>,
) -> laravel::Result<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    pick_with_default(console, prompt, noun, entries, None).await
}

/// Ask for one of `entries`, pre-filled with `default` when it matches an entry's value.
pub(super) async fn pick_with_default<T>(
    console: &mut Console,
    prompt: &str,
    noun: &str,
    entries: impl IntoIterator<Item = Entry<T>>,
    default: Option<&T>,
) -> laravel::Result<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    let entries = Arc::new(entries.into_iter().collect::<Vec<_>>());
    let invalid = format!("Select a {noun} from the list.");

    let mut question = console.ask(prompt).required(true);

    if let Some(entry) = default.and_then(|default| entries.iter().find(|entry| entry.value == *default)) {
        question = question.default(entry.label.clone());
    }

    let choice = question
        .autocomplete({
            let entries = Arc::clone(&entries);
            move |input: &str| {
                let input = input.to_lowercase();
                entries
                    .iter()
                    .filter(|entry| entry.search.contains(&input))
                    .map(|entry| entry.label.clone())
                    .collect()
            }
        })
        .validate({
            let entries = Arc::clone(&entries);
            move |answer: &String| {
                if entries.iter().any(|entry| entry.label == *answer) {
                    Ok(())
                } else {
                    Err(invalid.clone())
                }
            }
        })
        .await?;

    Ok(entries
        .iter()
        .find(|entry| entry.label == choice)
        .map(|entry| entry.value.clone())
        .expect("BUG: choice was validated against entries"))
}
