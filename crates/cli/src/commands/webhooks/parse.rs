use clap::Parser;

use super::{WebhooksArgs, WebhooksCommand};

/// Standalone parser so the tests don't pull in the whole `charter` tree.
#[derive(clap::Parser, Debug)]
struct OnlyWebhooks {
    #[command(flatten)]
    args: WebhooksArgs,
}

fn parse(argv: &[&str]) -> WebhooksArgs {
    OnlyWebhooks::try_parse_from(argv).expect("parse").args
}

#[test]
fn the_derive_is_well_formed() {
    <WebhooksArgs as clap::Args>::augment_args(clap::Command::new("webhooks")).debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["webhooks", "ls"]).command,
        WebhooksCommand::List
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["webhooks", "list"]).command,
        WebhooksCommand::List
    ));
}

#[test]
fn show_alias_resolves_to_view() {
    let args = parse(&["webhooks", "show", "posts-hook"]);
    assert!(matches!(
        args.command,
        WebhooksCommand::View { name } if name == "posts-hook"
    ));
}

#[test]
fn enabled_and_disabled_conflict() {
    let err = OnlyWebhooks::try_parse_from([
        "webhooks",
        "create",
        "posts-hook",
        "--url",
        "https://hooks.example.com/posts",
        "--event-pattern",
        "posts.*",
        "--enabled",
        "--disabled",
    ])
    .expect_err("--enabled and --disabled conflict");
    assert_eq!(err.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn create_parses_without_a_name_so_it_can_be_prompted_for() {
    let args = parse(&["webhooks", "create"]);
    assert!(matches!(
        args.command,
        WebhooksCommand::Create { name: None, .. }
    ));
}

#[test]
fn create_missing_url_under_json_names_the_url_flag() {
    let args = parse(&["webhooks", "create", "posts-hook"]);

    let err = args.preflight(true).expect_err("json never prompts");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.summary().contains("--url"), "{err}");
    assert!(err.next_steps()[0].contains("--json"), "{err}");
}

#[test]
fn a_fully_specified_create_passes_json_preflight() {
    let args = parse(&[
        "webhooks",
        "create",
        "posts-hook",
        "--url",
        "https://hooks.example.com/posts",
        "--event-pattern",
        "posts.*",
    ]);

    args.preflight(true).expect("complete");
}

#[test]
fn delete_without_yes_is_refused_before_any_database_work() {
    let args = parse(&["webhooks", "delete", "posts-hook"]);

    let err = args.preflight(false).expect_err("needs --yes");

    assert_eq!(err.code(), crate::Code::ArgsConfirmationRequired);
    assert!(err.next_steps()[0].contains("--yes"), "{err}");
}

#[test]
fn delete_with_yes_passes_preflight() {
    let args = parse(&["webhooks", "delete", "posts-hook", "--yes"]);

    args.preflight(false).expect("confirmed");
}

#[test]
fn update_with_no_changes_is_refused() {
    let args = parse(&["webhooks", "update", "posts-hook"]);

    let err = args.preflight(false).expect_err("nothing to update");

    assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
    assert!(err.summary().contains("nothing to update"), "{err}");
}

#[test]
fn update_with_a_url_passes_preflight() {
    let args = parse(&[
        "webhooks",
        "update",
        "posts-hook",
        "--url",
        "https://hooks.example.com/v2",
    ]);

    args.preflight(true).expect("has a change");
}
