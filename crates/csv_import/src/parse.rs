use std::io;

use crate::error::ImportError;

/// In-memory CSV: header row + every data row as a `Vec<String>` of raw cells.
///
/// Whitespace around cells is preserved by `csv` (no implicit trim); the
/// coercion layer trims when interpreting numeric/bool/etc. types but leaves
/// `string`/`text` cells alone so leading/trailing spaces in user data
/// survive a round trip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCsv {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// Parse `reader` as a CSV with a single header row.
///
/// The first non-empty row is treated as the header; every subsequent row is
/// a data row aligned by position. Rows with fewer cells than the header are
/// padded with empty strings; extra cells are dropped (the column wasn't in
/// the header so we have nowhere to put them).
pub fn parse_csv<R: io::Read>(reader: R) -> Result<ParsedCsv, ImportError> {
    let mut rdr = csv::ReaderBuilder::new()
        .has_headers(true)
        .trim(csv::Trim::None)
        .flexible(true)
        .from_reader(reader);

    let headers: Vec<String> = rdr
        .headers()?
        .iter()
        .map(|s| s.trim().to_owned())
        .collect();

    if headers.is_empty() || headers.iter().all(String::is_empty) {
        return Err(ImportError::Empty);
    }

    let n = headers.len();
    let mut rows = Vec::new();
    for record in rdr.records() {
        let record = record?;
        let mut row: Vec<String> = record.iter().take(n).map(str::to_owned).collect();
        if row.len() < n {
            row.resize(n, String::new());
        }
        rows.push(row);
    }

    Ok(ParsedCsv { headers, rows })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> ParsedCsv {
        parse_csv(s.as_bytes()).expect("parse")
    }

    #[test]
    fn header_only() {
        let p = parse("a,b,c\n");
        assert_eq!(p.headers, ["a", "b", "c"]);
        assert!(p.rows.is_empty());
    }

    #[test]
    fn trims_header_whitespace() {
        let p = parse(" name , age \n");
        assert_eq!(p.headers, ["name", "age"]);
    }

    #[test]
    fn one_row() {
        let p = parse("name,age\nAlice,30\n");
        assert_eq!(p.rows, vec![vec!["Alice".to_owned(), "30".to_owned()]]);
    }

    #[test]
    fn pads_short_rows() {
        let p = parse("a,b,c\n1,2\n");
        assert_eq!(
            p.rows,
            vec![vec!["1".to_owned(), "2".to_owned(), String::new()]]
        );
    }

    #[test]
    fn drops_extra_cells() {
        let p = parse("a,b\n1,2,3\n");
        assert_eq!(p.rows, vec![vec!["1".to_owned(), "2".to_owned()]]);
    }

    #[test]
    fn quoted_cells() {
        let p = parse("note\n\"hello, world\"\n");
        assert_eq!(p.rows, vec![vec!["hello, world".to_owned()]]);
    }

    #[test]
    fn empty_input_errors() {
        assert!(matches!(
            parse_csv(b"".as_slice()),
            Err(ImportError::Empty | ImportError::Parse(_))
        ));
    }
}
