use thiserror::Error;

/// Top-level import failure modes. Parse failures and per-row failures are
/// distinct because the handler turns them into different HTTP responses.
#[derive(Debug, Error)]
pub enum ImportError {
    #[error("csv parse failed: {0}")]
    Parse(String),

    #[error("csv is empty (no header row)")]
    Empty,

    #[error("internal serialization error: {0}")]
    Serialize(#[source] serde_json::Error),
}

impl From<csv::Error> for ImportError {
    fn from(err: csv::Error) -> Self {
        Self::Parse(err.to_string())
    }
}

/// One per-row validation problem. `row_index` is zero-based excluding the
/// header; `field` is the resource field name (or empty for row-level
/// errors).
#[derive(Debug, Clone)]
pub struct RowError {
    pub row_index: usize,
    pub field: String,
    pub code: &'static str,
    pub message: String,
}

/// Aggregated row-level errors. The handler caps how many it forwards before
/// truncating.
#[derive(Debug, Clone)]
pub struct RowErrors {
    pub errors: Vec<RowError>,
}

impl RowErrors {
    #[must_use]
    pub const fn new() -> Self {
        Self { errors: Vec::new() }
    }

    pub fn push(&mut self, err: RowError) {
        self.errors.push(err);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.errors.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.errors.len()
    }

    pub fn extend(&mut self, iter: impl IntoIterator<Item = RowError>) {
        self.errors.extend(iter);
    }
}

impl Default for RowErrors {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn csv_parse_error() -> csv::Error {
        // Header declares two fields; the record has one, which `csv`
        // rejects as `UnequalLengths` when `flexible` isn't set.
        let mut rdr = csv::ReaderBuilder::new().from_reader(b"a,b\n1\n".as_slice());
        rdr.records().next().unwrap().unwrap_err()
    }

    fn json_parse_error() -> serde_json::Error {
        serde_json::from_str::<i32>("not json").unwrap_err()
    }

    #[test]
    fn parse_display_includes_underlying_message() {
        let err = ImportError::Parse("boom".to_string());
        assert_eq!(err.to_string(), "csv parse failed: boom");
    }

    #[test]
    fn empty_display_is_fixed_message() {
        let err = ImportError::Empty;
        assert_eq!(err.to_string(), "csv is empty (no header row)");
    }

    #[test]
    fn serialize_display_includes_underlying_message() {
        let json_err = json_parse_error();
        let expected = format!("internal serialization error: {json_err}");
        let err = ImportError::Serialize(json_err);
        assert_eq!(err.to_string(), expected);
    }

    #[test]
    fn csv_error_converts_into_parse_variant_with_same_message() {
        let csv_err = csv_parse_error();
        let expected = format!("csv parse failed: {csv_err}");
        let err: ImportError = csv_err.into();
        assert_eq!(err.to_string(), expected);
        assert!(matches!(err, ImportError::Parse(_)));
    }

    #[test]
    fn new_row_errors_is_empty() {
        let errors = RowErrors::new();
        assert!(errors.is_empty());
        assert_eq!(errors.len(), 0);
    }

    #[test]
    fn default_row_errors_is_empty() {
        let errors = RowErrors::default();
        assert!(errors.is_empty());
        assert_eq!(errors.len(), 0);
    }

    #[test]
    fn push_adds_a_single_row_error() {
        let mut errors = RowErrors::new();
        errors.push(RowError {
            row_index: 0,
            field: "name".to_string(),
            code: "required",
            message: "name is required".to_string(),
        });

        assert!(!errors.is_empty());
        assert_eq!(errors.len(), 1);
        assert_eq!(errors.errors[0].row_index, 0);
        assert_eq!(errors.errors[0].field, "name");
        assert_eq!(errors.errors[0].code, "required");
        assert_eq!(errors.errors[0].message, "name is required");
    }

    #[test]
    fn extend_appends_all_row_errors() {
        let mut errors = RowErrors::new();
        errors.extend(vec![
            RowError {
                row_index: 0,
                field: "name".to_string(),
                code: "required",
                message: "name is required".to_string(),
            },
            RowError {
                row_index: 1,
                field: String::new(),
                code: "row_invalid",
                message: "row could not be parsed".to_string(),
            },
        ]);

        assert_eq!(errors.len(), 2);
        assert_eq!(errors.errors[1].row_index, 1);
        assert_eq!(errors.errors[1].field, "");
        assert_eq!(errors.errors[1].code, "row_invalid");
    }
}
