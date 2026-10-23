//! Pace old RDPSND playback on its audio worker, before FreeRDP can acknowledge
//! and discard a burst of later samples. Modern audio and the TCP/input worker
//! remain unpaced. All interception uses public channel/device callbacks.
use super::abi::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    ffi::{CStr, c_char, c_void},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

type Receive = unsafe extern "C" fn(*mut c_void, u16, *const u8, usize, u32, usize) -> i32;
type Register = unsafe extern "C" fn(*mut c_void, *mut SoundDevice);
type Entry = unsafe extern "C" fn(*mut SoundEntry) -> u32;
unsafe extern "C" {
    fn freerdp_rdpsnd_get_context(plugin: *mut c_void) -> *mut Context;
    fn freerdp_channels_get_id_by_name(instance: *mut Instance, name: *const c_char) -> u16;
}

/// Retain only the negotiation header, not audio or an unbounded channel PDU.
#[derive(Default)]
struct Announcement {
    header: Vec<u8>,
    total: usize,
    known: bool,
}
impl Announcement {
    fn observe(&mut self, data: &[u8], flags: u32, total: usize) -> Option<u16> {
        if self.known {
            return None;
        }
        if flags & 1 != 0 {
            self.header.clear();
            self.total = total;
        } else if self.header.is_empty() || self.total != total {
            return None;
        }
        self.header.extend(data.iter().take(24 - self.header.len()));
        let h = &self.header;
        // bPad is ignored by the protocol. Server 2003 leaves it uninitialized.
        if h.len() != 24 || h[0] != 7 {
            return None;
        }
        let body = usize::from(u16::from_le_bytes([h[2], h[3]]));
        let count = usize::from(u16::from_le_bytes([h[18], h[19]]));
        let version = u16::from_le_bytes([h[21], h[22]]);
        if body + 4 != total || count == 0 || 24 + count * 18 > total || version == 0 {
            return None;
        }
        self.known = true;
        Some(version)
    }
}

#[derive(Default)]
struct Clock {
    end: Option<Instant>,
}
impl Clock {
    fn enqueue(&mut self, now: Instant, duration: Duration) -> Instant {
        let end = self.end.unwrap_or(now).max(now) + duration;
        self.end = Some(end);
        // Keep at most a small playback lead, rather than buffering the file.
        end.checked_sub(Duration::from_millis(50))
            .unwrap_or(now)
            .max(now)
    }
}
struct State {
    receive: Receive,
    announcement: Mutex<Announcement>,
    legacy: AtomicBool,
    stopped: Mutex<bool>,
    wake: Condvar,
}
impl State {
    fn stop(&self) {
        *self.stopped.lock().unwrap() = true;
        self.wake.notify_all();
    }
    fn wait(&self, until: Instant) {
        let stopped = self.stopped.lock().unwrap();
        let _guard = self
            .wake
            .wait_timeout_while(
                stopped,
                until.saturating_duration_since(Instant::now()),
                |stopped| !*stopped,
            )
            .unwrap();
    }
}
fn connections() -> &'static Mutex<HashMap<usize, Arc<State>>> {
    static MAP: OnceLock<Mutex<HashMap<usize, Arc<State>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
pub struct Connection {
    context: usize,
    state: Arc<State>,
}
impl Connection {
    pub unsafe fn attach(context: *mut Context) -> Option<Self> {
        unsafe {
            let instance = (*context).instance;
            let receive = (*instance).ReceiveChannelData?;
            let state = Arc::new(State {
                receive,
                announcement: Mutex::new(Announcement::default()),
                legacy: AtomicBool::new(false),
                stopped: Mutex::new(false),
                wake: Condvar::new(),
            });
            connections()
                .lock()
                .unwrap()
                .insert(context as usize, state.clone());
            (*instance).ReceiveChannelData = Some(receive_channel);
            Some(Self {
                context: context as usize,
                state,
            })
        }
    }
    pub fn stop(&self) {
        self.state.stop();
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        self.stop();
        connections().lock().unwrap().remove(&self.context);
        unsafe {
            let instance = (*(self.context as *mut Context)).instance;
            (*instance).ReceiveChannelData = Some(self.state.receive);
        }
    }
}
unsafe extern "C" fn receive_channel(
    owner: *mut c_void,
    channel: u16,
    data: *const u8,
    length: usize,
    flags: u32,
    total: usize,
) -> i32 {
    unsafe {
        let instance = owner.cast::<Instance>();
        let context = (*instance).context;
        let state = connections()
            .lock()
            .unwrap()
            .get(&(context as usize))
            .cloned();
        let Some(state) = state else {
            return 0;
        };
        if !data.is_null()
            && channel == freerdp_channels_get_id_by_name(instance, c"rdpsnd".as_ptr())
        {
            let bytes = std::slice::from_raw_parts(data, length);
            if let Some(version) = state
                .announcement
                .lock()
                .unwrap()
                .observe(bytes, flags, total)
            {
                // Server 2003 uses RDPSND version 5. Windows 7 and later use
                // version 6+ and regulate their stream; never pace those peers.
                state.legacy.store(version <= 5, Ordering::Release);
                if version <= 5 {
                    eprintln!("Legacy audio playback pacing enabled (RDPSND version {version})");
                }
            }
        }
        (state.receive)(owner, channel, data, length, flags, total)
    }
}

