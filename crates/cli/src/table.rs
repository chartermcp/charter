//! Pretty and piped rendering shared by every `charter` command group.
//!
//! `output.rs`'s module doc calls stdout "the result — the part a script
//! would pipe", so every renderer here checks [`IsTerminal`] itself and
//! falls back to today's plain tab-separated lines when stdout is
//! redirected — `charter resources ls | awk -F'\t'` keeps working
//! byte-for-byte.

use std::io::{self, IsTerminal};

use comfy_table::presets::UTF8_BORDERS_ONLY;
use comfy_table::{ContentArrangement, Table};

use crate::output;

/// Render as a bordered table on a terminal, or headerless tab-separated
/// columns when stdout is redirected.
pub(crate) fn render(headers: &[&str], rows: &[Vec<String>]) -> crate::Result<()> {
    if io::stdout().is_terminal() {
        return output::result(format_args!("{}", pretty(headers, rows)));
    }
    if rows.is_empty() {
        return Ok(());
    }
    output::result(format_args!("{}", tsv(rows)))
}

/// Print an identity block: a two-column table on a terminal, or
/// self-labelling `label:\tvalue` lines when redirected so each still
/// stands alone for `grep`.
pub(crate) fn key_values(pairs: &[(&str, String)]) -> crate::Result<()> {
    if io::stdout().is_terminal() {
        return output::result(format_args!("{}", pretty_pairs(pairs, width_override())));
    }
    for (label, value) in pairs {
        output::result(format_args!("{label}:\t{value}"))?;
    }
    Ok(())
}

/// One "Fields"/"Permissions"-style section of `resources view`: a titled
/// table on a terminal, or the current `noun:\t...` / `plural:\t(none)`
/// lines when redirected. An empty list gets a plain "(none)" line rather
/// than an empty table, on a terminal, so absence still reads clearly.
pub(crate) fn section(
    title: &str,
    headers: &[&str],
    rows: &[Vec<String>],
    noun: &str,
    plural: &str,
) -> crate::Result<()> {
    if io::stdout().is_terminal() {
        output::result(format_args!("\n{title}"))?;
        return if rows.is_empty() {
            output::result(format_args!("(none)"))
        } else {
            output::result(format_args!("{}", pretty(headers, rows)))
        };
    }

    if rows.is_empty() {
        return output::result(format_args!("{plural}:\t(none)"));
    }
    for row in rows {
        output::result(format_args!("{noun}:\t{}", row.join("\t")))?;
    }
    Ok(())
}

/// A created record: the full row as a table on a terminal, or just its id
/// when redirected, so `charter resources create x | pbcopy` still captures
/// the identifier.
pub(crate) fn record_or_id(pairs: &[(&str, String)], id: &str) -> crate::Result<()> {
    if io::stdout().is_terminal() {
        return output::result(format_args!("{}", pretty_pairs(pairs, width_override())));
    }
    output::result(format_args!("{id}"))
}

/// A mutated record, shown only on a terminal: piped callers of `enable`
/// and `disable` get no stdout today and nothing here should change that.
pub(crate) fn record_if_tty(pairs: &[(&str, String)]) -> crate::Result<()> {
    if io::stdout().is_terminal() {
        return output::result(format_args!("{}", pretty_pairs(pairs, width_override())));
    }
    Ok(())
}

/// Narrower than this and Dynamic arrangement gives up on columns and
/// stacks one character per line, which is unreadable. A pty with an unset
/// window size reports 0 — `script`, `docker run -t` without a size, and
/// some CI runners all do — so treat anything implausible as "unknown" and
/// use a width that renders sanely instead.
const MIN_USABLE_WIDTH: u16 = 40;
const FALLBACK_WIDTH: u16 = 100;
const _: () = assert!(FALLBACK_WIDTH >= MIN_USABLE_WIDTH);

/// Table formatter: every header and cell rendered as UTF-8 box art, with a
/// header rule and no lines between rows. No color or other styling,
/// matching the rest of this CLI's output. Lets comfy-table detect the
/// real terminal width; only ever called once `render`/`section` have
/// already confirmed stdout is a terminal, so that detection path is live.
fn pretty(headers: &[&str], rows: &[Vec<String>]) -> String {
    pretty_with_width(headers, rows, width_override())
}

