use std::time::Duration;

/// Default backoff: 1s, 2s, 4s, 8s, … capped at 256s, for the 1-based
/// attempt number that just failed. `attempt == 0` is treated like `1`
/// rather than underflowing.
pub fn exponential(attempt: u32) -> Duration {
    let shift = attempt.saturating_sub(1).min(8);
    Duration::from_secs(1u64 << shift)
}

#[cfg(test)]
mod tests {
    use super::exponential;
    use std::time::Duration;

    #[test]
    fn first_attempt_waits_one_second() {
        assert_eq!(exponential(1), Duration::from_secs(1));
    }

    #[test]
    fn attempt_zero_is_treated_like_attempt_one() {
        assert_eq!(exponential(0), Duration::from_secs(1));
    }

    #[test]
    fn attempt_nine_hits_the_cap_boundary() {
        assert_eq!(exponential(9), Duration::from_secs(256));
    }

    #[test]
    fn far_past_the_cap_saturates_at_256_seconds() {
        assert_eq!(exponential(100), Duration::from_secs(256));
    }
}
