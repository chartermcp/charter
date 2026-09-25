//! The arrow-key list picker behind [`crate::prompt::Select`]'s `keys` mode.
//!
//! Raw mode is confined to this module: every other prompt stays
//! "write a line, read a line".

use std::io::Write;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::{cursor, execute, queue, style, terminal};

use super::error::{Error, Result};

/// Rows left for the message line and the shell prompt below.
const CHROME_ROWS: u16 = 2;

/// Show at least this many items even on an implausibly short terminal.
const MIN_VISIBLE: usize = 3;

/// Restores the terminal on every exit path, including an early `?` and a panic.
struct RawMode;

impl RawMode {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        Ok(Self)
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        drop(terminal::disable_raw_mode());
    }
}

/// Show `labels` as a highlighted list and return the index the user chose.
///
/// Up/Down (or `k`/`j`) move and wrap, Enter picks, Esc or Ctrl-C returns
/// [`Error::Cancelled`]. Keystrokes come from the real stdin; everything drawn
/// goes to `writer`, so a caller rendering to stderr keeps stdout clean.
pub(crate) fn pick<W: Write>(
    message: &str,
    labels: &[String],
    start: usize,
    writer: &mut W,
) -> Result<usize> {
    let _raw = RawMode::enter()?;
    execute!(writer, cursor::Hide)?;
    let chosen = run(message, labels, start, writer);
    // Runs whether the loop returned a choice or an error.
    drop(execute!(writer, cursor::Show));
    chosen
}

fn run<W: Write>(message: &str, labels: &[String], start: usize, writer: &mut W) -> Result<usize> {
    let mut current = start;
    let mut offset = 0;
    let mut drawn = 0;

    loop {
        let visible = visible_rows(labels.len());
        offset = window(current, offset, visible);
        let view = View {
            current,
            offset,
            visible,
            previous: drawn,
        };
        drawn = draw(message, labels, view, writer)?;

        let Event::Key(key) = event::read()? else {
            continue;
        };
        // Windows reports press and release; acting on both moves twice.
        if key.kind == KeyEventKind::Release {
            continue;
        }

        match key.code {
            KeyCode::Up | KeyCode::Char('k') => {
                current = (current + labels.len() - 1) % labels.len();
            }
            KeyCode::Down | KeyCode::Char('j') => {
                current = (current + 1) % labels.len();
            }
            KeyCode::Enter => {
                erase(drawn, writer)?;
                // `\r` too: raw mode leaves the cursor where it was.
                write!(writer, "{message}: {}\r\n", labels[current])?;
                writer.flush()?;
                return Ok(current);
            }
            KeyCode::Esc => return cancelled(drawn, writer),
            // Raw mode swallows SIGINT, so this is the only way out.
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return cancelled(drawn, writer);
            }
            KeyCode::Backspace
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::F(_)
            | KeyCode::Char(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_) => {}
        }
    }
}

/// Which slice of the list is on screen, and where the highlight sits.
#[derive(Clone, Copy)]
struct View {
    current: usize,
    offset: usize,
    visible: usize,
    /// Lines the previous frame drew, to erase before this one.
    previous: usize,
}

/// Redraw the block, returning how many lines it occupies.
fn draw<W: Write>(message: &str, labels: &[String], view: View, writer: &mut W) -> Result<usize> {
    let View {
        current,
        offset,
        visible,
        previous,
    } = view;
    erase(previous, writer)?;
    write!(writer, "{message}\r\n")?;

    let end = (offset + visible).min(labels.len());
    for (index, label) in labels.iter().enumerate().take(end).skip(offset) {
        if index == current {
            queue!(writer, style::SetAttribute(style::Attribute::Reverse))?;
            write!(writer, "> {label}")?;
            queue!(writer, style::SetAttribute(style::Attribute::Reset))?;
            write!(writer, "\r\n")?;
        } else {
            write!(writer, "  {label}\r\n")?;
        }
    }
    writer.flush()?;
    Ok(end - offset + 1)
}

fn erase<W: Write>(lines: usize, writer: &mut W) -> Result<()> {
    if lines == 0 {
        return Ok(());
    }
    execute!(
        writer,
        cursor::MoveToPreviousLine(u16::try_from(lines).unwrap_or(u16::MAX)),
        terminal::Clear(terminal::ClearType::FromCursorDown)
    )?;
    Ok(())
}

fn cancelled<W: Write>(drawn: usize, writer: &mut W) -> Result<usize> {
    erase(drawn, writer)?;
    writer.flush()?;
    Err(Error::Cancelled)
}

/// How many items fit. An unreadable terminal size shows the whole list.
fn visible_rows(total: usize) -> usize {
    let rows = terminal::size().map_or(total, |(_, rows)| {
        usize::from(rows.saturating_sub(CHROME_ROWS))
    });
    total.min(rows.max(MIN_VISIBLE))
}

/// Slide the window just far enough to keep `current` inside it.
const fn window(current: usize, offset: usize, visible: usize) -> usize {
    if current < offset {
        current
    } else if current >= offset + visible {
        current + 1 - visible
    } else {
        offset
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_does_not_move_while_the_cursor_is_inside_it() {
        assert_eq!(window(3, 2, 4), 2);
    }

    #[test]
    fn the_window_follows_the_cursor_off_the_bottom() {
        assert_eq!(window(6, 2, 4), 3);
    }

    #[test]
    fn the_window_follows_the_cursor_off_the_top() {
        assert_eq!(window(1, 4, 4), 1);
    }

    #[test]
    fn a_short_terminal_still_shows_some_items() {
        assert_eq!(visible_rows(0), 0);
    }
}
