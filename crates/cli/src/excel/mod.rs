//! Read an Excel file and describe its sheets as `(sheet name, columns)` where
//! each column has a name (from the first row) and an inferred type derived
//! from the values below the header. [`read_sheet`] returns one sheet's cell
//! values as strings, for callers that also want the data.

#![cfg_attr(
    test,
    allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::print_stdout,
        clippy::print_stderr,
        clippy::disallowed_macros,
        clippy::str_to_string,
    )
)]

use std::path::Path;

use calamine::{Data, DataType, Range, Reader, open_workbook_auto};

/// Failure opening the workbook file or reading one of its sheets.
#[derive(Debug, thiserror::Error)]
pub(crate) enum Error {
    #[error(transparent)]
    Calamine(#[from] calamine::Error),
    #[error("workbook has no sheet named `{0}`")]
    MissingSheet(String),
}

/// Shorthand for a result carrying an [`Error`].
pub(crate) type Result<T> = std::result::Result<T, Error>;

/// Every sheet found in the workbook.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Workbook {
    pub(crate) sheets: Vec<Sheet>,
}

/// One worksheet: its name and the columns inferred from its header and data rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Sheet {
    pub(crate) name: String,
    pub(crate) columns: Vec<Column>,
}

/// A column's header name and its inferred [`ColumnType`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) ty: ColumnType,
}

/// A column's data type, inferred by scanning every row below the header.
///
/// `Empty` covers both "no data rows" and "every value in this column was blank".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColumnType {
    String,
    Integer,
    Float,
    Boolean,
    DateTime,
    Duration,
    Empty,
}

/// One sheet's header row and every data row below it, as strings.
///
/// Headers are named the same way [`parse`] names columns, so a schema built
/// from [`Sheet`] and the data read here agree on column names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SheetData {
    pub(crate) name: String,
    pub(crate) headers: Vec<String>,
    pub(crate) rows: Vec<Vec<String>>,
}

/// Open the workbook at `path` (xlsx/xls/xlsb/ods auto-detected) and return
/// every sheet with its inferred column schema.
pub(crate) fn parse<P: AsRef<Path>>(path: P) -> Result<Workbook> {
    let mut wb = open_workbook_auto(path.as_ref())?;
    let names: Vec<String> = wb.sheet_names();
    let mut sheets = Vec::with_capacity(names.len());
    for name in names {
        let range = wb.worksheet_range(&name)?;
        sheets.push(sheet_from_range(name, &range));
    }
    Ok(Workbook { sheets })
}

/// Read `sheet`'s header row and every data row below it as strings.
///
/// Short rows are padded with empty strings to the header width and long rows
/// are truncated to it. Errors with [`Error::MissingSheet`] when the workbook
/// has no such sheet.
pub(crate) fn read_sheet<P: AsRef<Path>>(path: P, sheet: &str) -> Result<SheetData> {
    let mut wb = open_workbook_auto(path.as_ref())?;
    if !wb.sheet_names().iter().any(|n| n == sheet) {
        return Err(Error::MissingSheet(sheet.to_owned()));
    }
    let range = wb.worksheet_range(sheet)?;
    Ok(sheet_data_from_range(sheet.to_owned(), &range))
}

fn sheet_data_from_range(name: String, range: &Range<Data>) -> SheetData {
    let mut rows = range.rows();
    let Some(header) = rows.next() else {
        return SheetData {
            name,
            headers: Vec::new(),
            rows: Vec::new(),
        };
    };
    let headers: Vec<String> = header
        .iter()
        .enumerate()
        .map(|(i, cell)| header_name(cell, i))
        .collect();
    let width = headers.len();
    let rows = rows
        .map(|row| {
            let mut cells: Vec<String> = row.iter().take(width).map(cell_value).collect();
            cells.resize(width, String::new());
            cells
        })
        .collect();
    SheetData {
        name,
        headers,
        rows,
    }
}

