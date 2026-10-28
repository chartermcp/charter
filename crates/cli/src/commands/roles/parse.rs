use super::{RolesArgs, RolesCommand};

#[derive(clap::Parser, Debug)]
struct OnlyRoles {
    #[command(flatten)]
    args: RolesArgs,
}

fn parse(argv: &[&str]) -> RolesArgs {
    <OnlyRoles as clap::Parser>::try_parse_from(argv)
        .expect("parse")
        .args
}

#[test]
fn the_derive_is_well_formed() {
    <RolesArgs as clap::Args>::augment_args(clap::Command::new("roles")).debug_assert();
}

#[test]
fn ls_is_the_canonical_name_for_list() {
    assert!(matches!(
        parse(&["roles", "ls"]).command,
        RolesCommand::List
    ));
}

#[test]
fn list_still_works_as_an_alias_for_ls() {
    assert!(matches!(
        parse(&["roles", "list"]).command,
        RolesCommand::List
    ));
}

#[test]
fn show_alias_resolves_to_view() {
    let args = parse(&["roles", "show", "editor"]);
    assert!(matches!(
        args.command,
        RolesCommand::View { role } if role == "editor"
    ));
}
