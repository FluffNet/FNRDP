//! Host-side native AV1 negotiation, bounded frame flow and explicit fallback.
use super::*;
use std::{
    ffi::{c_char, c_void},
    ptr,
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn WTSQuerySessionInformationA(
        server: *mut c_void,
        id: u32,
        kind: i32,
        buffer: *mut *mut u8,
        length: *mut u32,
    ) -> i32;
    fn WTSFreeMemory(buffer: *mut c_void);
    fn WTSVirtualChannelOpenEx(session: u32, name: *const c_char, flags: u32) -> *mut c_void;
    fn WTSVirtualChannelClose(channel: *mut c_void) -> i32;
    fn WTSVirtualChannelRead(
        channel: *mut c_void,
        timeout: u32,
        buffer: *mut u8,
        size: u32,
        read: *mut u32,
    ) -> i32;
    fn WTSVirtualChannelWrite(
        channel: *mut c_void,
        buffer: *const u8,
        size: u32,
        written: *mut u32,
    ) -> i32;
}
pub struct Host {
    pub codec: Codec,
    pub h264_fallback: bool,
    split:bool,
    channel: *mut c_void,
    pub ready: bool,
    pub failed: bool,
    opened: Instant,
    sent: std::collections::VecDeque<(u32, Instant, usize)>,
    window: flow::Window,
    window_limit: usize,
    extended_feedback: bool,
    probe_feedback: bool,
    watchdog: flow::Watchdog,
    pub decode_ms: f64,
    pub reason: String,
    pub retry_cpu: bool,
    retried_cpu: bool,
    trace_blocked: std::cell::Cell<bool>,
}
impl Host {
    pub unsafe fn new(vcm: *mut c_void) -> Option<Self> {
        unsafe {
            let mut session = ptr::null_mut();
            let mut length = 0;
            if WTSQuerySessionInformationA(
                vcm,
                u32::MAX,
                WTSSessionId as i32,
                &mut session,
                &mut length,
            ) == 0
                || session.is_null()
            {
                return None;
            }
            if length < 4 {
                WTSFreeMemory(session.cast());
                return None;
            }
            let id = ptr::read_unaligned(session.cast::<u32>());
            WTSFreeMemory(session.cast());
            let channel = WTSVirtualChannelOpenEx(id, NAME.as_ptr(), 1 | 8);
            (!channel.is_null()).then_some(Self {
                codec: Codec::Av1,
                h264_fallback: false,
                split:false,
                channel,
                ready: false,
                failed: false,
                opened: Instant::now(),
                sent: std::collections::VecDeque::new(),
                window: flow::Window::new(),
                extended_feedback: false,
                probe_feedback: false,
                watchdog: flow::Watchdog::default(),
                window_limit: std::env::var("FNRDP_NATIVE_WINDOW_LIMIT").ok()
                    .and_then(|s| s.parse::<usize>().ok()).unwrap_or(MAX_IN_FLIGHT)
                    .clamp(2, MAX_IN_FLIGHT),
                decode_ms: 0.0,
                reason: String::new(),
                retry_cpu: false,
                retried_cpu: false,
                trace_blocked: std::cell::Cell::new(false),
            })
        }
    }
    pub fn poll(&mut self) {
        unsafe {
            if self.failed {
                return;
            }
            for _ in 0..8 {
                let mut length = 0;
                WTSVirtualChannelRead(self.channel, 0, ptr::null_mut(), 0, &mut length);
                if length == 0 {
                    break;
                }
                if length as usize > MAX_PACKET {
                    self.fail("Invalid native graphics packet");
                    return;
                }
                let mut bytes = vec![0; length as usize];
                if WTSVirtualChannelRead(self.channel, 0, bytes.as_mut_ptr(), length, &mut length)
                    == 0
                {
                    break;
                }
                bytes.truncate(length as usize);
                let Some((kind, id, body)) = parse(&bytes) else {
                    self.fail("Invalid native graphics response");
                    return;
                };
                let (body, capacity, probes) = if kind == HELLO { flow::offer(body) }
                    else { (body, self.window.capacity, self.probe_feedback) };
                if kind == HELLO {
                    self.watchdog.progress();
                    self.extended_feedback = capacity > flow::LEGACY_WINDOW;
                    self.probe_feedback = probes;
                    self.window.negotiate(capacity.min(self.window_limit));
                }
                match kind {
                    HELLO if body == AV1_H264_OFFER => {
                        self.h264_fallback = true;
                        self.split=true;
                        self.ready = true;
                        eprintln!("Native AV1 and H.264 full-color decoders negotiated");
                    }
                    HELLO if body == b"AV1-H264-FULLCOLOR-1;ffmpeg" => {
                        self.h264_fallback=true;self.ready=true;
                    }
                    HELLO if body == Codec::H264Split.hello() => {
                        self.codec=Codec::H264Split;self.ready=true;
                        eprintln!("Native H.264 independent full-color histories negotiated");
                    }
                    HELLO if body == b"AV1-FULLCOLOR-1;libdav1d" => {
                        self.ready = true;
                        eprintln!("Native AV1 full-color decoder negotiated");
                    }
                    HELLO if body == Codec::H264.hello() => {
                        self.codec = Codec::H264;
                        self.ready = true;
                        eprintln!("Native H.264 full-color decoder negotiated");
                    }
                    ACK if body.len() == 4 || (body.len() == 16 && self.extended_feedback) => {
                        if let Some(index) = self.sent.iter().position(|s| s.0 == id) {
                            let ack_ms = self.sent[index].1.elapsed().as_secs_f64() * 1000.0;
                            self.sent.drain(..=index);
                            self.watchdog.progress();
                            self.decode_ms =
                                f64::from(u32::from_le_bytes(body[..4].try_into().unwrap())) / 1000.0;
                            let field = |offset| if body.len() == 16 {
                                f64::from(u32::from_le_bytes(body[offset..offset+4].try_into().unwrap())) / 1000.0
                            } else { 0.0 };
                            self.window.observe(ack_ms, self.decode_ms, field(4), field(8), Instant::now());
                            crate::cadence::trace("ack", id as u64, ack_ms, self.window.size as f64);
                        }
                    }
                    PROBE if self.probe_feedback && body.is_empty() => {
                        self.watchdog.answer(id, Instant::now());
                    }
                    REJECT => {
                        self.fail(&String::from_utf8_lossy(body));
                        return;
                    }
                    RETRY_CPU if body.is_empty() && self.ready && !self.retried_cpu => {
                        self.retried_cpu = true;
                        self.retry_cpu = true;
                        self.sent.clear();
                        self.watchdog.progress();
                        eprintln!("Native AV1 restarting fresh decoder history for CPU recovery");
                    }
                    _ => {
                        self.fail("Unexpected native graphics response");
                        return;
                    }
                }
            }
            if let Some((_, at, _)) = self.sent.front() {
                let age = at.elapsed();
                if age > Duration::from_secs(1) && self.probe_feedback {
                    if let Some(id) = self.watchdog.probe(Instant::now()) {
                        self.write(&packet(PROBE, id, &[]));
                    }
                }
                if age > Duration::from_secs(3)
                    && (!self.probe_feedback || self.watchdog.stalled(Instant::now())) {
                    self.fail(&format!("{} graphics decoder stopped responding", self.codec.name()));
                }
            }
            if !self.ready && self.opened.elapsed() > Duration::from_secs(8) {
                self.fail("Client did not negotiate native graphics");
            }
        }
    }
    pub fn available(&self) -> bool {
        let available = self.ready && !self.failed && self.sent.len() < self.window.size
            && self.sent.iter().map(|s| s.2).sum::<usize>() < MAX_PACKET;
        if crate::cadence::trace_enabled() && self.trace_blocked.replace(!available) == available {
            crate::cadence::trace(if available { "flow_resume" } else { "flow_block" },
                self.sent.front().map_or(0, |s| s.0 as u64), self.sent.len() as f64,
                self.window.size as f64);
        }
        available
    }
    pub fn set_rate(&mut self, rate: f64) { self.window.rate(rate); }
    pub fn status(&self) -> crate::json::J {
        use crate::json::J;
        J::obj([
            ("adaptive", (self.window.capacity > flow::LEGACY_WINDOW).into()),
            ("window", self.window.size.into()),
            ("maxWindow", self.window.capacity.into()),
            ("inFlight", self.sent.len().into()),
            ("inFlightBytes", self.sent.iter().map(|s| s.2).sum::<usize>().into()),
            ("ackMs", self.window.ack_ms.into()),
            ("baseAckMs", self.window.base_ack_ms.into()),
            ("clientQueueMs", self.window.queue_ms.into()),
            ("transitJitterMs", self.window.jitter_ms.into()),
        ])
    }
    pub fn fallback_h264(&mut self) -> bool {
        if self.codec != Codec::Av1 || !self.h264_fallback || self.failed {
            return false;
        }
        self.codec = if self.split {Codec::H264Split} else {Codec::H264};
        self.sent.clear();
        self.watchdog.progress();
        self.decode_ms = 0.0;
        self.retried_cpu = false;
        self.retry_cpu = false;
        eprintln!("AV1 encoder unavailable; retaining native graphics with H.264");
        true
    }
    pub fn send(&mut self, id: u32, update: &Update) -> Option<u64> {
        if !self.available() {
            return None;
        }
        let body = update.encode()?;
        let bytes = packet(self.codec.kind(), id, &body);
        if !self.write(&bytes) {
            self.fail("Native graphics write failed");
            return None;
        }
        self.sent.push_back((id, Instant::now(), bytes.len()));
        crate::cadence::trace("sent", id as u64, bytes.len() as f64, self.sent.len() as f64);
        Some(bytes.len() as u64)
    }
    fn write(&self, bytes: &[u8]) -> bool {
        if bytes.len() > MAX_PACKET {
            return false;
        }
        let mut n = 0;
        unsafe {
            WTSVirtualChannelWrite(self.channel, bytes.as_ptr(), bytes.len() as u32, &mut n) != 0
                && n as usize == bytes.len()
        }
    }
    pub fn fail(&mut self, reason: &str) {
        self.reason = reason.chars().take(256).collect();
        self.failed = true;
        self.sent.clear();
        self.watchdog.progress();
        // A client that rejected the extension has no channel to receive STOP.
        // Its standard RDPGFX session has never left H.264.
        if self.ready {
            self.write(&packet(STOP, 0, &[]));
        }
        eprintln!("Native graphics fallback: {}", self.reason);
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        unsafe {
            WTSVirtualChannelClose(self.channel);
        }
    }
}