/// `None` to let comfy-table use the terminal width it detected, or an
/// explicit fallback when that width is missing or too small to lay columns
/// out in.
fn width_override() -> Option<u16> {
    match Table::new().width() {
        Some(width) if width >= MIN_USABLE_WIDTH => None,
        Some(_) | None => Some(FALLBACK_WIDTH),
    }
}

/// Pure formatter behind [`pretty`]: `width` overrides comfy-table's own
/// terminal-width lookup, which tests need since they don't run attached to
/// a real terminal and must wrap at a known width to stay deterministic.
fn pretty_with_width(headers: &[&str], rows: &[Vec<String>], width: Option<u16>) -> String {
    build(Some(headers), rows, width)
}

/// Label/value table for [`key_values`]. No header row: `FIELD`/`VALUE`
/// would only restate what the labels already say.
fn pretty_pairs(pairs: &[(&str, String)], width: Option<u16>) -> String {
    let rows: Vec<Vec<String>> = pairs
        .iter()
        .map(|(label, value)| vec![(*label).to_owned(), value.clone()])
        .collect();
    build(None, &rows, width)
}

fn build(headers: Option<&[&str]>, rows: &[Vec<String>], width: Option<u16>) -> String {
    let mut table = Table::new();
    table
        .load_style(UTF8_BORDERS_ONLY)
        .set_content_arrangement(ContentArrangement::Dynamic);
    if let Some(headers) = headers {
        table.set_header(headers.to_vec());
    }
    if let Some(width) = width {
        table.set_width(width);
    }
    for row in rows {
        table.add_row(row);
    }
    table.to_string()
}

