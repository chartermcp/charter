use super::{ApiKeysArgs, ApiKeysCommand};

#[derive(clap::Parser, Debug)]
struct OnlyApiKeys {
    #[command(flatten)]
    args: ApiKeysArgs,
}

fn parse(argv: &[&str]) -> ApiKeysArgs {
    <OnlyApiKeys as clap::Parser>::try_parse_from(argv)
        .expect("parse")
        .args
}

#[test]
fn the_derive_is_well_formed() {
    <ApiKeysArgs as clap::Args>::augment_args(clap::Command::new("api-keys")).debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["api-keys", "ls", "--email", "jane@example.com"]).command,
        ApiKeysCommand::List { .. }
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["api-keys", "list", "--email", "jane@example.com"]).command,
        ApiKeysCommand::List { .. }
    ));
}

#[test]
fn create_missing_email_under_json_is_an_error() {
    let args = parse(&["api-keys", "create"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.summary().contains("--email"), "{err}");
    assert!(err.next_steps()[0].contains("--json"), "{err}");
}

#[test]
fn a_fully_specified_create_passes_json_preflight() {
    let args = parse(&[
        "api-keys",
        "create",
        "--email",
        "jane@example.com",
        "--label",
        "laptop",
    ]);

    args.preflight(true).expect("complete");
}

#[test]
fn revoke_without_yes_is_refused_before_any_database_work() {
    let args = parse(&[
        "api-keys",
        "revoke",
        "--id",
        "00000000-0000-0000-0000-000000000000",
    ]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn revoke_with_yes_passes_preflight() {
    let args = parse(&[
        "api-keys",
        "revoke",
        "--id",
        "00000000-0000-0000-0000-000000000000",
        "--yes",
    ]);

    args.preflight(false).expect("confirmed");
}
