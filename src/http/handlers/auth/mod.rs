use laravel::prelude::*;
use laravel::validation::InvalidInput;

use crate::actions::users::UserError;

pub mod account;
pub mod home;
pub mod login;
pub mod logout;
pub mod page;
pub mod register;
pub mod tokens;

/// Turn a refusal the user can correct into a validation error on its form field.
pub(crate) fn form_error(error: laravel::Error) -> laravel::Error {
    let Some(field) = error.downcast_ref::<UserError>().and_then(UserError::field) else {
        return error;
    };

    let mut errors = InvalidInput::new();
    errors.add(field, error.to_string());
    errors.into()
}

/// Drop a stored console URL so a member is not sent to a 403 after login.
pub(crate) fn forget_inaccessible_console_intent(session: &Session) {
    let Some(url) = session.get::<String>("url.intended") else {
        return;
    };

    if is_console_url(&url) {
        session.forget("url.intended");
    }
}

/// Keep a docs return path so SSO login can send the user back to Try it.
pub(crate) fn remember_docs_intent(session: &Session, intended: &str) {
    if let Some(path) = docs_return_path(intended) {
        session.put("url.intended", path);
    }
}

fn docs_return_path(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.contains("://") || trimmed.starts_with("//") || trimmed.contains("..") {
        return None;
    }
    let path = intended_path(trimmed);
    if path == "/docs" || path.starts_with("/docs/") {
        Some(path.to_string())
    } else {
        None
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
