//! Prompting for commands that ask when an argument is missing.
//!
//! Questions go to **stderr**, not stdout, so `charter resources create > out`
//! still shows them and `--json` keeps a clean stdout — the same split
//! [`crate::output`] documents.
//!
//! Every helper takes its streams explicitly rather than reaching for stdin,
//! so the wizards built on top are unit-testable against a `Cursor`.

use std::fmt::Display;
use std::io::{self, BufRead, IsTerminal, Write};

use crate::prompt::{Ask, Confirm, Select};

/// Whether there is a person to ask: stdin and stderr are both terminals and
/// stdout is not carrying JSON.
///
/// A pipe, a CI run, or an agent driving the CLI all answer `false`, which
/// keeps them on the [`missing`] error rather than a prompt that would hang or
/// silently self-answer.
pub(crate) fn available(json: bool) -> bool {
    !json && io::stdin().is_terminal() && io::stderr().is_terminal()
}

/// Refuse an argument we can't ask for, saying why it wasn't asked for.
pub(crate) fn missing(what: &str, json: bool) -> crate::CliError {
    let remedy = if json {
        "`--json` never prompts, so pass it on the command line."
    } else {
        "Pass it on the command line, or re-run on a terminal to be prompted for it."
    };
    crate::CliError::new(
        crate::Code::ArgsMissingRequired,
        format!("missing required argument `{what}`"),
    )
    .with_step(remedy)
}

/// The streams a wizard prompts on. Stderr, not stdout, so a redirected result
/// doesn't swallow the questions.
pub(crate) fn streams() -> (io::StdinLock<'static>, io::StderrLock<'static>) {
    (io::stdin().lock(), io::stderr().lock())
}

/// How a menu is presented.
///
/// Passed down rather than sniffed from `stdin().is_terminal()` inside the
/// wizards: `cargo test` inherits the terminal's stdin, so a wizard that
/// decided for itself would put the test runner into raw mode and block on a
/// keypress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menus {
    /// Arrow keys and a highlighted row. Only when [`available`] said yes.
    Keys,
    /// A numbered list you type a number into. Works over a pipe.
    Numbered,
}

impl Menus {
    /// Pick the mode from the terminal. Only call this from a command's
    /// dispatch, never from a wizard — see the type's own note.
    pub(crate) fn detect() -> Self {
        if io::stdin().is_terminal() {
            Self::Keys
        } else {
            Self::Numbered
        }
    }

    const fn keys(self) -> bool {
        matches!(self, Self::Keys)
    }
}

/// Ask for a name that has to survive as a Postgres identifier.
///
/// Every rule here mirrors one the registry enforces, so the prompt re-asks
/// immediately instead of failing after a round trip. See [`resource_name`]
/// and [`field_name`] for the two that carry extra rules.
pub(crate) fn identifier(message: &str) -> Ask<String> {
    Ask::text(message).validate(|value: &String| {
        if value.len() > kernel::registry::rules::NAME_MAX {
            return Err(format!(
                "must be {} characters or fewer",
                kernel::registry::rules::NAME_MAX
            ));
        }
        kernel::validation::rules::identifier(value).map_err(|(_, why)| why)
    })
}

/// Ask for a resource name, which must also be lowercase: the data table's
/// name is lowercased, so `Posts` and `posts` would share one table.
pub(crate) fn resource_name(message: &str) -> Ask<String> {
    identifier(message).validate(|value: &String| {
        kernel::validation::rules::lowercase(value).map_err(|(_, why)| why)
    })
}

/// Ask for a field name, which must not be one of the row's own columns — a
/// field named `created_at` is stored but never read back.
pub(crate) fn field_name(message: &str) -> Ask<String> {
    identifier(message).validate(|value: &String| {
        if kernel::registry::rules::is_standard_column(value) {
            Err(format!(
                "`{value}` is one of the row's own columns; pick another name"
            ))
        } else {
            Ok(())
        }
    })
}

