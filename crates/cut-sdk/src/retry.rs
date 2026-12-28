//! Retry policy and protocol backoff pure functions (no wall-clock I/O here).

use core::time::Duration;

/// Client retry policy for idempotent reserve/submit operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub initial_backoff: Duration,
    pub multiplier: u32,
    pub max_backoff: Duration,
    pub max_attempts: u32,
    /// Jitter percentage (0..=100); deterministic callers may set 0.
    pub jitter_percent: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            initial_backoff: Duration::from_millis(500),
            multiplier: 2,
            max_backoff: Duration::from_secs(30),
            max_attempts: 3,
            jitter_percent: 20,
        }
    }
}

impl RetryPolicy {
    /// Backoff before attempt `attempt` (1-based; attempt 1 is the first retry).
    pub fn backoff_for_attempt(&self, attempt: u32, retry_after_secs: Option<u64>) -> Duration {
        if let Some(secs) = retry_after_secs {
            return Duration::from_secs(secs).min(self.max_backoff);
        }
        let exp = attempt.saturating_sub(1).min(31);
        let factor = self.multiplier.saturating_pow(exp);
        let scaled = self.initial_backoff.saturating_mul(factor);
        scaled.min(self.max_backoff)
    }
}

/// Protocol §8.3 callback retry backoff: 60 s ±20%, ×2, capped at 30 min,
/// unbounded attempts; only a 2xx ACK stops retries. Pure function keyed by
/// the 1-based delivery attempt number.
pub fn callback_backoff(attempt: u32, jitter_seed: u64) -> Duration {
    let exp = attempt.saturating_sub(1).min(10);
    let base_secs = 60u64.saturating_mul(1u64 << exp).min(1800);
    let delta = base_secs.saturating_mul(20) / 100;
    let secs = if jitter_seed == 0 {
        base_secs
    } else if jitter_seed & 1 == 0 {
        base_secs.saturating_sub(delta)
    } else {
        base_secs.saturating_add(delta)
    };
    Duration::from_secs(secs.min(1800))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_grows_and_caps() {
        let policy = RetryPolicy::default();
        assert_eq!(
            policy.backoff_for_attempt(1, None),
            Duration::from_millis(500)
        );
        assert_eq!(policy.backoff_for_attempt(2, None), Duration::from_secs(1));
        assert_eq!(policy.backoff_for_attempt(3, None), Duration::from_secs(2));
        assert_eq!(
            policy.backoff_for_attempt(10, None),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn retry_after_wins_and_is_capped() {
        let policy = RetryPolicy::default();
        assert_eq!(
            policy.backoff_for_attempt(1, Some(7)),
            Duration::from_secs(7)
        );
        assert_eq!(
            policy.backoff_for_attempt(1, Some(600)),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn callback_backoff_starts_at_60s_and_caps_at_30m() {
        assert_eq!(callback_backoff(1, 0), Duration::from_secs(60));
        assert_eq!(callback_backoff(1, 21), Duration::from_secs(72));
        assert_eq!(callback_backoff(10, 0), Duration::from_secs(1800));
        assert_eq!(callback_backoff(50, 0), Duration::from_secs(1800));
    }
}
