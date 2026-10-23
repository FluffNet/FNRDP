//! Passive per-connection TCP and UDP byte rates. Sampling sends no traffic.
use crate::json::J;
use std::{sync::Mutex, time::Instant};

static CURRENT: Mutex<Option<(f64, f64)>> = Mutex::new(None);

pub fn snapshot() -> J {
    CURRENT.lock().unwrap().map_or(J::Null, |(sent, received)| J::obj([
        ("uploadKBps", sent.into()), ("downloadKBps", received.into()),
    ]))
}
pub fn reset() {
    *CURRENT.lock().unwrap() = None;
}

#[derive(Default)]
pub struct Meter {
    previous: Option<(Instant, u64, u64)>,
}
impl Meter {
    fn rates(&mut self, now: Instant, sent: u64, received: u64) -> Option<(f64, f64)> {
        let previous = self.previous.replace((now, sent, received))?;
        let seconds = now.checked_duration_since(previous.0)?.as_secs_f64();
        if seconds == 0.0 || sent < previous.1 || received < previous.2 {
            return None; // Reconnect/counter reset establishes a fresh baseline.
        }
        Some(((sent - previous.1) as f64 / seconds / 1000.0,
            (received - previous.2) as f64 / seconds / 1000.0))
    }
    pub fn sample(&mut self, now: Instant, sent: u64, received: u64) {
        *CURRENT.lock().unwrap() = self.rates(now, sent, received);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn measures_elapsed_time_and_becomes_zero_when_idle() {
        let start = Instant::now();
        let mut meter = Meter::default();
        assert_eq!(meter.rates(start, 500, 1000), None);
        assert_eq!(meter.rates(start + Duration::from_secs(2), 4500, 13000), Some((2.0, 6.0)));
        assert_eq!(meter.rates(start + Duration::from_secs(4), 4500, 13000), Some((0.0, 0.0)));
    }
    #[test]
    fn reconnects_and_zero_intervals_cannot_show_spikes() {
        let start = Instant::now();
        let mut meter = Meter::default();
        assert_eq!(meter.rates(start, 9_000_000, 8_000_000), None);
        assert_eq!(meter.rates(start + Duration::from_secs(2), 100, 200), None);
        assert_eq!(meter.rates(start + Duration::from_secs(4), 2100, 6200), Some((1.0, 3.0)));
        assert_eq!(meter.rates(start + Duration::from_secs(4), 2100, 6200), None);
    }
}
