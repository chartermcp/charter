//! Self-service account endpoints under `/api/user` and `/api/users`.

use laravel::prelude::*;
use serde_json::json;

use crate::actions::users::{self, UserChanges};
use crate::models::{User, normalize_email, validate_user_email, validate_user_name, validate_user_password};
use crate::support::api::{ApiError, ApiErrors};
use crate::support::auth_gates;
use crate::support::ledger::{self, Source};
use crate::support::tokens::Principal;

#[laravel::input]
#[validate(anyone)]
pub struct SignUp {
    pub name: Option<String>,
    pub email: Option<String>,
    pub password: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
pub struct UpdateProfile {
    pub name: Option<String>,
    pub email: Option<String>,
}

#[laravel::input]
#[validate(anyone)]
pub struct ChangePassword {
    pub current_password: Option<String>,
    pub password: Option<String>,
}

/// Create a new user account when signups are enabled.
pub async fn store(request: Request) -> laravel::Result<Response> {
    if let Err(error) = auth_gates::require_password_mode() {
        return Ok(error.into_response());
    }
    if let Err(error) = auth_gates::require_signup_enabled() {
        return Ok(error.into_response());
    }

    if let Some(response) = reject_non_json_write(&request) {
        return Ok(response);
    }

    let input: SignUp = match request.parse() {
        Ok(input) => input,
        Err(_) => return Ok(ApiError::invalid_json("body must be a JSON object").into_response()),
    };

    let mut errors = Vec::new();

    let name = match input.name.as_deref().map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => match validate_user_name(name) {
            Ok(()) => Some(name.to_string()),
            Err(message) => {
                errors.push(ApiError::validation("invalid", "name", message).pointer("/name"));
                None
            }
        },
        None => {
            errors.push(ApiError::validation("required", "name", "name is required").pointer("/name"));
            None
        }
    };

    let email = match input
        .email
        .as_deref()
        .map(normalize_email)
        .filter(|email| !email.is_empty())
    {
        Some(email) => match validate_user_email(&email) {
            Ok(()) => Some(email),
            Err(message) => {
                errors.push(ApiError::validation("invalid", "email", message).pointer("/email"));
                None
            }
        },
        None => {
            errors.push(ApiError::validation("required", "email", "email is required").pointer("/email"));
            None
        }
    };

    let password = match input.password.as_deref().filter(|password| !password.is_empty()) {
        Some(password) => match validate_user_password(password) {
            Ok(()) => Some(password.to_string()),
            Err(message) => {
                errors.push(ApiError::validation("invalid", "password", message).pointer("/password"));
                None
            }
        },
        None => {
            errors.push(ApiError::validation("required", "password", "password is required").pointer("/password"));
            None
        }
    };

    if !errors.is_empty() {
        return Ok(ApiErrors::from(errors).into_response());
    }

    let name = name.expect("BUG: name is present after required-field checks");
    let email = email.expect("BUG: email is present after required-field checks");
    let password = password.expect("BUG: password is present after required-field checks");

    if let Err(error) = User::ensure_email_available(&email, None).await {
        return Ok(ApiError::conflict(error.to_string()).into_response());
    }

    let roles = match auth_gates::charter().resolve_default_roles().await {
        Ok(roles) => roles,
        Err(error) => return Ok(ApiError::bad_request(error.to_string()).into_response()),
    };

    ledger::source(Source::Api);

    match users::create(&name, &email, &password, &roles).await {
        Ok(user) => Ok((StatusCode::CREATED, Json(user_json(&user).await?)).into_response()),
        Err(error) => Ok(ApiError::bad_request(error.to_string()).into_response()),
    }
}

/// Show the authenticated user's profile.
pub async fn show(request: Request) -> laravel::Result<Response> {
    let user = current_user(&request).await?;
    Ok(Json(user_json(&user).await?).into_response())
}

