//! Regenerate `tests/fixtures/sample.xlsx`. Run with:
//!
//! ```sh
//! cargo run -p excel --example gen_fixture
//! ```

// Fixture generator: prints its output path on success and uses hard-coded
// column counts that comfortably fit in u16.
#![allow(
    clippy::print_stdout,
    clippy::disallowed_macros,
    clippy::cast_possible_truncation,
    clippy::type_complexity
)]

use std::path::PathBuf;

use rust_xlsxwriter::{ExcelDateTime, Format, Workbook};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("sample.xlsx");

    let mut wb = Workbook::new();
    let date_fmt = Format::new().set_num_format("yyyy-mm-dd");

    // --- Sheet 1: Users — one type per column, no surprises. ---
    let users = wb.add_worksheet();
    users.set_name("Users")?;
    for (col, name) in ["id", "email", "name", "score", "active", "signup"]
        .iter()
        .enumerate()
    {
        users.write(0, col as u16, *name)?;
    }
    let rows: &[(i32, &str, &str, f64, bool, (u16, u8, u8))] = &[
        (1, "alice@example.com", "Alice", 9.5, true, (2024, 1, 15)),
        (2, "bob@example.com", "Bob", 8.0, false, (2024, 2, 20)),
        (3, "carol@example.com", "Carol", 7.25, true, (2024, 3, 10)),
    ];
    for (i, (id, email, name, score, active, (y, m, d))) in rows.iter().enumerate() {
        let r = (i + 1) as u32;
        users.write(r, 0, *id)?;
        users.write(r, 1, *email)?;
        users.write(r, 2, *name)?;
        users.write(r, 3, *score)?;
        users.write_boolean(r, 4, *active)?;
        let dt = ExcelDateTime::from_ymd(*y, *m, *d)?;
        users.write_with_format(r, 5, &dt, &date_fmt)?;
    }

    // --- Sheet 2: Mixed — exercises edge cases (empty column, type mixing). ---
    let mixed = wb.add_worksheet();
    mixed.set_name("Mixed")?;
    for (col, name) in ["label", "value", "notes", "mixed"].iter().enumerate() {
        mixed.write(0, col as u16, *name)?;
    }
    // label=String, value=Float (int+float widens), notes=Empty, mixed=String (string+bool)
    mixed.write(1, 0, "alpha")?;
    mixed.write(1, 1, 1)?;
    mixed.write(1, 3, "yes")?;

    mixed.write(2, 0, "beta")?;
    mixed.write(2, 1, 2.5)?;
    mixed.write_boolean(2, 3, true)?;

    mixed.write(3, 0, "gamma")?;
    mixed.write(3, 1, 3)?;
    mixed.write(3, 3, "no")?;

    wb.save(&out)?;
    println!("wrote {}", out.display());
    Ok(())
}
