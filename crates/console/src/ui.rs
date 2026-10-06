//! Small helpers shared by the console pages.

use http::header::{HeaderValue, SET_COOKIE};
use topcoat::context::Cx;
use topcoat::router::response::response_headers;

use crate::host::{ConsoleError, SessionUpdate};

pub(crate) fn lift(err: ConsoleError) -> topcoat::Error {
    let message = err.to_string();
    drop(err);
    topcoat::Error::msg(message)
}

/// Attach session `Set-Cookie` headers to the response, including redirects.
pub(crate) fn apply_cookies(cx: &Cx, update: &SessionUpdate) -> Result<(), ConsoleError> {
    for raw in &update.set_cookie {
        let value = HeaderValue::from_str(raw).map_err(|_| ConsoleError::Unavailable)?;
        response_headers(cx).append(SET_COOKIE, value);
    }
    Ok(())
}

/// How a host call turned out, so pages share one match on [`ConsoleError`].
pub(crate) enum Outcome<T> {
    Ready(T),
    SignIn,
    Unavailable,
    Failed(String),
}

/// Sort a host result into the page states every operator screen handles.
pub(crate) fn outcome<T>(result: Result<T, ConsoleError>) -> Outcome<T> {
    match result {
        Ok(value) => Outcome::Ready(value),
        Err(ConsoleError::Unauthenticated) => Outcome::SignIn,
        Err(ConsoleError::Forbidden) => Outcome::Unavailable,
        Err(
            err @ (ConsoleError::NotFound
            | ConsoleError::Invalid(_)
            | ConsoleError::Fields(_)
            | ConsoleError::Unavailable),
        ) => Outcome::Failed(err.to_string()),
    }
}

/// `1 item` or `3 items`.
pub(crate) fn count_label(count: usize, singular: &str, plural: &str) -> String {
    if count == 1 {
        format!("1 {singular}")
    } else {
        format!("{count} {plural}")
    }
}

/// A sentence a person can read. Field problems keep their messages.
pub(crate) fn explain(err: &ConsoleError) -> String {
    match err {
        ConsoleError::Fields(issues) if !issues.is_empty() => issues
            .iter()
            .map(|issue| issue.message.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        ConsoleError::Unauthenticated
        | ConsoleError::Forbidden
        | ConsoleError::NotFound
        | ConsoleError::Invalid(_)
        | ConsoleError::Fields(_)
        | ConsoleError::Unavailable => err.to_string(),
    }
}

/// Field issues that didn't match a control, joined for a banner.
pub(crate) fn unmatched_issues(
    issues: &[crate::host::FieldIssue],
    known: &[String],
) -> Option<String> {
    let extra: Vec<&str> = issues
        .iter()
        .filter(|issue| !known.iter().any(|name| name == &issue.field))
        .map(|issue| issue.message.as_str())
        .collect();
    if extra.is_empty() {
        None
    } else {
        Some(extra.join(" "))
    }
}
