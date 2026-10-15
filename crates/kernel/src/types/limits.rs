//! Range limits the HTTP/MCP surfaces and the config importer both enforce,
//! so a webhook retry policy is refused the same way whichever door it
//! arrives through.
//!
//! [`RetryPolicy`] is the value object for webhook delivery retries.

/// The cap in the signed form `queue::Job::MAX_ATTEMPTS` is declared in.
/// Written here rather than converted from [`MAX_WEBHOOK_ATTEMPTS`], so the
/// job and the validators read one literal.
pub const MAX_WEBHOOK_ATTEMPTS_BUDGET: i32 = 20;

/// Most delivery attempts a webhook may ask for. The delivery job stops here,
/// so a stored policy can never promise retries the queue won't run.
pub const MAX_WEBHOOK_ATTEMPTS: u32 = MAX_WEBHOOK_ATTEMPTS_BUDGET.unsigned_abs();

/// Largest `backoffMultiplier` a retry policy may ask for.
const MAX_BACKOFF_MULTIPLIER: f64 = 10.0;

const MAX_ATTEMPTS_FIELD: &str = "retry_config.max_attempts";
const BACKOFF_MULTIPLIER_FIELD: &str = "retry_config.backoff_multiplier";
const INITIAL_DELAY_FIELD: &str = "retry_config.initial_delay_ms";
const MAX_DELAY_FIELD: &str = "retry_config.max_delay_ms";

/// A webhook retry policy's four numbers, in the form [`RetryPolicy::violations`]
/// checks. Callers build one from whatever shape they parsed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RetryPolicy {
    pub max_attempts: u32,
    pub backoff_multiplier: f64,
    pub initial_delay_ms: u64,
    pub max_delay_ms: u64,
}

/// One value a [`RetryPolicy`] is refused for: the field it belongs to, and a
/// message written for whoever supplied it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryViolation {
    pub field: &'static str,
    pub message: String,
}

impl std::fmt::Display for RetryPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "max_attempts={}, backoff_multiplier={}, initial_delay_ms={}, max_delay_ms={}",
            self.max_attempts, self.backoff_multiplier, self.initial_delay_ms, self.max_delay_ms
        )
    }
}

impl RetryPolicy {
    /// Every out-of-range value in the policy, in field order. Empty means the
    /// policy is acceptable.
    #[must_use]
    pub fn violations(&self) -> Vec<RetryViolation> {
        let mut found = Vec::new();

        if self.max_attempts == 0 {
            found.push(RetryViolation {
                field: MAX_ATTEMPTS_FIELD,
                message: "must be at least 1".to_owned(),
            });
        }
        if self.max_attempts > MAX_WEBHOOK_ATTEMPTS {
            found.push(RetryViolation {
                field: MAX_ATTEMPTS_FIELD,
                message: format!("must be at most {MAX_WEBHOOK_ATTEMPTS}"),
            });
        }
        // Also catches NaN, which `contains` reports as outside any range.
        if !(1.0..=MAX_BACKOFF_MULTIPLIER).contains(&self.backoff_multiplier) {
            found.push(RetryViolation {
                field: BACKOFF_MULTIPLIER_FIELD,
                message: format!("must be between 1.0 and {MAX_BACKOFF_MULTIPLIER:.1}"),
            });
        }
        if self.initial_delay_ms == 0 {
            found.push(RetryViolation {
                field: INITIAL_DELAY_FIELD,
                message: "must be at least 1".to_owned(),
            });
        }
        if self.max_delay_ms < self.initial_delay_ms {
            found.push(RetryViolation {
                field: MAX_DELAY_FIELD,
                message: "must be greater than or equal to initial_delay_ms".to_owned(),
            });
        }

        found
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_WEBHOOK_ATTEMPTS, RetryPolicy};

    fn valid() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 5,
            backoff_multiplier: 2.0,
            initial_delay_ms: 1_000,
            max_delay_ms: 300_000,
        }
    }

    #[test]
    fn a_policy_inside_every_range_has_no_violations() {
        assert!(valid().violations().is_empty());
    }

    #[test]
    fn the_attempt_cap_is_reported_with_the_cap_in_the_message() {
        let policy = RetryPolicy {
            max_attempts: MAX_WEBHOOK_ATTEMPTS + 1,
            ..valid()
        };
        let violations = policy.violations();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "retry_config.max_attempts");
        assert_eq!(
            violations[0].message,
            format!("must be at most {MAX_WEBHOOK_ATTEMPTS}")
        );
    }

    #[test]
    fn the_attempt_cap_itself_is_accepted() {
        let policy = RetryPolicy {
            max_attempts: MAX_WEBHOOK_ATTEMPTS,
            ..valid()
        };
        assert!(policy.violations().is_empty());
    }

    #[test]
    fn zero_attempts_is_refused() {
        let policy = RetryPolicy {
            max_attempts: 0,
            ..valid()
        };
        let violations = policy.violations();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "retry_config.max_attempts");
        assert_eq!(violations[0].message, "must be at least 1");
    }

    #[test]
    fn a_backoff_multiplier_below_one_or_not_a_number_is_refused() {
        for multiplier in [0.5, 10.5, f64::NAN] {
            let policy = RetryPolicy {
                backoff_multiplier: multiplier,
                ..valid()
            };
            let violations = policy.violations();
            assert_eq!(violations.len(), 1, "multiplier {multiplier}");
            assert_eq!(violations[0].field, "retry_config.backoff_multiplier");
            assert_eq!(violations[0].message, "must be between 1.0 and 10.0");
        }
    }

    #[test]
    fn a_zero_initial_delay_is_refused() {
        let policy = RetryPolicy {
            initial_delay_ms: 0,
            ..valid()
        };
        let violations = policy.violations();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "retry_config.initial_delay_ms");
    }

    #[test]
    fn a_max_delay_below_the_initial_delay_is_refused() {
        let policy = RetryPolicy {
            initial_delay_ms: 5_000,
            max_delay_ms: 1_000,
            ..valid()
        };
        let violations = policy.violations();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].field, "retry_config.max_delay_ms");
        assert_eq!(
            violations[0].message,
            "must be greater than or equal to initial_delay_ms"
        );
    }

    #[test]
    fn every_out_of_range_value_is_reported_in_field_order() {
        let policy = RetryPolicy {
            max_attempts: 0,
            backoff_multiplier: 0.0,
            initial_delay_ms: 0,
            max_delay_ms: 0,
        };
        let fields: Vec<&str> = policy.violations().iter().map(|v| v.field).collect();
        assert_eq!(
            fields,
            vec![
                "retry_config.max_attempts",
                "retry_config.backoff_multiplier",
                "retry_config.initial_delay_ms",
            ]
        );
    }
}
