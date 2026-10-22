//! Presentation acknowledgements include network transit, so the window must
//! cover the bandwidth-delay product without mistaking decoder backlog for RTT.
use std::{collections::VecDeque, time::{Duration, Instant}};

pub(super) const LEGACY_WINDOW: usize = 3;
pub(super) const WINDOW_OFFER: &[u8] = b";flow=32;probe=1";

pub(super) fn offer(body: &[u8]) -> (&[u8], usize, bool) {
    if let Some(hello) = body.strip_suffix(WINDOW_OFFER) {
        (hello, super::MAX_IN_FLIGHT, true)
    } else if let Some(hello) = body.strip_suffix(b";flow=32") {
        (hello, super::MAX_IN_FLIGHT, false)
    } else { (body, LEGACY_WINDOW, false) }
}

#[derive(Default)]
pub(super) struct Watchdog {
    probe: Option<(u32, Instant)>,
    sequence: u32,
    answered: Option<Instant>,
    responsive_since: Option<Instant>,
}
impl Watchdog {
    pub fn progress(&mut self) {
        self.probe = None;
        self.answered = None;
        self.responsive_since = None;
    }
    pub fn probe(&mut self, now: Instant) -> Option<u32> {
        if self.probe.is_some_and(|(_, at)| now.duration_since(at) < Duration::from_secs(1)) {
            return None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.probe = Some((self.sequence, now));
        Some(self.sequence)
    }
    pub fn answer(&mut self, id: u32, now: Instant) {
        if self.probe.is_none_or(|(expected, _)| expected != id) { return; }
        if self.answered.is_none_or(|at| now.duration_since(at) > Duration::from_secs(2)) {
            self.responsive_since = Some(now);
        }
        self.answered = Some(now);
    }
    pub fn stalled(&self, now: Instant) -> bool {
        // Only an endpoint that is answering probes, but cannot publish a
        // frame for three more seconds, provides evidence of decoder failure.
        // A network blackout is handled by transport recovery, not codec loss.
        self.answered.is_some_and(|at| now.duration_since(at) <= Duration::from_secs(2))
            && self.responsive_since.is_some_and(|at| now.duration_since(at) >= Duration::from_secs(3))
    }
}

pub(super) struct Window {
    pub capacity: usize,
    pub size: usize,
    pub ack_ms: f64,
    pub base_ack_ms: f64,
    pub queue_ms: f64,
    pub jitter_ms: f64,
    rate: f64,
    samples: VecDeque<f64>,
    resume_growth: Option<Instant>,
}

impl Window {
    pub fn new() -> Self {
        Self { capacity: LEGACY_WINDOW, size: 2, ack_ms: 0.0,
            base_ack_ms: 0.0, queue_ms: 0.0, jitter_ms: 0.0, rate: 60.0,
            samples: VecDeque::new(), resume_growth: None }
    }
    pub fn rate(&mut self, rate: f64) {
        if rate.is_finite() { self.rate = rate.clamp(1.0, 1000.0); }
    }
    pub fn negotiate(&mut self, capacity: usize) {
        self.capacity = capacity.clamp(2, super::MAX_IN_FLIGHT);
        self.size = 2;
        self.samples.clear();
        self.ack_ms = 0.0;
        self.base_ack_ms = 0.0;
        self.queue_ms = 0.0;
        self.jitter_ms = 0.0;
        self.resume_growth = None;
    }
    pub fn observe(&mut self, ack_ms: f64, decode_ms: f64, queue_ms: f64,
                   publish_ms: f64, now: Instant) {
        if ![ack_ms, decode_ms, queue_ms, publish_ms].iter()
            .all(|v| v.is_finite() && *v >= 0.0) { return; }
        self.ack_ms = ack_ms;
        self.queue_ms = queue_ms + publish_ms;
        // Keep the minimum of a rolling history. An expanding decoder queue
        // must never increase the estimated transit time and justify more work.
        self.samples.push_back((ack_ms - self.queue_ms).max(decode_ms));
        if self.samples.len() > 120 { self.samples.pop_front(); }
        self.base_ack_ms = self.samples.iter().copied().fold(f64::INFINITY, f64::min);
        self.jitter_ms = self.jitter_ms * 0.9
            + (ack_ms - self.queue_ms - self.base_ack_ms).max(0.0) * 0.1;
        if self.capacity <= LEGACY_WINDOW {
            self.size = if decode_ms > 0.0 && decode_ms <= 20.0 { self.capacity } else { 2 };
            return;
        }
        let interval_ms = (1000.0 / self.rate).max(decode_ms * 1.15).max(1.0);
        // Reverse-path loss can hold ACKs while forward graphics continue
        // decoding normally. Cover the observed tail, rather than stopping
        // capture after two intervals of delayed feedback. Bound that cushion
        // to one base round trip plus two intervals; decoder/publication
        // backlog still reduces the window below, and bytes remain bounded.
        let mut transit = self.samples.iter().copied().collect::<Vec<_>>();
        transit.sort_by(f64::total_cmp);
        let tail = transit[(transit.len() * 95).div_ceil(100).saturating_sub(1)];
        let transit_ms = tail.min(self.base_ack_ms * 2.0 + interval_ms * 2.0);
        let desired = ((transit_ms / interval_ms).ceil() as usize + 1)
            .clamp(2, self.capacity);
        if self.queue_ms > (interval_ms * 2.0).max(30.0) {
            if self.resume_growth.is_none_or(|at| now >= at) {
                self.size = self.size.saturating_sub(1).min(desired).max(2);
                self.resume_growth = Some(now + Duration::from_millis(500));
            }
        } else if desired < self.size {
            self.size = desired;
        } else if self.resume_growth.is_none_or(|at| now >= at) {
            self.size = desired.min(self.size + 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wan_window_covers_transit_without_a_fixed_sixty_fps_ceiling() {
        let now = Instant::now();
        let mut w = Window::new(); w.negotiate(32);
        for _ in 0..10 { w.observe(135.0, 8.0, 0.0, 0.0, now); }
        assert_eq!(w.size, 10);
        assert!(w.size as f64 / 0.135 >= 60.0);
        w.rate(170.0);
        for _ in 0..10 { w.observe(135.0, 3.0, 0.0, 0.0, now); }
        assert_eq!(w.size, 24);
        w.observe(2_000.0, 1.0, 0.0, 0.0, now);
        assert!(w.size <= 32);
    }
    #[test]
    fn decoder_backlog_cannot_inflate_the_window_and_growth_is_delayed() {
        let now = Instant::now();
        let mut w = Window::new(); w.negotiate(32);
        for _ in 0..10 { w.observe(135.0, 8.0, 0.0, 0.0, now); }
        w.observe(235.0, 8.0, 90.0, 10.0, now);
        assert_eq!(w.base_ack_ms, 135.0); assert_eq!(w.size, 9);
        w.observe(235.0, 8.0, 90.0, 10.0, now + Duration::from_millis(100));
        assert_eq!(w.size, 9);
        w.observe(135.0, 8.0, 0.0, 0.0, now + Duration::from_millis(200));
        assert_eq!(w.size, 9);
        w.observe(135.0, 8.0, 0.0, 0.0, now + Duration::from_millis(600));
        assert_eq!(w.size, 10);
        w.observe(190.0, 60.0, 0.0, 0.0, now + Duration::from_secs(1));
        assert!(w.size <= 4);
    }
    #[test]
    fn low_latency_legacy_and_invalid_feedback_remain_bounded() {
        let now = Instant::now(); let mut w = Window::new();
        w.observe(140.0, 8.0, 0.0, 0.0, now); assert_eq!(w.size, 3);
        w.observe(140.0, 70.0, 0.0, 0.0, now); assert_eq!(w.size, 2);
        w.negotiate(32); w.observe(4.0, 3.0, 0.0, 0.0, now);
        assert_eq!(w.size, 2);
        w.observe(f64::NAN, 3.0, 0.0, 0.0, now); assert_eq!(w.size, 2);
        assert_eq!(offer(b"H264;flow=32;probe=1"), (&b"H264"[..], 32, true));
        assert_eq!(offer(b"H264;flow=32"), (&b"H264"[..], 32, false));
        assert_eq!(offer(b"H264"), (&b"H264"[..], 3, false));
    }
    #[test]
    fn transit_jitter_has_a_small_budget_instead_of_an_unbounded_queue() {
        let now = Instant::now(); let mut w = Window::new(); w.negotiate(32);
        for _ in 0..10 { w.observe(135.0, 8.0, 0.0, 0.0, now); }
        for _ in 0..100 { w.observe(700.0, 8.0, 0.0, 0.0, now); }
        assert_eq!(w.base_ack_ms, 135.0);
        assert_eq!(w.size, 20);
        w.observe(700.0, 8.0, 100.0, 0.0, now);
        assert_eq!(w.size, 19);
    }
    #[test]
    fn delayed_return_feedback_does_not_pause_an_unblocked_forward_decoder() {
        let now = Instant::now(); let mut w = Window::new(); w.negotiate(32);
        for _ in 0..20 { w.observe(135.0, 8.0, 0.0, 0.0, now); }
        for _ in 0..8 { w.observe(300.0, 8.0, 0.0, 0.0, now); }
        assert_eq!(w.size, 19);
        // Briefly clean feedback must not immediately remove the cushion.
        w.observe(135.0, 8.0, 0.0, 0.0, now);
        assert_eq!(w.size, 19);
        // Receiver backlog takes precedence over the transit estimate.
        w.observe(350.0, 8.0, 50.0, 0.0, now);
        assert_eq!(w.size, 18);
        // The tail ages out rather than retaining a permanently larger queue.
        for n in 1..=130 { w.observe(135.0, 8.0, 0.0, 0.0,
            now + Duration::from_millis(n * 20)); }
        assert_eq!(w.size, 10);
    }
    #[test]
    fn recovery_headroom_cannot_override_a_slow_decoder() {
        let now = Instant::now(); let mut w = Window::new(); w.negotiate(32);
        for _ in 0..20 { w.observe(135.0, 8.0, 0.0, 0.0, now); }
        for _ in 0..10 { w.observe(300.0, 8.0, 0.0, 0.0, now); }
        assert_eq!(w.size, 19);
        w.observe(400.0, 60.0, 60.0, 0.0, now + Duration::from_millis(100));
        assert!(w.size <= 6);
    }
    #[test]
    fn network_blackout_is_not_a_decoder_failure_but_a_responsive_hang_is() {
        let start = Instant::now(); let mut w = Watchdog::default();
        let id = w.probe(start).unwrap();
        assert!(w.probe(start + Duration::from_millis(500)).is_none());
        w.answer(id + 1, start); // stale/unrelated reply
        assert!(!w.stalled(start + Duration::from_secs(30)));
        w.answer(id, start + Duration::from_secs(30));
        assert!(!w.stalled(start + Duration::from_secs(30)));
        for second in 31..=33 {
            let now = start + Duration::from_secs(second);
            let id = w.probe(now).unwrap(); w.answer(id, now);
        }
        assert!(w.stalled(start + Duration::from_secs(33)));
        assert!(!w.stalled(start + Duration::from_secs(36)));
        w.progress();
        assert!(!w.stalled(start + Duration::from_secs(33)));
    }
}
