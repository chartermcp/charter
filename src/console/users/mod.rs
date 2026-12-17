//! Console commands for managing users.

use std::collections::HashSet;

use laravel::console::{Choice, Console, command};
use laravel::str::Uuid;

use crate::models::{Role, User, normalize_email, validate_user_email, validate_user_name, validate_user_password};

use crate::console::error;

pub mod create;
pub mod list;
pub mod update;
pub mod view;

/// Manage users.
#[command("users")]
pub async fn users(
    #[arg(required = false)] subcommand: Option<String>,
    #[arg(long)] json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = async {
        let subcommand = match subcommand.as_deref() {
            Some(subcommand) => subcommand,
            None => {
                console
                    .choice(
                        "Please select a subcommand:",
                        [
                            Choice::new("create", "Create a new user"),
                            Choice::new("list", "List users"),
                            Choice::new("view", "View a user"),
                            Choice::new("update", "Update a user"),
                        ],
                    )
                    .await?
            }
        };

        match subcommand {
            "list" => error::propagate(list::list_users(json, console).await?)?,
            "create" => error::propagate(create::create_user(None, None, json, console).await?)?,
            "view" => error::propagate(view::view_user(None, json, console).await?)?,
            "update" => error::propagate(update::update_user(None, json, console).await?)?,
            _ => console.error("Invalid subcommand provided."),
        }

        Ok(())
    }
    .await;
    error::exit(console, json, result)
}

pub(super) async fn pick_user_id(console: &mut Console, prompt: &str) -> laravel::Result<Uuid> {
    if !User::query().exists().await? {
        return Err(laravel::Error::msg("no users found"));
    }

    Ok(console
        .search(prompt, |query: String| async move {
            let mut users = User::query();

            if !query.is_empty() {
                users = users.filter(User::email.contains(&query) | User::name.contains(&query));
            }

            let users = users.order_by(User::email).limit(15).get().await?;

            Ok(users
                .into_iter()
                .map(|user| Choice::new(user.id, user.email).hint(user.name)))
        })
        .placeholder("Search by email or name")
        .await?)
}

async fn ask_name(console: &mut Console, default: Option<&str>) -> laravel::Result<String> {
    let prompt = console.ask("Name of the user").required(true);
    let prompt = match default {
        Some(default) => prompt.default(default),
        None => prompt,
    };

    let name = prompt.validate(|name: &String| validate_user_name(name)).await?;

    Ok(name.trim().to_string())
}

/// Normalizes and validates an email argument, rejecting addresses held by another user.
async fn email_from_argument(email: &str, except_id: Option<Uuid>) -> laravel::Result<String> {
    let email = normalize_email(email);
    validate_user_email(&email).map_err(laravel::Error::msg)?;
    User::ensure_email_available(&email, except_id).await?;

    Ok(email)
}

async fn ask_email(console: &mut Console, default: Option<&str>, except_id: Option<Uuid>) -> laravel::Result<String> {
    let taken = User::taken_emails(except_id).await?;

    let prompt = console.ask("Email address").required(true);
    let prompt = match default {
        Some(default) => prompt.default(default),
        None => prompt,
    };

    let email = prompt
        .validate(move |email: &String| validate_available_email(&normalize_email(email), &taken))
        .await?;

    Ok(normalize_email(&email))
}

fn validate_available_email(email: &str, taken: &HashSet<String>) -> Result<(), String> {
    validate_user_email(email)?;

    if taken.contains(email) {
        return Err(format!("the email `{email}` is already taken"));
    }

    Ok(())
}

async fn ask_password(console: &mut Console) -> laravel::Result<String> {
    let password = console
        .password("Password")
        .required(true)
        .validate(|password: &String| validate_user_password(password))
        .await?;

    console
        .password("Confirm password")
        .required(true)
        .validate({
            let password = password.clone();
            move |confirmation: &String| -> Result<(), String> {
                if *confirmation == password {
                    Ok(())
                } else {
                    Err(String::from("passwords do not match"))
                }
            }
        })
        .await?;

    Ok(password)
}

/// Asks which roles the user should hold, re-checking each against the database.
///
/// When none exist, offers to create one and uses it if the user does.
async fn ask_roles(console: &mut Console, current: &[Uuid]) -> laravel::Result<Vec<Role>> {
    let roles = match super::roles::prompt_for_missing_roles(console).await? {
        super::roles::RoleSource::Prompted(roles) => return Ok(roles),
        super::roles::RoleSource::Existing(roles) => roles,
    };

    let choices = roles
        .iter()
        .map(|role| Choice::new(role.id, role.name.as_str()).hint(role.description.as_deref().unwrap_or_default()))
        .collect::<Vec<_>>();

    let selected = console
        .multiselect("Roles", choices)
        .default(current.iter().copied())
        .await?;

    let mut roles = Vec::with_capacity(selected.len());

    for id in selected {
        roles.push(Role::find_live_or_fail(id).await?);
    }

    Ok(roles)
}
