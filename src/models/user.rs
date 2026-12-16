use std::collections::HashSet;

use laravel::auth::social::Provider;
use laravel::auth::{Authenticatable, RememberToken};
use laravel::hash::PasswordHash;
use laravel::model::{BelongsToMany, Faker, IntoCreate, create, factory, model};
use laravel::str::Uuid;
use laravel::time::Timestamp;

use crate::models::{Role, RoleUser};
use crate::support::ledger::{self, Ledgered, Link};
use crate::support::tokens;

#[model]
#[derive(Authenticatable)]
pub struct User {
    pub id: Uuid,
    pub name: String,
    pub email: String,
    pub email_verified_at: Option<Timestamp>,
    #[serde(skip)]
    pub password: Option<PasswordHash>,
    #[serde(skip)]
    pub remember_token: Option<RememberToken>,
    pub provider: Option<Provider>,
    pub provider_id: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,

    #[belongs_to_many]
    pub roles: BelongsToMany<Role, RoleUser>,
}

impl User {
    /// Lowercased emails of every user except `except_id`, for uniqueness checks.
    pub async fn taken_emails(except_id: Option<Uuid>) -> laravel::Result<HashSet<String>> {
        Ok(Self::query()
            .get()
            .await?
            .into_iter()
            .filter(|user| Some(user.id) != except_id)
            .map(|user| user.email.to_lowercase())
            .collect())
    }

    pub async fn ensure_email_available(email: &str, except_id: Option<Uuid>) -> laravel::Result<()> {
        if Self::taken_emails(except_id).await?.contains(email) {
            return Err(laravel::Error::msg(format!("email `{email}` is already taken")));
        }

        Ok(())
    }

    pub async fn live_roles(&self) -> laravel::Result<Vec<Role>> {
        self.roles()
            .query()
            .filter(Role::deleted_at.is_null())
            .order_by(Role::name)
            .get()
            .await
    }

    pub async fn assign_role(&self, role: &Role) -> laravel::Result<()> {
        self.roles().attach(role).await?;
        tokens::forget_user(self.id).await?;
        ledger::record_link(Link::Assigned, role, self).await
    }

    pub async fn remove_role(&self, role: &Role) -> laravel::Result<()> {
        self.roles().detach(role).await?;
        tokens::forget_user(self.id).await?;
        ledger::record_link(Link::Revoked, role, self).await
    }

    pub async fn has_role(&self, name: &str) -> laravel::Result<bool> {
        Ok(self
            .roles()
            .query()
            .filter(Role::deleted_at.is_null() & Role::name.eq(name))
            .count()
            .await?
            > 0)
    }

    pub async fn has_any_role(&self, names: &[&str]) -> laravel::Result<bool> {
        if names.is_empty() {
            return Ok(false);
        }

        let names = names.iter().map(|name| (*name).to_string()).collect::<Vec<_>>();

        Ok(self
            .roles()
            .query()
            .filter(Role::deleted_at.is_null() & Role::name.is_in(names))
            .count()
            .await?
            > 0)
    }
}

impl Ledgered for User {
    const TYPE: &'static str = "user";
    const HIDDEN: &'static [&'static str] = &["password", "remember_token"];

    fn ledger_id(&self) -> String {
        self.id.to_string()
    }

    fn ledger_label(&self) -> String {
        self.email.clone()
    }
}

pub fn normalize_email(email: &str) -> String {
    email.trim().to_lowercase()
}

pub fn validate_user_name(name: &str) -> Result<(), String> {
    let name = name.trim();

    if name.is_empty() {
        return Err(String::from("Name cannot be empty"));
    }

    if name.chars().count() > 255 {
        return Err(String::from("Name cannot exceed 255 characters"));
    }

    if name.chars().any(char::is_control) {
        return Err(String::from("Name cannot contain control characters"));
    }

    Ok(())
}

/// Expects an email already passed through [`normalize_email`].
pub fn validate_user_email(email: &str) -> Result<(), String> {
    if email.is_empty() {
        return Err(String::from("Email cannot be empty"));
    }

    if email.chars().count() > 255 {
        return Err(String::from("Email cannot exceed 255 characters"));
    }

    if is_well_formed_email(email) {
        Ok(())
    } else {
        Err(String::from("Enter a valid email address"))
    }
}

fn is_well_formed_email(email: &str) -> bool {
    if email.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }

    let mut parts = email.split('@');

    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };

    !local.is_empty()
        && local.len() <= 64
        && domain.contains('.')
        && domain
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
}

pub fn validate_user_password(password: &str) -> Result<(), String> {
    let length = password.chars().count();

    if length < 8 {
        return Err(String::from("Password must be at least 8 characters"));
    }

    if length > 128 {
        return Err(String::from("Password cannot exceed 128 characters"));
    }

    Ok(())
}

#[factory(User)]
pub struct UserFactory;

impl UserFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<User> {
        create!(User {
            name: fake.name(),
            email: fake.unique().email(),
            email_verified_at: laravel::now(),
            password: "password",
            provider: None::<Provider>,
            provider_id: None::<String>,
        })
    }

    pub fn unverified(self) -> Self {
        self.state(|user, _| user.email_verified_at(None::<Timestamp>))
    }
}