pub(crate) fn ask(
    builder: Ask<String>,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<String> {
    builder.interact_on(reader, writer).map_err(render)
}

/// Ask for a value that may be left blank; an empty answer means `None`.
///
/// `Ask` re-prompts on an empty line unless it has a default, so this supplies
/// an empty one and maps it back.
pub(crate) fn optional_text(
    message: &str,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<Option<String>> {
    let answer = ask(
        Ask::text(message).default_labeled(String::new(), "none"),
        reader,
        writer,
    )?;
    Ok((!answer.is_empty()).then_some(answer))
}

pub(crate) fn confirm(
    builder: Confirm,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<bool> {
    builder.interact_on(reader, writer).map_err(render)
}

pub(crate) fn select<T: Display>(
    builder: Select<T>,
    menus: Menus,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> crate::Result<T> {
    builder
        .keys(menus.keys())
        .interact_on(reader, writer)
        .map_err(render)
}

/// Split a comma-separated answer, matching clap's `value_delimiter = ','` on
/// the flag the prompt stands in for.
pub(crate) fn split_list(answer: &str) -> Vec<String> {
    answer
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn render(err: crate::prompt::Error) -> crate::CliError {
    match err {
        crate::prompt::Error::Io(e) => crate::CliError::from(e),
        crate::prompt::Error::Eof => crate::CliError::new(
            crate::Code::PromptInputEnded,
            "input ended before every question was answered",
        )
        .with_step("Pass every required argument on the command line instead."),
        crate::prompt::Error::Cancelled => {
            crate::CliError::new(crate::Code::PromptCancelled, "cancelled")
        }
        other @ (crate::prompt::Error::Rejected(_) | crate::prompt::Error::Config(_)) => {
            crate::CliError::new(crate::Code::PromptFailed, other.to_string())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn input(text: &str) -> Cursor<Vec<u8>> {
        Cursor::new(text.as_bytes().to_vec())
    }

    #[test]
    fn json_output_is_never_interactive() {
        assert!(!available(true));
    }

    #[test]
    fn missing_offers_the_terminal_when_json_is_not_the_reason() {
        let err = missing("NAME", false);

        assert_eq!(err.code(), crate::Code::ArgsMissingRequired);
        assert!(err.summary().contains("`NAME`"), "{err}");
        assert!(err.next_steps()[0].contains("terminal"), "{err}");
    }

    /// Under `--json` the terminal is irrelevant — the flag itself is why.
    #[test]
    fn missing_blames_json_when_that_is_the_reason() {
        let err = missing("NAME", true);

        assert!(err.next_steps()[0].contains("--json"), "{err}");
        assert!(!err.next_steps()[0].contains("terminal"), "{err}");
    }

    #[test]
    fn optional_text_maps_an_empty_answer_to_none() {
        let mut out = Vec::new();

        let got = optional_text("Description", &mut input("\n"), &mut out).unwrap();

        assert_eq!(got, None);
        assert_eq!(String::from_utf8(out).unwrap(), "Description [none]: ");
    }

    #[test]
    fn optional_text_keeps_a_typed_answer() {
        let mut out = Vec::new();

        let got = optional_text("Description", &mut input("Blog posts\n"), &mut out).unwrap();

        assert_eq!(got, Some("Blog posts".to_owned()));
    }

    #[test]
    fn identifier_reprompts_until_the_name_is_usable() {
        let mut out = Vec::new();

        let got = ask(identifier("Name"), &mut input("1posts\nposts\n"), &mut out).unwrap();

        assert_eq!(got, "posts");
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("must start with a letter"), "{printed}");
    }

    #[test]
    fn identifier_rejects_a_name_past_the_length_limit() {
        let long = "a".repeat(kernel::registry::rules::NAME_MAX + 1);
        let mut out = Vec::new();

        let got = ask(
            identifier("Name"),
            &mut input(&format!("{long}\nposts\n")),
            &mut out,
        )
        .unwrap();

        assert_eq!(got, "posts");
        let printed = String::from_utf8(out).unwrap();
        assert!(printed.contains("63 characters or fewer"), "{printed}");
    }

    #[test]
    fn eof_without_an_answer_says_the_input_ended() {
        let mut out = Vec::new();

        let err = ask(identifier("Name"), &mut input(""), &mut out).expect_err("no input");

        assert!(err.to_string().contains("input ended"), "{err}");
    }

    #[test]
    fn a_resource_name_must_be_lowercase() {
        let mut out = Vec::new();

        let got = ask(
            resource_name("Name"),
            &mut input("Posts\nposts\n"),
            &mut out,
        )
        .unwrap();

        assert_eq!(got, "posts");
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("must be lowercase"),
            "the rejection should say why"
        );
    }

    #[test]
    fn a_field_name_cannot_be_one_of_the_rows_own_columns() {
        let mut out = Vec::new();

        let got = ask(
            field_name("Name"),
            &mut input("created_at\npublished_at\n"),
            &mut out,
        )
        .unwrap();

        assert_eq!(got, "published_at");
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("one of the row's own columns"),
            "the rejection should say why"
        );
    }

    /// Uppercase is fine for a field: only the resource name becomes a table.
    #[test]
    fn a_field_name_may_contain_uppercase() {
        let mut out = Vec::new();

        let got = ask(field_name("Name"), &mut input("publishedAt\n"), &mut out).unwrap();

        assert_eq!(got, "publishedAt");
    }

    #[test]
    fn split_list_trims_and_drops_blanks() {
        assert_eq!(split_list("id, title ,,body"), ["id", "title", "body"]);
        assert_eq!(split_list(""), Vec::<String>::new());
    }
}
