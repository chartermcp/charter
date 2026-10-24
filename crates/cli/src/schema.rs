//! Walk clap's `Command` tree into a stable JSON/markdown schema for docs
//! and external tooling.

use std::fmt::Write as _;

use clap::{Arg, ArgAction, Command};
use serde::Serialize;

/// One command or subcommand in the CLI tree.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct CommandNode {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_about: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after_long_help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgNode>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subcommands: Vec<Self>,
}

/// One flag or positional argument.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub(crate) struct ArgNode {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short: Option<char>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_help: Option<String>,
    pub required: bool,
    pub global: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub possible_values: Vec<String>,
    pub action: String,
}

/// Build a [`CommandNode`] tree from a clap [`Command`].
pub(crate) fn from_command(cmd: &Command) -> CommandNode {
    CommandNode {
        name: cmd.get_name().to_owned(),
        about: styled(cmd.get_about()),
        long_about: styled(cmd.get_long_about()),
        after_long_help: styled(cmd.get_after_long_help()),
        version: cmd.get_version().map(str::to_owned),
        args: cmd
            .get_arguments()
            .filter(|arg| !skip_arg(arg))
            .map(arg_node)
            .collect(),
        subcommands: cmd
            .get_subcommands()
            .filter(|sub| !sub.is_hide_set())
            .map(from_command)
            .collect(),
    }
}

/// Serialize the command tree as pretty-printed JSON.
pub(crate) fn schema_json(cmd: &Command) -> crate::Result<String> {
    let node = from_command(cmd);
    Ok(serde_json::to_string_pretty(&node)?)
}

/// Render the website CLI reference markdown from the command tree.
pub(crate) fn schema_markdown(cmd: &Command) -> String {
    let root = from_command(cmd);
    let mut out = String::new();

    out.push_str(MARKDOWN_PREAMBLE);

    out.push_str("## Global flags\n\n");
    if root.args.is_empty() {
        out.push_str("None.\n\n");
    } else {
        for arg in &root.args {
            write_arg_bullet(&mut out, arg);
        }
        out.push('\n');
    }

    out.push_str("## Commands\n\n");
    out.push_str(
        "Every command below comes from the live `charter` binary. Hidden tooling commands are omitted.\n\n",
    );

    for sub in &root.subcommands {
        write_command_section(&mut out, sub, 3, "charter");
    }

    out.push_str(MARKDOWN_EPILOGUE);
    out
}

const MARKDOWN_PREAMBLE: &str = "\
---
eyebrow: Manage
title: CLI
lead: One binary runs the server and manages everything it serves.
description: The Charter CLI.
next_href: /docs/environment-variables/
next_title: Environment variables
---

## How it connects

Management commands talk to the database named by `DATABASE_URL` directly, the same database the server uses. There is no separate login. Anyone who can reach the database can change the registry. A `.env` in the current directory is loaded automatically.

";

const MARKDOWN_EPILOGUE: &str = "\
## Reading records

The CLI manages the registry, accounts and keys. Records themselves are read and written over REST or MCP.

API key plaintext is printed once, when the key is minted. Only its hash is stored.

## Errors

Every failure prints a stable code such as `config.invalid_file`, and the process exits with a code for its category. With `--json`, the error is printed as JSON too.
";

fn write_command_section(out: &mut String, node: &CommandNode, heading_level: usize, parent: &str) {
    let path = format!("{parent} {}", node.name);
    let hashes = "#".repeat(heading_level.min(6));
    let _ = writeln!(out, "{hashes} `{path}`\n");

    if let Some(about) = node.long_about.as_ref().or(node.about.as_ref()) {
        let trimmed = about.trim();
        if !trimmed.is_empty() {
            let _ = writeln!(out, "{trimmed}\n");
        }
    }

    if !node.args.is_empty() {
        out.push_str("**Flags**\n\n");
        for arg in &node.args {
            write_arg_bullet(out, arg);
        }
        out.push('\n');
    }

    if let Some(after) = node.after_long_help.as_ref() {
        let trimmed = after.trim();
        if !trimmed.is_empty() {
            let _ = writeln!(out, "```\n{trimmed}\n```\n");
        }
    }

    for sub in &node.subcommands {
        write_command_section(out, sub, heading_level + 1, &path);
    }
}

