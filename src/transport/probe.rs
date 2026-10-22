//! One bounded UDP availability budget per TCP connection.
use std::time::{Duration, Instant};
pub struct Probe {
    failures: u8,
    due: Instant,
}
impl Probe {
    pub fn new(now: Instant) -> Self {
        Self {
            failures: 0,
            due: now,
        }
    }
    pub fn failed(&mut self, now: Instant) {
        self.failures = self.failures.saturating_add(1).min(3);
        self.due = now + Duration::from_secs(5 * u64::from(self.failures));
    }
    pub fn due(&self, now: Instant) -> bool {
        self.failures < 3 && now >= self.due
    }
    pub fn exhausted(&self) -> bool {
        self.failures == 3
    }
    pub fn attempt(&self) -> u8 {
        self.failures + 1
    }
    pub fn failures_count(&self) -> u8 {
        self.failures
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_failures_stop_probing_until_a_new_connection() {
        let start = Instant::now();
        let mut p = Probe::new(start);
        assert!(p.due(start));
        for failure in 1..=3 {
            assert_eq!(p.attempt(), failure);
            let now = start + Duration::from_secs(u64::from(failure) * 20);
            p.failed(now);
            assert!(!p.due(now));
            assert_eq!(
                p.due(now + Duration::from_secs(5 * u64::from(failure))),
                failure < 3
            );
        }
        assert!(p.exhausted());
        assert!(!p.due(start + Duration::from_secs(86400)));
        assert!(Probe::new(start).due(start));
    }
}