/// Pure formatter: one line per row, cells joined by a single tab, no
/// header — headerless TSV is what `awk`/`cut` want.
fn tsv(rows: &[Vec<String>]) -> String {
    rows.iter()
        .map(|row| row.join("\t"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Every `pretty*` test below pins this width rather than calling
    // `pretty()`: `cargo test` isn't attached to a real terminal, so
    // comfy-table's own width lookup would be unreliable here, and the wrap
    // test specifically needs a known width to wrap against.
    const TEST_WIDTH: u16 = 100;

    fn rows() -> Vec<Vec<String>> {
        vec![
            vec!["1".to_owned(), "posts".to_owned(), "enabled".to_owned()],
            vec!["2".to_owned(), "comments".to_owned(), "disabled".to_owned()],
        ]
    }

    #[test]
    fn tsv_emits_no_header_row() {
        let rendered = tsv(&rows());

        assert!(
            !rendered.contains("ID") && !rendered.contains("NAME"),
            "tsv output must not include a header row: {rendered:?}"
        );
    }

    #[test]
    fn tsv_joins_cells_with_a_single_tab() {
        let rendered = tsv(&[vec![
            "1".to_owned(),
            "posts".to_owned(),
            "enabled".to_owned(),
            "read-write".to_owned(),
            "authenticated".to_owned(),
        ]]);

        assert_eq!(rendered, "1\tposts\tenabled\tread-write\tauthenticated");
    }

    #[test]
    fn tsv_output_matches_the_historical_list_row_format() {
        // `handle_list` printed exactly one tab-joined row per line, no
        // header, before pretty tables existed. Piped consumers must keep
        // seeing exactly this.
        let rendered = tsv(&rows());

        assert_eq!(rendered, "1\tposts\tenabled\n2\tcomments\tdisabled");
    }

    #[test]
    fn pretty_includes_the_header_text() {
        let rendered = pretty_with_width(&["ID", "NAME", "STATE"], &rows(), Some(TEST_WIDTH));

        assert!(rendered.contains("ID"));
        assert!(rendered.contains("NAME"));
        assert!(rendered.contains("STATE"));
    }

    #[test]
    fn pretty_includes_every_cell_text() {
        let rendered = pretty_with_width(&["ID", "NAME", "STATE"], &rows(), Some(TEST_WIDTH));

        assert!(rendered.contains("posts"));
        assert!(rendered.contains("comments"));
        assert!(rendered.contains("enabled"));
        assert!(rendered.contains("disabled"));
    }

    #[test]
    fn pretty_on_an_empty_row_set_does_not_panic() {
        let rendered = pretty_with_width(&["ID", "NAME"], &[], Some(TEST_WIDTH));

        assert!(rendered.contains("ID"));
        assert!(rendered.contains("NAME"));
    }

    #[test]
    fn pretty_wraps_a_long_cell_across_multiple_lines_instead_of_truncating() {
        let long = "a really long description that must wrap inside its column instead of \
                     stretching the table past its configured width"
            .to_owned();
        let rendered = pretty_with_width(
            &["ID", "DESCRIPTION"],
            &[vec!["1".to_owned(), long.clone()]],
            Some(TEST_WIDTH),
        );

        // A truncating renderer would end the cell in comfy-table's `...`
        // indicator and never print the tail of `long`; a wrapping one
        // prints every word, just split across several lines.
        assert!(
            !rendered.contains('\u{2026}'),
            "expected wrapping, found a truncation ellipsis: {rendered}"
        );
        for word in long.split_whitespace() {
            assert!(
                rendered.contains(word),
                "expected wrapped output to still contain {word:?}: {rendered}"
            );
        }
        assert!(
            rendered.lines().count() > 4,
            "expected the long cell to wrap across multiple lines: {rendered}"
        );
    }

    /// A pty with an unset window size reports 0, and laying a table out in
    /// 0 columns stacks one character per line. `width_override` is what
    /// keeps that from reaching a user.
    #[test]
    fn a_degenerate_terminal_width_would_render_unreadably() {
        let stacked = pretty_with_width(&["ID", "NAME"], &rows(), Some(0));

        assert!(
            stacked.lines().count() > rows().len() + 4,
            "expected width 0 to stack characters vertically: {stacked}"
        );
    }

    #[test]
    fn the_fallback_width_renders_each_row_on_one_line() {
        let rendered = pretty_with_width(&["ID", "NAME"], &rows(), Some(FALLBACK_WIDTH));

        // Two data rows, plus the top border, header, header rule and
        // bottom border: nothing wrapped onto a continuation line.
        assert_eq!(rendered.lines().count(), 6, "{rendered}");
    }

    fn pairs() -> Vec<(&'static str, String)> {
        vec![
            ("id", "1".to_owned()),
            ("name", "posts".to_owned()),
            ("description", "Blog posts".to_owned()),
        ]
    }

    #[test]
    fn pretty_pairs_renders_every_label_and_value() {
        let rendered = pretty_pairs(&pairs(), Some(TEST_WIDTH));

        for (label, value) in pairs() {
            assert!(rendered.contains(label), "missing {label}: {rendered}");
            assert!(rendered.contains(&value), "missing {value}: {rendered}");
        }
    }

    #[test]
    fn pretty_pairs_has_no_header_row() {
        let rendered = pretty_pairs(&pairs(), Some(TEST_WIDTH));

        // Three pairs plus a top and bottom border. A header would add its
        // own row and the `╞═══╡` rule on top of that.
        assert_eq!(rendered.lines().count(), 5, "{rendered}");
        assert!(!rendered.contains('╞'), "{rendered}");
    }

    // `record_or_id` and `record_if_tty` only pick which of these
    // already-tested renderers to use, gated on `IsTerminal`, which isn't
    // exercisable from a non-terminal test process; `pretty_pairs_*` above
    // covers the table branch both of them render on a terminal.

    #[test]
    fn pretty_pairs_matches_the_pairs_a_created_or_mutated_record_would_show() {
        // Same fixture `handle_create`/`handle_set_enabled` build via
        // `identity()`: id, name, and an optional description.
        let created = vec![
            ("id", "1".to_owned()),
            ("name", "posts".to_owned()),
            ("description", "Blog posts".to_owned()),
        ];
        let rendered = pretty_pairs(&created, Some(TEST_WIDTH));

        for (label, value) in &created {
            assert!(rendered.contains(label), "missing {label}: {rendered}");
            assert!(rendered.contains(value), "missing {value}: {rendered}");
        }
    }
}
