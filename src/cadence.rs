//! One-second activity windows. Idle desktops must not report their configured
//! refresh mode as delivered frames, or retain a stale moving-frame reading.
use std::time::{Duration, Instant};
pub(crate) fn trace_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("FNRDP_FRAME_TRACE").as_deref() == Ok("1"))
}
/// Explicit diagnostic mode records identifiers and timing, never frame data.
pub(crate) fn trace(stage: &str, id: u64, a: f64, b: f64) {
    if trace_enabled() {
        // Per-fragment logging can itself throttle a high-bandwidth stream.
        // Frame timings and transport faults remain useful without logging
        // tens of thousands of ordinary payload fragments every second.
        if stage.starts_with("udp_payload_") {
            static PACKETS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            if !*PACKETS.get_or_init(|| std::env::var("FNRDP_PACKET_TRACE").as_deref() == Ok("1")) {
                return;
            }
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default().as_secs_f64();
        eprintln!("FNRDP_FRAME_TRACE {now:.6} {stage} {id} {a:.3} {b:.3}");
    }
}
#[derive(Default)]
pub struct Cadence {
    start: Option<Instant>, last: Option<Instant>, frames: u64,
    pub total: u64, rate: f64,
    intervals: std::collections::VecDeque<Duration>,
}
impl Cadence {
    pub fn record(&mut self, now: Instant) {
        self.total += 1;
        if self.last.is_some_and(|last| now.duration_since(last) > Duration::from_secs(2)) {
            self.start=None; self.frames=0; self.rate=0.0;
            self.intervals.clear();
        }
        if let Some(last) = self.last.filter(|last| now.duration_since(*last) <= Duration::from_secs(2)) {
            self.intervals.push_back(now.duration_since(last));
            while self.intervals.len() > 256 { self.intervals.pop_front(); }
        }
        self.last=Some(now);
        let Some(start)=self.start else {self.start=Some(now);return;};
        self.frames+=1;
        let elapsed=now.duration_since(start);
        if elapsed >= Duration::from_secs(1) {
            self.rate=self.frames as f64/elapsed.as_secs_f64(); self.start=Some(now); self.frames=0;
        }
    }
    pub fn rate(&self, now: Instant) -> f64 {
        if self.last.is_some_and(|last| now.duration_since(last) <= Duration::from_secs(2)) {self.rate} else {0.0}
    }
    pub fn intervals(&self, now: Instant) -> crate::json::J {
        use crate::json::J;
        let mut values = if self.last.is_some_and(|last| now.duration_since(last) <= Duration::from_secs(2)) {
            self.intervals.iter().map(|v| v.as_secs_f64() * 1000.0).collect::<Vec<_>>()
        } else { Vec::new() };
        values.sort_by(f64::total_cmp);
        let percentile = |p: usize| values.get((values.len() * p).div_ceil(100).saturating_sub(1)).copied().unwrap_or(0.0);
        J::obj([("samples", values.len().into()), ("p50Ms", percentile(50).into()), ("p95Ms", percentile(95).into()), ("maxMs", values.last().copied().unwrap_or(0.0).into())])
    }
}
#[derive(Default)]
pub struct OutputTiming {pub decoded: Cadence, pub presented: Cadence, presented_revision:u64}
impl OutputTiming {
    pub fn present(&mut self, revision:u64, now:Instant) {
        if revision > self.presented_revision {
            crate::cadence::trace("present", revision, 0.0, 0.0);
            self.presented_revision=revision; self.presented.record(now);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frame_intervals_expose_stalls_and_expire_after_idle() {
        let start = Instant::now(); let mut cadence = Cadence::default();
        for n in 0..=100 { cadence.record(start + Duration::from_millis(n * 16)); }
        let stalled = start + Duration::from_millis(1680); cadence.record(stalled);
        let stats = cadence.intervals(stalled);
        assert_eq!(stats["p50Ms"].num(), 16.0);
        assert_eq!(stats["p95Ms"].num(), 16.0);
        assert_eq!(stats["maxMs"].num(), 80.0);
        assert_eq!(cadence.intervals(stalled + Duration::from_secs(3))["samples"].int(), 0);
        cadence.record(stalled + Duration::from_secs(3));
        assert_eq!(cadence.intervals(stalled + Duration::from_secs(3))["samples"].int(), 0);
        for n in 1..=1000 { cadence.record(stalled + Duration::from_secs(3) + Duration::from_millis(n * 6)); }
        assert_eq!(cadence.intervals(stalled + Duration::from_secs(9))["samples"].int(), 256);
    }
    #[test]
    fn independent_outputs_measure_their_own_frames_and_expire_while_idle() {
        let start=Instant::now(); let mut fast=Cadence::default(); let mut slow=Cadence::default();
        for n in 0..=120 {let at=start+Duration::from_secs_f64(n as f64/60.0);fast.record(at);if n%2==0{slow.record(at);}}
        assert!((fast.rate(start+Duration::from_secs(2))-60.0).abs()<0.01);
        assert!((slow.rate(start+Duration::from_secs(2))-30.0).abs()<0.01);
        assert_eq!(fast.total,121);assert_eq!(slow.total,61);
        assert_eq!(fast.rate(start+Duration::from_secs(5)),0.0);
        fast.record(start+Duration::from_secs(10));assert_eq!(fast.rate(start+Duration::from_secs(10)),0.0);
    }
}
