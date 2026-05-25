use std::time::Duration;

/// Default backoff: 1s, 2s, 4s, 8s, … capped at 256s. `attempt` is the 1-based
/// attempt number that just failed; the returned duration is how long to wait
/// before the next attempt.
pub fn exponential(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(8);
    Duration::from_secs(1u64 << shift)
}