fn write_arg_bullet(out: &mut String, arg: &ArgNode) {
    let mut label = String::new();
    if let Some(short) = arg.short {
        let _ = write!(label, "`-{short}`");
    }
    if let Some(long) = &arg.long {
        if !label.is_empty() {
            label.push_str(", ");
        }
        let _ = write!(label, "`--{long}`");
        if let Some(value_name) = &arg.value_name {
            if takes_value(&arg.action) {
                let _ = write!(label, " {value_name}");
            }
        }
    } else if arg.long.is_none() && arg.short.is_none() {
        // Positional.
        if let Some(value_name) = &arg.value_name {
            let _ = write!(label, "`{value_name}`");
        } else {
            let _ = write!(label, "`{}`", arg.id);
        }
    }

    if let Some(env) = &arg.env {
        let _ = write!(label, " (`{env}`)");
    }
    if arg.required {
        label.push_str(" (required)");
    }
    if let Some(default) = &arg.default {
        let _ = write!(label, " [default: `{default}`]");
    }

    let help = arg
        .help
        .as_deref()
        .or(arg.long_help.as_deref())
        .unwrap_or("")
        .trim();

    if help.is_empty() {
        let _ = writeln!(out, "- {label}");
    } else {
        let _ = writeln!(out, "- {label} — {help}");
    }

    // Bool/count flags expose clap's internal true/false values; those are
    // noise in the docs, so only list possibles for value-taking args.
    if takes_value(&arg.action) && !arg.possible_values.is_empty() {
        let values = arg
            .possible_values
            .iter()
            .map(|v| format!("`{v}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "  - possible values: {values}");
    }
}

fn arg_node(arg: &Arg) -> ArgNode {
    let value_name = arg
        .get_value_names()
        .and_then(|names| names.first())
        .map(ToString::to_string);

    let default = arg
        .get_default_values()
        .first()
        .and_then(|v| v.to_str())
        .map(str::to_owned);

    let possible_values = arg
        .get_possible_values()
        .iter()
        .filter(|v| !v.is_hide_set())
        .map(|v| v.get_name().to_owned())
        .collect();

    ArgNode {
        id: arg.get_id().to_string(),
        long: arg.get_long().map(str::to_owned),
        short: arg.get_short(),
        help: styled(arg.get_help()),
        long_help: styled(arg.get_long_help()),
        required: arg.is_required_set(),
        global: arg.is_global_set(),
        env: arg.get_env().and_then(|e| e.to_str()).map(str::to_owned),
        value_name,
        default,
        possible_values,
        action: action_name(arg.get_action()).to_owned(),
    }
}

fn skip_arg(arg: &Arg) -> bool {
    if arg.is_hide_set() {
        return true;
    }
    matches!(
        arg.get_action(),
        ArgAction::Help | ArgAction::HelpShort | ArgAction::HelpLong | ArgAction::Version
    )
}

const fn action_name(action: &ArgAction) -> &'static str {
    match action {
        ArgAction::Set => "set",
        ArgAction::Append => "append",
        ArgAction::Count => "count",
        ArgAction::SetTrue => "set_true",
        ArgAction::SetFalse => "set_false",
        ArgAction::Help => "help",
        ArgAction::HelpShort => "help_short",
        ArgAction::HelpLong => "help_long",
        ArgAction::Version => "version",
        // clap marks ArgAction non-exhaustive.
        _ => "other",
    }
}

fn takes_value(action: &str) -> bool {
    matches!(action, "set" | "append")
}

fn styled(s: Option<&clap::builder::StyledStr>) -> Option<String> {
    s.map(ToString::to_string).filter(|s| !s.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;
    use crate::args::Cli;

    fn root() -> CommandNode {
        from_command(&Cli::command())
    }

    #[test]
    fn the_root_name_is_charter() {
        assert_eq!(root().name, "charter");
    }

    #[test]
    fn known_top_level_commands_appear() {
        let root = root();
        let names: Vec<_> = root.subcommands.iter().map(|c| c.name.as_str()).collect();
        for expected in [
            "serve",
            "dev",
            "resources",
            "export",
            "import",
            "fields",
            "users",
        ] {
            assert!(names.contains(&expected), "missing {expected} in {names:?}");
        }
    }

    #[test]
    fn dump_cli_is_hidden_from_the_schema() {
        let root = root();
        assert!(root.subcommands.iter().all(|c| c.name != "dump-cli"));
    }

    #[test]
    fn the_global_json_flag_is_present() {
        let root = root();
        let json = root
            .args
            .iter()
            .find(|a| a.long.as_deref() == Some("json"))
            .expect("global --json");
        assert!(json.global);
        assert!(
            json.help
                .as_deref()
                .is_some_and(|h| h.contains("machine-readable JSON"))
        );
    }

    #[test]
    fn export_path_flag_is_present_with_help() {
        let root = root();
        let export = root
            .subcommands
            .iter()
            .find(|c| c.name == "export")
            .expect("export");
        let path = export
            .args
            .iter()
            .find(|a| a.long.as_deref() == Some("path"))
            .expect("export --path");
        assert!(!path.required, "charter.toml is the default path");
        assert_eq!(path.default.as_deref(), Some("charter.toml"));
        assert_eq!(path.env.as_deref(), Some("CHARTER_EXPORT_PATH"));
        assert!(
            path.help
                .as_deref()
                .is_some_and(|h| h.contains("configuration file"))
        );
    }

    #[test]
    fn markdown_contains_cli_frontmatter() {
        let md = schema_markdown(&Cli::command());
        assert!(md.contains("title: CLI"));
        assert!(md.contains("## How it connects"));
        assert!(md.contains("## Global flags"));
        assert!(md.contains("## Commands"));
        assert!(md.contains("## Reading records"));
        assert!(md.contains("## Errors"));
        assert!(md.contains("`--json`"));
        assert!(md.contains("`charter export`"));
    }

    #[test]
    fn schema_json_round_trips_the_root_name() {
        let json = schema_json(&Cli::command()).expect("json");
        let value: serde_json::Value = serde_json::from_str(&json).expect("parse");
        assert_eq!(value["name"], "charter");
    }
}
