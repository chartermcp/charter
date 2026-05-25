use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("database error: {0}")]
    Db(#[from] db::Error),

    #[error("serialize job payload: {0}")]
    Serialize(#[source] serde_json::Error),

    #[error("no handler registered for job_type `{0}`")]
    UnknownJobType(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Returned by [`crate::Job::handle`]. Carries the failure message that lands
/// in `queue_jobs.last_error` (or `queue_failed_jobs.last_error` after the
/// final attempt).
#[derive(Debug, Error)]
pub enum JobError {
    #[error("{0}")]
    Message(String),

    #[error("deserialize payload: {0}")]
    Deserialize(String),

    #[error(transparent)]
    Other(#[from] Box<dyn std::error::Error + Send + Sync>),
}

impl JobError {
    pub fn msg(s: impl Into<String>) -> Self {
        Self::Message(s.into())
    }
}
