//! Black-box CLI tests that drive the real `charter` binary.

mod boot;
mod config;
mod fields;
mod ledger;
mod misc;
mod permissions;
mod resources;
mod roles;
mod serve;
mod tokens;
mod users;

use crate::support::{Cli, CliOutput, World};

/// Find a UUID on a CLI table row that also contains `needle`.
pub(crate) fn id_from_list(output: &str, needle: &str) -> String {
    for line in output.lines() {
        if !line.contains(needle) {
            continue;
        }
        if let Some(id) = uuid_in(line) {
            return id;
        }
    }
    panic!("no id for `{needle}` in:\n{output}");
}

fn uuid_in(line: &str) -> Option<String> {
    line.split_whitespace().find_map(|token| {
        let token = token.trim_matches(|c: char| !c.is_ascii_hexdigit() && c != '-');
        if token.len() == 36 && token.chars().filter(|c| *c == '-').count() == 4 {
            Some(token.to_string())
        } else {
            None
        }
    })
}

/// Run a command, answering a default-false confirmation with yes.
pub(crate) async fn cli_yes(world: &World, args: &[&str]) -> CliOutput {
    world.cli_with(Cli::new(args.iter().copied()).stdin("y\n")).await
}

/// Create a resource with `-n` so the review confirm uses its default.
pub(crate) async fn create_resource(world: &World, name: &str, description: &str) -> String {
    world
        .cli(["resources:create", name, "true", description, "false", "false", "-n"])
        .await
        .assert_success();
    let listed = world.cli(["resources:list"]).await;
    listed.assert_success();
    id_from_list(&listed.stdout, name)
}

/// Create a field with `-n`. Existing resources are left unassigned.
pub(crate) async fn create_field(world: &World, name: &str, content_type: &str, display_name: &str) -> String {
    world
        .cli(["fields:create", name, content_type, display_name, "", "-n"])
        .await
        .assert_success();
    let listed = world.cli(["fields:list"]).await;
    listed.assert_success();
    id_from_list(&listed.stdout, name)
}

/// Attach a field, accepting binding defaults on a PTY.
pub(crate) async fn attach_field(world: &World, field_id: &str, resource_id: &str, resource_has_fields: bool) {
    let stdin = if resource_has_fields {
        "\n\n\n\n\n\n\n\n"
    } else {
        "\n\n\n\n\n\n\n"
    };
    world
        .cli_with(Cli::new(["fields:attach", field_id, resource_id]).stdin(stdin))
        .await
        .assert_success();
}

/// Assert a `--json` failure: documented code, exit status, empty stdout.
pub(crate) fn assert_json_error(output: &CliOutput, code: &str, exit: i32) {
    assert_eq!(
        output.status, exit,
        "expected exit {exit} for {code}, stdout:\n{}\nstderr:\n{}",
        output.stdout, output.stderr
    );
    assert!(
        output.stdout.trim().is_empty(),
        "json failures must leave stdout empty, got:\n{}",
        output.stdout
    );
    let error = output.error_json();
    assert_eq!(error["error"]["code"], code, "stderr:\n{}", output.stderr);
    assert_eq!(error["error"]["exit_code"], exit);
    assert!(
        error["error"]["summary"]
            .as_str()
            .is_some_and(|summary| !summary.is_empty())
    );
    assert!(error["error"]["fields"].is_array());
    assert!(error["error"]["next_steps"].is_array());
}
