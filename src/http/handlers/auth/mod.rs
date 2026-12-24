use laravel::prelude::*;

pub mod account;
pub mod home;
pub mod login;
pub mod logout;
pub mod page;
pub mod register;
pub mod tokens;

/// Drop a stored console URL so a member is not sent to a 403 after login.
pub(crate) fn forget_inaccessible_console_intent(session: &Session) {
    let Some(url) = session.get::<String>("url.intended") else {
        return;
    };

    if is_console_url(&url) {
        session.forget("url.intended");
    }
}

fn is_console_url(url: &str) -> bool {
    let path = intended_path(url);
    path == "/console" || path.starts_with("/console/")
}

fn intended_path(url: &str) -> &str {
    let without_fragment = url.split(['?', '#']).next().unwrap_or(url);
    if let Some((_, rest)) = without_fragment.split_once("://") {
        rest.find('/').map(|index| &rest[index..]).unwrap_or("/")
    } else {
        without_fragment
    }
}
