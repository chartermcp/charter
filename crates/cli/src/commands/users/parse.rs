use clap::Parser;

use super::{UsersArgs, UsersCommand};

#[derive(clap::Parser, Debug)]
struct OnlyUsers {
    #[command(flatten)]
    args: UsersArgs,
}

fn parse(argv: &[&str]) -> UsersArgs {
    OnlyUsers::try_parse_from(argv).expect("parse").args
}

#[test]
fn the_derive_is_well_formed() {
    <UsersArgs as clap::Args>::augment_args(clap::Command::new("users")).debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["users", "ls"]).command,
        UsersCommand::List { .. }
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["users", "list"]).command,
        UsersCommand::List { .. }
    ));
}

#[test]
fn show_alias_resolves_to_view() {
    let args = parse(&["users", "show", "jane@example.com"]);
    assert!(matches!(
        args.command,
        UsersCommand::View { email } if email == "jane@example.com"
    ));
}

#[test]
fn create_missing_email_under_json_is_an_error() {
    let args = parse(&["users", "create"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.summary().contains("--email"), "{err}");
    assert!(err.next_steps()[0].contains("--json"), "{err}");
}

#[test]
fn create_missing_name_under_json_names_the_name_flag() {
    let args = parse(&["users", "create", "--email", "jane@example.com"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert!(err.summary().contains("--name"), "{err}");
}

#[test]
fn a_fully_specified_create_passes_json_preflight() {
    let args = parse(&[
        "users",
        "create",
        "--email",
        "jane@example.com",
        "--name",
        "Jane Doe",
        "--role",
        "editor",
    ]);

    args.preflight(true).expect("complete");
}

#[test]
fn create_with_a_password_passes_preflight() {
    let args = parse(&[
        "users",
        "create",
        "--email",
        "jane@example.com",
        "--name",
        "Jane Doe",
        "--password",
        "hunter2",
    ]);

    args.preflight(true).expect("password is not prompted");
}

#[test]
fn delete_without_yes_is_refused_before_any_database_work() {
    let args = parse(&["users", "delete", "jane@example.com"]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn delete_with_yes_passes_preflight() {
    let args = parse(&["users", "delete", "jane@example.com", "--yes"]);

    args.preflight(false).expect("confirmed");
}

#[test]
fn update_with_no_changes_is_refused() {
    let args = parse(&["users", "update", "jane@example.com"]);

    let err = args.preflight(false).expect_err("nothing to update");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
}

#[test]
fn role_and_clear_role_conflict() {
    let err = OnlyUsers::try_parse_from([
        "users",
        "update",
        "jane@example.com",
        "--role",
        "editor",
        "--clear-role",
    ])
    .expect_err("conflict");
    assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn a_zero_limit_is_rejected() {
    let err = OnlyUsers::try_parse_from(["users", "ls", "--limit", "0"]).expect_err("limit");
    assert_eq!(err.kind(), clap::error::ErrorKind::ValueValidation);
}
