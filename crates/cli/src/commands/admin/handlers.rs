use db::auth::{AdminIdentities, Admins, CreateAdmin};
use server::password;

use super::Partial;
use super::json::{AdminCreated, AdminDeleted, AdminListItem, IdentityLinked, IdentityRef};
use crate::{interactive, output};

pub(super) async fn handle_create(
    admins: &Admins,
    json: bool,
    email: Option<String>,
    name: Option<String>,
    password: Option<&str>,
) -> crate::Result<()> {
    // `argon2::password_hash::Error` is `no_std` and so doesn't
    // implement `std::error::Error`; carry its message across.
    let password_hash = password
        .map(|p| {
            password::hash(p)
                .map_err(|err| crate::CliError::new(crate::Code::AuthHashFailed, err.to_string()))
        })
        .transpose()?;

    let given = Partial { email, name };
    let (email, name) = match given.complete() {
        Ok(both) => both,
        Err(given) if interactive::available(json) => {
            let (mut reader, mut writer) = interactive::streams();
            given.prompt(&mut reader, &mut writer)?
        }
        Err(given) => return Err(interactive::missing(given.missing_arg(), json)),
    };

    let row = admins
        .create(CreateAdmin {
            name,
            email,
            password_hash,
        })
        .await
        .map_err(crate::CliError::from)?;

    note(
        json,
        format_args!(
            "Created admin `{}`. Their first sign-in with a verified \
             `{}` claims this row.",
            row.name, row.email
        ),
    )?;
    if json {
        crate::json::print(&AdminCreated {
            id: row.id,
            email: &row.email,
            name: &row.name,
            disabled: row.disabled,
        })
    } else {
        output::result(format_args!("{}", row.id))
    }
}

pub(super) async fn handle_list(
    admins: &Admins,
    identities: &AdminIdentities,
    json: bool,
) -> crate::Result<()> {
    let rows = admins.list().await.map_err(crate::CliError::from)?;
    let mut listed = Vec::with_capacity(rows.len());
    for row in rows {
        let linked = identities
            .list_for_admin(row.id)
            .await
            .map_err(crate::CliError::from)?;
        listed.push((row, linked));
    }

    if json {
        let payload: Vec<AdminListItem<'_>> = listed
            .iter()
            .map(|(row, linked)| AdminListItem {
                id: row.id,
                email: &row.email,
                name: &row.name,
                disabled: row.disabled,
                identities: linked
                    .iter()
                    .map(|identity| IdentityRef {
                        issuer: &identity.issuer,
                        subject: &identity.subject,
                    })
                    .collect(),
            })
            .collect();
        return crate::json::print(&payload);
    }

    if listed.is_empty() {
        output::status(format_args!(
            "No admins. Create one with `charter admin create`."
        ))?;
        return Ok(());
    }
    for (row, linked) in listed {
        let state = if row.disabled { "disabled" } else { "enabled" };
        let bindings = if linked.is_empty() {
            "unclaimed".to_owned()
        } else {
            linked
                .iter()
                .map(|i| format!("{}#{}", i.issuer, i.subject))
                .collect::<Vec<_>>()
                .join(",")
        };
        output::result(format_args!(
            "{}\t{}\t{}\t{}\t{}",
            row.id, row.email, row.name, state, bindings
        ))?;
    }
    Ok(())
}

pub(super) async fn handle_set_disabled(
    admins: &Admins,
    json: bool,
    email: &str,
    disabled: bool,
) -> crate::Result<()> {
    let row = require_admin(admins, email).await?;
    admins
        .set_disabled(row.id, disabled)
        .await
        .map_err(crate::CliError::from)?;
    let verb = if disabled { "Disabled" } else { "Enabled" };
    note(json, format_args!("{verb} `{email}`."))?;
    if json {
        crate::json::print(&AdminCreated {
            id: row.id,
            email: &row.email,
            name: &row.name,
            disabled,
        })?;
    }
    Ok(())
}

pub(super) async fn handle_link(
    admins: &Admins,
    identities: &AdminIdentities,
    json: bool,
    email: &str,
    issuer: &str,
    subject: &str,
) -> crate::Result<()> {
    let row = require_admin(admins, email).await?;
    identities
        .link(db::auth::LinkAdminIdentity {
            admin_id: row.id,
            issuer: issuer.to_owned(),
            subject: subject.to_owned(),
            email: row.email.clone(),
        })
        .await
        .map_err(crate::CliError::from)?;
    note(
        json,
        format_args!("Linked {issuer}#{subject} to `{email}`."),
    )?;
    if json {
        crate::json::print(&IdentityLinked {
            email,
            issuer,
            subject,
        })?;
    }
    Ok(())
}

pub(super) async fn handle_unlink(
    identities: &AdminIdentities,
    json: bool,
    issuer: &str,
    subject: &str,
) -> crate::Result<()> {
    let removed = identities
        .unlink(issuer, subject)
        .await
        .map_err(crate::CliError::from)?;
    if !removed {
        return Err(crate::CliError::not_found(
            format!("no identity bound for {issuer}#{subject}"),
            "charter admin ls",
        ));
    }
    note(json, format_args!("Unlinked {issuer}#{subject}."))?;
    if json {
        crate::json::print(&IdentityRef { issuer, subject })?;
    }
    Ok(())
}

pub(super) async fn handle_delete(admins: &Admins, json: bool, email: &str) -> crate::Result<()> {
    let row = require_admin(admins, email).await?;
    admins.delete(row.id).await.map_err(crate::CliError::from)?;
    note(
        json,
        format_args!("Deleted `{email}` and all of its identity bindings."),
    )?;
    if json {
        crate::json::print(&AdminDeleted {
            id: row.id,
            email: &row.email,
        })?;
    }
    Ok(())
}

/// Look up by email, turning "no such admin" into a clear error rather than a
/// silent no-op.
async fn require_admin(admins: &Admins, email: &str) -> crate::Result<db::auth::AdminRow> {
    admins
        .find_by_email(email)
        .await
        .map_err(crate::CliError::from)?
        .ok_or_else(|| {
            crate::CliError::not_found(format!("no admin with email `{email}`"), "charter admin ls")
        })
}

/// Progress prose, suppressed under `--json` since stdout there is pure JSON.
fn note(json: bool, args: std::fmt::Arguments<'_>) -> crate::Result<()> {
    if json {
        return Ok(());
    }
    output::status(args)
}