static PULSE: OnceLock<usize> = OnceLock::new();
static ALSA: OnceLock<usize> = OnceLock::new();
pub unsafe fn provider(subsystem: *const c_char, original: *mut c_void) -> *mut c_void {
    unsafe {
        if subsystem.is_null() || original.is_null() {
            return original;
        }
        match CStr::from_ptr(subsystem).to_bytes() {
            b"pulse" => {
                PULSE.get_or_init(|| original as usize);
                pulse_entry as *mut c_void
            }
            b"alsa" => {
                ALSA.get_or_init(|| original as usize);
                alsa_entry as *mut c_void
            }
            _ => original,
        }
    }
}
thread_local! { static REGISTRATION: RefCell<Option<Register>> = const { RefCell::new(None) }; }
unsafe extern "C" fn pulse_entry(entry: *mut SoundEntry) -> u32 {
    unsafe { device_entry(entry, *PULSE.get().unwrap()) }
}
unsafe extern "C" fn alsa_entry(entry: *mut SoundEntry) -> u32 {
    unsafe { device_entry(entry, *ALSA.get().unwrap()) }
}
unsafe fn device_entry(entry: *mut SoundEntry, original: usize) -> u32 {
    unsafe {
        if entry.is_null() {
            return 13;
        }
        let Some(register) = (*entry).pRegisterRdpsndDevice else {
            return 13;
        };
        let original: Entry = std::mem::transmute(original);
        let mut copy = std::ptr::read(entry);
        copy.pRegisterRdpsndDevice = Some(register_device);
        let previous = REGISTRATION.with(|v| v.replace(Some(register)));
        let result = original(&mut copy);
        REGISTRATION.with(|v| v.replace(previous));
        result
    }
}
struct Device {
    state: Arc<State>,
    original: SoundDevice,
    timing: Mutex<(Option<u64>, Clock)>,
}
// The copied public ABI record holds callbacks and the opaque library pointer.
// Only its owning FreeRDP audio worker invokes those callbacks. Other threads
// access the Arc's cancellation state, never the device or library pointer.
unsafe impl Send for Device {}
unsafe impl Sync for Device {}
fn devices() -> &'static Mutex<HashMap<usize, Arc<Device>>> {
    static MAP: OnceLock<Mutex<HashMap<usize, Arc<Device>>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}
