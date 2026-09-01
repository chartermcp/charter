//! Everything the CLI prints goes through here.
//!
//! **stdout is the result** — the part a script would pipe — and **stderr is
//! everything else**: status, banners, warnings, errors. That split also keeps
//! `charter mcp`'s stdout a clean JSON-RPC channel.
//!
//! The print macros are banned elsewhere in favour of `tracing`; this module
//! writes stdout/stderr directly instead.

use std::fmt;
use std::io::{self, IsTerminal, Write};

/// Write one line, in a single write so nothing interleaves.
///
/// A reader that has gone away — `charter export | head` — counts as done
/// rather than as an error, so this can't panic the way `println!` would.
fn write_line(mut writer: impl Write, args: fmt::Arguments<'_>) -> io::Result<()> {
    let line = format!("{args}\n");
    match writer
        .write_all(line.as_bytes())
        .and_then(|()| writer.flush())
    {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Ok(()),
        Err(e) => Err(e),
    }
}

/// A command's actual output, on stdout. Call with `format_args!(...)`.
pub(crate) fn result(args: fmt::Arguments<'_>) -> crate::Result<()> {
    Ok(write_line(io::stdout(), args)?)
}

/// Progress text, on stderr, so it never lands in a pipeline.
pub(crate) fn status(args: fmt::Arguments<'_>) -> crate::Result<()> {
    Ok(write_line(io::stderr(), args)?)
}

/// A warning, on stderr. Same stream as [`status`]; separate for clarity at
/// the call site.
pub(crate) fn warn(args: fmt::Arguments<'_>) -> crate::Result<()> {
    Ok(write_line(io::stderr(), args)?)
}

/// Write a banner to stderr, whether or not anyone is watching. Use this for
/// one that still matters when the output is redirected to a file.
pub(crate) fn banner(text: &str) -> crate::Result<()> {
    let mut stderr = io::stderr();
    stderr.write_all(text.as_bytes())?;
    stderr.flush()?;
    Ok(())
}

/// Write a banner only when stderr is a terminal. For decoration, which is
/// just noise in a log.
pub(crate) fn banner_if_tty(text: &str) -> crate::Result<()> {
    if io::stderr().is_terminal() {
        banner(text)
    } else {
        Ok(())
    }
}

/// Print a failure to stderr, as an indented block or as one JSON object.
///
/// Errors go to stderr even under `--json` so a redirected stdout keeps only
/// results in it: `charter resources ls --json > out.json` leaves `out.json`
/// empty on failure rather than writing an error object where a script
/// expects a list. Callers branch on the exit code instead.
///
/// Can't itself fail — the process is exiting either way.
pub fn report_error(error: &crate::CliError, json: bool) {
    let rendered = if json {
        error.render_json()
    } else {
        error.render_human()
    };
    drop(write_line(io::stderr(), format_args!("{rendered}")));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lets a test drive write failures without a real file descriptor.
    struct FailingWriter(io::ErrorKind);

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            Err(io::Error::from(self.0))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn broken_pipe_is_swallowed() {
        let writer = FailingWriter(io::ErrorKind::BrokenPipe);

        let result = write_line(writer, format_args!("hello"));

        assert!(result.is_ok(), "{result:?}");
    }

    #[test]
    fn other_errors_propagate() {
        let writer = FailingWriter(io::ErrorKind::PermissionDenied);

        let err = write_line(writer, format_args!("hello")).unwrap_err();

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
    }

    #[test]
    fn exactly_one_newline_is_appended() {
        let mut buf: Vec<u8> = Vec::new();

        write_line(&mut buf, format_args!("line one")).unwrap();

        assert_eq!(buf, b"line one\n");
    }
}
