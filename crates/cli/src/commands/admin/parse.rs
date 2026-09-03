use std::io::Cursor;

use super::*;

fn input(text: &str) -> Cursor<Vec<u8>> {
    Cursor::new(text.as_bytes().to_vec())
}

/// Standalone parser to exercise the derive without the whole `charter`
/// command tree in the way.
#[derive(clap::Parser, Debug)]
struct OnlyAdmin {
    #[command(flatten)]
    args: AdminArgs,
}

fn parse(argv: &[&str]) -> AdminArgs {
    <OnlyAdmin as clap::Parser>::try_parse_from(argv)
        .expect("parse")
        .args
}

#[test]
fn the_derive_is_well_formed() {
    <AdminArgs as clap::Args>::augment_args(clap::Command::new("admin")).debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["admin", "ls"]).command,
        AdminCommand::List
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["admin", "list"]).command,
        AdminCommand::List
    ));
}

#[test]
fn missing_arg_names_the_first_absent_one() {
    assert_eq!(Partial::default().missing_arg(), "--email");
    assert_eq!(
        Partial {
            email: Some("jane@example.com".to_owned()),
            ..Partial::default()
        }
        .missing_arg(),
        "--name"
    );
}

#[test]
fn a_complete_command_line_needs_no_prompting() {
    let given = Partial {
        email: Some("jane@example.com".to_owned()),
        name: Some("Jane Doe".to_owned()),
    };

    let (email, name) = given.complete().expect("nothing left to ask");

    assert_eq!(email, "jane@example.com");
    assert_eq!(name, "Jane Doe");
}

#[test]
fn the_wizard_asks_for_the_email_and_name() {
    let mut out = Vec::new();

    let (email, name) = Partial::default()
        .prompt(&mut input("jane@example.com\nJane Doe\n"), &mut out)
        .unwrap();

    assert_eq!(email, "jane@example.com");
    assert_eq!(name, "Jane Doe");
}

#[test]
fn the_wizard_reprompts_an_address_that_is_not_an_email() {
    let mut out = Vec::new();

    let (email, _) = Partial::default()
        .prompt(&mut input("jane\njane@example.com\nJane Doe\n"), &mut out)
        .unwrap();

    assert_eq!(email, "jane@example.com");
    assert!(!String::from_utf8(out).unwrap().is_empty());
}

/// A password must never be asked for: these prompts echo.
#[test]
fn the_wizard_never_asks_for_a_password() {
    let mut out = Vec::new();

    Partial::default()
        .prompt(&mut input("jane@example.com\nJane Doe\n"), &mut out)
        .unwrap();

    let printed = String::from_utf8(out).unwrap().to_lowercase();
    assert!(!printed.contains("password"), "{printed}");
}

#[test]
fn delete_without_yes_still_parses() {
    let args = parse(&["admin", "delete", "--email", "jane@example.com"]);
    assert!(matches!(
        args.command,
        AdminCommand::Delete { yes: false, .. }
    ));
}

#[test]
fn delete_without_yes_is_refused_before_any_database_work() {
    let args = parse(&["admin", "delete", "--email", "jane@example.com"]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn delete_with_yes_passes_preflight() {
    let args = parse(&["admin", "delete", "--email", "jane@example.com", "--yes"]);

    args.preflight(false).expect("confirmed");
}

#[test]
fn create_missing_email_under_json_is_an_error() {
    let args = parse(&["admin", "create"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.next_steps()[0].contains("--json"), "{err}");
    assert!(!err.next_steps()[0].contains("terminal"), "{err}");
}

#[test]
fn a_fully_specified_create_passes_json_preflight() {
    let args = parse(&[
        "admin",
        "create",
        "--email",
        "jane@example.com",
        "--name",
        "Jane Doe",
    ]);

    args.preflight(true).expect("nothing left to ask");
}
