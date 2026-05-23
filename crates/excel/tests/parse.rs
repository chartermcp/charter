#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::disallowed_macros,
    clippy::str_to_string
)]

use std::path::PathBuf;

use excel::{ColumnType, parse};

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
