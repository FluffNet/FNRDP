//! Bounded recovery for delayed graphics acknowledgements.
use std::time::Duration;

pub(super) fn timed_out(elapsed: Duration) -> bool {
    elapsed >= Duration::from_secs(15)
}

#[derive(Default)]
pub(super) struct Recovery {
    revision: u64,
    redrawn: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Action { Fallback, Redraw, Refuse }

impl Recovery {
    // Only genuine client progress replenishes recovery. Locally retiring
    // outstanding frames during surface replacement must not replenish it.
    pub(super) fn observe(&mut self, revision: u64) {
        if self.revision != revision {
            self.revision = revision;
            self.redrawn = false;
        }
    }

    pub(super) fn next(&mut self, has_fallback: bool) -> Action {
        if has_fallback { Action::Fallback }
        else if !self.redrawn {
            self.redrawn = true;
            Action::Redraw
        } else { Action::Refuse }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delayed_client_gets_fifteen_seconds() {
        for seconds in [0, 5, 10, 14] {
            assert!(!timed_out(Duration::from_secs(seconds)));
        }
        assert!(timed_out(Duration::from_secs(15)));
    }
    #[test]
    fn dead_client_exhausts_fallback_and_one_redraw() {
        let mut r = Recovery::default();
        assert_eq!(r.next(true), Action::Fallback);
        assert_eq!(r.next(false), Action::Redraw);
        for _ in 0..100 {
            r.observe(0);
            assert_eq!(r.next(false), Action::Refuse);
        }
    }
    #[test]
    fn real_progress_rearms_recovery() {
        let mut r = Recovery::default();
        assert_eq!(r.next(false), Action::Redraw);
        assert_eq!(r.next(false), Action::Refuse);
        r.observe(1);
        assert_eq!(r.next(false), Action::Redraw);
        r.observe(1);
        assert_eq!(r.next(false), Action::Refuse);
    }
}