/// Update the authenticated user's name and/or email.
pub async fn update(request: Request) -> laravel::Result<Response> {
    let user = current_user(&request).await?;

    if let Some(response) = reject_non_json_write(&request) {
        return Ok(response);
    }

    let input: UpdateProfile = match request.parse() {
        Ok(input) => input,
        Err(_) => return Ok(ApiError::invalid_json("body must be a JSON object").into_response()),
    };

    if input.name.is_none() && input.email.is_none() {
        return Ok(ApiError::bad_request("provide name and/or email to update").into_response());
    }

    let mut errors = Vec::new();

    let name = if let Some(name) = input.name.as_deref().map(str::trim) {
        if name.is_empty() {
            errors.push(ApiError::validation("required", "name", "name cannot be empty").pointer("/name"));
            None
        } else if let Err(message) = validate_user_name(name) {
            errors.push(ApiError::validation("invalid", "name", message).pointer("/name"));
            None
        } else {
            Some(name.to_string())
        }
    } else {
        None
    };

    let email = if let Some(email) = input.email.as_deref().map(normalize_email) {
        if email.is_empty() {
            errors.push(ApiError::validation("required", "email", "email cannot be empty").pointer("/email"));
            None
        } else if let Err(message) = validate_user_email(&email) {
            errors.push(ApiError::validation("invalid", "email", message).pointer("/email"));
            None
        } else {
            Some(email)
        }
    } else {
        None
    };

    if !errors.is_empty() {
        return Ok(ApiErrors::from(errors).into_response());
    }

    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    match users::update(
        user.id,
        UserChanges {
            name,
            email,
            ..UserChanges::default()
        },
    )
    .await
    {
        Ok(user) => Ok(Json(user_json(&user).await?).into_response()),
        Err(error) => {
            let message = error.to_string();
            if message.contains("already taken") {
                Ok(ApiError::conflict(message).into_response())
            } else {
                Ok(ApiError::bad_request(message).into_response())
            }
        }
    }
}

/// Change the authenticated user's password.
pub async fn update_password(request: Request) -> laravel::Result<Response> {
    if let Err(error) = auth_gates::require_password_mode() {
        return Ok(error.into_response());
    }

    let mut user = current_user(&request).await?;

    if let Some(response) = reject_non_json_write(&request) {
        return Ok(response);
    }

    let input: ChangePassword = match request.parse() {
        Ok(input) => input,
        Err(_) => return Ok(ApiError::invalid_json("body must be a JSON object").into_response()),
    };

    let mut errors = Vec::new();

    let current = match input
        .current_password
        .as_deref()
        .filter(|password| !password.is_empty())
    {
        Some(password) => Some(password),
        None => {
            errors.push(
                ApiError::validation("required", "current_password", "current password is required")
                    .pointer("/current_password"),
            );
            None
        }
    };

    let password = match input.password.as_deref().filter(|password| !password.is_empty()) {
        Some(password) => match validate_user_password(password) {
            Ok(()) => Some(password),
            Err(message) => {
                errors.push(ApiError::validation("invalid", "password", message).pointer("/password"));
                None
            }
        },
        None => {
            errors.push(ApiError::validation("required", "password", "password is required").pointer("/password"));
            None
        }
    };

    if !errors.is_empty() {
        return Ok(ApiErrors::from(errors).into_response());
    }

    let current = current.expect("BUG: current password is present after required-field checks");
    let password = password.expect("BUG: password is present after required-field checks");

    ledger::source(Source::Api);
    ledger::acting_as(&user).await?;

    match users::change_password(&mut user, current, password).await {
        Ok(()) => Ok(StatusCode::NO_CONTENT.into_response()),
        Err(error) => {
            let message = error.to_string();
            if message.contains("incorrect") {
                Ok(ApiError::validation("invalid", "current_password", message)
                    .pointer("/current_password")
                    .into_response())
            } else {
                Ok(ApiError::bad_request(message).into_response())
            }
        }
    }
}

async fn current_user(request: &Request) -> laravel::Result<User> {
    let principal = Principal::of(request)?;
    User::query()
        .filter(User::id.eq(principal.user_id))
        .first_or_fail()
        .await
}

async fn user_json(user: &User) -> laravel::Result<serde_json::Value> {
    let roles = user.live_roles().await?;
    Ok(json!({
        "id": user.id,
        "name": user.name,
        "email": user.email,
        "email_verified_at": user.email_verified_at,
        "provider": user.provider.as_ref().map(|provider| provider.to_string()),
        "created_at": user.created_at,
        "updated_at": user.updated_at,
        "roles": roles.iter().map(|role| json!({
            "id": role.id,
            "name": role.name,
        })).collect::<Vec<_>>(),
    }))
}

fn reject_non_json_write(request: &Request) -> Option<Response> {
    let has_body = request.content().is_some_and(|body| !body.is_empty());
    if !has_body || is_json_content_type(request) {
        return None;
    }

    Some(ApiError::unsupported_media_type("Content-Type must be application/json").into_response())
}

fn is_json_content_type(request: &Request) -> bool {
    let Some(content_type) = request.header("content-type") else {
        return false;
    };
    let media_type = content_type.split(';').next().unwrap_or(content_type).trim();

    media_type.eq_ignore_ascii_case("application/json") || media_type.to_ascii_lowercase().ends_with("+json")
}
