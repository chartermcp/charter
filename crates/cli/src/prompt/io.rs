use std::io::{BufRead, Write};

use super::error::{Error, Result};

/// Write the prompt, flush it, and read one trimmed line.
///
/// Returns [`Error::Eof`] when the stream is exhausted, which is how Ctrl-D and
/// a closed pipe both surface. Callers decide whether that means "use the
/// default" or "give up".
pub(crate) fn read_line(
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
    prompt: &str,
) -> Result<String> {
    write!(writer, "{prompt}")?;
    writer.flush()?;

    let mut buf = String::new();
    if reader.read_line(&mut buf)? == 0 {
        // Leave the cursor on a fresh line so the shell prompt isn't glued to ours.
        writeln!(writer)?;
        return Err(Error::Eof);
    }
    Ok(buf.trim().to_owned())
}

/// Report why the last answer was rejected, indented under the prompt.
pub(crate) fn complain(writer: &mut dyn Write, msg: &str) -> Result<()> {
    writeln!(writer, "  {msg}")?;
    Ok(())
}
