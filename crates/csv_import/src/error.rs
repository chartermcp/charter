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

/// One per-row validation problem.
///
/// `row_index` is zero-based **excluding the header**; `field` is the
/// resource field name (or empty for row-level errors). `code` matches the
/// JSON:API error code the handler will emit.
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
