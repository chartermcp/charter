use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Parser, Subcommand};

use crate::commands::{
    AdminArgs, ApiKeysArgs, DevArgs, DumpCliArgs, ExportArgs, FieldsArgs, HealthArgs, ImportArgs,
    LicenseArgs, McpArgs, MigrateArgs, OrgArgs, PermissionsArgs, ResourcesArgs, RolesArgs,
    ServeArgs, ServiceAccountArgs, SetupArgs, UpgradeArgs, UsersArgs, WebhooksArgs, WorkArgs,
};

#[derive(Parser)]
#[command(
    name = "charter",
    version,
    about = "\nOpen source API runtime
One config file becomes an MCP server, a REST API, an OpenAPI spec and docs."
)]
pub(crate) struct Cli {
    #[command(flatten)]
    pub global: GlobalArgs,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(clap::Args)]
pub(crate) struct GlobalArgs {
    /// Increase logging detail; repeat for more
    // The default parser for an `ArgAction::Count` field rejects an empty
    // string, which would abort startup on a bare `CHARTER_VERBOSE=` line
    // in `.env`, hence the explicit `value_parser`. On the CLI the flag
    // increments (`-vv` = 2); from the env it's absolute (`=2` means 2).
    #[arg(
        short,
        long,
        global = true,
        env = "CHARTER_VERBOSE",
        action = clap::ArgAction::Count,
        value_parser = crate::flags::level
    )]
    pub verbose: u8,

    /// Print machine-readable JSON instead of columns
    // Global so a failure can be reported as JSON from any subcommand, even
    // the ones whose success output is a running server rather than a
    // document. Never read directly at the top level — `wants_json()`
    // resolves it for the error printer, which runs outside the parse.
    #[arg(long, global = true)]
    pub json: bool,

    /// Load env vars from this file [default: ./.env when present]
    // Never read directly — `peek_env_file()` resolves this value before
    // `Cli::parse()` runs, so the file can feed clap's other `env = ...`
    // fallbacks. No `default_value`: that would claim `.env` was loaded
    // even when it doesn't exist.
    #[arg(long, value_name = "PATH", global = true, env = "CHARTER_ENV_FILE")]
    pub env_file: Option<PathBuf>,
}

#[derive(Subcommand)]
pub(crate) enum Command {
    Serve(ServeArgs),
    Dev(DevArgs),
    Work(WorkArgs),
    Migrate(MigrateArgs),
    Health(HealthArgs),
    Upgrade(UpgradeArgs),
    Import(ImportArgs),
    Setup(SetupArgs),
    Export(ExportArgs),
    Mcp(McpArgs),
    ServiceAccount(ServiceAccountArgs),
    Admin(AdminArgs),
    Resources(ResourcesArgs),
    // Boxed: `FieldsArgs`'s ~30-flag `create`/`update` variants make it far
    // larger than every sibling variant here, which would otherwise bloat
    // `Command` itself to that size.
    Fields(Box<FieldsArgs>),
    Permissions(PermissionsArgs),
    Webhooks(WebhooksArgs),
    Users(UsersArgs),
    ApiKeys(ApiKeysArgs),
    Roles(RolesArgs),
    Org(OrgArgs),
    License(LicenseArgs),
    DumpCli(DumpCliArgs),
}

/// Whether `--json` was passed, resolved without a clap parse.
///
/// The error printer lives in the binary, which reports failures from before
/// the parse (the env file) and from after `Cli` has been dropped, so it can't
/// read [`GlobalArgs::json`]. Same situation as [`peek_env_file`].
pub fn wants_json() -> bool {
    wants_json_in(std::env::args_os().skip(1))
}

/// `wants_json` with argv passed in, so tests can drive it without mutating
/// process globals.
fn wants_json_in<I: Iterator<Item = OsString>>(args: I) -> bool {
    // Exact match only: `--json-lines` or a value like `--format=json` is a
    // different flag and must not turn on JSON error output.
    args.take_while(|arg| arg != "--")
        .any(|arg| arg == "--json")
}

/// Resolve the env file to load, before the full clap parse.
///
/// Precedence: `--env-file`, then `CHARTER_ENV_FILE`, then `./.env`.
/// Hand-rolled because the file must be loaded before [`crate::run`]
/// parses — by then it's too late for clap's `env = ...` fallbacks to see it.
pub fn peek_env_file() -> Option<PathBuf> {
    let args = std::env::args_os().skip(1);
    peek_env_file_in(args, std::env::var_os("CHARTER_ENV_FILE"))
}

