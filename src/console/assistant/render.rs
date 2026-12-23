//! Terminal output for answers and activity steps.
//!
//! Answers and tool results are untrusted text, so everything here drops control characters and
//! escapes markup before it reaches the terminal.

use laravel::console::{Console, escape_markup};
use serde_json::Value;

use crate::ai::trail::{Step, ToolState};

const MAX_DETAIL_LINES: usize = 200;
const MAX_HEADLINE_CHARS: usize = 100;

fn plain(text: &str) -> String {
    text.chars()
        .map(|character| if character.is_control() { ' ' } else { character })
        .collect()
}

fn shortened(text: &str) -> String {
    let text = plain(text.trim());

    match text.char_indices().nth(MAX_HEADLINE_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

fn print(console: &mut Console, text: &str) {
    console.markup(escape_markup(text));
}

/// What a tool was asked for, such as `list_records posts`.
pub(super) fn tool_label(name: &str, arguments: &Value) -> String {
    let targets = ["resource", "id"]
        .into_iter()
        .filter_map(|key| arguments.get(key)?.as_str())
        .collect::<Vec<_>>();

    shortened(&format!("{name} {}", targets.join(" ")))
}

/// One line for a finished step.
pub(super) fn headline(step: &Step) -> String {
    match step {
        Step::Reasoning { text, .. } => {
            let first = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
            format!("Thought: {}", shortened(first))
        }
        Step::Tool {
            name,
            arguments,
            state,
            result,
            error,
            ..
        } => {
            let label = tool_label(name, arguments);

            match (state, error, result.as_ref().and_then(summary)) {
                (ToolState::Failed, Some(error), _) => format!("{label} · failed: {}", shortened(error)),
                (ToolState::Stopped, ..) => format!("{label} · stopped"),
                (_, _, Some(summary)) => format!("{label} · {summary}"),
                _ => label,
            }
        }
    }
}

fn summary(result: &Value) -> Option<String> {
    let (count, noun) = if let Some(total) = result.pointer("/meta/total").and_then(Value::as_u64) {
        (total, "record")
    } else if let Some(resources) = result.get("resources").and_then(Value::as_array) {
        (resources.len() as u64, "resource")
    } else {
        let fields = result.get("fields").and_then(Value::as_array)?;
        (fields.len() as u64, "field")
    };

    Some(format!("{count} {noun}{}", if count == 1 { "" } else { "s" }))
}

/// Print everything a step holds: the reasoning text, or the tool's arguments and result.
pub(super) fn details(console: &mut Console, step: &Step) {
    match step {
        Step::Reasoning { text, .. } => block(console, "reasoning", text),
        Step::Tool {
            arguments,
            result,
            error,
            ..
        } => {
            block(console, "arguments", &pretty(arguments));
            if let Some(result) = result {
                block(console, "result", &pretty(result));
            }
            if let Some(error) = error {
                block(console, "error", error);
            }
        }
    }
}

fn pretty(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => format!("{other:#}"),
    }
}

fn block(console: &mut Console, label: &str, text: &str) {
    let total = text.lines().count();

    print(console, &format!("    {label}:"));
    for line in text.lines().take(MAX_DETAIL_LINES) {
        print(console, &format!("      {line}"));
    }
    if total > MAX_DETAIL_LINES {
        print(console, &format!("      … {} more lines", total - MAX_DETAIL_LINES));
    }
}

/// Print a Markdown answer, drawing its tables with the console's own table style. Code blocks and
/// other text print as written.
pub(super) fn answer(console: &mut Console, markdown: &str) {
    let lines = markdown.lines().collect::<Vec<_>>();
    let mut index = 0;
    let mut fenced = false;

    while index < lines.len() {
        let line = lines[index];

        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        } else if !fenced && let Some((headers, rows)) = table_at(&lines[index..]) {
            let height = rows.len() + 2;
            if print_table(console, &headers, &rows) {
                index += height;
                continue;
            }
        }

        print(console, line);
        index += 1;
    }
}

type Row = Vec<String>;

/// The Markdown table that starts on the first line, if there is one.
fn table_at(lines: &[&str]) -> Option<(Row, Vec<Row>)> {
    let headers = cells(lines.first()?)?;
    let divider = cells(lines.get(1)?)?;

    let divides = divider.len() == headers.len()
        && divider
            .iter()
            .all(|cell| cell.contains('-') && cell.chars().all(|character| matches!(character, '-' | ':')));
    if !divides {
        return None;
    }

    let rows = lines[2..]
        .iter()
        .map_while(|line| cells(line))
        .map(|mut row| {
            row.resize(headers.len(), String::new());
            row
        })
        .collect();

    Some((headers, rows))
}

fn cells(line: &str) -> Option<Row> {
    let line = line.trim();
    if !line.contains('|') {
        return None;
    }

    let line = line.strip_prefix('|').unwrap_or(line);
    let mut cells = vec![String::new()];
    let mut characters = line.chars().peekable();

    while let Some(character) = characters.next() {
        match character {
            '\\' if characters.next_if_eq(&'|').is_some() => push(&mut cells, '|'),
            '|' if characters.peek().is_none() => break,
            '|' => cells.push(String::new()),
            other => push(&mut cells, other),
        }
    }

    Some(cells.iter().map(|cell| plain(cell.trim())).collect())
}

fn push(cells: &mut [String], character: char) {
    if let Some(cell) = cells.last_mut() {
        cell.push(character);
    }
}

/// Draw a table, or return false when it has more columns than this supports. The console's table
/// takes a column count known at compile time.
fn print_table(console: &mut Console, headers: &[String], rows: &[Row]) -> bool {
    macro_rules! by_width {
        ($($width:literal)*) => {
            match headers.len() {
                $($width => fixed_table::<$width>(console, headers, rows),)*
                _ => return false,
            }
        };
    }

    by_width!(1 2 3 4 5 6 7 8 9 10 11 12);

    true
}

fn fixed_table<const N: usize>(console: &mut Console, headers: &[String], rows: &[Row]) {
    let fixed = |row: &[String]| std::array::from_fn::<_, N, _>(|column| row[column].clone());

    console.table(fixed(headers), rows.iter().map(|row| fixed(row)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_need_a_matching_divider_and_keep_escaped_pipes() {
        let lines = [
            "| Title | Note |",
            "| --- | :-: |",
            r"| One | a \| b |",
            "| Two |",
            "",
            "After",
        ];

        let (headers, rows) = table_at(&lines).expect("a table");
        assert_eq!(headers, ["Title", "Note"]);
        assert_eq!(rows, [["One", "a | b"], ["Two", ""]]);

        assert!(table_at(&["a | b", "plain text"]).is_none());
        assert!(table_at(&["| a | b |", "| --- |"]).is_none());
    }

    #[test]
    fn headlines_drop_control_characters_and_stay_short() {
        let step = Step::Reasoning {
            id: "1".into(),
            text: format!("\n\u{1b}[31m{}", "x".repeat(300)),
        };

        let headline = headline(&step);
        assert!(!headline.contains('\u{1b}'));
        assert!(headline.chars().count() < 120);
    }
}
