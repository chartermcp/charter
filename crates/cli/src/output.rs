//! Stream policy for everything the CLI writes, and the one place the
//! print-macro lint is turned off.
//!
//! `clippy.toml` disallows `print!`/`println!`/`eprint!`/`eprintln!`
//! workspace-wide in favor of `tracing`, which is right for diagnostics but
//! wrong for a command's actual output — a `charter export` row needs to be
//! clean, pipeable text, not wrapped in a timestamp and level.
//!
//! Split by *stream*, not by macro: **stdout is the result** — the part a
//! script can pipe ([`result`] and [`prompt`] are its only writers here) —
//! and **stderr is everything else** (status, banners, warnings, errors),
//! which also keeps `charter mcp`'s stdout a clean JSON-RPC channel.
//!
//! The lint allow lives here, once, so a stray `println!` elsewhere in the
//! crate still warns and points at this module.
#![allow(clippy::disallowed_macros, clippy::print_stdout, clippy::print_stderr)]

use std::fmt;
use std::io::{self, BufRead, IsTerminal, Write};

/// Write one line to `writer`, appending the newline the way `println!`
/// would, in a single `write_all` + `flush` so nothing else on the stream
/// can land in between.
///
/// Unlike `println!`/`eprintln!`, does not panic when the reader has gone
/// away — the `charter export | head` case, where later writes fail with
/// [`io::ErrorKind::BrokenPipe`]. That case is treated as "the reader is
/// done", not an error; anything else still propagates.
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

/// A command's result, on stdout — the output it exists to produce, as
/// opposed to status text about producing it. Call with `format_args!(...)`.
pub(crate) fn result(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stdout(), args)
}

/// Progress or status text, on stderr — e.g. "Created ./foo". Kept off
/// stdout so it never lands in a pipeline next to the actual result.
pub(crate) fn status(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stderr(), args)
}

/// A warning, on stderr. Distinct from [`status`] only in intent at the
/// call site; both land on the same stream.
pub(crate) fn warn(args: fmt::Arguments<'_>) -> io::Result<()> {
    write_line(io::stderr(), args)
}

/// Write a pre-built, newline-terminated banner to stderr, unconditionally.
///
/// Use this, not [`banner_if_tty`], for a banner that must survive being
/// redirected — `charter dev 2>&1 | tee dev.log` still needs it even though
/// `tee`'s end of the pipe is never a terminal.
pub(crate) fn banner(text: &str) -> io::Result<()> {
    let mut stderr = io::stderr();
    stderr.write_all(text.as_bytes())?;
    stderr.flush()
}

/// Write a pre-built banner to stderr, only when stderr is a terminal.
///
/// For decoration rather than content — e.g. `charter mcp`'s startup banner,
/// which is noise in the log of a client that spawns it as a child process.
/// [`banner`] is the unconditional counterpart.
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
/// Returns the answer verbatim, including the trailing newline `read_line`
/// leaves in place; callers are expected to trim it.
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
/// The only `pub` item in this module: `src/main.rs` calls this to report
/// failures from before [`crate::run`] is even reached, through the same
/// stream policy as everything else here.
///
/// Infallible: the process is exiting non-zero regardless, so a write error
/// here is discarded rather than given anywhere to go.
pub fn report_error(message: impl fmt::Display) {
    drop(write_line(io::stderr(), format_args!("error: {message}")));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::expect_used)]

    use super::*;

    /// Drives `write_line`'s error handling without a real fd.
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
