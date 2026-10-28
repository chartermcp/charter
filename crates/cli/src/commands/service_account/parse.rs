use super::{KeyCommand, ServiceAccountArgs, ServiceAccountCommand};

/// Standalone parser to exercise the derive without the whole `charter`
/// command tree in the way.
#[derive(clap::Parser, Debug)]
struct OnlyServiceAccount {
    #[command(flatten)]
    args: ServiceAccountArgs,
}

fn parse(argv: &[&str]) -> ServiceAccountArgs {
    <OnlyServiceAccount as clap::Parser>::try_parse_from(argv)
        .expect("parse")
        .args
}

#[test]
fn the_derive_is_well_formed() {
    <ServiceAccountArgs as clap::Args>::augment_args(clap::Command::new("service-account"))
        .debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["service-account", "ls"]).command,
        ServiceAccountCommand::List
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["service-account", "list"]).command,
        ServiceAccountCommand::List
    ));
}

/// The nested `key` group has its own `List`, renamed separately.
#[test]
fn key_ls_is_the_canonical_name_and_list_is_its_alias() {
    for argv in [
        ["service-account", "key", "ls", "--email", "ci@example.com"],
        [
            "service-account",
            "key",
            "list",
            "--email",
            "ci@example.com",
        ],
    ] {
        assert!(matches!(
            parse(&argv).command,
            ServiceAccountCommand::Key {
                command: KeyCommand::List { email },
            } if email == "ci@example.com"
        ));
    }
}

#[test]
fn delete_without_yes_still_parses() {
    let args = parse(&["service-account", "delete", "--email", "ci@example.com"]);
    assert!(matches!(
        args.command,
        ServiceAccountCommand::Delete { yes: false, .. }
    ));
}

#[test]
fn delete_without_yes_is_refused_before_any_database_work() {
    let args = parse(&["service-account", "delete", "--email", "ci@example.com"]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn delete_with_yes_passes_preflight() {
    let args = parse(&[
        "service-account",
        "delete",
        "--email",
        "ci@example.com",
        "--yes",
    ]);

    args.preflight(false).expect("confirmed");
}

#[test]
fn key_revoke_without_yes_is_refused_before_any_database_work() {
    let args = parse(&[
        "service-account",
        "key",
        "revoke",
        "--id",
        "00000000-0000-0000-0000-000000000000",
    ]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn key_revoke_with_yes_passes_preflight() {
    let args = parse(&[
        "service-account",
        "key",
        "revoke",
        "--id",
        "00000000-0000-0000-0000-000000000000",
        "--yes",
    ]);

    args.preflight(false).expect("confirmed");
}

#[test]
fn create_missing_email_under_json_is_an_error() {
    let args = parse(&["service-account", "create"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.next_steps()[0].contains("--json"), "{err}");
    assert!(!err.next_steps()[0].contains("terminal"), "{err}");
}

#[test]
fn create_missing_role_under_json_names_the_role_flag() {
    let args = parse(&[
        "service-account",
        "create",
        "--email",
        "ci@example.com",
        "--name",
        "ci",
    ]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.summary().contains("--role"), "{err}");
}

#[test]
fn a_fully_specified_create_passes_json_preflight() {
    let args = parse(&[
        "service-account",
        "create",
        "--email",
        "ci@example.com",
        "--name",
        "ci",
        "--role",
        "agent",
    ]);

    args.preflight(true).expect("nothing left to ask");
}

#[test]
fn key_create_missing_email_under_json_is_an_error() {
    let args = parse(&["service-account", "key", "create"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.next_steps()[0].contains("--json"), "{err}");
}
