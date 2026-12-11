//! Rust session lifecycle, concurrency, reconnect and channel policy.
//! The Rust runtime executes system FreeRDP operations through verified bindings.
use crate::{clipboard::Clipboard, crypto::Secret, json::J, monitors};
use std::collections::VecDeque;
use std::ffi::{CString, c_char, c_void};
use std::sync::{
    Arc, Condvar, Mutex, OnceLock, Weak,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::time::{Duration, Instant};
struct Recovery {
    connected: AtomicBool,
    requested: AtomicBool,
    selected_protocol: AtomicU32,
    options: Mutex<J>,
    pending_options: Mutex<Option<J>>,
}
impl Default for Recovery {
    fn default() -> Self {
        Self {
            connected: AtomicBool::new(false),
            requested: AtomicBool::new(false),
            selected_protocol: AtomicU32::new(0),
            options: Mutex::new(J::Null),
            pending_options: Mutex::new(None),
        }
    }
}
fn recovery_route() -> &'static Mutex<Weak<Recovery>> {
    static ROUTE: OnceLock<Mutex<Weak<Recovery>>> = OnceLock::new();
    ROUTE.get_or_init(|| Mutex::new(Weak::new()))
}
pub struct RecoveryBinding(Weak<Recovery>);
impl Drop for RecoveryBinding {
    fn drop(&mut self) {
        let mut route = recovery_route().lock().unwrap();
        if route.ptr_eq(&self.0) {
            *route = Weak::new();
        }
    }
}
pub fn request_recovery() -> bool {
    recovery_route().lock().unwrap().upgrade().is_some_and(|r| {
        r.connected.load(Ordering::Acquire)
            && r.requested
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
    })
}
pub fn request_restart(options: &J) -> Result<(), String> {
    let active = recovery_route()
        .lock()
        .unwrap()
        .upgrade()
        .ok_or("No connected session is available.")?;
    let mut next = active.options.lock().unwrap().clone();
    let J::Object(ref mut values) = next else {
        return Err("No connected session is available.".into());
    };
    // Only negotiated resource/appearance settings may change. Never reuse
    // the active secret for a different server, account or security policy.
    for key in crate::state::RECONNECT_OPTIONS {
        if options.has(key) {
            if !matches!(&options[key], J::String(value) if !value.contains(['\0', '\n', '\r', '\t']))
            {
                return Err("Invalid session setting.".into());
            }
            values.insert((*key).into(), options[key].clone());
        }
    }
    crate::arguments(&option_wire(&next))?;
    let mut pending = active.pending_options.lock().unwrap();
    if !active.connected.load(Ordering::Acquire)
        || active
            .requested
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return Err(
            "No connected session is available, or a restart is already in progress.".into(),
        );
    }
    *pending = Some(next);
    Ok(())
}
pub fn active_options() -> Option<J> {
    let active = recovery_route().lock().unwrap().upgrade()?;
    active
        .connected
        .load(Ordering::Acquire)
        .then(|| active.options.lock().unwrap().clone())
}
fn option_wire(options: &J) -> String {
    options
        .map()
        .iter()
        .map(|(key, value)| format!("{key}\t{}\n", value.str()))
        .collect()
}
fn restart_arguments(options: &J, previous: &str) -> Result<String, String> {
    let next = crate::arguments(&option_wire(options))?;
    // Keep the working route, including any initial compatibility fallback.
    let security = previous.lines().find(|arg| arg.starts_with("/sec:"));
    Ok(next
        .lines()
        .map(|arg| {
            if arg.starts_with("/sec:") {
                security.unwrap_or(arg)
            } else {
                arg
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}
// The existing active-session route also exposes negotiated information to
// the Rust application state, without adding protocol logic to the Qt adapter.
pub fn selected_security_protocol() -> Option<u32> {
    let active = recovery_route().lock().unwrap().upgrade()?;
    active
        .connected
        .load(Ordering::Acquire)
        .then(|| active.selected_protocol.load(Ordering::Acquire))
}
pub struct Input {
    pub kind: i32,
    pub value: J,
    pub data: Vec<u8>,
}
#[derive(Default)]
struct Inputs {
    queue: VecDeque<Input>,
}
#[derive(Default)]
pub struct Frame {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixels: Vec<u8>,
    pub images: Vec<crate::presentation::Image>,
}
#[repr(C)]
pub struct Callbacks {
    pub initialize: fn(*mut c_void, *const c_char, *const c_char, *const c_char, u32, bool) -> i32,
    pub connect: fn(*mut c_void) -> bool,
    pub step: fn(*mut c_void) -> i32,
    pub reconnect: fn(*mut c_void) -> bool,
    pub retry_secret: fn(*mut c_void) -> Vec<u8>,
    pub error: fn(*mut c_void) -> NativeError,
    pub cleanup: fn(*mut c_void),
    pub status: fn(*mut c_void, *const c_char, *const c_char),
    pub rejected: fn(*mut c_void),
}
#[repr(C)]
pub struct NativeError {
    pub code: u32,
    pub protocol: u32,
    pub authentication: bool,
    pub compatibility_retry: bool,
    pub transport_retry: bool,
    pub message: *const c_char,
    pub name: *const c_char,
}
impl NativeError {
    fn reconnectable(&self) -> bool {
        // ERRINFO describes a deliberate server termination, including takeover.
        self.code != 0 && self.code >> 16 != 1 && !self.authentication
    }
}
struct Policy {
    clipboard: Clipboard,
    clipboard_enabled: bool,
    reconnect_enabled: bool,
    ready: bool,
    caps: Option<(u32, u32, u32)>,
    layout: Option<J>,
    network: Network,
}
#[derive(Default)]
struct Network {
    report: Option<(Instant, i32, i32)>,
    sampled: Option<Instant>,
}
impl Network {
    fn due(&mut self, now: Instant) -> bool {
        if self
            .sampled
            .is_some_and(|t| now.duration_since(t) < Duration::from_secs(2))
        {
            return false;
        }
        self.sampled = Some(now);
        true
    }
    fn sample(&self, now: Instant, tcp: &J, ping: Option<i32>) -> J {
        let report = self
            .report
            .filter(|(t, _, _)| now.duration_since(*t) < Duration::from_secs(30));
        let (latency, bandwidth, rdp) = if let Some(latency) = ping.filter(|ms| *ms >= 0) {
            (latency, report.map_or(-1, |(_, _, bandwidth)| bandwidth), false)
        } else if let Some((_, latency, bandwidth)) = report {
            (latency, bandwidth, true)
        } else {
            let latency = tcp
                .arr()
                .iter()
                .filter(|v| {
                    v["established"].bool() && v["rttUs"].int() > 0 && v["ackAgeMs"].int() < 30000
                })
                .map(|v| {
                    ((v["rttUs"].int().saturating_add(999)) / 1000).min(i32::MAX as i64) as i32
                })
                .max()
                .unwrap_or(-1);
            (latency, -1, false)
        };
        J::obj([
            ("latencyMs", latency.into()),
            ("bandwidthKbps", bandwidth.into()),
            ("measuredByRdp", rdp.into()),
            ("level", quality(latency).into()),
        ])
    }
}
pub fn quality(latency: i32) -> i32 {
    if latency < 0 {
        0
    } else if latency < 100 {
        3
    } else if latency < 300 {
        2
    } else {
        1
    }
}
pub fn performance_flags(options: &J) -> u32 {
    [
        ("disableWallpaper", 1),
        ("disableDrag", 2),
        ("disableAnimations", 4),
        ("disableThemes", 8),
        ("fontSmoothing", 0x80),
    ]
    .iter()
    .filter(|(key, _)| options[key].str() == "1")
    .fold(0, |mask, (_, bit)| mask | bit)
}
pub struct Session {
    options: J,
    pub context: Mutex<*mut crate::rdp::abi::Context>,
    pub initial: Mutex<J>,
    pub pixels: Mutex<Frame>,
    password: Mutex<Option<Secret>>,
    stop: AtomicBool,
    frame: AtomicBool,
    first_image: AtomicBool,
    resolution_restart: AtomicBool,
    recovery: Arc<Recovery>,
    inputs: Mutex<Inputs>,
    certificate: Mutex<Option<i32>>,
    certificate_wake: Condvar,
    policy: Mutex<Policy>,
}
// Only abort-connect touches this pointer off-thread, under the context lock.
unsafe impl Send for Session {}
unsafe impl Sync for Session {}
impl Session {
    pub fn new(options: J, password: Vec<u8>) -> Self {
        let clipboard_enabled = options["clipboard"].str() != "0";
        let reconnect_enabled = options["reconnect"].str() != "0";
        Self {
            context: Mutex::new(std::ptr::null_mut()),
            initial: Mutex::new(J::Null),
            pixels: Mutex::new(Frame::default()),
            options: options.clone(),
            password: Mutex::new(Some(Secret(password))),
            stop: AtomicBool::new(false),
            frame: AtomicBool::new(false),
            first_image: AtomicBool::new(false),
            resolution_restart: AtomicBool::new(false),
            recovery: Arc::new(Recovery {
                options: Mutex::new(options),
                ..Recovery::default()
            }),
            inputs: Mutex::new(Inputs::default()),
            certificate: Mutex::new(None),
            certificate_wake: Condvar::new(),
            policy: Mutex::new(Policy {
                clipboard: Clipboard::default(),
                clipboard_enabled,
                reconnect_enabled,
                ready: false,
                caps: None,
                layout: None,
                network: Network::default(),
            }),
        }
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    pub fn set_selected_security_protocol(&self, protocol: u32) {
        self.recovery
            .selected_protocol
            .store(protocol, Ordering::Release);
    }
    pub fn received_image(&self) {
        self.first_image.store(true, Ordering::Release);
    }
    pub fn bind_recovery(&self) -> RecoveryBinding {
        let route = Arc::downgrade(&self.recovery);
        *recovery_route().lock().unwrap() = route.clone();
        RecoveryBinding(route)
    }
    pub fn resolution_changed_without_display_control(&self) {
        self.resolution_restart.store(true, Ordering::Release);
    }
    pub fn stop(&self) {
        self.recovery.connected.store(false, Ordering::Release);
        self.stop.store(true, Ordering::Release);
        self.answer_certificate(0);
        let context = self.context.lock().unwrap();
        if !context.is_null() {
            unsafe {
                crate::rdp::abi::freerdp_abort_connect_context(*context);
            }
        }
    }
    pub fn wait_for_reconnect_retry(&self, delay: Duration) -> bool {
        let guard = self.certificate.lock().unwrap();
        let _ = self.certificate_wake
            .wait_timeout_while(guard, delay, |_| !self.stopped())
            .unwrap();
        !self.stopped()
    }
    pub fn answer_certificate(&self, decision: i32) {
        *self.certificate.lock().unwrap() = Some(decision.clamp(0, 2));
        self.certificate_wake.notify_all();
    }
    pub fn certificate_begin(&self) -> bool {
        if self.certificate_automatic_decision().is_some() {
            return false;
        }
        *self.certificate.lock().unwrap() = None;
        true
    }
    pub fn certificate_automatic_decision(&self) -> Option<u32> {
        if self.stopped() {
            return Some(0);
        }
        match self.options["authentication"].str() {
            "0" => Some(2), // Accept for this connection, without storing trust.
            "1" => Some(0), // Reject an unverified identity without prompting.
            _ => None,      // Default and unspecified policies require a decision.
        }
    }
    pub fn certificate_wait(&self) -> i32 {
        let mut v = self.certificate.lock().unwrap();
        while v.is_none() && !self.stopped() {
            v = self.certificate_wake.wait(v).unwrap();
        }
        if self.stopped() { 0 } else { v.unwrap_or(0) }
    }
    pub fn push(&self, input: Input) {
        let mut q = self.inputs.lock().unwrap();
        if input.kind == 2 {
            let flags = input.value["code"].int() as u32;
            if flags == crate::rdp::abi::PTR_FLAGS_MOVE
                && q.queue.back().is_some_and(|last| {
                    last.kind == 2
                        && last.value["code"].int() as u32 == crate::rdp::abi::PTR_FLAGS_MOVE
                })
            {
                // Send the latest absolute position when decoding falls behind,
                // including during a drag. Other input events break the run.
                *q.queue.back_mut().unwrap() = input;
                return;
            }
        }
        if input.kind == 4 {
            q.queue.retain(|v| v.kind != 4);
        }
        if input.kind == 3 || input.kind == 6 {
            q.queue.retain(|v| v.kind != 3 && v.kind != 6);
        }
        q.queue.push_back(input);
    }
    pub fn pop(&self) -> Option<Input> {
        self.inputs.lock().unwrap().queue.pop_front()
    }
    pub fn frame(&self, publish: bool) -> bool {
        if publish {
            !self.frame.swap(true, Ordering::AcqRel)
        } else {
            self.frame.store(false, Ordering::Release);
            false
        }
    }
    pub fn network_due(&self) -> bool {
        self.policy.lock().unwrap().network.due(Instant::now())
    }
    pub fn call(&self, input: &J) -> J {
        let mut p = self.policy.lock().unwrap();
        match input["op"].str() {
            "runtime-option" => match input["key"].str() {
                "clipboard" => {
                    let enabled = input["enabled"].bool();
                    if p.clipboard_enabled != enabled {
                        // Invalidate queued downloads and drops, retaining the
                        // in-flight response marker so a late reply is discarded.
                        p.clipboard.local(None);
                        p.clipboard_enabled = enabled;
                    }
                }
                "reconnect" => p.reconnect_enabled = input["enabled"].bool(),
                _ => {}
            },
            "clipboard-enabled" => return J::obj([("enabled", p.clipboard_enabled.into())]),
            "clipboard-ready" => p.ready = true,
            "clipboard-local" => p.clipboard.local(if input.has("x") {
                Some((input["x"].int() as i32, input["y"].int() as i32))
            } else {
                None
            }),
            "clipboard-remote" => {
                if !p.clipboard_enabled {
                    return J::Null;
                }
                let formats = input["formats"].arr();
                let named = |name: &str| {
                    formats
                        .iter()
                        .find(|f| f["name"].str().eq_ignore_ascii_case(name))
                        .map(|f| f["id"].int() as u32)
                };
                let mut f = Vec::new();
                if let Some(id) = named("FileGroupDescriptorW") {
                    f.push((id, 4));
                }
                if let Some(id) = named("PNG").or_else(|| named("image/png")) {
                    f.push((id, 1));
                }
                for (id, kind) in [(8, 2), (17, 3), (13, 0)] {
                    if formats.iter().any(|f| f["id"].int() == id as i64) {
                        f.push((id, kind));
                    }
                }
                p.clipboard.remote(&f, input["files"].bool());
            }
            "clipboard-request" => {
                if !p.clipboard_enabled {
                    return J::Null;
                }
                return match p.clipboard.request() {
                    Some((id, kind)) => J::obj([("id", (id as i64).into()), ("kind", kind.into())]),
                    None => J::obj([("complete", p.clipboard.complete().into())]),
                };
            }
            "clipboard-response" => {
                return p
                    .clipboard
                    .response()
                    .map_or(J::Null, |kind| J::obj([("kind", kind.into())]));
            }
            "clipboard-received" => p
                .clipboard
                .received(input["kind"].int() as i32, input["success"].bool()),
            "clipboard-announce" => {
                if !p.ready {
                    return J::obj([("ready", false.into())]);
                }
                p.clipboard.announce();
                let mut formats = Vec::new();
                if !p.clipboard_enabled {
                    return J::obj([("ready", true.into()), ("formats", J::Array(formats))]);
                }
                if input["image"].bool() {
                    formats.push(J::obj([("id", 0xc000.into()), ("name", "PNG".into())]));
                    formats.push(J::obj([("id", 8.into())]));
                }
                if input["files"].bool() {
                    formats.push(J::obj([
                        ("id", 0xc001.into()),
                        ("name", "FileGroupDescriptorW".into()),
                    ]));
                }
                formats.push(J::obj([("id", 13.into())]));
                return J::obj([("ready", true.into()), ("formats", J::Array(formats))]);
            }
            "clipboard-announce-failed" => p.clipboard.announce_failed(),
            "clipboard-ack" => {
                let ok = input["ok"].bool();
                let failed = p.clipboard_enabled && p.clipboard.current_ack_failed(ok);
                let drop = p.clipboard.acknowledge(ok);
                return if failed {
                    J::obj([("imageFallback", true.into())])
                } else {
                    drop.map_or(J::Null, |(x, y)| J::obj([("x", x.into()), ("y", y.into())]))
                };
            }
            "clipboard-disconnect" => {
                p.ready = false;
                p.clipboard.disconnect();
            }
            "disconnect" => {
                p.ready = false;
                p.clipboard.disconnect();
                p.caps = None;
                p.network = Network::default();
            }
            "display-caps" => {
                p.caps = Some((
                    input["count"].int() as u32,
                    input["a"].int() as u32,
                    input["b"].int() as u32,
                ))
            }
            "display-disconnect" => p.caps = None,
            "display-layout" => p.layout = monitors::layout(&input["screens"]).ok(),
            "display-single" => {
                p.layout = monitors::layout(&J::Array(vec![J::obj([
                    ("width", (input["width"].int().clamp(200, 8192) & !1).into()),
                    ("height", input["height"].int().clamp(200, 8192).into()),
                    ("primary", true.into()),
                ])]))
                .ok()
            }
            "display-take" => {
                if let Some((count, a, b)) = p.caps {
                    if let Some(layout) = p.layout.take() {
                        return if monitors::allowed_by_server(&layout, count, a, b) {
                            layout
                        } else {
                            J::obj([("error","The server cannot accept this monitor arrangement. Using the primary monitor.".into())])
                        };
                    }
                }
            }
            "network-report" => {
                p.network.report = Some((
                    Instant::now(),
                    input["latency"].int().clamp(0, i32::MAX as i64) as i32,
                    input["bandwidth"].int().clamp(-1, i32::MAX as i64) as i32,
                ))
            }
            "network-sample" => return p.network.sample(Instant::now(), &input["tcp"],
                input.has("pingMs").then(|| input["pingMs"].int().clamp(0, i32::MAX as i64) as i32)),
            _ => {}
        }
        J::Null
    }
    pub fn run(&self, owner: *mut c_void, cb: &Callbacks) {
        self.run_with_clock(owner, cb, Instant::now);
    }
    fn run_with_clock(&self, owner: *mut c_void, cb: &Callbacks, mut now: impl FnMut() -> Instant) {
        let status = |state: &str, message: String| {
            self.recovery
                .connected
                .store(state == "connected", Ordering::Release);
            if std::env::var_os("FNRDP_TRACE").is_some() {
                eprintln!("Rust session: {state}; {message}");
            }
            let state = CString::new(state).unwrap();
            let message = CString::new(message.replace('\0', "")).unwrap();
            (cb.status)(owner, state.as_ptr(), message.as_ptr());
        };
        let computer = self.options["computer"].str();
        status("connecting", format!("Resolving {computer}…"));
        let setup = (|| {
            let original = crate::endpoint(computer)?;
            let resolved = if self.options["gateway"].str().is_empty() {
                crate::resolver::resolve_with_cancel(computer, || self.stopped())?
            } else {
                format!("{}\t{}\tRD Gateway", original.host, original.port)
            };
            let parts: Vec<_> = resolved.split('\t').collect();
            status("connecting", format!("Connecting to {computer}…"));
            let mut options = self.options.map();
            options.insert("originalComputer".into(), computer.into());
            options.insert(
                "computer".into(),
                format!(
                    "{}:{}",
                    if parts[0].contains(':') {
                        format!("[{}]", parts[0])
                    } else {
                        parts[0].into()
                    },
                    parts[1]
                )
                .into(),
            );
            let options = J::Object(options);
            Ok::<_, String>((
                crate::arguments(&option_wire(&options))?,
                original.host,
                options,
            ))
        })();
        let (args, host, mut resolved_options) = match setup {
            Ok(v) => v,
            Err(e) => {
                status(
                    if self.stopped() {
                        "disconnected"
                    } else {
                        "error"
                    },
                    e,
                );
                return;
            }
        };
        if self.stopped() {
            status("disconnected", "Connection cancelled.".into());
            return;
        }
        let mut performance = performance_flags(&self.options);
        let mut bitmap_cache = self.options["bitmapCache"].str() == "1";
        let mut args = CString::new(args).unwrap();
        let host = CString::new(host).unwrap();
        let mut secret = self
            .password
            .lock()
            .unwrap()
            .take()
            .unwrap_or(Secret(Vec::new()));
        secret.0.push(0);
        let mut password = Some(secret);
        let mut retries = 0;
        let mut initial_negotiation = true;
        let mut image_retries = 0;
        let mut failure = String::new();
        let mut sleep_inhibitor: Option<std::os::fd::OwnedFd> = None;
        'connection: loop {
            if self.stopped() {
                break;
            }
            self.first_image.store(false, Ordering::Release);
            self.resolution_restart.store(false, Ordering::Release);
            let connected = loop {
                let init = (cb.initialize)(
                    owner,
                    args.as_ptr(),
                    password.as_ref().unwrap().0.as_ptr().cast(),
                    host.as_ptr(),
                    performance,
                    bitmap_cache,
                );
                if init != 0 {
                    failure = format!("FreeRDP rejected a connection setting (code {init}).");
                    break false;
                }
                if self.stopped() {
                    break false;
                }
                if (cb.connect)(owner) {
                    initial_negotiation = false;
                    break true;
                }
                let error = (cb.error)(owner);
                if self.stopped()
                    || !initial_negotiation
                    || retries >= 3
                    || !(error.compatibility_retry || error.transport_retry)
                {
                    break false;
                }
                if error.transport_retry {
                    retries += 1;
                    (cb.cleanup)(owner);
                    eprintln!("FNRDP startup transport recovery: attempt {retries}/3; security settings preserved; error={:#x}", error.code);
                    status("connecting", "Connection interrupted. Reconnecting…".into());
                    if !self.wait_for_reconnect_retry(Duration::from_millis(500)) {
                        break false;
                    }
                    continue;
                }
                let next = crate::rdp::security::compatibility_arguments(
                    args.to_str().unwrap(),
                    error.protocol,
                );
                if next == args.to_str().unwrap() {
                    break false;
                }
                // Keep the secret only until bounded startup recovery ends or an image arrives.
                // Do not report rejection or forget a saved secret between attempts.
                retries += 1;
                (cb.cleanup)(owner);
                args = CString::new(next).unwrap();
                status("connecting", "Negotiating a compatible connection…".into());
            };
            if connected {
                #[cfg(not(test))]
                if sleep_inhibitor.is_none() {
                    sleep_inhibitor = crate::wallet::inhibit_sleep(
                        "com.flufflinux.FNRDP",
                        "Connected to a remote desktop",
                    );
                }
                let started = now();
                let mut image_announced = false;
                status("connecting", "Waiting for the remote desktop…".into());
                while !self.stopped() {
                    let step = (cb.step)(owner);
                    let reconnect_enabled = self.policy.lock().unwrap().reconnect_enabled;
                    if !image_announced && self.first_image.load(Ordering::Acquire) {
                        image_announced = true;
                        // Erase our retry secret as soon as startup succeeds.
                        drop(password.take());
                        status("connected", format!("Connected to {computer}"));
                    }
                    match step {
                        1 => {
                            let manual_recovery =
                                self.recovery.requested.swap(false, Ordering::AcqRel);
                            let resize_recovery =
                                self.resolution_restart.swap(false, Ordering::AcqRel)
                                    && reconnect_enabled;
                            if image_announced
                                && (manual_recovery || resize_recovery)
                                && !self.stopped()
                            {
                                if manual_recovery {
                                    if let Some(next) =
                                        self.recovery.pending_options.lock().unwrap().take()
                                    {
                                        let mut resolved = next.map();
                                        resolved.insert(
                                            "computer".into(),
                                            resolved_options["computer"].clone(),
                                        );
                                        resolved.insert(
                                            "originalComputer".into(),
                                            resolved_options["originalComputer"].clone(),
                                        );
                                        resolved_options = J::Object(resolved);
                                        match restart_arguments(
                                            &resolved_options,
                                            args.to_str().unwrap(),
                                        ) {
                                            Ok(next_args) => {
                                                args = CString::new(next_args).unwrap()
                                            }
                                            Err(error) => {
                                                failure = error;
                                                break;
                                            }
                                        }
                                        performance = performance_flags(&next);
                                        bitmap_cache = next["bitmapCache"].str() == "1";
                                        *self.recovery.options.lock().unwrap() = next;
                                    }
                                }
                                // FreeRDP already retains the active connection's
                                // credentials for transport recovery. Borrow a
                                // temporary copy only for this fresh session.
                                let mut secret = Secret((cb.retry_secret)(owner));
                                secret.0.push(0);
                                password = Some(secret);
                                image_retries = 0;
                                *self.inputs.lock().unwrap() = Inputs::default();
                                status(
                                    "connecting",
                                    if manual_recovery {
                                        "Waiting for the remote desktop…"
                                    } else {
                                        "Remote resolution changed. Restoring input…"
                                    }
                                    .into(),
                                );
                                (cb.cleanup)(owner);
                                // Let the server finish detaching its old
                                // desktop transport before a fresh logon.
                                std::thread::sleep(Duration::from_secs(1));
                                continue 'connection;
                            }
                            // A static desktop is healthy after its first image. Never
                            // interpret an absence of subsequent updates as a failure.
                            if !image_announced
                                // A cold host may still be creating and locking
                                // its desktop. Do not tear down that first logon
                                // before its image and reconnect grant can arrive.
                                // Allow the old transport's bounded handoff
                                // and this desktop's first picture separately.
                                && now().duration_since(started) >= Duration::from_secs(30)
                            {
                                if reconnect_enabled && image_retries < 2 && !self.stopped() {
                                    image_retries += 1;
                                    status(
                                        "connecting",
                                        format!(
                                            "No desktop image yet. Trying again ({image_retries}/2)…"
                                        ),
                                    );
                                    (cb.cleanup)(owner);
                                    continue 'connection;
                                }
                                failure = "The remote computer accepted the connection, but its desktop did not become available. Please try connecting again.".into();
                                break;
                            }
                        }
                        2 if reconnect_enabled
                            && !self.stopped()
                            && (cb.error)(owner).reconnectable() =>
                        {
                            status("connecting", "Connection interrupted. Reconnecting…".into());
                            if !(cb.reconnect)(owner) || self.stopped() {
                                break;
                            }
                            if image_announced {
                                status("connected", format!("Reconnected to {computer}"));
                            }
                        }
                        -1 => {
                            failure = "The remote desktop event loop failed.".into();
                            break;
                        }
                        _ => break,
                    }
                }
            }
            break;
        }
        drop(sleep_inhibitor.take());
        drop(password);
        let error = (cb.error)(owner);
        if !self.stopped() && error.authentication {
            (cb.rejected)(owner);
        }
        if !self.stopped() && error.code != 0 && failure.is_empty() {
            // Adapter supplies borrowed, stable FreeRDP error constants.
            let text = |p: *const c_char| {
                if p.is_null() {
                    String::new()
                } else {
                    unsafe { std::ffi::CStr::from_ptr(p) }
                        .to_string_lossy()
                        .into_owned()
                }
            };
            failure = if error.code == 0x10005 {
                format!("This session was disconnected because another connection was made to the same remote computer using the same user account.\n{}", text(error.name))
            } else if error.code == 0x10007 {
                "The remote computer could not start or resume your desktop. It may still be restarting. Try connecting again.".into()
            } else {
                format!("{}\n{}", text(error.message), text(error.name))
            };
        }
        (cb.cleanup)(owner);
        status(
            if failure.is_empty() || self.stopped() {
                "disconnected"
            } else {
                "error"
            },
            if self.stopped() {
                "Disconnected.".into()
            } else if failure.is_empty() {
                "The remote session ended.".into()
            } else {
                failure
            },
        );
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn deliberate_server_endings_explain_the_cause_without_retrying_or_rejecting_credentials() {
        use super::*;
        #[derive(Default)]
        struct Probe { code: u32, attempts: usize, rejected: bool, cleaned: bool, states: Vec<(String, String)> }
        unsafe fn probe<'a>(p: *mut c_void) -> &'a mut Probe { unsafe { &mut *p.cast() } }
        fn connect(p: *mut c_void) -> bool { unsafe { probe(p).attempts += 1; } false }
        fn error(p: *mut c_void) -> NativeError {
            let code = unsafe { probe(p).code };
            NativeError {
                code, protocol: 1, authentication: false,
                compatibility_retry: crate::rdp::security::Decisions::default().compatibility_retry(1, code),
                transport_retry: false,
                message: c"Library message".as_ptr(),
                name: if code == 0x10005 { c"ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION".as_ptr() }
                    else { c"ERRINFO_SERVER_DENIED_CONNECTION".as_ptr() },
            }
        }
        fn status(p: *mut c_void, state: *const c_char, message: *const c_char) {
            unsafe { probe(p).states.push((
                std::ffi::CStr::from_ptr(state).to_string_lossy().into_owned(),
                std::ffi::CStr::from_ptr(message).to_string_lossy().into_owned(),
            )); }
        }
        let callbacks = Callbacks {
            initialize: |_,_,_,_,_,_| 0, connect,
            step: |_| panic!("Refused desktop must not enter the connected event loop"),
            reconnect: |_| panic!("Server refusal must not reconnect"),
            retry_secret: |_| panic!("Server refusal must not retry credentials"), error,
            cleanup: |p| unsafe { probe(p).cleaned = true; }, status,
            rejected: |p| unsafe { probe(p).rejected = true; },
        };
        for code in [0x10005, 0x10007] {
            let session = Session::new(J::obj([
                ("computer", "192.0.2.1".into()), ("username", "qa".into()), ("reconnect", "1".into()),
            ]), b"test".to_vec());
            let mut result = Probe { code, ..Probe::default() };
            session.run((&mut result as *mut Probe).cast(), &callbacks);
            assert_eq!(result.attempts, 1);
            assert!(result.cleaned);
            assert!(!result.rejected);
            let (state, message) = result.states.last().unwrap();
            assert_eq!(state, "error");
            if code == 0x10005 {
                assert!(message.contains("same remote computer using the same user account"));
                assert!(message.ends_with("ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION"));
            } else {
                assert!(message.contains("could not start or resume your desktop"));
            }
            assert!(!message.contains("password"));
        }
    }
    #[test]
    fn deliberate_server_endings_never_trigger_automatic_reconnect() {
        for (code, authentication, expected) in [
            (0, false, false),
            (0x10001, false, false),
            (0x10005, false, false),
            (0x1000c, false, false),
            (0x2000d, false, true),
            (0x20009, true, false),
        ] {
            let error = super::NativeError {
                code,
                protocol: 2,
                authentication,
                compatibility_retry: false,
                transport_retry: false,
                message: std::ptr::null(),
                name: std::ptr::null(),
            };
            assert_eq!(error.reconnectable(), expected, "error {code:#x}");
        }
    }
    #[test]
    fn disabled_clipboard_cancels_late_replies_and_can_enable_after_login() {
        let s = super::Session::new(super::J::obj([("clipboard", "0".into())]), vec![]);
        let command = |op: &str| super::J::obj([("op", op.into())]);
        let toggle = |enabled| {
            s.call(&super::J::obj([
                ("op", "runtime-option".into()),
                ("key", "clipboard".into()),
                ("enabled", super::J::Bool(enabled)),
            ]))
        };
        let remote = super::J::obj([
            ("op", "clipboard-remote".into()),
            (
                "formats",
                super::J::Array(vec![super::J::obj([("id", 13.into())])]),
            ),
        ]);
        s.call(&command("clipboard-ready"));
        assert!(
            s.call(&command("clipboard-announce"))["formats"]
                .arr()
                .is_empty()
        );
        s.call(&remote);
        assert!(!s.call(&command("clipboard-request")).has("id"));
        toggle(true);
        assert_eq!(
            s.call(&command("clipboard-announce"))["formats"]
                .arr()
                .len(),
            1
        );
        s.call(&remote);
        assert_eq!(s.call(&command("clipboard-request"))["id"].int(), 13);
        toggle(false);
        toggle(true);
        s.call(&remote);
        // The old request must finish before a new one can be sent.
        assert!(!s.call(&command("clipboard-request")).has("id"));
        assert_eq!(s.call(&command("clipboard-response")), super::J::Null);
        assert_eq!(s.call(&command("clipboard-request"))["id"].int(), 13);
        assert_eq!(s.call(&command("clipboard-response"))["kind"].int(), 0);
        s.call(&command("clipboard-local"));
        s.call(&command("clipboard-announce"));
        toggle(false);
        assert_eq!(
            s.call(&super::J::obj([
                ("op", "clipboard-ack".into()),
                ("ok", true.into())
            ])),
            super::J::Null
        );
    }
    use super::*;
    #[test]
    fn appearance_choices_survive_settings_profiles_and_ignored_legacy_presets() {
        use crate::{config, export_profile, import_profile, state::AppState};
        for network in [
            "auto",
            "modem",
            "broadband-low",
            "broadband-high",
            "wan",
            "lan",
        ] {
            for choices in 0..32 {
                let mut state = AppState::new(J::obj([("options/network", network.into())]));
                let mut set = |key: &str, value: &str| {
                    state.call(&J::obj([
                        ("op", "set-option".into()),
                        ("key", key.into()),
                        ("value", value.into()),
                    ]));
                };
                set("computer", "localhost");
                for (key, bit) in [
                    ("disableWallpaper", 1),
                    ("disableDrag", 2),
                    ("disableAnimations", 4),
                    ("disableThemes", 8),
                    ("fontSmoothing", 16),
                ] {
                    set(key, if choices & bit != 0 { "1" } else { "0" });
                }
                let expected = (choices & 15) | if choices & 16 != 0 { 0x80 } else { 0 };
                let saved = state.call(&J::obj([("op", "snapshot".into())]));
                let restarted = AppState::new(saved["settings"].clone());
                let profile = export_profile(&restarted.wire()).unwrap();
                assert!(!profile.contains("fnrdp network"));
                assert!(!saved["settings"].map().contains_key("options/network"));
                let args =
                    crate::arguments(&format!("{}network\t{network}\n", restarted.wire())).unwrap();
                assert!(args.lines().any(|arg| arg == "/network:lan"));
                assert_eq!(
                    args.lines()
                        .filter(|arg| arg.starts_with("/network:"))
                        .count(),
                    1
                );
                let profile = format!("{profile}fnrdp network:s:{network}\r\n");
                let imported = config(&import_profile(&profile).unwrap()).unwrap();
                let options = J::Object(
                    imported
                        .into_iter()
                        .map(|(key, value)| (key, value.into()))
                        .collect(),
                );
                assert_eq!(performance_flags(&options), expected);
                assert!(!options.map().contains_key("network"));
            }
        }
    }
    #[test]
    fn owned_input_snapshots_coalesce_without_native_payloads() {
        let s = super::Session::new(super::J::Null, vec![]);
        for kind in [0, 4, 4, 3, 6] {
            s.push(super::Input {
                kind,
                value: super::J::Null,
                data: vec![kind as u8],
            });
        }
        assert_eq!(s.pop().unwrap().kind, 0);
        assert_eq!(s.pop().unwrap().kind, 4);
        assert_eq!(s.pop().unwrap().kind, 6);
        assert!(s.pop().is_none());
    }
    #[test]
    fn delayed_absolute_motion_keeps_latest_position_and_button_order() {
        for (press, release) in [
            (0x9000, 0x1000),
            (
                crate::input::EXTENDED_MOUSE | 0x8001,
                crate::input::EXTENDED_MOUSE | 1,
            ),
            (
                crate::input::EXTENDED_MOUSE | 0x8002,
                crate::input::EXTENDED_MOUSE | 2,
            ),
        ] {
            let session = super::Session::new(super::J::Null, vec![]);
            let send = |flags: u32, x: i64| {
                session.push(super::Input {
                    kind: 2,
                    value: super::J::obj([("code", (flags as i64).into()), ("x", x.into())]),
                    data: vec![],
                })
            };
            for x in 0..1000 {
                send(0x800, x);
            }
            send(press, 1000);
            for x in 1001..1004 {
                send(0x800, x);
            }
            send(release, 1004);
            send(0x800, 1005);
            send(0x800, 1006);
            let mut positions = vec![];
            while let Some(input) = session.pop() {
                positions.push(input.value["x"].int());
            }
            assert_eq!(positions, [999, 1000, 1003, 1004, 1006]);
        }
    }
    #[test]
    fn captured_camera_counts_survive_backlog_and_button_transitions() {
        let session = super::Session::new(super::J::Null, vec![]);
        let mut expected = Vec::new();
        // A busy decoder must not replace relative reports with a final
        // position or let presses/releases change their signed counts.
        for cycle in 0..100 {
            for (flags, x, y) in [
                (crate::input::RELATIVE_MOUSE | 0x0800, 3, -1),
                (crate::input::RELATIVE_MOUSE | 0x9000, 0, 0),
                (crate::input::RELATIVE_MOUSE | 0x0800, -32767, 32767),
                (crate::input::RELATIVE_MOUSE | 0x1000, 0, 0),
                (crate::input::RELATIVE_MOUSE | 0x0800, 32767, -32767),
            ] {
                session.push(super::Input {
                    kind: 2,
                    value: super::J::obj([
                        ("code", (flags as i64).into()),
                        ("x", x.into()),
                        ("y", y.into()),
                    ]),
                    data: vec![],
                });
                expected.push((flags as i64, x, y));
            }
            // Also interleave a real keyboard transition.
            session.push(super::Input {
                kind: 0,
                value: super::J::obj([("code", 1.into()), ("down", (cycle % 2 == 0).into())]),
                data: vec![],
            });
        }
        let mut actual = Vec::new();
        let mut keys = 0;
        while let Some(input) = session.pop() {
            if input.kind == 2 {
                actual.push((input.value["code"].int(), input.value["x"].int(), input.value["y"].int()));
            } else { keys += 1; }
        }
        assert_eq!(actual, expected);
        assert_eq!(keys, 100);
        assert_eq!(actual.iter().map(|(_, x, _)| x).sum::<i64>(), 300);
        assert_eq!(actual.iter().map(|(_, _, y)| y).sum::<i64>(), -100);
    }
    #[test]
    fn certificate_policies_prompt_reject_or_accept_temporarily_and_honor_cancellation() {
        for (policy, decision) in [
            ("0", Some(2)),
            ("1", Some(0)),
            ("2", None),
            ("3", None),
            ("", None),
        ] {
            let session = Session::new(J::obj([("authentication", policy.into())]), vec![]);
            assert_eq!(session.certificate_automatic_decision(), decision);
            assert_eq!(session.certificate_begin(), decision.is_none());
            session.stop();
            assert_eq!(session.certificate_automatic_decision(), Some(0));
            assert!(!session.certificate_begin());
            assert_eq!(session.certificate_wait(), 0);
        }
    }
    #[test]
    fn cancellation_and_answers_wake_the_session_thread() {
        use std::sync::Arc;
        let s = Arc::new(Session::new(
            J::obj([("authentication", "2".into())]),
            vec![],
        ));
        assert!(s.certificate_begin());
        let worker = s.clone();
        let thread = std::thread::spawn(move || worker.certificate_wait());
        s.answer_certificate(2);
        assert_eq!(thread.join().unwrap(), 2);
        assert!(s.certificate_begin());
        let worker = s.clone();
        let thread = std::thread::spawn(move || worker.certificate_wait());
        s.stop();
        assert_eq!(thread.join().unwrap(), 0);
    }
    #[test]
    fn cancelling_reconnect_wakes_the_retry_delay() {
        let session = std::sync::Arc::new(Session::new(J::obj([]), vec![]));
        let worker = session.clone();
        let started = std::time::Instant::now();
        let thread = std::thread::spawn(move || {
            worker.wait_for_reconnect_retry(Duration::from_secs(30))
        });
        std::thread::sleep(Duration::from_millis(20));
        session.stop();
        assert!(!thread.join().unwrap());
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(!session.wait_for_reconnect_retry(Duration::from_secs(30)));
        let healthy = Session::new(J::obj([]), vec![]);
        assert!(healthy.wait_for_reconnect_retry(Duration::ZERO));
    }
    #[test]
    fn controller_reconnects_and_always_cleans_up() {
        #[derive(Default)]
        struct Native {
            session: *const Session,
            steps: usize,
            code: u32,
            cleaned: bool,
            cancel_on_reconnect: bool,
            rejected: bool,
            states: Vec<String>,
        }
        unsafe fn native<'a>(p: *mut c_void) -> &'a mut Native {
            unsafe { &mut *p.cast() }
        }
        fn initialize(
            _: *mut c_void,
            _: *const c_char,
            password: *const c_char,
            _: *const c_char,
            _: u32,
            _: bool,
        ) -> i32 {
            assert_eq!(
                unsafe { std::ffi::CStr::from_ptr(password) }.to_bytes(),
                b"test"
            );
            0
        }
        fn connect(p: *mut c_void) -> bool {
            unsafe { &*native(p).session }.received_image();
            true
        }
        fn step(p: *mut c_void) -> i32 {
            let n = unsafe { native(p) };
            n.steps += 1;
            if n.steps == 1 {
                n.code = 1;
                2
            } else {
                0
            }
        }
        fn reconnect(p: *mut c_void) -> bool {
            let n = unsafe { native(p) };
            n.code = 0;
            if n.cancel_on_reconnect {
                unsafe { &*n.session }.stop();
            }
            true
        }
        fn error(p: *mut c_void) -> NativeError {
            NativeError {
                protocol: 8,
                code: unsafe { native(p) }.code,
                authentication: false,
                compatibility_retry: false,
                transport_retry: false,
                message: c"failure".as_ptr(),
                name: c"test".as_ptr(),
            }
        }
        fn cleanup(p: *mut c_void) {
            unsafe { native(p) }.cleaned = true;
        }
        fn status(p: *mut c_void, state: *const c_char, _: *const c_char) {
            unsafe { native(p) }.states.push(
                unsafe { std::ffi::CStr::from_ptr(state) }
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        fn rejected(p: *mut c_void) {
            unsafe { native(p) }.rejected = true;
        }
        let cb = Callbacks {
            initialize,
            connect,
            step,
            reconnect,
            retry_secret: |_| panic!("No desktop resize in this test"),
            error,
            cleanup,
            status,
            rejected,
        };
        for cancel_on_reconnect in [false, true] {
            let s = Session::new(
                J::obj([
                    ("computer", "192.0.2.1".into()),
                    ("username", "test".into()),
                    ("reconnect", "1".into()),
                ]),
                b"test".to_vec(),
            );
            let mut n = Native {
                session: &s,
                cancel_on_reconnect,
                ..Native::default()
            };
            s.run((&mut n as *mut Native).cast(), &cb);
            assert!(n.cleaned);
            assert!(!n.rejected);
            assert_eq!(n.states.iter().filter(|s| *s == "connected").count(), if cancel_on_reconnect { 1 } else { 2 });
            assert_eq!(n.states.last().unwrap(), "disconnected");
        }
    }
    #[test]
    fn initial_compatibility_retry_is_bounded_and_reports_only_final_rejection() {
        struct Native {
            session: *const Session,
            eligible: bool,
            succeeds: bool,
            cancel: bool,
            cascade: bool,
            transport: bool,
            initial_args: Option<String>,
            attempts: usize,
            cleanups: usize,
            rejected: usize,
            code: u32,
            states: Vec<String>,
        }
        unsafe fn native<'a>(p: *mut c_void) -> &'a mut Native {
            unsafe { &mut *p.cast() }
        }
        fn initialize(
            p: *mut c_void,
            args: *const c_char,
            password: *const c_char,
            _: *const c_char,
            _: u32,
            _: bool,
        ) -> i32 {
            let n = unsafe { native(p) };
            let args = unsafe { std::ffi::CStr::from_ptr(args) }.to_str().unwrap();
            assert!(args.lines().any(|a| a.starts_with("/sec:")
                && a.contains(if n.attempts == 0 || n.transport { "ext:on" } else { "ext:off" })));
            assert_eq!(
                unsafe { std::ffi::CStr::from_ptr(password) }.to_bytes(),
                b"test"
            );
            assert!(args.contains("tls:on"));
            if n.transport {
                if let Some(initial) = &n.initial_args {
                    assert_eq!(args, initial, "transport retry changed connection/security policy");
                } else {
                    n.initial_args = Some(args.into());
                }
            }
            n.code = 0;
            0
        }
        fn connect(p: *mut c_void) -> bool {
            let n = unsafe { native(p) };
            n.attempts += 1;
            if n.cancel {
                unsafe { &*n.session }.stop();
            }
            n.code = if n.attempts == 2 && n.succeeds { 0 } else if n.transport { 0x0002_000d } else { 1 };
            if n.code == 0 {
                unsafe { &*n.session }.received_image();
            }
            n.code == 0
        }
        fn error(p: *mut c_void) -> NativeError {
            let n = unsafe { native(p) };
            NativeError {
                protocol: if n.cascade {
                    [8, 2, 1, 0][n.attempts.saturating_sub(1).min(3)]
                } else {
                    8
                },
                code: n.code,
                authentication: n.code != 0 && !n.transport,
                compatibility_retry: n.eligible,
                transport_retry: n.transport,
                message: c"failure".as_ptr(),
                name: c"test".as_ptr(),
            }
        }
        fn cleanup(p: *mut c_void) {
            unsafe { native(p) }.cleanups += 1;
        }
        fn status(p: *mut c_void, state: *const c_char, _: *const c_char) {
            unsafe { native(p) }.states.push(
                unsafe { std::ffi::CStr::from_ptr(state) }
                    .to_str()
                    .unwrap()
                    .into(),
            );
        }
        fn rejected(p: *mut c_void) {
            unsafe { native(p) }.rejected += 1;
        }
        let cb = Callbacks {
            initialize,
            connect,
            error,
            cleanup,
            status,
            rejected,
            step: |_| 0,
            reconnect: |_| false,
            retry_secret: |_| panic!("No connected desktop in this test"),
        };
        for (eligible, succeeds, cancel, cascade, transport, attempts, rejected_count, final_state) in [
            (true, true, false, false, false, 2, 0, "disconnected"),
            (true, false, false, false, false, 2, 1, "error"),
            (false, false, false, false, false, 1, 1, "error"),
            (true, false, true, false, false, 1, 0, "disconnected"),
            (true, false, false, true, false, 3, 1, "error"),
            (true, true, false, true, false, 2, 0, "disconnected"),
            (false, true, false, false, true, 2, 0, "disconnected"),
            (false, false, false, false, true, 4, 0, "error"),
            (false, false, true, false, true, 1, 0, "disconnected"),
        ] {
            let session = Session::new(
                J::obj([
                    ("computer", "192.0.2.1".into()),
                    ("username", "test".into()),
                ]),
                b"test".to_vec(),
            );
            let mut n = Native {
                session: &session,
                eligible,
                succeeds,
                cancel,
                cascade,
                transport,
                initial_args: None,
                attempts: 0,
                cleanups: 0,
                rejected: 0,
                code: 0,
                states: vec![],
            };
            session.run((&mut n as *mut Native).cast(), &cb);
            assert_eq!(n.attempts, attempts);
            assert_eq!(n.cleanups, attempts);
            assert_eq!(n.rejected, rejected_count);
            assert_eq!(n.states.last().unwrap(), final_state);
            assert_eq!(
                n.states.iter().filter(|s| *s == "connected").count(),
                usize::from((eligible || transport) && succeeds && !cancel)
            );
        }
    }
    #[test]
    fn recovery_route_rejects_idle_duplicate_and_expired_sessions() {
        let old = Session::new(J::Null, vec![]);
        let old_binding = old.bind_recovery();
        assert!(!request_recovery());
        assert_eq!(selected_security_protocol(), None);
        old.set_selected_security_protocol(8);
        old.recovery.connected.store(true, Ordering::Release);
        assert_eq!(selected_security_protocol(), Some(8));
        assert!(request_recovery());
        assert!(!request_recovery());
        assert!(old.recovery.requested.swap(false, Ordering::AcqRel));
        let current = Session::new(J::Null, vec![]);
        let current_binding = current.bind_recovery();
        assert_eq!(selected_security_protocol(), None);
        current.set_selected_security_protocol(1);
        current.recovery.connected.store(true, Ordering::Release);
        drop(old_binding);
        assert_eq!(selected_security_protocol(), Some(1));
        let mut app = crate::state::AppState::new(J::obj([]));
        app.call(&J::obj([
            ("op", "status".into()),
            ("state", "connected".into()),
        ]));
        assert_eq!(
            app.view()["sessionCapabilities"]["securityProtocol"].int(),
            1
        );
        current.set_selected_security_protocol(0);
        assert_eq!(
            app.view()["sessionCapabilities"]["securityProtocol"].int(),
            0
        );
        app.call(&J::obj([
            ("op", "status".into()),
            ("state", "connecting".into()),
        ]));
        assert_eq!(
            app.view()["sessionCapabilities"]["securityProtocol"],
            J::Null
        );
        assert!(request_recovery());
        current.stop();
        assert!(!request_recovery());
        assert_eq!(selected_security_protocol(), None);
        drop(current_binding);
        assert!(!request_recovery());
        assert_eq!(selected_security_protocol(), None);
        let options = J::obj([
            ("computer", "192.0.2.1".into()),
            ("username", "test".into()),
            ("audio", "0".into()),
            ("printers", "0".into()),
        ]);
        let restart = Session::new(options.clone(), vec![]);
        let binding = restart.bind_recovery();
        assert!(request_restart(&options).is_err());
        restart.recovery.connected.store(true, Ordering::Release);
        let pending = J::obj([
            ("computer", "192.0.2.99".into()),
            ("username", "other".into()),
            ("authentication", "1".into()),
            ("gateway", "192.0.2.99".into()),
            ("audio", "2".into()),
            ("printers", "1".into()),
        ]);
        assert!(request_restart(&pending).is_ok());
        assert!(request_restart(&pending).is_err());
        let next = restart
            .recovery
            .pending_options
            .lock()
            .unwrap()
            .take()
            .unwrap();
        assert_eq!(next["computer"], options["computer"]);
        assert_eq!(next["username"], options["username"]);
        assert!(!next.has("gateway") && !next.has("authentication"));
        assert_eq!(next["audio"].str(), "2");
        assert_eq!(next["printers"].str(), "1");
        let previous = crate::rdp::security::compatibility_arguments(
            &crate::arguments(&option_wire(&options)).unwrap(),
            2,
        );
        let args = restart_arguments(&next, &previous).unwrap();
        assert!(args.lines().any(|arg| arg == "/audio-mode:2"));
        assert_eq!(
            args.lines().find(|arg| arg.starts_with("/sec:")),
            previous.lines().find(|arg| arg.starts_with("/sec:"))
        );
        restart.recovery.requested.store(false, Ordering::Release);
        assert!(request_restart(&J::obj([("audio", "invalid".into())])).is_err());
        assert!(!restart.recovery.requested.load(Ordering::Acquire));
        assert!(
            request_restart(&J::obj([("shareFolder", "\ncomputer\t192.0.2.99".into())])).is_err()
        );
        drop(binding);
    }
    #[test]
    fn first_image_recovery_reuses_credentials_and_security_and_is_bounded() {
        struct Native {
            session: *const Session,
            recover_on: usize,
            first_frame_after: usize,
            cancel: bool,
            reject_retry: bool,
            resize: bool,
            manual: bool,
            connects: usize,
            steps: usize,
            cleanups: usize,
            rejected: usize,
            args: String,
            states: Vec<(String, String)>,
        }
        unsafe fn native<'a>(p: *mut c_void) -> &'a mut Native {
            unsafe { &mut *p.cast() }
        }
        fn initialize(
            p: *mut c_void,
            args: *const c_char,
            password: *const c_char,
            _: *const c_char,
            performance: u32,
            cache: bool,
        ) -> i32 {
            let n = unsafe { native(p) };
            let args = unsafe { std::ffi::CStr::from_ptr(args) }.to_str().unwrap();
            if n.args.is_empty() {
                n.args = args.into();
            }
            if n.manual && n.connects > 0 {
                assert!(args.lines().any(|a| a == "/audio-mode:2"));
                assert!(args.lines().any(|a| a == "/printer"));
                assert_eq!(performance, 1);
                assert!(!cache);
                assert_eq!(
                    args.lines().find(|a| a.starts_with("/sec:")),
                    n.args.lines().find(|a| a.starts_with("/sec:"))
                );
            } else {
                assert_eq!(
                    args, n.args,
                    "Missing images must not lower negotiated security"
                );
            }
            assert_eq!(
                unsafe { std::ffi::CStr::from_ptr(password) }.to_bytes(),
                b"unsaved"
            );
            0
        }
        fn connect(p: *mut c_void) -> bool {
            let n = unsafe { native(p) };
            n.connects += 1;
            !(n.reject_retry && n.connects > 1)
        }
        fn step(p: *mut c_void) -> i32 {
            let n = unsafe { native(p) };
            n.steps += 1;
            let s = unsafe { &*n.session };
            if n.cancel {
                s.stop();
                return 1;
            }
            if n.resize && n.steps == 2 {
                s.resolution_changed_without_display_control();
            }
            if n.manual && n.steps == 2 {
                let mut options = s.options.map();
                for (key, value) in [
                    ("audio", "2"),
                    ("printers", "1"),
                    ("disableWallpaper", "1"),
                    ("bitmapCache", "0"),
                ] {
                    options.insert(key.into(), value.into());
                }
                *s.recovery.pending_options.lock().unwrap() = Some(J::Object(options));
                s.recovery.requested.store(true, Ordering::Release);
            }
            if (n.manual || n.resize || n.connects == n.recover_on)
                && n.steps >= n.first_frame_after
            {
                s.received_image();
            }
            // Keep an established, static desktop running well past the timeout.
            if (n.manual || n.resize || n.connects == n.recover_on) && n.steps > 30 {
                0
            } else {
                1
            }
        }
        fn error(p: *mut c_void) -> NativeError {
            let n = unsafe { native(p) };
            let rejected = n.reject_retry && n.connects > 1;
            NativeError {
                code: u32::from(rejected),
                protocol: 1,
                authentication: rejected,
                compatibility_retry: true,
                transport_retry: false,
                message: c"failure".as_ptr(),
                name: c"test".as_ptr(),
            }
        }
        fn cleanup(p: *mut c_void) {
            unsafe { native(p) }.cleanups += 1;
        }
        fn rejected(p: *mut c_void) {
            unsafe { native(p) }.rejected += 1;
        }
        fn status(p: *mut c_void, state: *const c_char, message: *const c_char) {
            let text = |p| {
                unsafe { std::ffi::CStr::from_ptr(p) }
                    .to_str()
                    .unwrap()
                    .to_owned()
            };
            unsafe { native(p) }
                .states
                .push((text(state), text(message)));
        }
        let cb = Callbacks {
            initialize,
            connect,
            step,
            error,
            cleanup,
            rejected,
            status,
            reconnect: |_| panic!("A missing first image requires a fresh session"),
            retry_secret: |p| {
                assert!(unsafe { native(p) }.resize || unsafe { native(p) }.manual);
                b"unsaved".to_vec()
            },
        };
        for (
            recover_on,
            enabled,
            cancel,
            reject_retry,
            resize,
            manual,
            attempts,
            final_state,
            rejects,
            first_frame_after,
        ) in [
            (1, true, false, false, false, false, 1, "disconnected", 0, 0),
            // The desktop arrives after the old five-second deadline. Keep
            // its first connection alive instead of issuing another login.
            (
                1,
                true,
                false,
                false,
                false,
                false,
                1,
                "disconnected",
                0,
                10,
            ),
            // A slow dual-monitor host can still be preparing its first
            // picture after fifteen seconds. Do not replace that login.
            (1, true, false, false, false, false, 1, "disconnected", 0, 20),
            (2, true, false, false, false, false, 2, "disconnected", 0, 0),
            (3, true, false, false, false, false, 3, "disconnected", 0, 0),
            (0, true, false, false, false, false, 3, "error", 0, 0),
            (0, false, false, false, false, false, 1, "error", 0, 0),
            (0, true, true, false, false, false, 1, "disconnected", 0, 0),
            (0, true, false, true, false, false, 2, "error", 1, 0),
            (1, true, false, false, true, false, 2, "disconnected", 0, 0),
            (1, false, false, false, true, false, 1, "disconnected", 0, 0),
            (1, true, false, false, false, true, 2, "disconnected", 0, 0),
            (1, false, false, false, false, true, 2, "disconnected", 0, 0),
            (1, true, false, true, false, true, 2, "error", 1, 0),
        ] {
            let s = Session::new(
                J::obj([
                    ("computer", "192.0.2.1".into()),
                    ("username", "test".into()),
                    ("reconnect", if enabled { "1" } else { "0" }.into()),
                ]),
                b"unsaved".to_vec(),
            );
            let mut n = Native {
                session: &s,
                recover_on,
                first_frame_after,
                cancel,
                reject_retry,
                resize,
                manual,
                connects: 0,
                steps: 0,
                cleanups: 0,
                rejected: 0,
                args: String::new(),
                states: vec![],
            };
            let start = Instant::now();
            let mut ticks = 0;
            s.run_with_clock((&mut n as *mut Native).cast(), &cb, || {
                ticks += 1;
                start + Duration::from_secs(ticks)
            });
            assert_eq!(n.connects, attempts);
            assert_eq!(n.cleanups, attempts);
            assert_eq!(n.rejected, rejects);
            assert_eq!(n.states.last().unwrap().0, final_state);
            assert_eq!(
                n.states.iter().filter(|(s, _)| s == "connected").count(),
                usize::from(recover_on != 0)
                    + usize::from((manual || resize && enabled) && !reject_retry)
            );
            if final_state == "error" && !reject_retry {
                assert!(
                    n.states
                        .last()
                        .unwrap()
                        .1
                        .contains("desktop did not become available")
                );
            }
            assert!(s.password.lock().unwrap().is_none());
        }
    }
    #[test]
    fn negotiated_clipboard_formats_and_stale_replies_share_one_policy() {
        let s = Session::new(J::Null, vec![]);
        let formats = J::Array(vec![
            J::obj([("id", 13.into())]),
            J::obj([("id", 8.into())]),
            J::obj([("id", 49155.into()), ("name", "pNg".into())]),
        ]);
        s.call(&J::obj([
            ("op", "clipboard-remote".into()),
            ("formats", formats.clone()),
        ]));
        assert_eq!(
            s.call(&J::obj([("op", "clipboard-request".into())]))["kind"].int(),
            1
        );
        s.call(&J::obj([("op", "clipboard-local".into())]));
        assert_eq!(
            s.call(&J::obj([("op", "clipboard-response".into())])),
            J::Null
        );
        s.call(&J::obj([
            ("op", "clipboard-remote".into()),
            ("formats", formats),
        ]));
        s.call(&J::obj([("op", "clipboard-request".into())]));
        s.call(&J::obj([("op", "clipboard-response".into())]));
        s.call(&J::obj([
            ("op", "clipboard-received".into()),
            ("kind", 1.into()),
            ("success", true.into()),
        ]));
        assert_eq!(
            s.call(&J::obj([("op", "clipboard-request".into())]))["kind"].int(),
            0
        );
    }
    #[test]
    fn ping_boundaries_and_freshness() {
        for (ms, l) in [
            (-1, 0),
            (0, 3),
            (10, 3),
            (99, 3),
            (100, 2),
            (299, 2),
            (300, 1),
        ] {
            assert_eq!(quality(ms), l);
        }
        let now = Instant::now();
        let mut n = Network::default();
        assert!(n.due(now));
        assert!(!n.due(now + Duration::from_millis(1999)));
        assert!(n.due(now + Duration::from_secs(2)));
        n.report = Some((now, 10, 100));
        assert_eq!(n.sample(now, &J::Null, None)["level"].int(), 3);
        assert_eq!(
            n.sample(now + Duration::from_secs(31), &J::Null, None)["latencyMs"].int(),
            -1
        );
    }
    #[test]
    fn independent_ping_excludes_graphics_dispatch_with_rdp_and_legacy_fallbacks() {
        let now = Instant::now();
        let tcp = J::Array(vec![J::obj([
            ("established", true.into()),
            ("rttUs", 135494.into()),
            ("ackAgeMs", 117.into()),
        ])]);
        let mut network = Network::default();
        assert_eq!(network.sample(now, &tcp, None)["latencyMs"].int(), 136);
        assert_eq!(network.sample(now, &tcp, Some(1))["latencyMs"].int(), 1);
        network.report = Some((now, 25, 20000));
        let native = network.sample(now, &tcp, None);
        assert_eq!(native["latencyMs"].int(), 25);
        assert_eq!(native["bandwidthKbps"].int(), 20000);
        assert!(native["measuredByRdp"].bool());
        let direct = network.sample(now, &tcp, Some(1));
        assert_eq!(direct["latencyMs"].int(), 1);
        assert_eq!(direct["bandwidthKbps"].int(), 20000);
        assert!(!direct["measuredByRdp"].bool());
        assert_eq!(network.sample(now + Duration::from_secs(31), &tcp, Some(1))["latencyMs"].int(), 1);
        let stale = J::Array(vec![J::obj([
            ("established", true.into()), ("rttUs", 135494.into()), ("ackAgeMs", 30001.into()),
        ])]);
        assert_eq!(Network::default().sample(now, &stale, None)["latencyMs"].int(), -1);
    }
    #[test]
    fn cancellation_wakes_certificate_and_caps_bound_layout() {
        let s = Session::new(J::obj([("authentication", "2".into())]), vec![]);
        assert!(s.certificate_begin());
        s.stop();
        assert_eq!(s.certificate_wait(), 0);
        s.call(&J::obj([
            ("op", "display-single".into()),
            ("width", 1280.into()),
            ("height", 720.into()),
        ]));
        assert_eq!(s.call(&J::obj([("op", "display-take".into())])), J::Null);
        s.call(&J::obj([
            ("op", "display-caps".into()),
            ("count", 1.into()),
            ("a", 8192.into()),
            ("b", 8192.into()),
        ]));
        assert_eq!(
            s.call(&J::obj([("op", "display-take".into())]))["bounds"]["width"].int(),
            1280
        );
    }
}