fn device(pointer: *mut SoundDevice) -> Option<Arc<Device>> {
    devices().lock().unwrap().get(&(pointer as usize)).cloned()
}
unsafe extern "C" fn register_device(plugin: *mut c_void, pointer: *mut SoundDevice) {
    unsafe {
        let Some(register) = REGISTRATION.with(|v| *v.borrow()) else {
            return;
        };
        let context = freerdp_rdpsnd_get_context(plugin);
        let state = connections()
            .lock()
            .unwrap()
            .get(&(context as usize))
            .cloned();
        if !pointer.is_null()
            && let Some(state) = state
        {
            devices().lock().unwrap().insert(
                pointer as usize,
                Arc::new(Device {
                    state,
                    original: std::ptr::read(pointer),
                    timing: Mutex::new((None, Clock::default())),
                }),
            );
            (*pointer).Open = Some(open);
            if (*pointer).Play.is_some() {
                (*pointer).Play = Some(play);
            }
            if (*pointer).PlayEx.is_some() {
                (*pointer).PlayEx = Some(play_ex);
            }
            (*pointer).Close = Some(close);
            (*pointer).Free = Some(free);
        }
        register(plugin, pointer);
    }
}
fn pcm_rate(format: &HostAudioFormat) -> Option<u64> {
    if format.wFormatTag != 1
        || !(1..=8).contains(&format.nChannels)
        || !(8000..=192000).contains(&format.nSamplesPerSec)
        || ![8, 16, 24, 32].contains(&format.wBitsPerSample)
    {
        return None;
    }
    let align = u64::from(format.nChannels) * u64::from(format.wBitsPerSample) / 8;
    let rate = align * u64::from(format.nSamplesPerSec);
    (u64::from(format.nBlockAlign) == align && u64::from(format.nAvgBytesPerSec) == rate)
        .then_some(rate)
}
unsafe extern "C" fn open(
    pointer: *mut SoundDevice,
    format: *const HostAudioFormat,
    latency: u32,
) -> i32 {
    unsafe {
        let Some(d) = device(pointer) else {
            return 0;
        };
        let result = d.original.Open.map_or(0, |f| f(pointer, format, latency));
        *d.timing.lock().unwrap() = (
            if result != 0 {
                format.as_ref().and_then(pcm_rate)
            } else {
                None
            },
            Clock::default(),
        );
        result
    }
}
fn pace(d: &Device, size: usize) {
    if !d.state.legacy.load(Ordering::Acquire) {
        return;
    }
    let until = {
        let mut timing = d.timing.lock().unwrap();
        let Some(rate) = timing.0 else {
            return;
        };
        let nanos = (size as u128) * 1_000_000_000 / u128::from(rate);
        // A legacy PDU is UINT16-sized. Permit decoded PCM expansion, while
        // refusing an unreasonable wait from malformed sizes or formats.
        if nanos == 0 || nanos > 8_000_000_000 {
            return;
        }
        timing
            .1
            .enqueue(Instant::now(), Duration::from_nanos(nanos as u64))
    };
    d.state.wait(until);
}
unsafe extern "C" fn play(pointer: *mut SoundDevice, data: *const u8, size: usize) -> u32 {
    unsafe {
        let Some(d) = device(pointer) else {
            return 0;
        };
        let result = d.original.Play.map_or(0, |f| f(pointer, data, size));
        pace(&d, size);
        result
    }
}
unsafe extern "C" fn play_ex(
    pointer: *mut SoundDevice,
    format: *const HostAudioFormat,
    data: *const u8,
    size: usize,
) -> u32 {
    unsafe {
        let Some(d) = device(pointer) else {
            return 0;
        };
        let result = d
            .original
            .PlayEx
            .map_or(0, |f| f(pointer, format, data, size));
        pace(&d, size);
        result
    }
}
unsafe extern "C" fn close(pointer: *mut SoundDevice) {
    unsafe {
        if let Some(d) = device(pointer) {
            *d.timing.lock().unwrap() = (None, Clock::default());
            if let Some(f) = d.original.Close {
                f(pointer);
            }
        }
    }
}
unsafe extern "C" fn free(pointer: *mut SoundDevice) {
    unsafe {
        let d = devices().lock().unwrap().remove(&(pointer as usize));
        if let Some(d) = d {
            (*pointer).Open = d.original.Open;
            (*pointer).Play = d.original.Play;
            (*pointer).PlayEx = d.original.PlayEx;
            (*pointer).Close = d.original.Close;
            (*pointer).Free = d.original.Free;
            if let Some(f) = d.original.Free {
                f(pointer);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn modern_device_callbacks_preserve_latency_and_free_restores_original_close() {
        use std::sync::atomic::AtomicUsize;
        static CLOSED: AtomicUsize = AtomicUsize::new(0);
        unsafe extern "C" fn receive(
            _: *mut c_void,
            _: u16,
            _: *const u8,
            _: usize,
            _: u32,
            _: usize,
        ) -> i32 {
            1
        }
        unsafe extern "C" fn original_open(
            _: *mut SoundDevice,
            _: *const HostAudioFormat,
            _: u32,
        ) -> i32 {
            1
        }
        unsafe extern "C" fn original_play(_: *mut SoundDevice, _: *const u8, _: usize) -> u32 {
            37
        }
        unsafe extern "C" fn original_close(_: *mut SoundDevice) {
            CLOSED.fetch_add(1, Ordering::SeqCst);
        }
        unsafe extern "C" fn original_free(p: *mut SoundDevice) {
            unsafe {
                ((*p).Close.unwrap())(p);
            }
        }
        let state = Arc::new(State {
            receive,
            announcement: Mutex::new(Announcement::default()),
            legacy: AtomicBool::new(false),
            stopped: Mutex::new(false),
            wake: Condvar::new(),
        });
        let mut original: SoundDevice = zero();
        original.Open = Some(original_open);
        original.Play = Some(original_play);
        original.Close = Some(original_close);
        original.Free = Some(original_free);
        let mut wrapped = original;
        wrapped.Close = Some(close);
        wrapped.Free = Some(free);
        let pointer = &mut wrapped as *mut SoundDevice;
        let d = Arc::new(Device {
            state,
            original,
            timing: Mutex::new((None, Clock::default())),
        });
        devices()
            .lock()
            .unwrap()
            .insert(pointer as usize, d.clone());
        let mut format: HostAudioFormat = zero();
        format.wFormatTag = 1;
        format.nChannels = 2;
        format.nSamplesPerSec = 22050;
        format.nAvgBytesPerSec = 88200;
        format.nBlockAlign = 4;
        format.wBitsPerSample = 16;
        unsafe {
            assert_eq!(open(pointer, &format, 123), 1);
            assert_eq!(play(pointer, [0u8; 4].as_ptr(), 4), 37);
            assert!(
                d.timing.lock().unwrap().1.end.is_none(),
                "Modern audio must never enter the pacing clock"
            );
            free(pointer);
        }
        assert!(!devices().lock().unwrap().contains_key(&(pointer as usize)));
        assert_eq!(CLOSED.load(Ordering::SeqCst), 1);
        format.nAvgBytesPerSec = 1;
        assert_eq!(pcm_rate(&format), None);
    }
    fn announcement(version: u16) -> Vec<u8> {
        let mut bytes = vec![0; 42];
        bytes[0] = 7;
        bytes[2..4].copy_from_slice(&38u16.to_le_bytes());
        bytes[18..20].copy_from_slice(&1u16.to_le_bytes());
        bytes[21..23].copy_from_slice(&version.to_le_bytes());
        bytes
    }
    #[test]
    fn fragmented_announcement_retains_only_header_and_exact_audio_version() {
        for version in [2, 5, 6, 8] {
            for split in 1..24 {
                let bytes = announcement(version);
                let mut parser = Announcement::default();
                assert_eq!(parser.observe(&bytes[..split], 1, bytes.len()), None);
                assert_eq!(
                    parser.observe(&bytes[split..], 2, bytes.len()),
                    Some(version)
                );
                assert_eq!(parser.header.len(), 24);
                assert_eq!(parser.observe(&announcement(5), 3, 42), None);
            }
        }
    }
    #[test]
    fn malformed_and_unrelated_pdus_cannot_enable_pacing() {
        for at in [0, 2, 18, 21] {
            let mut bytes = announcement(5);
            bytes[at] = if at == 2 { 255 } else { 0 };
            assert_eq!(Announcement::default().observe(&bytes, 3, 42), None);
        }
        assert_eq!(
            Announcement::default().observe(&announcement(5)[24..], 2, 42),
            None
        );
        let mut bytes = announcement(5);
        bytes[1] = 0xd3;
        bytes[23] = 0xf5;
        assert_eq!(Announcement::default().observe(&bytes, 3, 42), Some(5));
    }
    #[test]
    fn twelve_second_burst_keeps_every_block_with_bounded_playback_lead() {
        let start = Instant::now();
        let duration = Duration::from_nanos(32768 * 1_000_000_000 / 88200);
        let mut clock = Clock::default();
        let mut now = start;
        for count in 1..=33 {
            now = clock.enqueue(now, duration);
            assert_eq!(clock.end.unwrap() - now, Duration::from_millis(50));
            assert_eq!(clock.end.unwrap() - start, duration * count);
        }
        assert!(now - start > Duration::from_secs(12));
        let later = now + Duration::from_secs(60);
        assert_eq!(
            clock.enqueue(later, duration),
            later + duration - Duration::from_millis(50)
        );
    }
    #[test]
    fn cancellation_wakes_audio_wait_without_waiting_for_a_large_packet() {
        unsafe extern "C" fn receive(
            _: *mut c_void,
            _: u16,
            _: *const u8,
            _: usize,
            _: u32,
            _: usize,
        ) -> i32 {
            1
        }
        let state = Arc::new(State {
            receive,
            announcement: Mutex::new(Announcement::default()),
            legacy: AtomicBool::new(true),
            stopped: Mutex::new(false),
            wake: Condvar::new(),
        });
        let other = state.clone();
        let started = Instant::now();
        let worker =
            std::thread::spawn(move || other.wait(Instant::now() + Duration::from_secs(8)));
        state.stop();
        worker.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
