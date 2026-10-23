//! Standard RDP network-quality reports, without bandwidth padding at idle.
use super::*;

#[derive(Default)]
pub(super) struct Quality {
    last: Option<Instant>,
    pending: Option<(u16, Instant)>,
    sequence: u16,
    base: Option<u32>,
    average: Option<u32>,
    bandwidth: Option<u32>,
    bandwidth_pending: Option<(u16, Instant)>,
    connect_complete: bool,
}
impl Quality {
    fn request(&mut self, now: Instant) -> Option<u16> {
        if self
            .last
            .is_some_and(|at| now.duration_since(at) < Duration::from_secs(15))
        {
            return None;
        }
        self.last = Some(now);
        self.sequence = self.sequence.wrapping_add(1);
        self.pending = Some((self.sequence, now));
        Some(self.sequence)
    }
    fn response(&mut self, sequence: u16, now: Instant) -> Option<(u32, u32)> {
        let (expected, sent) = self.pending?;
        if expected != sequence {
            return None;
        }
        self.pending = None;
        let elapsed = now.checked_duration_since(sent)?;
        if elapsed > Duration::from_secs(10) {
            return None;
        }
        let ms = elapsed.as_millis().min(u128::from(u32::MAX)) as u32;
        let base = self.base.map_or(ms, |base| base.min(ms));
        let average = self.average.map_or(ms, |average| {
            ((u64::from(average) * 3 + u64::from(ms)) / 4) as u32
        });
        self.base = Some(base);
        self.average = Some(average);
        Some((base, average))
    }
    pub(super) unsafe fn attach(&mut self, context: *mut Context) {
        let auto = unsafe { autodetect_get(context) };
        if auto.is_null() {
            return;
        }
        unsafe {
            (*auto).custom = (self as *mut Self).cast();
            (*auto).OnConnectTimeAutoDetectBegin = Some(begin);
            (*auto).RTTMeasureResponse = Some(response);
            (*auto).BandwidthMeasureResults = Some(bandwidth_response);
            (*auto).NetworkCharacteristicsSync = Some(sync);
            (*auto).OnConnectTimeAutoDetectProgress = Some(progress);
        }
    }
    pub(super) unsafe fn poll(&mut self, context: *mut Context) {
        if unsafe { freerdp_settings_get_bool((*context).settings, FreeRDP_NetworkAutoDetect) } == 0
        {
            return;
        }
        let auto = unsafe { autodetect_get(context) };
        if !auto.is_null()
            && let Some(sequence) = self.request(Instant::now())
        {
            unsafe {
                send_request(auto, sequence);
            }
        }
    }
}
unsafe fn send_request(auto: *mut AutoDetect, sequence: u16) -> bool {
    unsafe {
        (*auto)
            .RTTMeasureRequest
            .is_some_and(|send| send(auto, 0, sequence) != 0)
    }
}
unsafe extern "C" fn begin(auto: *mut AutoDetect) -> i32 {
    if auto.is_null() || unsafe { (*auto).custom.is_null() } {
        return 3;
    }
    let quality = unsafe { &mut *(*auto).custom.cast::<Quality>() };
    match quality.request(Instant::now()) {
        Some(sequence) if unsafe { send_request(auto, sequence) } => 1,
        _ => {
            quality.connect_complete = true;
            3
        }
    }
}
unsafe extern "C" fn response(auto: *mut AutoDetect, transport: i32, sequence: u16) -> i32 {
    if auto.is_null() || unsafe { (*auto).custom.is_null() } {
        return 1;
    }
    let quality = unsafe { &mut *(*auto).custom.cast::<Quality>() };
    let first = quality.base.is_none();
    if let Some((_, average)) = quality.response(sequence, Instant::now()) {
        if first {
            eprintln!("Standard RDP network-quality reports active: RTT {average} ms");
        }
        if first {
            // One bounded 16 KiB sample during negotiation, never at idle.
            // Windows needs the standard bandwidth result as well as RTT to
            // populate its native connection-quality indicator.
            quality.sequence = quality.sequence.wrapping_add(1);
            let seq = quality.sequence;
            quality.bandwidth_pending = Some((seq, Instant::now()));
            let sent = unsafe {
                (*auto).BandwidthMeasureStart.is_some_and(|send| send(auto, transport, seq) != 0)
                    && (0..3).all(|_| (*auto).BandwidthMeasurePayload.is_some_and(|send| send(auto, transport, seq, 4096) != 0))
                    // MS-RDPBCGR requires a nonempty final payload for a
                    // connect-time stop (0x002B), unlike a continuous stop.
                    && (*auto).BandwidthMeasureStop.is_some_and(|send| send(auto, transport, seq, 4096) != 0)
            };
            if sent {
                return 1;
            }
            quality.bandwidth_pending = None;
            quality.connect_complete = true;
        }
        unsafe {
            report(auto, transport, sequence, quality);
        }
    }
    1
}
unsafe fn report(auto: *mut AutoDetect, transport: i32, sequence: u16, q: &Quality) {
    let (Some(base), Some(average)) = (q.base, q.average) else {
        return;
    };
    let mut result: NetworkResult = zero();
    result.r#type = if q.bandwidth.is_some() {
        RDP_NETCHAR_RESULT_TYPE_BASE_RTT_BW_AVG_RTT
    } else {
        RDP_NETCHAR_RESULT_TYPE_BASE_RTT_AVG_RTT
    };
    result.baseRTT = base;
    result.averageRTT = average;
    result.bandwidth = q.bandwidth.unwrap_or(0);
    if let Some(send) = unsafe { (*auto).NetworkCharacteristicsResult } {
        // Optional reports must not disconnect or alter graphics/audio pacing.
        unsafe {
            send(auto, transport, sequence, &result);
        }
    }
}
fn bandwidth(bytes: u32, client_ms: u32, elapsed: Duration) -> Option<u32> {
    if bytes == 0 {
        return None;
    }
    // A coarse client clock can report zero for a fast LAN transfer. The
    // complete server-side probe interval provides a conservative lower bound
    // in that case, rather than fabricating a link speed or dividing by zero.
    let ms = if client_ms > 0 {
        u128::from(client_ms)
    } else {
        elapsed.as_micros().div_ceil(1000).max(1)
    };
    Some((u128::from(bytes) * 8 / ms).clamp(1, u128::from(u32::MAX)) as u32)
}
unsafe extern "C" fn bandwidth_response(
    auto: *mut AutoDetect,
    transport: i32,
    sequence: u16,
    _: u16,
    ms: u32,
    bytes: u32,
) -> i32 {
    if auto.is_null() || unsafe { (*auto).custom.is_null() } {
        return 1;
    }
    let q = unsafe { &mut *(*auto).custom.cast::<Quality>() };
    let Some((expected, start)) = q.bandwidth_pending else {
        return 1;
    };
    if expected != sequence {
        return 1;
    }
    q.bandwidth_pending = None;
    q.connect_complete = true;
    q.bandwidth = bandwidth(bytes, ms, start.elapsed());
    eprintln!(
        "Standard RDP initial bandwidth sample: {} kbit/s",
        q.bandwidth.unwrap_or(0)
    );
    unsafe {
        report(auto, transport, sequence, q);
    }
    1
}
unsafe extern "C" fn progress(auto: *mut AutoDetect) -> i32 {
    if auto.is_null() || unsafe { (*auto).custom.is_null() } {
        return 3;
    }
    let q = unsafe { &mut *(*auto).custom.cast::<Quality>() };
    // Optional measurement cannot prevent the desktop from activating if a
    // peer omits a response or does not implement the complete quality probe.
    if q.last
        .is_some_and(|at| at.elapsed() >= Duration::from_secs(3))
    {
        q.connect_complete = true;
    }
    if q.connect_complete { 3 } else { 1 }
}
unsafe extern "C" fn sync(
    auto: *mut AutoDetect,
    transport: i32,
    sequence: u16,
    bandwidth: u32,
    rtt: u32,
) -> i32 {
    if auto.is_null() || unsafe { (*auto).custom.is_null() } {
        return 1;
    }
    let q = unsafe { &mut *(*auto).custom.cast::<Quality>() };
    if !q.pending.is_some_and(|(seq, _)| seq == sequence)
        && !q.bandwidth_pending.is_some_and(|(seq, _)| seq == sequence)
    {
        return 1;
    }
    // A reconnecting Windows client can reuse its previous network sample
    // instead of asking for another connect-time bandwidth transfer.
    q.pending = None;
    q.bandwidth_pending = None;
    q.base = Some(rtt);
    q.average = Some(rtt);
    q.bandwidth = (bandwidth > 0).then_some(bandwidth);
    q.connect_complete = true;
    unsafe {
        report(auto, transport, sequence, q);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn optional_probe_failure_and_timeout_allow_desktop_activation() {
        let mut quality = Quality::default();
        let mut auto: AutoDetect = zero();
        auto.custom = (&mut quality as *mut Quality).cast();
        assert_eq!(unsafe { begin(&mut auto) }, 3);
        assert!(quality.connect_complete);
        quality.connect_complete = false;
        quality.last = Some(Instant::now() - Duration::from_secs(4));
        assert_eq!(unsafe { progress(&mut auto) }, 3);
        assert!(quality.connect_complete);
    }
    #[test]
    fn initial_bandwidth_sample_handles_coarse_clocks_without_inventing_capacity() {
        assert_eq!(bandwidth(65536, 20, Duration::from_millis(40)), Some(26214));
        assert_eq!(bandwidth(65536, 0, Duration::from_millis(40)), Some(13107));
        assert_eq!(bandwidth(0, 0, Duration::ZERO), None);
    }
    #[test]
    fn real_rtt_ignores_stale_and_duplicate_replies() {
        let start = Instant::now();
        let mut q = Quality::default();
        let seq = q.request(start).unwrap();
        assert_eq!(
            q.response(seq + 1, start + Duration::from_millis(500)),
            None
        );
        assert_eq!(
            q.response(seq, start + Duration::from_millis(20)),
            Some((20, 20))
        );
        assert_eq!(q.response(seq, start + Duration::from_millis(900)), None);
        let seq = q.request(start + Duration::from_secs(15)).unwrap();
        assert_eq!(
            q.response(seq, start + Duration::from_millis(15040)),
            Some((20, 25))
        );
    }
    #[test]
    fn sparse_idle_sampling_recovers_after_lost_replies() {
        let start = Instant::now();
        let mut q = Quality::default();
        let first = q.request(start).unwrap();
        for ms in 1..15000 {
            assert!(q.request(start + Duration::from_millis(ms)).is_none());
        }
        let next = q.request(start + Duration::from_secs(15)).unwrap();
        assert_eq!(q.response(first, start + Duration::from_secs(16)), None);
        assert_eq!(
            q.response(next, start + Duration::from_millis(15001)),
            Some((1, 1))
        );
    }
    #[test]
    fn sequence_wrap_and_expired_samples_are_bounded() {
        let start = Instant::now();
        let mut q = Quality {
            sequence: u16::MAX,
            ..Quality::default()
        };
        assert_eq!(q.request(start), Some(0));
        assert_eq!(q.response(0, start + Duration::from_secs(11)), None);
        assert_eq!(q.base, None);
    }
}
