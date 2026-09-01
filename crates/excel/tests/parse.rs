#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::path::PathBuf;

use excel::{ColumnType, Error, parse, read_sheet};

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