fn cell_value(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        // An Excel date/time cell displays as its serial number (45306), so
        // render the date it stands for instead.
        Data::DateTime(dt) if !dt.is_duration() => cell
            .as_datetime()
            .map_or_else(|| cell.to_string(), |dt| dt.to_string()),
        Data::String(_)
        | Data::Int(_)
        | Data::Float(_)
        | Data::Bool(_)
        | Data::DateTime(_)
        | Data::DateTimeIso(_)
        | Data::DurationIso(_)
        | Data::Error(_) => cell.to_string(),
    }
}

fn sheet_from_range(name: String, range: &Range<Data>) -> Sheet {
    let mut rows = range.rows();
    let Some(header) = rows.next() else {
        return Sheet {
            name,
            columns: Vec::new(),
        };
    };
    let mut inferred: Vec<Option<ColumnType>> = vec![None; header.len()];
    for row in rows {
        for (i, cell) in row.iter().enumerate().take(header.len()) {
            inferred[i] = Some(merge(inferred[i], classify(cell)));
        }
    }
    let columns = header
        .iter()
        .enumerate()
        .map(|(i, cell)| Column {
            name: header_name(cell, i),
            ty: inferred[i].unwrap_or(ColumnType::Empty),
        })
        .collect();
    Sheet { name, columns }
}

fn header_name(cell: &Data, index: usize) -> String {
    match cell {
        Data::String(s) if !s.trim().is_empty() => s.trim().to_owned(),
        Data::Empty | Data::String(_) => format!("column_{}", index + 1),
        Data::Int(_)
        | Data::Float(_)
        | Data::Bool(_)
        | Data::DateTime(_)
        | Data::DateTimeIso(_)
        | Data::DurationIso(_)
        | Data::Error(_) => cell.to_string(),
    }
}

fn classify(cell: &Data) -> ColumnType {
    match cell {
        Data::Empty => ColumnType::Empty,
        Data::String(s) if s.is_empty() => ColumnType::Empty,
        // `Error` cells surface as opaque error strings to downstream callers,
        // so they classify the same as ordinary string cells.
        Data::String(_) | Data::Error(_) => ColumnType::String,
        Data::Int(_) => ColumnType::Integer,
        Data::Float(_) => ColumnType::Float,
        Data::Bool(_) => ColumnType::Boolean,
        Data::DateTime(dt) => {
            if dt.is_duration() {
                ColumnType::Duration
            } else {
                ColumnType::DateTime
            }
        }
        Data::DateTimeIso(_) => ColumnType::DateTime,
        Data::DurationIso(_) => ColumnType::Duration,
    }
}

