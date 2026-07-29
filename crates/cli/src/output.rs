//! Stream policy for everything the CLI writes, and the one place the
//! print-macro lint is turned off.
//!
//! `clippy.toml` disallows `print!`/`println!`/`eprint!`/`eprintln!`
//! workspace-wide with the reason "use tracing instead" — right for
//! `tracing::info!`/`error!` diagnostics, wrong for a command's actual
//! output. A `charter export` row or an `init` prompt is not a log line that
//! escaped through the wrong macro; it is the thing the command was invoked
//! to produce. Converting it to `tracing` would mean it goes nowhere until
//! [`crate::logging`] installs a subscriber, and even then it would arrive
//! wrapped in a timestamp and level instead of being the clean, pipeable text
//! a shell script greps.
//!
//! So the two concerns are split by *stream*, not by macro:
//!
//! - **stdout is the result.** It is the part of the contract a script can
//!   pipe — `charter export | jq` or `charter export | head` need exactly the
//!   bytes the command promises and nothing else. [`result`] and [`prompt`]
//!   are the only writers of stdout in this module.
//! - **stderr is everything else** — status lines, banners, warnings, and
//!   errors. Keeping all of it off stdout is also what keeps `charter mcp`'s
//!   stdout a clean JSON-RPC channel; see `crate::commands::mcp`, whose
//!   hand-rolled banner predates this module and is the precedent [`banner`]
//!   and [`banner_if_tty`] generalize.
//!
//! The lint allow lives here, once, as a module-level inner attribute —
//! every other file in the crate keeps the lint active, so a stray
//! `println!` in a command file still warns and points whoever wrote it at
//! this module instead of at a local `#[allow]`.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::fmt;
use std::io::{self, BufRead, IsTerminal, Write};

/// Write one line to `writer`, appending the newline the way `println!`
/// would.
///
/// The line is assembled into a single `String` and written with one
/// `write_all` + `flush`, rather than writing `args` and the newline as two
/// separate calls, so nothing else on the same stream can land in between
/// the text and its terminator.
///
/// `println!`/`eprintln!` panic when the reader has gone away — the classic
/// `charter export | head` case, where `head` closes its end of the pipe as
/// soon as it has enough lines and every later write to stdout fails with
/// [`io::ErrorKind::BrokenPipe`]. `unwrap_used`/`unwrap_in_result` are denied
/// workspace-wide, so panicking here is not an option even by accident; a
/// broken pipe is instead treated as "the reader is done", not an error,
/// while any other failure — a full disk, a closed fd from something other
/// than a pipe — still propagates so it can be reported.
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

/// A command's result, on stdout.
///
/// This is the one stream a caller may pipe or capture — the output a
/// command exists to produce, as opposed to status text about producing it.
/// Call this with `format_args!(...)`, the same argument `println!` takes.
pub(crate) fn result(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stdout(), args)
}

/// Progress or status text, on stderr.
///
/// For a line that describes what the command is doing rather than the
/// result it produces — "Created ./foo", "Wrote compose.yaml". Kept off
/// stdout so it never lands in a pipeline next to the actual result.
pub(crate) fn status(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stderr(), args)
}

/// A warning, on stderr.
///
/// Distinct from [`status`] only in intent at the call site — a warning is
/// something the user should notice, not routine progress — both land on the
/// same stream.
pub(crate) fn warn(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stderr(), args)
}

/// Write a pre-built banner to stderr, unconditionally.
///
/// `text` must already be newline-terminated; it is written with a single
/// `write_all` + `flush` so a signal or an interleaved log line can never
/// land in the middle of it — the same reasoning `crate::commands::mcp`'s
/// original hand-rolled banner used before this module existed.
///
/// Use this, not [`banner_if_tty`], for a banner that must survive being
/// redirected — `charter dev 2>&1 | tee dev.log` still needs the banner in
/// the log even though `tee`'s end of the pipe is never a terminal.
pub(crate) fn banner(text: &str) -> io::Result<()> {
    let mut stderr = io::stderr();
    stderr.write_all(text.as_bytes())?;
    stderr.flush()
}

/// Write a pre-built banner to stderr, only when stderr is a terminal.
///
/// For a banner that is decoration rather than content — `charter mcp`'s
/// startup banner, read by a human who launched it directly, but noise in
/// the log of a client that spawns `charter mcp` as a child process and
/// pipes its stderr straight to a file. [`banner`] is the unconditional
/// counterpart, for a banner whose audience is a log file as often as a
/// terminal.
pub(crate) fn banner_if_tty(text: &str) -> io::Result<()> {
    if io::stderr().is_terminal() {
        banner(text)
    } else {
        Ok(())
    }
}

/// Print `message` with no trailing newline, flush so the cursor stays on
/// the prompt line, then read one line from stdin.
///
/// The returned `String` keeps whatever the user typed verbatim, including
/// the trailing newline `read_line` leaves in place — matching the behavior
/// `crate::commands::init`'s original `prompt` had, whose callers already
/// trim the answer before using it.
pub(crate) fn prompt(message: &str) -> io::Result<String> {
    let mut stdout = io::stdout();
    stdout.write_all(message.as_bytes())?;
    stdout.flush()?;

    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

/// Report a bootstrap failure to stderr.
///
/// The only `pub` item in this module: `src/main.rs`, in the parent
/// `charter` package, calls this as `cli::report_error(e)` to report
/// failures from before [`crate::run`] is even reached — loading the env
/// file, parsing arguments — through the same stream policy as everything
/// else here, without needing a lint allow of its own.
///
/// Infallible: if stderr itself is broken, the process is exiting non-zero
/// regardless, so the write error is discarded rather than given anywhere to
/// go.
pub fn report_error(message: impl fmt::Display) {
    drop(write_line(io::stderr(), format_args!("error: {message}")));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    /// A `Write` that always fails with a fixed `ErrorKind`, to drive
    /// `write_line`'s error handling without touching a real fd.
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