/// `peek_env_file` with both inputs passed in, so tests can drive it without
/// mutating process globals.
fn peek_env_file_in<I: Iterator<Item = OsString>>(
    mut args: I,
    from_env: Option<OsString>,
) -> Option<PathBuf> {
    while let Some(arg) = args.next() {
        if arg == "--env-file" {
            return args.next().map(PathBuf::from);
        }

        if let Some(value) = arg.to_str().and_then(|s| s.strip_prefix("--env-file=")) {
            return Some(PathBuf::from(value));
        }
    }

    from_env.map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn peek(argv: &[&str], from_env: Option<&str>) -> Option<PathBuf> {
        let argv = argv.iter().copied().map(OsString::from);
        peek_env_file_in(argv, from_env.map(OsString::from))
    }

    #[test]
    fn the_space_form_of_the_flag_is_found() {
        let found = peek(&["--env-file", "custom.env"], None);

        assert_eq!(found, Some(PathBuf::from("custom.env")));
    }

    #[test]
    fn the_equals_form_of_the_flag_is_found() {
        let found = peek(&["--env-file=custom.env"], None);

        assert_eq!(found, Some(PathBuf::from("custom.env")));
    }

    #[test]
    fn the_flag_beats_the_environment() {
        let found = peek(&["--env-file", "argv.env"], Some("from-env.env"));

        assert_eq!(found, Some(PathBuf::from("argv.env")));
    }

    #[test]
    fn the_environment_is_used_when_the_flag_is_absent() {
        let found = peek(&["serve", "--port", "8080"], Some("from-env.env"));

        assert_eq!(found, Some(PathBuf::from("from-env.env")));
    }

    #[test]
    fn neither_source_yields_none() {
        assert_eq!(peek(&["serve"], None), None);
    }

    #[test]
    fn the_flag_is_found_after_a_subcommand() {
        let found = peek(&["mcp", "--env-file", "x.env"], None);

        assert_eq!(found, Some(PathBuf::from("x.env")));
    }

    fn wants_json(argv: &[&str]) -> bool {
        wants_json_in(argv.iter().copied().map(OsString::from))
    }

    #[test]
    fn the_json_flag_is_found_before_the_subcommand() {
        assert!(wants_json(&["--json", "resources", "ls"]));
    }

    #[test]
    fn the_json_flag_is_found_after_the_subcommand() {
        assert!(wants_json(&["resources", "ls", "--json"]));
    }

    #[test]
    fn no_json_flag_means_human_output() {
        assert!(!wants_json(&["resources", "ls"]));
    }

    #[test]
    fn a_flag_that_merely_starts_with_json_is_not_the_json_flag() {
        assert!(!wants_json(&["export", "--json-lines"]));
        assert!(!wants_json(&["export", "--format=json"]));
    }

    #[test]
    fn json_after_the_end_of_options_marker_is_a_value_not_a_flag() {
        assert!(!wants_json(&["resources", "view", "--", "--json"]));
    }

    /// Covers what the per-group `--json` flags used to assert individually,
    /// now that one global flag replaces all four.
    #[test]
    fn the_global_json_flag_parses_on_either_side_of_the_subcommand() {
        for argv in [
            &["charter", "--json", "resources", "list"],
            &["charter", "resources", "list", "--json"],
        ] {
            let cli = Cli::try_parse_from(argv).expect("argv must parse");

            assert!(cli.global.json, "{argv:?}");
        }

        let cli = Cli::try_parse_from(["charter", "resources", "list"]).expect("argv must parse");

        assert!(!cli.global.json);
    }

    /// Catches malformed `#[arg]` attributes at test time rather than on the
    /// binary's first run.
    #[test]
    fn the_clap_definition_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn management_commands_parse_at_the_top_level() {
        for argv in [
            &["charter", "webhooks", "ls"][..],
            &["charter", "users", "ls"][..],
            &["charter", "api-keys", "ls", "--email", "jane@example.com"][..],
            &["charter", "roles", "ls"][..],
        ] {
            Cli::try_parse_from(argv).expect("argv must parse");
        }
    }
}