/// Fold a new observation into the column's running type. `Empty` never
/// wins over a concrete type; `Integer`/`Float` widen to `Float`; any other
/// disagreement collapses to `String`.
fn merge(current: Option<ColumnType>, new: ColumnType) -> ColumnType {
    use ColumnType::{Empty, Float, Integer, String};
    match (current, new) {
        (None | Some(Empty), k) | (Some(k), Empty) => k,
        (Some(a), b) if a == b => a,
        (Some(Integer), Float) | (Some(Float), Integer) => Float,
        _ => String,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use calamine::Data;

    #[test]
    fn merge_promotes_int_and_float_to_float() {
        let t = merge(Some(ColumnType::Integer), ColumnType::Float);
        assert_eq!(t, ColumnType::Float);
        let t = merge(Some(ColumnType::Float), ColumnType::Integer);
        assert_eq!(t, ColumnType::Float);
    }

    #[test]
    fn merge_keeps_first_concrete_over_empty() {
        let t = merge(Some(ColumnType::Empty), ColumnType::String);
        assert_eq!(t, ColumnType::String);
        let t = merge(Some(ColumnType::Boolean), ColumnType::Empty);
        assert_eq!(t, ColumnType::Boolean);
    }

    #[test]
    fn merge_collapses_unrelated_to_string() {
        let t = merge(Some(ColumnType::Boolean), ColumnType::Integer);
        assert_eq!(t, ColumnType::String);
    }

    #[test]
    fn classifies_primitives() {
        assert_eq!(classify(&Data::Empty), ColumnType::Empty);
        assert_eq!(classify(&Data::String(String::new())), ColumnType::Empty);
        assert_eq!(classify(&Data::String("x".into())), ColumnType::String);
        assert_eq!(classify(&Data::Int(1)), ColumnType::Integer);
        assert_eq!(classify(&Data::Float(1.5)), ColumnType::Float);
        assert_eq!(classify(&Data::Bool(true)), ColumnType::Boolean);
        assert_eq!(
            classify(&Data::DateTimeIso("2024-01-01".into())),
            ColumnType::DateTime
        );
        assert_eq!(
            classify(&Data::DurationIso("PT1H".into())),
            ColumnType::Duration
        );
    }

    #[test]
    fn header_fallback_for_blank_cells() {
        assert_eq!(header_name(&Data::Empty, 0), "column_1");
        assert_eq!(header_name(&Data::String("  ".into()), 2), "column_3");
        assert_eq!(header_name(&Data::String(" id ".into()), 0), "id");
    }

    #[test]
    fn sheet_from_range_uses_first_row_as_header_and_infers_types() {
        // | id | name  | score | active |
        // | 1  | alice | 9.5   | true   |
        // | 2  | bob   | 8     | false  |
        let cells = vec![
            Data::String("id".into()),
            Data::String("name".into()),
            Data::String("score".into()),
            Data::String("active".into()),
            Data::Int(1),
            Data::String("alice".into()),
            Data::Float(9.5),
            Data::Bool(true),
            Data::Int(2),
            Data::String("bob".into()),
            Data::Int(8),
            Data::Bool(false),
        ];
        let range = Range::from_sparse(
            cells
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let row = u32::try_from(i / 4).expect("test fixture has < u32::MAX rows");
                    let col = u32::try_from(i % 4).expect("test fixture has < u32::MAX cols");
                    calamine::Cell::new((row, col), v)
                })
                .collect(),
        );
        let sheet = sheet_from_range("Sheet1".into(), &range);
        assert_eq!(sheet.name, "Sheet1");
        assert_eq!(
            sheet.columns,
            vec![
                Column {
                    name: "id".into(),
                    ty: ColumnType::Integer
                },
                Column {
                    name: "name".into(),
                    ty: ColumnType::String
                },
                Column {
                    name: "score".into(),
                    ty: ColumnType::Float
                },
                Column {
                    name: "active".into(),
                    ty: ColumnType::Boolean
                },
            ]
        );
    }

    #[test]
    fn empty_column_below_header_yields_empty_type() {
        let cells = vec![
            Data::String("a".into()),
            Data::String("b".into()),
            Data::Int(1),
            Data::Empty,
        ];
        let range = Range::from_sparse(
            cells
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let row = u32::try_from(i / 2).expect("test fixture has < u32::MAX rows");
                    let col = u32::try_from(i % 2).expect("test fixture has < u32::MAX cols");
                    calamine::Cell::new((row, col), v)
                })
                .collect(),
        );
        let sheet = sheet_from_range("S".into(), &range);
        assert_eq!(sheet.columns[0].ty, ColumnType::Integer);
        assert_eq!(sheet.columns[1].ty, ColumnType::Empty);
    }

    #[test]
    fn sheet_data_reads_every_row_at_the_header_width() {
        let cells = vec![
            Data::String("a".into()),
            Data::String("b".into()),
            Data::Int(1),
            Data::Empty,
            Data::Int(2),
            Data::String("x".into()),
        ];
        let range = Range::from_sparse(
            cells
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let row = u32::try_from(i / 2).expect("test fixture has < u32::MAX rows");
                    let col = u32::try_from(i % 2).expect("test fixture has < u32::MAX cols");
                    calamine::Cell::new((row, col), v)
                })
                .collect(),
        );
        let data = sheet_data_from_range("S".into(), &range);
        assert_eq!(data.headers, vec!["a", "b"]);
        assert_eq!(data.rows, vec![vec!["1", ""], vec!["2", "x"]]);
    }

    #[test]
    fn cell_value_renders_empty_as_the_empty_string() {
        assert_eq!(cell_value(&Data::Empty), "");
        assert_eq!(cell_value(&Data::Bool(true)), "true");
        assert_eq!(cell_value(&Data::Float(9.5)), "9.5");
    }

    #[test]
    fn mixed_column_collapses_to_string() {
        let cells = vec![Data::String("x".into()), Data::Int(1), Data::Bool(true)];
        let range = Range::from_sparse(
            cells
                .into_iter()
                .enumerate()
                .map(|(i, v)| {
                    let row = u32::try_from(i).expect("test fixture has < u32::MAX rows");
                    calamine::Cell::new((row, 0), v)
                })
                .collect(),
        );
        let sheet = sheet_from_range("S".into(), &range);
        assert_eq!(sheet.columns[0].ty, ColumnType::String);
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("sample.xlsx")
    }

    #[test]
    fn parses_sample_xlsx_into_expected_shape() {
        let wb = parse(fixture()).expect("parse sample.xlsx");
        let names: Vec<_> = wb.sheets.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Users", "Mixed"]);

        let users = wb.sheets.iter().find(|s| s.name == "Users").unwrap();
        let users_cols: Vec<_> = users
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.ty))
            .collect();
        assert_eq!(
            users_cols,
            vec![
                ("id", ColumnType::Float),
                ("email", ColumnType::String),
                ("name", ColumnType::String),
                ("score", ColumnType::Float),
                ("active", ColumnType::Boolean),
                ("signup", ColumnType::DateTime),
            ],
            "xlsx stores all numbers as f64, so even integer-valued columns surface as Float"
        );

        let mixed = wb.sheets.iter().find(|s| s.name == "Mixed").unwrap();
        let mixed_cols: Vec<_> = mixed
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.ty))
            .collect();
        assert_eq!(
            mixed_cols,
            vec![
                ("label", ColumnType::String),
                ("value", ColumnType::Float),
                ("notes", ColumnType::Empty),
                ("mixed", ColumnType::String),
            ]
        );
    }

    #[test]
    fn reads_users_sheet_values_as_strings() {
        let data = read_sheet(fixture(), "Users").expect("read Users");
        assert_eq!(data.name, "Users");
        assert_eq!(
            data.headers,
            vec!["id", "email", "name", "score", "active", "signup"]
        );
        assert_eq!(
            data.rows,
            vec![
                vec![
                    "1",
                    "alice@example.com",
                    "Alice",
                    "9.5",
                    "true",
                    "2024-01-15 00:00:00"
                ],
                vec![
                    "2",
                    "bob@example.com",
                    "Bob",
                    "8",
                    "false",
                    "2024-02-20 00:00:00"
                ],
                vec![
                    "3",
                    "carol@example.com",
                    "Carol",
                    "7.25",
                    "true",
                    "2024-03-10 00:00:00"
                ],
            ]
        );
    }

    #[test]
    fn pads_cells_the_sheet_leaves_blank() {
        let data = read_sheet(fixture(), "Mixed").expect("read Mixed");
        assert_eq!(data.headers, vec!["label", "value", "notes", "mixed"]);
        assert!(
            data.rows.iter().all(|row| row.len() == 4),
            "every row is padded to the header width: {:?}",
            data.rows
        );
        assert_eq!(data.rows[0], vec!["alpha", "1", "", "yes"]);
        assert_eq!(data.rows[1], vec!["beta", "2.5", "", "true"]);
    }

    #[test]
    fn unknown_sheet_name_is_an_error() {
        let err = read_sheet(fixture(), "Nope").expect_err("no sheet named Nope");
        assert!(
            matches!(&err, Error::MissingSheet(name) if name == "Nope"),
            "expected MissingSheet, got {err:?}"
        );
    }
}
