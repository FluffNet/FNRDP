//! Optional native audio endpoints. Capture starts only when the remote device is in use.
use super::*;
use crate::rdp::abi::*;
use std::{
    collections::BTreeMap,
    ffi::c_void,
    io::{Read, Write},
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
type WriteChannel = unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32, *mut c_void) -> u32;
type CloseChannel = unsafe extern "C" fn(*mut c_void, u32) -> u32;
unsafe extern "C" {
    fn freerdp_channels_client_load_ex(
        channels: *mut c_void,
        settings: *mut c_void,
        entry: unsafe extern "C" fn(*mut MicrophoneEntry, *mut c_void) -> i32,
        data: *mut c_void,
    ) -> i32;
    fn fcntl(fd: i32, command: i32, ...) -> i32;
    fn ioctl(fd: i32, request: usize, value: usize) -> i32;
}
struct Plugin {
    open: unsafe extern "C" fn(
        *mut c_void,
        *mut u32,
        *mut std::ffi::c_char,
        unsafe extern "C" fn(*mut c_void, u32, u32, *mut c_void, u32, u32, u32),
    ) -> u32,
    close: CloseChannel,
    write: WriteChannel,
    handle: u32,
    init: usize,
    mask: u8,
    stop: Arc<AtomicBool>,
    pending: Arc<AtomicUsize>,
    fragments: Mutex<Fragments>,
    queue: Mutex<Option<SyncSender<Vec<u8>>>>,
    worker: Option<JoinHandle<()>>,
}
unsafe extern "C" fn entry(api: *mut MicrophoneEntry, init: *mut c_void) -> i32 {
    unsafe {
        if api.is_null()
            || (*api).cbSize < std::mem::size_of::<MicrophoneEntry>() as u32
            || (*api).context.is_null()
        {
            return 0;
        }
        let a = &*api;
        let (Some(open), Some(close), Some(write), Some(initialize)) = (
            a.pVirtualChannelOpenEx,
            a.pVirtualChannelCloseEx,
            a.pVirtualChannelWriteEx,
            a.pVirtualChannelInitEx,
        ) else {
            return 0;
        };
        if a.pExtendedData.is_null() {
            return 0;
        }
        let mask = *a.pExtendedData.cast::<u8>();
        eprintln!("Native audio endpoint channel initialized, directions {mask}");
        let p = Box::into_raw(Box::new(Plugin {
            open,
            close,
            write,
            init: init as usize,
            handle: 0,
            mask,
            stop: Arc::new(AtomicBool::new(false)),
            pending: Arc::new(AtomicUsize::new(0)),
            fragments: Mutex::new(Fragments::default()),
            queue: Mutex::new(None),
            worker: None,
        }));
        let mut def: MicrophoneChannelDef = zero();
        def.name = if mask == 128 {
            *b"fnrdpct\0"
        } else {
            *b"fnrdpau\0"
        }
        .map(|b| b as _);
        def.options = 0xc0000000;
        if initialize(
            p.cast(),
            std::ptr::null_mut(),
            init,
            &mut def,
            1,
            1,
            init_event,
        ) != 0
        {
            drop(Box::from_raw(p));
            return 0;
        }
        1
    }
}
unsafe extern "C" fn control_entry(api: *mut MicrophoneEntry, init: *mut c_void) -> i32 {
    // FreeRDP identifies a loaded static-channel plugin by its entry function.
    // Keep a distinct entry for desktop control even when audio is also enabled.
    if api.is_null() {
        return 0;
    }
    unsafe {
        let mut api = std::ptr::read(api);
        let mut mask = 128u8;
        api.pExtendedData = (&mut mask as *mut u8).cast();
        entry(&mut api, init)
    }
}
pub unsafe fn register(context: *mut Context, mut mask: u8) -> bool {
    unsafe {
        if mask == 0 {
            return true;
        }
        freerdp_channels_client_load_ex(
            (*context).channels,
            (*context).settings,
            if mask == 128 { control_entry } else { entry },
            (&mut mask as *mut u8).cast(),
        ) == 0
    }
}
unsafe extern "C" fn init_event(
    user: *mut c_void,
    _init: *mut c_void,
    event: u32,
    _data: *mut c_void,
    _len: u32,
) {
    unsafe {
        if user.is_null() {
            return;
        }
        let p = &mut *user.cast::<Plugin>();
        match event {
            1 => {
                eprintln!("Native audio endpoint channel connected");
                if (p.open)(
                    p.init as _,
                    &mut p.handle,
                    if p.mask == 128 {
                        c"fnrdpct"
                    } else {
                        c"fnrdpau"
                    }
                    .as_ptr()
                    .cast_mut(),
                    open_event,
                ) != 0
                {
                    return;
                }
                p.stop.store(false, Ordering::Release);
                let (tx, rx) = mpsc::sync_channel(64);
                *p.queue.lock().unwrap() = Some(tx);
                let wire = Wire {
                    init: p.init,
                    handle: p.handle,
                    write: p.write,
                    pending: p.pending.clone(),
                };
                let stop = p.stop.clone();
                let mask = p.mask;
                p.worker = Some(thread::spawn(move || {
                    if mask == 128 {
                        crate::interaction::client(wire, rx, stop)
                    } else {
                        run(wire, rx, stop, mask)
                    }
                }));
            }
            3 | 4 => {
                p.stop.store(true, Ordering::Release);
                if let Some(worker) = p.worker.take() {
                    let _ = worker.join();
                }
                *p.queue.lock().unwrap() = None;
                if p.handle != 0 {
                    let _ = (p.close)(p.init as _, p.handle);
                    p.handle = 0;
                }
                if event == 4 {
                    drop(Box::from_raw(user.cast::<Plugin>()));
                }
            }
            _ => {}
        }
    }
}
unsafe extern "C" fn open_event(
    user: *mut c_void,
    _handle: u32,
    event: u32,
    data: *mut c_void,
    length: u32,
    total: u32,
    flags: u32,
) {
    unsafe {
        if user.is_null() {
            return;
        }
        let p = &*user.cast::<Plugin>();
        if matches!(event, 11 | 12) {
            if !data.is_null() {
                drop(Box::from_raw(data.cast::<Vec<u8>>()));
                p.pending.fetch_sub(1, Ordering::AcqRel);
            }
        } else if event == 10 && !data.is_null() && length as usize <= MAX_PACKET {
            let b = std::slice::from_raw_parts(data.cast::<u8>(), length as usize);
            if let Some(b) = p.fragments.lock().unwrap().push(b, total as usize, flags) {
                if let Some(tx) = &*p.queue.lock().unwrap() {
                    let _ = tx.try_send(b);
                }
            }
        }
    }
}
pub(crate) struct Wire {
    init: usize,
    handle: u32,
    write: WriteChannel,
    pending: Arc<AtomicUsize>,
}
impl Wire {
    pub(crate) fn send(&self, kind: u8, id: u32, body: &[u8]) -> bool {
        if body.len() + 10 > MAX_PACKET || self.pending.load(Ordering::Acquire) >= 32 {
            return false;
        }
        let b = Box::into_raw(Box::new(packet(kind, id, body)));
        self.pending.fetch_add(1, Ordering::AcqRel);
        let ok = unsafe {
            (self.write)(
                self.init as _,
                self.handle,
                (*b).as_mut_ptr().cast(),
                (*b).len() as u32,
                b.cast(),
            ) == 0
        };
        if !ok {
            unsafe {
                drop(Box::from_raw(b));
            }
            self.pending.fetch_sub(1, Ordering::AcqRel);
        }
        ok
    }
}
fn pulse(args: &[&str]) -> Option<String> {
    let out = Command::new("/usr/bin/pactl")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().into())
}
fn enumerate(mask: u8, ids: &mut BTreeMap<String, u32>, next: &mut u32) -> Option<Vec<Device>> {
    let mut devices: Vec<Device> = Vec::new();
    for (output, kind, default_key) in [
        (false, "sources", "get-default-source"),
        (true, "sinks", "get-default-sink"),
    ] {
        if mask & if output { 2 } else { 1 } == 0 {
            continue;
        }
        let default = pulse(&[default_key])?;
        // Some system pactl versions replace non-ASCII JSON strings with
        // "(null)". Its text listing retains the device's original UTF-8 name.
        let rows = text_devices(&pulse(&["list", kind])?);
        for (name, label, monitor) in rows {
            if devices.len() >= LIMIT {
                break;
            }
            if name.is_empty()
                || name.ends_with(".monitor")
                || name.starts_with("fnrdp_")
                || monitor
            {
                continue;
            }
            let label = if label.is_empty() { &name } else { &label };
            let mut label: String = label
                .chars()
                .filter(|c| !c.is_control())
                .take(128)
                .collect();
            while label.len() > 256 {
                label.pop();
            }
            let key = format!("{output}:{name}:{label}");
            let id = *ids.entry(key).or_insert_with(|| {
                *next += 1;
                *next
            });
            devices.push(Device {
                id,
                name: name.clone(),
                label,
                default: name == default,
                output,
            });
            if devices.len() >= LIMIT {
                break;
            }
        }
    }
    Some(devices)
}
fn text_devices(text: &str) -> Vec<(String, String, bool)> {
    let mut rows = Vec::new();
    let mut row = (String::new(), String::new(), false);
    for line in text.lines() {
        if !line.starts_with(char::is_whitespace) && line.contains(" #") {
            if !row.0.is_empty() {
                rows.push(row);
            }
            row = (String::new(), String::new(), false);
        }
        let line = line.trim();
        if let Some(name) = line.strip_prefix("Name: ") {
            row.0 = name.into();
        }
        if let Some(label) = line.strip_prefix("Description: ") {
            row.1 = label.into();
        }
        if line
            .strip_prefix("Monitor of Sink: ")
            .is_some_and(|value| value != "n/a")
            || line == "device.class = \"monitor\""
        {
            row.2 = true;
        }
    }
    if !row.0.is_empty() {
        rows.push(row);
    }
    rows
}
struct DeviceInventory {
    request: Option<SyncSender<DeviceRequest>>,
    replies: Receiver<Vec<Device>>,
    worker: Option<JoinHandle<()>>,
}
enum DeviceRequest {
    Refresh,
    RecoverOutput(String),
}
fn recover_output(name: &str) {
    // Reset only this user's selected sink, never the server or kernel driver.
    // Always attempt resume, including after a failed/timed-out suspend.
    for state in ["1", "0"] {
        let Ok(mut child) = Command::new("/usr/bin/pactl")
            .args(["suspend-sink", name, state])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
        else { continue; };
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                _ => { let _ = child.kill(); let _ = child.wait(); break; }
            }
        }
    }
}
#[derive(Default)]
struct DeviceEvents {
    child: Option<Child>,
    buffer: Vec<u8>,
    retry: Option<Instant>,
}
fn device_event(line: &[u8]) -> bool {
    // Client/stream creation is not a device change. In particular, querying
    // the inventory must not cause another refresh through its own client.
    [b" on sink #".as_slice(), b" on source #", b" on card #", b" on server"]
        .iter().any(|kind| line.windows(kind.len()).any(|part| part == *kind))
}
impl DeviceEvents {
    fn changed(&mut self) -> bool {
        if self.child.as_mut().is_some_and(|c| c.try_wait().ok().flatten().is_some()) {
            self.child.take();
            self.buffer.clear();
        }
        let mut changed = false;
        if self.child.is_none() && self.retry.is_none_or(|at| Instant::now() >= at) {
            self.retry = Some(Instant::now() + Duration::from_secs(1));
            if let Ok(mut child) = Command::new("/usr/bin/pactl").arg("subscribe")
                .env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() {
                let fd = child.stdout.as_ref().unwrap().as_raw_fd();
                if unsafe { fcntl(fd, 4, fcntl(fd, 3, 0) | 0x800) } >= 0 {
                    self.child = Some(child);
                    changed = true; // Rebuild after the audio server returns too.
                } else { let _ = child.kill(); let _ = child.wait(); }
            }
        }
        let mut bytes = [0; 4096];
        if let Some(child) = &mut self.child {
            for _ in 0..8 {
                match child.stdout.as_mut().unwrap().read(&mut bytes) {
                    Ok(n) if n > 0 => self.buffer.extend_from_slice(&bytes[..n]),
                    _ => break,
                }
            }
        }
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            changed |= device_event(&self.buffer[..end]);
            self.buffer.drain(..=end);
        }
        if self.buffer.len() > 8192 { self.buffer.clear(); }
        changed
    }
}
impl Drop for DeviceEvents {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child { let _ = child.kill(); let _ = child.wait(); }
    }
}
impl DeviceInventory {
    fn start(mask: u8) -> Self {
        let mut ids = BTreeMap::new();
        let mut next = 0;
        Self::spawn(move || enumerate(mask, &mut ids, &mut next), true)
    }
    #[cfg(test)]
    fn with_query(query: impl FnMut() -> Option<Vec<Device>> + Send + 'static) -> Self {
        Self::spawn(query, false)
    }
    fn spawn(mut query: impl FnMut() -> Option<Vec<Device>> + Send + 'static, monitor: bool) -> Self {
        let (request, requests) = mpsc::sync_channel(1);
        let (updates, replies) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let mut events = monitor.then(DeviceEvents::default);
            loop {
                let requested = match requests.recv_timeout(Duration::from_millis(100)) {
                    Ok(DeviceRequest::Refresh) => true,
                    Ok(DeviceRequest::RecoverOutput(name)) => {
                        recover_output(&name);
                        true
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => false,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let changed = events.as_mut().is_some_and(DeviceEvents::changed);
                if (requested || changed) && let Some(devices) = query() {
                    let _ = updates.try_send(devices);
                }
            }
        });
        Self { request: Some(request), replies, worker: Some(worker) }
    }
    fn refresh(&self) {
        if let Some(request) = &self.request { let _ = request.try_send(DeviceRequest::Refresh); }
    }
    fn recover(&self, name: &str) -> bool {
        self.request.as_ref().is_some_and(|request|
            request.try_send(DeviceRequest::RecoverOutput(name.into())).is_ok())
    }
}
impl Drop for DeviceInventory {
    fn drop(&mut self) {
        self.request.take();
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}
struct Stream {
    child: Child,
    buffer: Vec<u8>,
    playback: PlaybackProgress,
}
#[derive(Default)]
struct PlaybackProgress {
    queued: usize,
    stalled: Option<Instant>,
    last_pcm: Option<Instant>,
    retry: Option<Instant>,
    attempts: u8,
}
impl PlaybackProgress {
    fn observe(&mut self, now: Instant, queued: usize, pending: bool) -> bool {
        let consumed = queued < self.queued;
        self.queued = queued;
        let fresh = self.last_pcm.is_some_and(|at| now.duration_since(at) < Duration::from_millis(250));
        if consumed || queued == 0 || !pending || !fresh {
            self.stalled = None;
            if consumed { self.attempts = 0; }
            return false;
        }
        let since = *self.stalled.get_or_insert(now);
        now.duration_since(since) >= Duration::from_secs(1)
            && self.attempts < 3 && self.retry.is_none_or(|at| now >= at)
    }
    fn recovering(&mut self, now: Instant) {
        self.attempts += 1;
        self.retry = Some(now + Duration::from_secs(10));
    }
}
fn pipe_queued(fd: i32) -> Option<usize> {
    let mut bytes = 0i32;
    // FIONREAD observes the pipe without consuming or recording any audio.
    (unsafe { ioctl(fd, 0x541b, (&mut bytes as *mut i32) as usize) } == 0 && bytes >= 0).then_some(bytes as usize)
}
// PCM is stereo s16 at 44.1 kHz. Keep recent sound after a scheduling/network
// burst instead of preserving old samples and discarding the current action.
const PLAYBACK_BYTES: usize = 44_100 * 4 * 80 / 1000;
fn append_playback(buffer: &mut Vec<u8>, bytes: &[u8]) {
    let keep = bytes.len().min(PLAYBACK_BYTES);
    let old = PLAYBACK_BYTES - keep;
    if buffer.len() > old { buffer.drain(..buffer.len() - old); }
    buffer.extend_from_slice(&bytes[bytes.len() - keep..]);
}
fn limit_playback_pipe(fd: i32) {
    // The ordinary 64 KiB pipe alone holds 372 ms of sound. Two pages bound
    // that to 46 ms, while allowing another write during a partial-page read.
    // A single page starves pacat's paced reader. No elevated privilege needed.
    if unsafe { fcntl(fd, 1031, 8192) } < 0 { // Linux F_SETPIPE_SZ.
        eprintln!("Cannot limit native audio playback pipe: {}", std::io::Error::last_os_error());
    }
}
impl Stream {
    fn start(device: &Device) -> Option<Self> {
        let mut c = Command::new(if device.output {
            "/usr/bin/pacat"
        } else {
            "/usr/bin/parec"
        });
        c.args([
            "--raw",
            "--format=s16le",
            "--rate=44100",
            "--channels=2",
            "--latency-msec=40",
            "--client-name=FNRDP",
            &format!("--device={}", device.name),
        ])
        .stderr(Stdio::null());
        if device.output {
            c.stdin(Stdio::piped()).stdout(Stdio::null());
        } else {
            c.stdin(Stdio::null()).stdout(Stdio::piped());
        }
        let mut child = c.spawn().ok()?;
        let fd = if device.output {
            child.stdin.as_ref()?.as_raw_fd()
        } else {
            child.stdout.as_ref()?.as_raw_fd()
        };
        if device.output { limit_playback_pipe(fd); }
        if unsafe { fcntl(fd, 4, fcntl(fd, 3, 0) | 0x800) } < 0 {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        Some(Self {
            child,
            buffer: Vec::new(),
            playback: PlaybackProgress::default(),
        })
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn run(wire: Wire, rx: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, mask: u8) {
    let mut ready = false;
    let mut acknowledged = false;
    let mut devices: Vec<Device> = Vec::new();
    let inventory = DeviceInventory::start(mask);
    let mut streams: BTreeMap<u32, Stream> = BTreeMap::new();
    let mut last = Instant::now() - Duration::from_secs(5);
    while !stop.load(Ordering::Acquire) {
        for _ in 0..64 {
            let Ok(b) = rx.try_recv() else {
                break;
            };
            let Some((kind, id, body)) = parse(&b) else {
                continue;
            };
            match kind {
                HELLO if body == [mask] || body.is_empty() => {
                    ready = true;
                    last = Instant::now() - Duration::from_secs(5);
                }
                READY => {
                    acknowledged = true;
                }
                ACTIVE if acknowledged && body.len() == 1 => {
                    if body[0] == 0 {
                        // Stop microphone capture immediately when unused.
                        // Keep speaker playback alive: killing it here cuts
                        // the final samples and makes focus changes audible.
                        if devices.iter().any(|d| d.id == id && !d.output) {
                            streams.remove(&id);
                        }
                    } else if let Some(d) =
                        devices.iter().find(|d: &&Device| d.id == id && !d.output)
                    {
                        if let std::collections::btree_map::Entry::Vacant(e) = streams.entry(id) {
                            if let Some(s) = Stream::start(d) {
                                e.insert(s);
                            }
                        }
                    }
                }
                PCM if acknowledged && body.len() % 4 == 0 => {
                    if let Some(d) = devices.iter().find(|d| d.id == id && d.output) {
                        // Delivery pauses retain the player and its clock.
                        // Recover only a player that actually exited.
                        if streams.get_mut(&id).is_some_and(|s|
                            s.child.try_wait().ok().flatten().is_some()) {
                            streams.remove(&id);
                        }
                        if let std::collections::btree_map::Entry::Vacant(e) = streams.entry(id) {
                            if let Some(s) = Stream::start(d) {
                                e.insert(s);
                            }
                        }
                        if let Some(s) = streams.get_mut(&id) {
                            append_playback(&mut s.buffer, body);
                            s.playback.last_pcm = Some(Instant::now());
                        }
                    }
                }
                _ => {}
            }
        }
        if ready && !acknowledged && last.elapsed() >= Duration::from_secs(2) {
            last = Instant::now();
            // Retry only the initial handshake. Once acknowledged, subscribe
            // events drive refreshes; no periodic device query remains.
            inventory.refresh();
        }
        while ready && let Ok(new) = inventory.replies.try_recv() {
            if (new != devices || !acknowledged) && wire.send(INVENTORY, 0, &encode(&new)) {
                devices = new;
                streams.retain(|id, _| devices.iter().any(|d| d.id == *id));
            }
        }
        let mut bytes = [0u8; 8192];
        for (id, s) in &mut streams {
            if let Some(input) = &mut s.child.stdin {
                let now = Instant::now();
                if let Some(queued) = pipe_queued(input.as_raw_fd())
                    && s.playback.observe(now, queued, !s.buffer.is_empty())
                    && let Some(device) = devices.iter().find(|d| d.id == *id && d.output)
                    && inventory.recover(&device.name)
                {
                    eprintln!("Recovering stalled native audio output {id}");
                    s.playback.recovering(now);
                }
                if let Ok(n) = input.write(&s.buffer) {
                    s.buffer.drain(..n);
                    s.playback.queued += n;
                }
            } else if let Some(output) = &mut s.child.stdout {
                for _ in 0..8 {
                    match output.read(&mut bytes) {
                        Ok(n) if n > 0 => {
                            s.buffer.extend_from_slice(&bytes[..n]);
                            let n = s.buffer.len() / 4 * 4;
                            if !wire.send(PCM, *id, &s.buffer[..n]) {
                                s.buffer.clear();
                                break;
                            }
                            s.buffer.drain(..n);
                        }
                        _ => break,
                    }
                }
            }
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_recovery_requires_fresh_audio_and_a_non_consuming_player() {
        let start = Instant::now();
        let mut progress = PlaybackProgress { queued: 8192, ..Default::default() };
        // No incoming sound, a network pause, or an empty pipe cannot reset a device.
        assert!(!progress.observe(start, 8192, true));
        progress.last_pcm = Some(start);
        assert!(!progress.observe(start, 8192, true));
        assert!(!progress.observe(start + Duration::from_secs(2), 8192, true));
        for tick in 0..20 {
            let now = start + Duration::from_secs(3) + Duration::from_millis(tick * 100);
            progress.last_pcm = Some(now);
            // A slow player that still consumes frames must never be reset.
            assert!(!progress.observe(now, 4096, true));
            progress.queued += 4096;
        }
        let stalled = start + Duration::from_secs(6);
        progress.last_pcm = Some(stalled);
        assert!(!progress.observe(stalled, 8192, true));
        let now = stalled + Duration::from_secs(1);
        progress.last_pcm = Some(now);
        assert!(progress.observe(now, 8192, true));
        progress.recovering(now);
        assert!(!progress.observe(now, 8192, true));
        // A dead driver gets bounded retries, not a repeated reset loop.
        for seconds in [11, 21] {
            let now = stalled + Duration::from_secs(seconds);
            progress.last_pcm = Some(now);
            assert!(progress.observe(now, 8192, true));
            progress.recovering(now);
        }
        let now = stalled + Duration::from_secs(40);
        progress.last_pcm = Some(now);
        assert!(!progress.observe(now, 8192, true));
        assert!(!progress.observe(now, 4096, true));
        assert_eq!(progress.attempts, 0);
    }
    #[test]
    fn output_pipe_probe_observes_progress_without_consuming_samples() {
        use std::os::unix::net::UnixStream;
        let (mut writer, mut reader) = UnixStream::pair().unwrap();
        writer.write_all(&[7; 1764]).unwrap();
        assert_eq!(pipe_queued(reader.as_raw_fd()), Some(1764));
        let mut bytes = [0; 1764];
        reader.read_exact(&mut bytes).unwrap();
        assert_eq!(bytes, [7; 1764]);
        assert_eq!(pipe_queued(reader.as_raw_fd()), Some(0));
    }
    #[test]
    fn audio_device_notifications_ignore_stream_and_inventory_client_churn() {
        for line in ["Event 'new' on sink #8", "Event 'remove' on source #9",
            "Event 'change' on card #1", "Event 'change' on server #4294967295",
            "Event 'change' on server"] {
            assert!(device_event(line.as_bytes()));
        }
        for line in ["Event 'new' on client #8", "Event 'remove' on sink-input #9",
            "Event 'change' on source-output #3"] {
            assert!(!device_event(line.as_bytes()));
        }
    }
    #[test]
    fn slow_device_discovery_leaves_live_audio_io_available() {
        use std::os::unix::net::UnixStream;
        let (entered, started) = mpsc::sync_channel(1);
        let (release, wait) = mpsc::sync_channel(1);
        let inventory = DeviceInventory::with_query(move || {
            entered.send(()).ok()?;
            wait.recv().ok()?;
            Some(Vec::new())
        });
        let release = release; // Open the gate before joining if an assertion fails.
        inventory.refresh();
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(matches!(inventory.replies.try_recv(), Err(mpsc::TryRecvError::Empty)));
        let (mut producer, mut consumer) = UnixStream::pair().unwrap();
        consumer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
        let pcm = vec![17; 7056]; // One real 40 ms stereo PCM period.
        producer.write_all(&pcm).unwrap();
        let mut played = vec![0; pcm.len()];
        consumer.read_exact(&mut played).unwrap();
        assert_eq!(played, pcm, "Audio IO must progress while discovery is blocked");
        release.send(()).unwrap();
        assert!(inventory.replies.recv_timeout(Duration::from_secs(2)).unwrap().is_empty());
    }
    #[test]
    fn delayed_playback_keeps_the_recent_stereo_samples_after_a_large_burst() {
        let mut buffer = vec![1; PLAYBACK_BYTES];
        append_playback(&mut buffer, &vec![2; 1764]);
        assert_eq!(buffer.len(), PLAYBACK_BYTES);
        assert_eq!(&buffer[PLAYBACK_BYTES - 1764..], vec![2; 1764]);
        let burst: Vec<_> = (0..65536).map(|n| n as u8).collect();
        append_playback(&mut buffer, &burst);
        assert_eq!(buffer, burst[burst.len() - PLAYBACK_BYTES..]);
        assert_eq!(buffer.len() % 4, 0);
    }
    #[test]
    fn a_paused_audio_reader_cannot_accumulate_a_third_second_in_its_pipe() {
        // Hold the read end open without consuming it, then model playback's
        // nonblocking producer running ahead during a scheduling pause.
        let mut child = Command::new("/bin/sleep").arg("30").stdin(Stdio::piped()).spawn().unwrap();
        let input = child.stdin.as_mut().unwrap();
        let fd = input.as_raw_fd();
        limit_playback_pipe(fd);
        let flags = unsafe { fcntl(fd, 3, 0) };
        let nonblocking = unsafe { fcntl(fd, 4, flags | 0x800) };
        let mut queued = 0;
        let error = loop {
            match input.write(&[0; 1764]) {
                Ok(n) => queued += n,
                Err(e) => break e.kind(),
            }
            if queued > 65536 { break std::io::ErrorKind::Other; }
        };
        let _ = child.kill(); let _ = child.wait();
        assert_eq!(nonblocking, 0);
        assert_eq!(error, std::io::ErrorKind::WouldBlock);
        assert!(queued > 0 && queued <= 8192);
    }
    #[test]
    fn device_names_preserve_unicode_quotes_and_monitor_filtering() {
        let rows = text_devices(
            "Source #1\n\tName: usb_input\n\tDescription: QA \"Quoted\" & O'Brien - מיקרופון\n\tMonitor of Sink: n/a\nSource #2\n\tName: sink.monitor\n\tDescription: Monitor\n\tMonitor of Sink: 42\n",
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, "QA \"Quoted\" & O'Brien - מיקרופון");
        assert!(!rows[0].2);
        assert!(rows[1].2);
    }
}
