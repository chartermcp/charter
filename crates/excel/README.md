# excel

Read an Excel workbook and describe its shape: every sheet's name, and for
each sheet every column's name (from the first row) and inferred type. Backed
by [`calamine`](https://crates.io/crates/calamine), so xlsx, xls, xlsb, and
ods are all auto-detected from the file's bytes.

`parse` returns a schema. `read_sheet` returns one sheet's cell values as
strings, for callers that want the data too.

## Quick start

```rust
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let wb = excel::parse("data/report.xlsx")?;
    for sheet in &wb.sheets {
        println!("# {}", sheet.name);
        for col in &sheet.columns {
            println!("  {:<24} {:?}", col.name, col.ty);
        }
    }
    Ok(())
}
```

Example output for the fixture in `tests/fixtures/sample.xlsx`:

```text
# Users
  id                       Float
  email                    String
  name                     String
  score                    Float
  active                   Boolean
  signup                   DateTime
# Mixed
  label                    String
  value                    Float
  notes                    Empty
  mixed                    String
```

## Model

```rust
pub struct Workbook  { pub sheets: Vec<Sheet> }
pub struct Sheet     { pub name: String, pub columns: Vec<Column> }
pub struct Column    { pub name: String, pub ty: ColumnType }
pub struct SheetData { pub name: String, pub headers: Vec<String>, pub rows: Vec<Vec<String>> }

pub enum ColumnType {
    String,
    Integer,
    Float,
    Boolean,
    DateTime,
    Duration,
    Empty,
}
```

`parse(path) -> Result<Workbook>` opens the workbook, iterates sheets in
declaration order, and treats row 0 of each sheet as the header.

## Cell values

`read_sheet(path, sheet) -> Result<SheetData>` reads one sheet's header row
and every data row below it as strings, naming headers exactly as `parse`
names columns. Rows shorter than the header are padded with empty strings and
longer ones truncated, so every row is the header's width. An empty cell reads
as `""`; a date/time cell reads as the date it stands for rather than the
serial number Excel stores. An unknown sheet name is `Error::MissingSheet`.

```rust
let data = excel::read_sheet("data/report.xlsx", "Users")?;
assert_eq!(data.headers, ["id", "email", "name", "score", "active", "signup"]);
```

## Column names

| Header cell                | Column name              |
|----------------------------|--------------------------|
| Non-empty string           | trimmed string           |
| Empty cell or whitespace   | `column_<N>` (1-indexed) |
| Number / bool / date       | the cell's `Display`     |

## Type inference

Each cell below the header is classified, then folded into the column's
running type:

| Cell                                | Classification |
|-------------------------------------|----------------|
| `Empty`, or `""`                    | `Empty`        |
| Non-empty string                    | `String`       |
| Integer                             | `Integer`      |
| Float                               | `Float`        |
| Boolean                             | `Boolean`      |
| Excel date/time, or ISO date/time   | `DateTime`     |
| Excel duration, or ISO duration     | `Duration`     |
| `#NAME?` / `#REF!` / other error    | `String`       |

Fold rules:

| Running        | Cell           | Result    |
|----------------|----------------|-----------|
| `Empty` / none | any `X`        | `X`       |
| `X`            | `Empty`        | `X`       |
| `X`            | `X`            | `X`       |
| `Integer`      | `Float`        | `Float`   |
| `Float`        | `Integer`      | `Float`   |
| anything else  | mismatched     | `String`  |

A column that is empty below the header is reported as `Empty`.

> **xlsx note:** xlsx stores every number as a 64-bit float, so even
> integer-valued columns (`1`, `2`, `3` in the sheet) surface as
> `ColumnType::Float`. `Integer` typically appears for binary `.xls` /
> `.xlsb` workbooks.

## Errors

`excel::Error` wraps `calamine::Error` (file IO, malformed workbook), plus
`MissingSheet` for a sheet name the workbook doesn't have. Convert with `?`
and let it propagate.

## Test fixture

`tests/fixtures/sample.xlsx` is a real workbook with two sheets exercising
every `ColumnType` and the fold rules. To regenerate it (after editing the
generator):

```sh
cargo run -p excel --example gen_fixture
```

The integration test in `tests/parse.rs` parses this file and pins the
expected schema.
