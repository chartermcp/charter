//! Random person names and emails for black-box e2e tests.

use std::sync::atomic::{AtomicU64, Ordering};

use fake::Fake;
use fake::faker::name::en::{FirstName, LastName};

static NEXT: AtomicU64 = AtomicU64::new(1);

/// A generated user identity. The email is unique across parallel tests.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Person {
    /// Display name passed to `users:create`.
    pub name: String,
    /// Unique email passed to `users:create` and `tokens:create`.
    pub email: String,
}

/// Random display name and a unique email. Call once per user.
#[must_use]
pub fn person() -> Person {
    let first: String = FirstName().fake();
    let last: String = LastName().fake();
    let name = format!("{first} {last}");
    let email = unique_email(&first, &last);
    Person { name, email }
}

/// Random display name. Prefer [`person`] when you also need the matching email.
#[must_use]
pub fn person_name() -> String {
    person().name
}

/// Unique email. Prefer [`person`] when you also need the matching name.
#[must_use]
pub fn person_email() -> String {
    person().email
}

fn unique_email(first: &str, last: &str) -> String {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}.{}+{}.{n}@example.com", slug(first), slug(last), std::process::id())
}

fn slug(value: &str) -> String {
    let slug: String = value
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .take(20)
        .collect();
    if slug.is_empty() { String::from("user") } else { slug }
}
