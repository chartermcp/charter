//! Why a run failed, without the provider's own text: it can quote the API key or the request.

use laravel::ai::{InsufficientCredits, Overloaded, ProviderError, RateLimited};
use laravel::http::client;
use laravel::prelude::Enum;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    RejectedKey,
    NoCredit,
    RateLimited,
    Overloaded,
    TimedOut,
    Unreachable,
    Other,
}

impl FailureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::RejectedKey => "rejected_key",
            Self::NoCredit => "no_credit",
            Self::RateLimited => "rate_limited",
            Self::Overloaded => "overloaded",
            Self::TimedOut => "timed_out",
            Self::Unreachable => "unreachable",
            Self::Other => "other",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::RejectedKey => "The provider rejected this key.",
            Self::NoCredit => "The provider account has no credit left.",
            Self::RateLimited => "The provider is limiting requests. Try again shortly.",
            Self::Overloaded => "The provider is overloaded. Try again shortly.",
            Self::TimedOut => "The provider took too long to respond. Try again.",
            Self::Unreachable => "Assistant could not reach the provider. Try again shortly.",
            Self::Other => "Assistant could not complete this reply. Try again.",
        }
    }

    /// Whether another key could fix the failure.
    pub fn is_key_fault(self) -> bool {
        matches!(self, Self::RejectedKey | Self::NoCredit)
    }
}

/// A provider failure that is safe to log and report.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("Assistant run failed (provider: {provider}, kind: {kind:?}, status: {status:?})")]
pub struct RunFailure {
    pub provider: String,
    pub kind: FailureKind,
    pub status: Option<u16>,
}

impl RunFailure {
    /// Describe an error from `provider`, or return `None` when the provider didn't cause it.
    pub fn from_provider(provider: &str, error: &laravel::Error) -> Option<Self> {
        let (kind, status) = if error.is::<RateLimited>() {
            (FailureKind::RateLimited, None)
        } else if error.is::<Overloaded>() {
            (FailureKind::Overloaded, None)
        } else if error.is::<InsufficientCredits>() {
            (FailureKind::NoCredit, None)
        } else if let Some(error) = error.downcast_ref::<ProviderError>() {
            let kind = match error.status {
                Some(401 | 403) => FailureKind::RejectedKey,
                _ => FailureKind::Other,
            };
            (kind, error.status)
        } else {
            let error = error.downcast_ref::<client::Error>()?;
            let kind = match error {
                client::Error::Connection(error) if error.is_timeout() => FailureKind::TimedOut,
                client::Error::Connection(_) => FailureKind::Unreachable,
                _ => FailureKind::Other,
            };
            (kind, error.response().map(|response| response.status().as_u16()))
        };

        Some(Self {
            provider: provider.to_owned(),
            kind,
            status,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "sk-live-secret-value";

    fn failure(error: impl Into<laravel::Error>) -> RunFailure {
        RunFailure::from_provider("openai", &error.into()).expect("the provider caused this error")
    }

    #[test]
    fn typed_provider_errors_keep_their_cause_and_lose_their_text() {
        let rejected = failure(ProviderError::new("openai", Some(401), SECRET, false));
        let limited = failure(RateLimited::new("openai", SECRET, None));
        let overloaded = failure(Overloaded::new("openai", SECRET, None));
        let no_credit = failure(InsufficientCredits::new("openai", SECRET));
        let other = failure(ProviderError::new("openai", Some(400), SECRET, false));

        assert_eq!((rejected.kind, rejected.status), (FailureKind::RejectedKey, Some(401)));
        assert_eq!(limited.kind, FailureKind::RateLimited);
        assert_eq!(overloaded.kind, FailureKind::Overloaded);
        assert_eq!(no_credit.kind, FailureKind::NoCredit);
        assert_eq!((other.kind, other.status), (FailureKind::Other, Some(400)));

        for failure in [rejected, limited, overloaded, no_credit, other] {
            assert!(!format!("{failure} {failure:?} {}", failure.kind.message()).contains(SECRET));
        }
    }

    #[test]
    fn errors_from_outside_the_provider_are_not_described() {
        assert_eq!(
            RunFailure::from_provider("openai", &laravel::Error::msg("database is locked")),
            None
        );
    }
}
