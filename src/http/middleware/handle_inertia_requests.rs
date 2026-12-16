use laravel::inertia::{self, Props, props};
use laravel::prelude::*;
use serde::Serialize;

use crate::models::User;
use crate::support::auth_gates;

pub struct HandleInertiaRequests;

#[derive(Serialize)]
struct SharedUser {
    id: laravel::str::Uuid,
    name: String,
    email: String,
}

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        let charter = auth_gates::charter();
        let user: Option<User> = request.user().await?;
        let shared_user = user.as_ref().map(|user| SharedUser {
            id: user.id,
            name: user.name.clone(),
            email: user.email.clone(),
        });

        Ok(props! {
            name => laravel::config().app.name.clone(),
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
            auth => props! {
                user => shared_user,
                authMode => charter.auth_mode()?.as_str(),
                allowSignup => charter.allows_signup() && charter.allows_password_auth()?,
                ssoProviders => if charter.allows_sso()? {
                    auth_gates::configured_sso_providers()
                } else {
                    Vec::<&str>::new()
                },
            },
        })
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
