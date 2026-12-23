//! FNRDP Host. System FreeRDP handles the protocol; Rust owns all host policy.
#![allow(unsafe_op_in_unsafe_fn)]
mod audio;
mod camera;
mod auth;
mod wallet_login;
mod clipboard;
mod connection;
mod cursor;
pub mod desktop;
mod desktop_environment;
mod devices;
mod display;
mod effects;
mod files;
mod file_progress;
mod file_view;
mod transfer_stage;
pub(crate) mod graphics;
#[cfg(test)]
mod graphics_tests;
mod guard;
mod input;
mod layout;
mod legacy;
mod login;
pub(crate) mod listener_settings;
mod manager;
mod names;
mod native_drop;
mod notifications;
mod output;
mod ownership;
mod panels;
mod plasma;
pub(crate) mod pointer_observer;
mod quality;
mod reconnect;
mod recovery;
mod remote_login;
mod router;
mod seat;
mod session;
mod session_exit;
mod storage;
#[cfg(test)]
mod tests;
mod video;
use crate::json::J;
use crate::rdp::abi::*;
use desktop::{Capture, Desktop};
use std::{
    ffi::{CString, c_char, c_void},
    net::TcpListener,
    os::fd::IntoRawFd,
    process::Command,
    ptr,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
static NEXT_CONNECTION_ID: AtomicU64 = AtomicU64::new(1);
static STOPPING: AtomicBool = AtomicBool::new(false);
static PHYSICAL_TAKEOVER: AtomicU64 = AtomicU64::new(0);
static USER_SWITCH: AtomicU64 = AtomicU64::new(0);
static DESKTOP_OWNER: LazyLock<ownership::Desktop> = LazyLock::new(ownership::Desktop::default);
extern "C" fn takeover_signal(_: i32) {
    PHYSICAL_TAKEOVER.fetch_add(1, Ordering::Relaxed);
}
extern "C" fn switch_user_signal(_: i32) {
    USER_SWITCH.fetch_add(1, Ordering::Relaxed);
}
extern "C" fn stop_signal(_: i32) {
    STOPPING.store(true, Ordering::Relaxed);
}
struct ActiveSession(std::path::PathBuf);
impl ActiveSession {
    fn new() -> Result<Self, String> {
        let path = std::path::PathBuf::from(
            std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing private host runtime")?,
        )
        .join("active");
        std::fs::write(&path, b"active\n").map_err(|e| e.to_string())?;
        let active = Self(path);
        // A native physical desktop can be reused by RDP too. Retain this
        // per-worker-runtime hint after disconnect so its next physical login
        // gets the same bounded audio check as an FNRDP-created desktop.
        std::fs::write(active.0.with_file_name("was-remote"), b"1\n")
            .map_err(|e| e.to_string())?;
        Ok(active)
    }
}
impl Drop for ActiveSession {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
unsafe extern "C" {
    fn shutdown(fd: i32, how: i32) -> i32;
    fn freerdp_peer_new(fd: i32) -> *mut HostPeer;
    fn freerdp_peer_context_new(peer: *mut HostPeer) -> i32;
    fn freerdp_peer_context_free(peer: *mut HostPeer);
    fn freerdp_peer_free(peer: *mut HostPeer);
    fn freerdp_key_new_from_file_enc(file: *const c_char, password: *const c_char) -> *mut c_void;
    fn freerdp_certificate_new_from_file(file: *const c_char) -> *mut c_void;
    fn freerdp_settings_set_pointer_len(
        settings: *mut c_void,
        key: u32,
        value: *const c_void,
        len: usize,
    ) -> i32;
    fn freerdp_settings_get_pointer_array(
        settings: *const c_void,
        key: u32,
        offset: usize,
    ) -> *const c_void;
    fn WTSOpenServerA(context: *mut c_char) -> *mut c_void;
    fn WTSCloseServer(handle: *mut c_void);
    fn WTSVirtualChannelManagerGetEventHandle(handle: *mut c_void) -> *mut c_void;
    fn WTSVirtualChannelManagerCheckFileDescriptorEx(handle: *mut c_void, auto_open: i32) -> i32;
    fn WTSVirtualChannelManagerGetDrdynvcState(handle: *mut c_void) -> u8;
    fn winpr_InitializeSSL(flags: u32) -> i32;
    fn FreeRDP_InitWtsApi() -> *const c_void;
    fn WTSRegisterWtsApiFunctionTable(table: *const c_void) -> i32;
    fn signal(number: i32, handler: extern "C" fn(i32)) -> usize;
    fn freerdp_set_error_info(rdp: *mut c_void, code: u32);
    fn freerdp_send_error_info(rdp: *mut c_void) -> i32;
}
#[derive(Clone)]
struct Config {
    user: String,
    credentials: String,
    authentication: manager::Mode,
    port: u16,
    virtual_outputs: bool,
    udp_runtime: Option<std::path::PathBuf>,
}
struct PeerState {
    connection_id: u64,
    connected_at: Instant,
    desktop_announced: bool,
    quality: Box<quality::Quality>,
    graphics_stages: GraphicsStages,
    ownership: Option<ownership::Lease<'static>>,
    replaced: Arc<AtomicBool>,
    physical_generation: u64,
    config: Config,
    desktop: Option<Desktop>,
    initial_lock_keys: Option<u32>,
    captures: Vec<(Capture, i32, i32)>,
    cursor: cursor::Sender,
    layout: Option<layout::Layout>,
    clipboard: Option<clipboard::Channel>,
    native_drop: Option<native_drop::Relay>,
    display: Option<display::Channel>,
    audio: Option<audio::Channel>,
    camera: Option<camera::Channel>,
    physical_audio: Option<audio::physical::Outputs>,
    interaction: Option<crate::interaction::Host>,
    refresh_preferences: Option<J>,
    refresh_applied: bool,
    refresh_attempts: u8,
    refresh_rate: f64,
    refresh_monitors: Vec<(String, f64)>,
    last_status: Instant,
    devices: Option<devices::Channel>,
    topology: Vec<(i32, i32, u32, u32)>,
    encoder: Option<video::Encoder>,
    graphics: Option<graphics::Channel>,
    active: Option<ActiveSession>,
    vcm: *mut c_void,
    frame: Vec<u8>,
    native_capture: bool,
    output: output::Output,
    width: u32,
    height: u32,
    last_frame: Instant,
    last_image: Instant,
    activation_started: Instant,
    authenticated: bool,
    logon_announced: bool,
    cookie_refreshed: Instant,
    login: Option<guard::Login>,
    signin: Option<login::Screen>,
    close_sent: bool,
    connection_refused: bool,
    redirect_target: Option<String>,
    redirected: Option<Instant>,
    pending_motion: Option<(u16, u16, u16)>,
    switch_generation: u64,
    desktop_watch: Option<session_exit::DesktopWatch>,
    session_end_reason: Option<&'static str>,
}
struct GraphicsStages {
    since: Instant,
    frames: u32,
    times: [Duration; 3],
}
impl Default for GraphicsStages {
    fn default() -> Self {
        Self {
            since: Instant::now(),
            frames: 0,
            times: [Duration::ZERO; 3],
        }
    }
}
impl GraphicsStages {
    fn record(&mut self, times: [Duration; 3]) {
        for (total, time) in self.times.iter_mut().zip(times) {
            *total += time;
        }
        self.frames += 1;
        if self.since.elapsed() >= Duration::from_secs(5) {
            let ms = self
                .times
                .map(|t| t.as_secs_f64() * 1000.0 / f64::from(self.frames));
            eprintln!(
                "Graphics host stages/frame: capture {:.2} ms, composition {:.2} ms, encode/delivery {:.2} ms",
                ms[0], ms[1], ms[2]
            );
            *self = Self::default();
        }
    }
}
fn flush_motion(state: &mut PeerState) {
    if let Some((flags, x, y)) = state.pending_motion.take()
        && let Some(desktop) = &state.desktop
    {
        desktop.mouse(flags, x, y);
    }
}
unsafe fn receive_pending(peer: *mut HostPeer) -> bool {
    unsafe {
        // Expensive software encoding must not limit input processing to one
        // network PDU per video frame. Drain ready input in a bounded batch.
        let started = Instant::now();
        for _ in 0..256 {
            if (*peer).CheckFileDescriptor.unwrap()(peer) == 0 {
                return false;
            }
            if started.elapsed() >= Duration::from_millis(4) {
                break;
            }
            let mut handles = [ptr::null_mut(); 32];
            let count = (*peer).GetEventHandles.unwrap()(peer, handles.as_mut_ptr(), 32);
            if count == 0 || count > 32 {
                return false;
            }
            let ready = WaitForMultipleObjects(count, handles.as_ptr(), 0, 0);
            if ready == 0x102 {
                break;
            } // WAIT_TIMEOUT: no buffered input ready.
            if ready == u32::MAX {
                return false;
            }
        }
        flush_motion(state(peer));
        true
    }
}
unsafe fn state(peer: *mut HostPeer) -> &'static mut PeerState {
    unsafe { &mut *(*peer).ContextExtra.cast::<PeerState>() }
}
unsafe fn peer(input: *mut HostInput) -> *mut HostPeer {
    unsafe { (*((*input).context.cast::<HostContext>())).peer }
}
unsafe extern "C" fn logon(
    peer: *mut HostPeer,
    _identity: *const HostIdentity,
    automatic: i32,
) -> i32 {
    // FreeRDP invokes Logon for TLS before the encrypted Client Info PDU.
    // Permit only bounded protocol setup here; application authentication,
    // desktop startup and all device access remain gated separately below.
    if automatic == 0 {
        let s = state(peer);
        let protocol =
            freerdp_settings_get_uint32((*(*peer).context).settings, FreeRDP_SelectedProtocol);
        return i32::from(s.config.authentication.password_signin() && s.config.authentication.accepts(protocol));
    }
    authenticate_account(peer)
}
unsafe fn authenticate_account(peer: *mut HostPeer) -> i32 {
    unsafe {
        let state = state(peer);
        // NLA delegated credentials and TLS Client Info both populate settings.
        let settings = (*(*peer).context).settings;
        let user = freerdp_settings_get_string(settings, FreeRDP_Username);
        let password = freerdp_settings_get_string(settings, FreeRDP_Password);
        let protocol = freerdp_settings_get_uint32(settings, FreeRDP_SelectedProtocol);
        if protocol == 1
            && state.config.authentication.password_signin()
            && state.signin.is_none()
            && manager::mode(&state.config.user) == state.config.authentication
            && manager::eligible(&state.config.user)
            && (user.is_null()
                || std::ffi::CStr::from_ptr(user).to_bytes().is_empty()
                || std::ffi::CStr::from_ptr(user).to_bytes() == state.config.user.as_bytes())
        {
            let request = freerdp_settings_get_pointer(settings, FreeRDP_ClientAutoReconnectCookie)
                .cast::<HostReconnectRequest>();
            if !request.is_null() && (*request).cbLen != 0 {
                if (*request).cbLen == 28 && (*request).version == 1 {
                    let request = reconnect::Request {
                        id: (*request).logonId,
                        proof: (*request).securityVerifier,
                    };
                    state.login = guard::resume(&state.config.user, &request);
                    if state.login.is_some() {
                        state.authenticated = true;
                        state.activation_started = Instant::now();
                        eprintln!("Connection event=authenticated connection={}-{} account={} method=reconnect", std::process::id(), state.connection_id, state.config.user);
                        eprintln!("TLS session resumed with standard RDP reconnect proof");
                        return 1;
                    }
                }
                // A revoked reconnect must not silently become a fresh logon
                // with the client's cached password after physical takeover.
                // Explicit input in the isolated sign-in screen can use PAM.
                eprintln!("TLS reconnect denied; fresh interactive sign-in required");
                return 0;
            }
        }
        if user.is_null() || password.is_null() {
            eprintln!("Authentication rejected: missing account credentials");
            return 0;
        }
        let user = std::ffi::CStr::from_ptr(user).to_string_lossy();
        let mut password = std::ffi::CStr::from_ptr(password)
            .to_string_lossy()
            .into_owned();
        let broker = std::env::var("FNRDP_HOST_ACCOUNT_BROKER").is_ok_and(|value| value == "1");
        let protocol = freerdp_settings_get_uint32(settings, FreeRDP_SelectedProtocol);
        let accepted = state.config.authentication.accepts(protocol)
            && manager::mode(&state.config.user) == state.config.authentication
            && manager::eligible(&state.config.user)
            && user == state.config.user
            && if broker {
                state.login = guard::verify(&user, &password);
                state.login.is_some()
            } else {
                auth::check(&user, &password)
            };
        for b in password.as_bytes_mut() {
            std::ptr::write_volatile(b, 0);
        }
        state.authenticated = accepted;
        eprintln!("Connection event=authentication connection={}-{} account={} result={}", std::process::id(), state.connection_id, state.config.user, if accepted { "accepted" } else { "rejected" });
        if accepted {
            state.activation_started = Instant::now();
        }
        eprintln!(
            "{} + PAM account authentication {}",
            state.config.authentication.name().to_uppercase(),
            if accepted { "accepted" } else { "rejected" }
        );
        i32::from(accepted)
    }
}
unsafe extern "C" fn capabilities(peer: *mut HostPeer) -> i32 {
    i32::from(state(peer).authenticated || state(peer).config.authentication.password_signin())
}
unsafe extern "C" fn reached_state(peer: *mut HostPeer, stage: i32) -> i32 {
    // The host does not implement a persistent bitmap cache. A client's
    // Confirm Active can otherwise enable it in the negotiated settings and
    // make FreeRDP wait for a persistent-key list during finalization.
    if stage == CONNECTION_STATE_FINALIZATION_PERSISTENT_KEY_LIST as i32 {
        freerdp_settings_set_bool((*(*peer).context).settings, FreeRDP_BitmapCachePersistEnabled, 0);
    }
    // Client Info has been parsed now. Authenticate before licensing and UDP
    // bootstrapping, rather than waiting until the later capabilities callback.
    if stage == CONNECTION_STATE_CONNECT_TIME_AUTO_DETECT_REQUEST as i32
        && !state(peer).authenticated
    {
        let authenticated = authenticate_account(peer);
        // mstsc may omit credentials for TLS and expect a server sign-in UI.
        // Only the isolated sign-in surface is authorized until PAM succeeds.
        return if state(peer).config.authentication.password_signin() {
            1
        } else {
            authenticated
        };
    }
    1
}
unsafe extern "C" fn synchronize(input: *mut HostInput, flags: u32) -> i32 {
    unsafe {
        let s = state(peer(input));
        if let Some(signin) = &mut s.signin {
            signin.synchronize(flags);
        }
        if let Some(desktop) = &mut s.desktop {
            desktop.synchronize_lock_keys(flags);
        } else {
            s.initial_lock_keys = Some(flags);
        }
    }
    1
}
unsafe extern "C" fn key(input: *mut HostInput, flags: u16, scan: u8) -> i32 {
    unsafe {
        let s = state(peer(input));
        flush_motion(s);
        if !s.authenticated {
            if let Some(signin) = &mut s.signin {
                signin.key(flags, scan);
            }
            return 1;
        }
        if let Some(d) = &mut s.desktop {
            if let Some(code) = input::scan_code(scan, flags) {
                d.key(code, flags & 0x8000 == 0);
            }
        }
        1
    }
}
unsafe extern "C" fn unicode(input: *mut HostInput, flags: u16, code: u16) -> i32 {
    unsafe {
        flush_motion(state(peer(input)));
        if !state(peer(input)).authenticated {
            if let Some(signin) = &mut state(peer(input)).signin {
                signin.unicode(flags, code);
            }
            return 1;
        }
        if let Some(d) = &mut state(peer(input)).desktop {
            d.unicode(code, flags & 0x8000 == 0);
        }
        1
    }
}
unsafe extern "C" fn mouse(input: *mut HostInput, flags: u16, x: u16, y: u16) -> i32 {
    unsafe {
        let s = state(peer(input));
        if !s.authenticated {
            if let Some(signin) = &mut s.signin {
                signin.click(flags, x, y);
            }
            return 1;
        }
        if s.native_drop.is_some() {
            return 1;
        }
        if flags == 0x800 {
            s.pending_motion = Some((flags, x, y));
            return 1;
        }
        // Apply the latest position before an ordered button or wheel event.
        flush_motion(s);
        if let Some(d) = &s.desktop {
            d.mouse(flags, x, y);
        }
        1
    }
}
unsafe extern "C" fn relative_mouse(input: *mut HostInput, flags: u16, x: i16, y: i16) -> i32 {
    let s = state(peer(input));
    if s.authenticated && s.native_drop.is_none() {
        flush_motion(s);
        if let Some(desktop) = &s.desktop {
            desktop.relative_mouse(flags, x, y);
        }
    }
    1
}
unsafe extern "C" fn refresh_rect(context: *mut Context, _: u8, _: *const HostRectangle) -> i32 {
    unsafe {
        let s = state((*context.cast::<HostContext>()).peer);
        s.output.refresh();
        if let Some(graphics) = &mut s.graphics {
            graphics.refresh();
        }
    }
    1
}
unsafe extern "C" fn extended_mouse(input: *mut HostInput, flags: u16, x: u16, y: u16) -> i32 {
    let s = state(peer(input));
    flush_motion(s);
    if s.authenticated {
        if let Some(desktop) = &s.desktop {
            desktop.extended_mouse(flags, x, y);
        }
    }
    1
}
unsafe extern "C" fn suppress_output(
    context: *mut Context,
    allow: u8,
    _: *const HostRectangle,
) -> i32 {
    unsafe {
        let s = state((*context.cast::<HostContext>()).peer);
        if s.output.allow(allow != 0) {
            eprintln!(
                "Desktop updates {} by client",
                if allow == 0 { "paused" } else { "resumed" }
            );
        }
        if allow != 0 {
            s.last_image = Instant::now();
            if let Some(graphics) = &mut s.graphics {
                graphics.refresh();
            }
        }
    }
    1
}
unsafe extern "C" fn post_connect(peer: *mut HostPeer) -> i32 {
    unsafe {
        let settings = (*(*peer).context).settings;
        if clipboard::legacy_client((*peer).context) {
            (*peer).SendChannelData = Some(legacy::send_channel);
        }
        // The context initially installs client send callbacks here. A host
        // must consume these client requests, never reflect them to mstsc.
        let update = (*(*peer).context.cast::<HostContext>()).update;
        (*update).RefreshRect = Some(refresh_rect);
        (*update).SuppressOutput = Some(suppress_output);
        let s = state(peer);
        if !s.authenticated {
            if !s.config.authentication.password_signin() {
                return reject_connection(s, "Password sign-in is unavailable for this account");
            }
            let requested = freerdp_settings_get_string(settings, FreeRDP_Username);
            if !requested.is_null() {
                let requested = std::ffi::CStr::from_ptr(requested).to_string_lossy();
                if !requested.is_empty() && requested != s.config.user {
                    if !auth::valid_user(&requested)
                        || !manager::eligible(&requested)
                        || manager::mode(&requested) == manager::Mode::Off
                    {
                        return reject_connection(s, "The requested account is unavailable for Remote Desktop");
                    }
                    s.redirect_target = Some(requested.into_owned());
                    return 1;
                }
            }
            let w = freerdp_settings_get_uint32(settings, FreeRDP_DesktopWidth);
            let h = freerdp_settings_get_uint32(settings, FreeRDP_DesktopHeight);
            if !valid_size(w, h) || u64::from(w) * u64::from(h) > 8_388_608 {
                return 0;
            }
            let layout = freerdp_settings_get_uint32(settings, FreeRDP_KeyboardLayout);
            let monitors = (0..freerdp_settings_get_uint32(settings, FreeRDP_MonitorCount).min(8))
                .filter_map(|i| {
                    let m = freerdp_settings_get_pointer_array(
                        settings,
                        FreeRDP_MonitorDefArray,
                        i as usize,
                    )
                    .cast::<Monitor>();
                    m.as_ref().copied()
                })
                .collect::<Vec<_>>();
            let region = login::primary_region(&monitors, w, h);
            match login::Screen::new(&s.config.user, w, h, layout, region) {
                Ok(screen) => s.signin = Some(screen),
                Err(error) => {
                    eprintln!("Sign-in screen: {error}");
                    return 0;
                }
            }
            s.width = w;
            s.height = h;
            s.encoder = video::Encoder::new(settings).ok();
            s.graphics = graphics::Channel::new(s.vcm, (*peer).context)
                .ok()
                .flatten();
            eprintln!("TLS sign-in screen ready; desktop and resource channels remain closed");
            return 1;
        }
        if s.ownership.is_none() {
            let generation = s.physical_generation;
            match DESKTOP_OWNER.claim(
                s.replaced.clone(),
                || !STOPPING.load(Ordering::Acquire)
                    && PHYSICAL_TAKEOVER.load(Ordering::Acquire) == generation,
                Duration::from_secs(15),
            ) {
                Ok(lease) => s.ownership = Some(lease),
                Err(error) => {
                    eprintln!("Authenticated desktop handover: {error}");
                    // A busy or cancelled handover is a server refusal, not
                    // a user logging off. Send the precise terminal reason.
                    return reject_connection(s, &error);
                }
            }
        }
        if let Err(error) = audio::routes::remember(
            freerdp_settings_get_bool(settings, FreeRDP_RemoteConsoleAudio) != 0,
        ) {
            eprintln!("Native audio selection could not be saved: {error}");
        }
        if let Some(login) = &mut s.login {
            if let Err(e) = login.prepare() {
                eprintln!("Desktop login: {e}");
                return reject_connection(s, &e);
            }
        }
        let w = freerdp_settings_get_uint32(settings, FreeRDP_DesktopWidth);
        let h = freerdp_settings_get_uint32(settings, FreeRDP_DesktopHeight);
        if !valid_size(w, h) {
            eprintln!("Rejected oversized desktop {w}x{h}");
            return reject_connection(s, "Invalid desktop dimensions");
        }
        s.width = w;
        s.height = h;
        s.encoder = match video::Encoder::new(settings) {
            Ok(e) => Some(e),
            Err(e) => {
                eprintln!("{e}");
                return reject_connection(s, &e);
            }
        };
        let mut desktop = match Desktop::connect() {
            Ok(d) => d,
            Err(e) => {
                eprintln!("{e}");
                return reject_connection(s, &e);
            }
        };
        let setup = (|| -> Result<(), String> {
            if s.config.virtual_outputs {
                s.layout = Some(layout::Layout::save()?);
                let count = freerdp_settings_get_uint32(settings, FreeRDP_MonitorCount);
                if count > 8 {
                    return Err("A maximum of eight monitors is supported".into());
                }
                let mut monitors = Vec::new();
                for i in 0..count.max(1) {
                    let p = if count > 0 {
                        freerdp_settings_get_pointer_array(
                            settings,
                            FreeRDP_MonitorDefArray,
                            i as usize,
                        )
                        .cast::<Monitor>()
                    } else {
                        ptr::null()
                    };
                    let (x, y, mw, mh) = if p.is_null() {
                        (0, 0, w, h)
                    } else {
                        ((*p).x, (*p).y, (*p).width as u32, (*p).height as u32)
                    };
                    if !valid_size(mw, mh) {
                        return Err("Invalid client monitor dimensions".into());
                    }
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|e| e.to_string())?
                        .as_millis();
                    monitors.push((format!("FNRDP-{stamp}-{}", i + 1), x, y, mw, mh));
                }
                let left = monitors.iter().map(|m| m.1).min().unwrap_or(0);
                s.topology = monitors
                    .iter()
                    .map(|(_, x, y, w, h)| (*x, *y, *w, *h))
                    .collect();
                let top = monitors.iter().map(|m| m.2).min().unwrap_or(0);
                for (_, x, y, mw, mh) in &monitors {
                    if i64::from(*x) - i64::from(left) + i64::from(*mw) > i64::from(w)
                        || i64::from(*y) - i64::from(top) + i64::from(*mh) > i64::from(h)
                    {
                        return Err("Client monitor layout exceeds the negotiated desktop".into());
                    }
                }
                let mut nodes = Vec::new();
                for (name, x, y, mw, mh) in &monitors {
                    eprintln!(
                        "Request virtual monitor {name}: {mw}x{mh} at {x},{y}; desktop {w}x{h}"
                    );
                    let node = desktop.stream(0, 0, *mw, *mh, Some(name))?;
                    nodes.push(node);
                }
                s.layout.as_ref().unwrap().activate(
                    &monitors
                        .iter()
                        .map(|(n, x, y, _, _)| (n.clone(), *x, *y))
                        .collect::<Vec<_>>(),
                )?;
                for ((_, x, y, mw, mh), node) in monitors.iter().zip(nodes) {
                    let node = if node == 0 {
                        desktop.stream(*x, *y, *mw, *mh, None)?
                    } else {
                        node
                    };
                    s.captures.push((Capture::new(node,*mw,*mh)?, *x - left, *y - top));
                }
                desktop.origin = (0, 0);
            } else {
                let node = desktop.stream(0, 0, w, h, None)?;
                s.captures.push((Capture::new(node,w,h)?, 0, 0));
            }
            Ok(())
        })();
        if let Err(e) = setup {
            eprintln!("{e}");
            return reject_connection(s, &e);
        }
        s.active = match ActiveSession::new() {
            Ok(active) => Some(active),
            Err(e) => {
                eprintln!("{e}");
                return reject_connection(s, &e);
            }
        };
        // Publish ownership before ready() releases the physical-input lease.
        // Otherwise the seat broker could briefly see neither protection source.
        if let Some(login) = &mut s.login {
            if let Err(e) = login.ready() {
                s.active.take();
                eprintln!("Console protection: {e}");
                return reject_connection(s, &e);
            }
            if let Err(error) = login.physical_cameras() { eprintln!("Native cameras unavailable: {error}"); }
            if freerdp_settings_get_bool(settings, FreeRDP_RemoteConsoleAudio) != 0 {
                match login.physical_playback().and_then(|()| audio::physical::Outputs::new()) {
                    Ok(outputs) => s.physical_audio = Some(outputs),
                    Err(error) => eprintln!("Host playback unavailable: {error}"),
                }
            }
        }
        s.last_image = Instant::now();
        if let Some(layout) = &s.layout {
            desktop.pointer_regions = layout.pointer_regions(&s.topology);
        }
        if let Some(flags) = s.initial_lock_keys.take() {
            desktop.synchronize_lock_keys(flags);
        }
        s.desktop_watch = match session_exit::DesktopWatch::new() {
            Ok(watch) => Some(watch),
            Err(error) => { eprintln!("Desktop lifecycle observer: {error}"); None }
        };
        s.desktop = Some(desktop);
        s.interaction = crate::interaction::Host::new(s.vcm);
        if !clipboard::legacy_client((*peer).context) {
            match clipboard::Channel::new(s.vcm, (*peer).context) {
                Ok(c) => s.clipboard = Some(c),
                Err(e) => eprintln!("Clipboard: {e}"),
            };
        }
        match display::Channel::new(s.vcm, (*peer).context) {
            Ok(channel) => s.display = Some(channel),
            Err(e) => eprintln!("Display control: {e}"),
        }
        if s.graphics.is_none() {
            match graphics::Channel::new(s.vcm, (*peer).context) {
                Ok(channel) => s.graphics = channel,
                Err(error) => eprintln!("Graphics pipeline: {error}; using the surface codec"),
            }
        }
        if !clipboard::legacy_client((*peer).context) {
            match audio::Channel::new(s.vcm, (*peer).context) {
                Ok(channel) => s.audio = Some(channel),
                Err(e) => eprintln!("Audio: {e}"),
            }
        }
        match camera::Channel::new(s.vcm, (*peer).context) {
            Ok(channel) => s.camera = Some(channel),
            Err(error) => eprintln!("Camera redirection: {error}"),
        }
        match devices::Channel::new(s.vcm, (*peer).context) {
            Ok(channel) => s.devices = Some(channel),
            Err(e) => eprintln!("Client devices: {e}"),
        }
        eprintln!("Desktop capture started: {w}x{h}");
        1
    }
}
fn reject_connection(state: &mut PeerState, reason: &str) -> i32 {
    eprintln!("Connection refused: {reason}");
    eprintln!("Connection event=refused connection={}-{} account={} reason={reason:?}", std::process::id(), state.connection_id, state.config.user);
    state.connection_refused = true;
    // The owner loop closes and drains after this callback unwinds. Never
    // recursively process peer events inside PostConnect.
    0
}
unsafe extern "C" fn activate(peer: *mut HostPeer) -> i32 {
    unsafe {
        let settings = (*(*peer).context).settings;
        let s = state(peer);
        if let Some(user) = s.redirect_target.take() {
            if !router::redirect(peer, &user) {
                return 0;
            }
            eprintln!("Redirecting hintless TLS connection to account {user}");
            s.redirected = Some(Instant::now());
            // The redirection is the final PDU. Do not append DeactivateAll or
            // start a sign-in graphics pipeline for this unrelated account.
            s.close_sent = true;
            return 1;
        }
        match video::Encoder::new(settings) {
            Ok(encoder) => {
                s.encoder = Some(encoder);
                s.frame.clear();
                s.output.refresh();
                if s.authenticated && !s.logon_announced {
                    if let Err(error) =
                        recovery::announce((*peer).context, &s.config.user, s.login.as_mut())
                    {
                        eprintln!("Session recovery: {error}");
                        return 0;
                    }
                    s.logon_announced = true;
                    s.cookie_refreshed = Instant::now();
                }
                if s.authenticated && !s.desktop_announced {
                    s.desktop_announced = true;
                    eprintln!("Connection event=desktop-ready connection={}-{} account={}", std::process::id(), s.connection_id, s.config.user);
                }
                if s.authenticated && clipboard::legacy_client((*peer).context) {
                    // Old mstsc starts resource redirection only after the
                    // logon notification, rather than during PostConnect.
                    if s.clipboard.is_none() {
                        match clipboard::Channel::new(s.vcm, (*peer).context) {
                            Ok(channel) => s.clipboard = Some(channel),
                            Err(e) => eprintln!("Clipboard: {e}"),
                        }
                    }
                    if s.audio.is_none() {
                        match audio::Channel::new(s.vcm, (*peer).context) {
                            Ok(channel) => s.audio = Some(channel),
                            Err(e) => eprintln!("Audio: {e}"),
                        }
                    }
                }
                1
            }
            Err(e) => {
                eprintln!("Surface activation: {e}");
                0
            }
        }
    }
}
unsafe fn resize(peer: *mut HostPeer, monitors: &[DisplayMonitor]) -> Result<(), String> {
    unsafe {
        let (width, height) = display::bounds(monitors).ok_or("Invalid live monitor layout")?;
        let topology = monitors
            .iter()
            .map(|m| (m.Left, m.Top, m.Width, m.Height))
            .collect::<Vec<_>>();
        let s = state(peer);
        if s.topology == topology && (s.width, s.height) == (width, height) {
            return Ok(());
        }
        if !s.config.virtual_outputs {
            return Err("Live resizing requires owned virtual outputs".into());
        }
        if let (Some(mut relay), Some(desktop)) = (s.native_drop.take(), &s.desktop) {
            relay.cancel(desktop);
        }
        let layout = s
            .layout
            .as_ref()
            .ok_or("The original output layout is unavailable")?;
        layout.prepare_transition();
        let mut desktop = Desktop::connect()?;
        let left = monitors.iter().map(|m| m.Left).min().unwrap();
        let top = monitors.iter().map(|m| m.Top).min().unwrap();
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| e.to_string())?
            .as_nanos();
        let mut outputs = Vec::new();
        let mut nodes = Vec::new();
        for (i, m) in monitors.iter().enumerate() {
            let name = format!("FNRDP-{stamp}-{}", i + 1);
            nodes.push(desktop.stream(0, 0, m.Width, m.Height, Some(&name))?);
            outputs.push((name, m.Left, m.Top));
        }
        if let Err(error) = layout.activate(&outputs) {
            // Nothing has been committed to RDP yet. Dropping the candidate
            // removes its virtual outputs while keeping the existing desktop,
            // capture, input and graphics surface alive. A later resize can
            // try again; a compositor rejection must not become a link loss.
            eprintln!("Live resize deferred; keeping the current desktop: {error}");
            layout.refresh_panels();
            return Ok(());
        }
        let mut captures = Vec::new();
        for (m, node) in monitors.iter().zip(nodes) {
            let node = if node == 0 {
                desktop.stream(m.Left, m.Top, m.Width, m.Height, None)?
            } else {
                node
            };
            captures.push((Capture::new(node,m.Width,m.Height)?, m.Left - left, m.Top - top));
        }
        desktop.origin = (0, 0);
        desktop.pointer_regions = layout.pointer_regions(&topology);
        let settings = (*(*peer).context).settings;
        freerdp_settings_set_uint32(settings, FreeRDP_DesktopWidth, width);
        freerdp_settings_set_uint32(settings, FreeRDP_DesktopHeight, height);
        let definitions = monitors
            .iter()
            .map(|m| {
                let mut d: Monitor = zero();
                d.x = m.Left;
                d.y = m.Top;
                d.width = m.Width as i32;
                d.height = m.Height as i32;
                d.is_primary = u32::from(m.Flags & 1 != 0);
                d.attributes.desktopScaleFactor = m.DesktopScaleFactor;
                d.attributes.deviceScaleFactor = m.DeviceScaleFactor;
                d.attributes.physicalWidth = m.PhysicalWidth;
                d.attributes.physicalHeight = m.PhysicalHeight;
                d
            })
            .collect::<Vec<_>>();
        freerdp_settings_set_monitor_def_array_sorted(
            settings,
            definitions.as_ptr(),
            definitions.len(),
        );
        freerdp_settings_set_bool(
            settings,
            FreeRDP_UseMultimon,
            i32::from(definitions.len() > 1),
        );
        s.captures = captures;
        s.refresh_applied = false;
        s.refresh_attempts = 0;
        s.desktop = Some(desktop);
        s.width = width;
        s.height = height;
        s.topology = topology;
        s.frame.clear();
        s.last_image = Instant::now();
        let update = (*(*peer).context.cast::<HostContext>()).update;
        s.activation_started = Instant::now();
        if (*update)
            .DesktopResize
            .is_none_or(|send| send((*peer).context) == 0)
        {
            return Err("The client could not activate the resized desktop".into());
        }
        eprintln!(
            "Live desktop resized: {width}x{height}, {} monitor(s); session preserved",
            monitors.len()
        );
        Ok(())
    }
}
pub fn valid_size(w: u32, h: u32) -> bool {
    (200..=16384).contains(&w)
        && (200..=16384).contains(&h)
        && u64::from(w) * u64::from(h) <= 33554432
}
fn frame_timestamp(last: Instant, now: Instant, period: Duration) -> Instant {
    let next = last + period;
    if now >= next && now.duration_since(next) < period {
        next
    } else {
        now
    }
}
fn source_paces_frames(graphics:bool, signin:bool, target:f64, rates:impl Iterator<Item=f64>)->bool {
    let mut rates=rates.peekable();
    graphics && !signin && rates.peek().is_some() && rates.all(|rate|rate.is_finite() && rate>=24.0 && rate<=target+0.1)
}
fn graphics_region(before: &[u8], after: &[u8], w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let mut bounds = None;
    for y in (0..h).step_by(32) {
        for x in (0..w).step_by(64) {
            let right = (x + 64).min(w);
            let bottom = (y + 32).min(h);
            if (y..bottom).any(|row| {
                let start = ((row * w + x) * 4) as usize;
                let end = ((row * w + right) * 4) as usize;
                before[start..end] != after[start..end]
            }) {
                bounds = Some(match bounds {
                    None => (x, y, right, bottom),
                    Some((l, t, r, b)) => (x.min(l), y.min(t), right.max(r), bottom.max(b)),
                });
            }
        }
    }
    bounds
}
// Reopen capture on the existing virtual outputs after a mode change. The
// compositor creates the original PipeWire format at 60 Hz; changing only
// the display mode must not leave that old capture ceiling in place.
fn recapture_outputs(state: &mut PeerState, rates: &[(String, f64)]) -> Result<(), String> {
    if rates.len() != state.captures.len() {
        return Err("Waiting for matching capture outputs".into());
    }
    let desktop = state.desktop.as_mut().ok_or("Desktop is unavailable")?;
    let mut next = Vec::new();
    let result = (|| {
        for ((name, _), (capture, x, y)) in rates.iter().zip(&state.captures) {
            let node = desktop.capture_output(name)?;
            next.push((Capture::new(node,capture.width(),capture.height())?, *x, *y));
        }
        Ok::<(), String>(())
    })();
    if result.is_ok() {
        state.captures = next;
        state.output.refresh();
    }
    let nodes = state
        .captures
        .iter()
        .map(|(c, _, _)| c.node())
        .collect::<Vec<_>>();
    desktop.retire_capture_streams(&nodes);
    result
}
unsafe fn send_frame(peer: *mut HostPeer) -> bool {
    unsafe {
        let s = state(peer);
        if !s.output.enabled() {
            return true;
        }
        // Let queued graphics drain before producing another frame. Control
        // and dynamic-channel negotiation must not sit behind bitmap backlog.
        if (*peer)
            .IsWriteBlocked
            .is_some_and(|blocked| blocked(peer) != 0)
        {
            return true;
        }
        if let Some(shape) =
            cursor::select(s.captures.iter().map(|(capture, _, _)| capture.cursor()))
        {
            if !s.cursor.send((*peer).context, shape) {
                return false;
            }
        }
        if let Some(graphics) = &mut s.graphics {
            graphics.set_refresh_rate(s.refresh_rate);
        }
        let graphics = s.graphics.as_ref().is_some_and(|g| g.active());
        // Negotiate GFX before sending pixels. In particular, a reconnecting
        // client can retain its graphics decoder: legacy surface commands
        // before ResetGraphics must not race the new channel's initialization.
        // Clients that do not open GFX still get the legacy path after timeout.
        if s.graphics.as_ref().is_some_and(|g| g.negotiating()) {
            return true;
        }
        if s.graphics.as_ref().is_some_and(|g| !g.available()) {
            return true;
        }
        if s.graphics.as_ref().is_some_and(|g| g.pending_outputs()) {
            // Collect a completed batch even when no new desktop damage has
            // arrived. Do not consume newer captures while workers own a job.
            return s.graphics.as_mut().unwrap().send_outputs(&mut Vec::new(), false, s.width, s.height).unwrap_or(true);
        }
        if !source_paces_frames(graphics,s.signin.is_some(),s.refresh_rate,s.captures.iter().map(|(c,_,_)|c.refresh_rate())) && s.last_frame.elapsed()
            < Duration::from_secs_f64(if graphics {
                1.0 / s.refresh_rate.clamp(24.0, 1000.0)
            } else {
                0.066
            })
        {
            return true;
        }
        let (w, h) = (s.width, s.height);
        let capture_started = Instant::now();
        let mut captures = s
            .captures
            .iter()
            .filter_map(|(capture, x, y)| capture.frame().map(|frame| (frame, *x, *y)))
            .collect::<Vec<_>>();

        if let Some(signin) = &mut s.signin {
            if let Some(frame) = signin.frame() {
                captures.push((
                    (frame.0, frame.1, desktop::CapturePixels::owned(frame.2)),
                    0,
                    0,
                ));
            }
        }
        let any = !captures.is_empty();
        if !any && !s.output.redraw() {
            if !s.native_capture && s.frame.is_empty() && s.last_image.elapsed() > Duration::from_secs(15) {
                eprintln!("No desktop image arrived; ending the session");
                return false;
            }
            return true;
        }
        // Keep the refresh phase across millisecond wait overshoot. Rebasing
        // every late frame to 'now' accumulated jitter into a lower FPS cap.
        // After an idle period or overrun, rebase instead of catching up.
        s.last_frame = frame_timestamp(
            s.last_frame,
            Instant::now(),
            Duration::from_secs_f64(if graphics {
                1.0 / s.refresh_rate.clamp(24.0, 1000.0)
            } else {
                0.066
            }),
        );
        let capture_time = capture_started.elapsed();
        let compose_started = Instant::now();
        if graphics {
            let channel = s.graphics.as_mut().unwrap();
            if let Some(sent) = channel.send_outputs(&mut captures, s.output.redraw(), w, h) {
                s.native_capture = true;
                s.frame.clear();
                s.last_image = Instant::now();
                s.output.rendered();
                s.graphics_stages
                    .record([capture_time, Duration::ZERO, compose_started.elapsed()]);
                return sent;
            }
            if s.native_capture {
                // Rebuild only during compatibility handover. Unchanged
                // outputs retain their last complete picture during fallback.
                s.frame = channel.cached_desktop(w, h).unwrap_or_default();
                s.native_capture = false;
            }
            // Update the persistent desktop in place. The capture rows already
            // identify the changed outputs, so do not clone the whole desktop
            // and scan that copy again before cropping encoder surfaces.
            if !any && s.frame.is_empty() {
                return true;
            }
            let reset = s.output.redraw() || s.frame.len() != (w * h * 4) as usize;
            s.frame.resize((w * h * 4) as usize, 0);
            let mut damage = if reset { Some((0, 0, w, h)) } else { None };
            for ((cw, ch, pixels), x, y) in captures {
                if x < 0 || y < 0 || pixels.len()!=(cw as usize*ch as usize*4) {
                    continue;
                }
                let (x, y) = (x as u32, y as u32);
                let columns = cw.min(w.saturating_sub(x));
                for row in 0..ch.min(h.saturating_sub(y)) {
                    let from = (row * cw * 4) as usize;
                    let to = (((row + y) * w + x) * 4) as usize;
                    let source = &pixels[from..from + columns as usize * 4];
                    let target = &mut s.frame[to..to + columns as usize * 4];
                    if reset || source != target {
                        target.copy_from_slice(source);
                        let next = (x, y + row, x + columns, y + row + 1);
                        damage = Some(damage.map_or(next, |old: (u32, u32, u32, u32)| {
                            (
                                old.0.min(next.0),
                                old.1.min(next.1),
                                old.2.max(next.2),
                                old.3.max(next.3),
                            )
                        }));
                    }
                }
            }
            s.last_image = Instant::now();
            if let Some(region) = damage {
                let compose_time = compose_started.elapsed();
                let encode_started = Instant::now();
                if !s.graphics.as_mut().unwrap().send(&s.frame, w, h, region) {
                    return false;
                }
                s.graphics_stages
                    .record([capture_time, compose_time, encode_started.elapsed()]);
            }
            s.output.rendered();
            return true;
        }

        let direct = captures.len() == 1
            && captures[0].1 == 0
            && captures[0].2 == 0
            && captures[0].0.0 == w
            && captures[0].0.1 == h;
        let mut bytes = if direct {
            captures.pop().unwrap().0.2.into_vec()
        } else if s.frame.len() == (w * h * 4) as usize {
            s.frame.clone()
        } else {
            vec![0u8; (w * h * 4) as usize]
        };
        if bytes.len()!=(w as usize*h as usize*4) {return true;}
        for ((cw, ch, pixels), x, y) in captures {
            if x<0 || y<0 || pixels.len()!=(cw as usize*ch as usize*4) {continue;}
            for row in 0..ch.min(h.saturating_sub(y as u32)) {
                let columns = cw.min(w.saturating_sub(x as u32));
                let from = (row * cw * 4) as usize;
                let to = (((row + y as u32) * w + x as u32) * 4) as usize;
                bytes[to..to + columns as usize * 4]
                    .copy_from_slice(&pixels[from..from + columns as usize * 4]);
            }
        }
        let cached = s.frame.len() == bytes.len() && !s.frame.is_empty();
        if !any && !(cached && s.output.redraw()) {
            if s.frame.is_empty() && s.last_image.elapsed() > Duration::from_secs(15) {
                eprintln!("No desktop image arrived; ending the session");
                return false;
            }
            return true;
        }
        s.last_image = Instant::now();
        if graphics {
            let region = if s.output.redraw() || s.frame.len() != bytes.len() {
                Some((0, 0, w, h))
            } else {
                graphics_region(&s.frame, &bytes, w, h)
            };
            if let Some(region) = region {
                if !s.graphics.as_mut().unwrap().send(&bytes, w, h, region) {
                    return false;
                }
            }
            s.frame = bytes;
            s.output.rendered();
            return true;
        }
        // Send changed tiles, bounded below the classic RDP bitmap PDU limit.
        let Some(encoder) = &mut s.encoder else {
            return false;
        };
        let width = w.min(s.width);
        let height = h.min(s.height);
        let reset = s.frame.len() != bytes.len() || s.output.redraw();
        for y in (0..height).step_by(32) {
            for x in (0..width).step_by(64) {
                let tw = (width - x).min(64);
                let th = (height - y).min(32);
                let changed = reset
                    || (y..y + th).any(|row| {
                        let start = ((row * w + x) * 4) as usize;
                        bytes[start..start + tw as usize * 4]
                            != s.frame[start..start + tw as usize * 4]
                    });
                if !changed {
                    continue;
                }
                let start = ((y * w + x) * 4) as usize;
                if !encoder.send(peer, (x, y, tw, th), &bytes[start..], w * 4) {
                    return false;
                }
            }
        }
        if reset {
            eprintln!("First desktop image sent: {w}x{h}, {}", encoder.name());
        }
        s.frame = bytes;
        s.output.rendered();
        true
    }
}
// Send a terminal protocol reason before closing TLS. Both shutdown and
// takeover must revoke recovery grants, unlike an interrupted network link.
unsafe fn end_connection(peer: *mut HostPeer, state: &mut PeerState, reason: u32) {
    let rdp = (*(*peer).context.cast::<HostContext>()).rdp;
    // This is the server Error Info PDU namespace, not a client fatal code.
    eprintln!("Closing RDP peer: server_error_info={reason}");
    state.authenticated = false;
    state.close_sent = true;
    freerdp_set_error_info(rdp, reason);
    freerdp_send_error_info(rdp);
    if let Some(close) = (*peer).Close {
        close(peer);
    }
    // Keep the router and TLS transport alive while the client receives the
    // ErrorInfo/MCS disconnect. Read its remaining input to avoid a TCP reset.
    let closing = Instant::now();
    while closing.elapsed() < Duration::from_secs(2) {
        if (*peer).DrainOutputBuffer.is_none_or(|drain| drain(peer) < 0) {
            break;
        }
        let mut handles = [ptr::null_mut(); 32];
        let count = (*peer).GetEventHandles.unwrap()(peer, handles.as_mut_ptr(), 32);
        if count == 0 || count > 32 {
            break;
        }
        WaitForMultipleObjects(count, handles.as_ptr(), 0, 30);
        if (*peer).CheckFileDescriptor.unwrap()(peer) == 0 {
            break;
        }
    }
}

fn handle(fd: i32, config: Config, physical_generation: u64) -> Result<(), String> {
    unsafe {
        let peer = freerdp_peer_new(fd);
        if peer.is_null() {
            return Err("Cannot allocate RDP peer".into());
        }
        (*peer).ContextSize = std::mem::size_of::<Context>();
        if freerdp_peer_context_new(peer) == 0 {
            freerdp_peer_free(peer);
            return Err("Cannot allocate peer context".into());
        }
        let connection_id = NEXT_CONNECTION_ID.fetch_add(1, Ordering::Relaxed);
        eprintln!("Connection event=accepted connection={}-{} account={}", std::process::id(), connection_id, config.user);
        let mut state = Box::new(PeerState {
            connection_id,
            connected_at: Instant::now(),
            desktop_announced: false,
            quality: Box::default(),
            graphics_stages: GraphicsStages::default(),
            ownership: None,
            replaced: Arc::new(AtomicBool::new(false)),
            physical_generation,
            config,
            desktop: None,
            initial_lock_keys: None,
            captures: Vec::new(),
            cursor: cursor::Sender::default(),
            layout: None,
            clipboard: None,
            native_drop: None,
            display: None,
            audio: None,
            camera: None,
            physical_audio: None,
            interaction: None,
            refresh_preferences: None,
            refresh_applied: false,
            refresh_attempts: 0,
            refresh_rate: 60.0,
            refresh_monitors: Vec::new(),
            last_status: Instant::now(),
            devices: None,
            topology: Vec::new(),
            encoder: None,
            graphics: None,
            active: None,
            vcm: ptr::null_mut(),
            frame: Vec::new(),
            native_capture: false,
            output: output::Output::default(),
            width: 0,
            height: 0,
            last_frame: Instant::now(),
            last_image: Instant::now(),
            activation_started: Instant::now(),
            authenticated: false,
            logon_announced: false,
            cookie_refreshed: Instant::now(),
            login: None,
            signin: None,
            close_sent: false,
            connection_refused: false,
            redirect_target: None,
            redirected: None,
            pending_motion: None,
            switch_generation: USER_SWITCH.load(Ordering::Acquire),
            desktop_watch: None,
            session_end_reason: None,
        });
        (*peer).ContextExtra = (&mut *state as *mut PeerState).cast();
        let mut transport = None;
        let result = (|| {
            let settings = (*(*peer).context).settings;
            // OpenSSL TLS1_2_VERSION. The public setting is a UINT16.
            freerdp_settings_set_uint16(settings, FreeRDP_TLSMinVersion, 0x0303);
            let nla = state.config.authentication == manager::Mode::Nla;
            if state.config.authentication == manager::Mode::Legacy {
                // Standard RDP High encryption: 128-bit RC4 in both directions.
                // This explicit compatibility mode never permits an unencrypted
                // connection or weak 40/56-bit negotiation.
                freerdp_settings_set_uint32(settings, FreeRDP_EncryptionMethods, 2);
                freerdp_settings_set_uint32(settings, FreeRDP_EncryptionLevel, 3);
            }
            for (key, value) in [
                (FreeRDP_NlaSecurity, u32::from(nla)),
                (FreeRDP_ExtSecurity, 0),
                (FreeRDP_TlsSecurity, u32::from(!nla)),
                (FreeRDP_RdpSecurity, u32::from(state.config.authentication == manager::Mode::Legacy)),
                (FreeRDP_NegotiateSecurityLayer, 1),
                (FreeRDP_ColorDepth, 32),
            ] {
                if key == FreeRDP_ColorDepth {
                    freerdp_settings_set_uint32(settings, key, value);
                } else {
                    freerdp_settings_set_bool(settings, key, value as i32);
                }
            }
            freerdp_settings_set_uint32(
                settings,
                FreeRDP_LargePointerFlag,
                LARGE_POINTER_FLAG_96x96 | LARGE_POINTER_FLAG_384x384,
            );
            for key in [FreeRDP_RemoteFxCodec, FreeRDP_BitmapCacheEnabled, FreeRDP_BitmapCachePersistEnabled] {
                freerdp_settings_set_bool(settings, key, 0);
            }
            freerdp_settings_set_bool(settings, FreeRDP_NSCodec, 1);
            freerdp_settings_set_bool(
                settings,
                FreeRDP_SupportGraphicsPipeline,
                i32::from(std::env::var("FNRDP_HOST_GRAPHICS").as_deref() != Ok("nscodec")),
            );
            freerdp_settings_set_bool(settings, FreeRDP_SurfaceCommandsEnabled, 1);
            freerdp_settings_set_bool(settings, FreeRDP_SupportMonitorLayoutPdu, 1);
            freerdp_settings_set_bool(settings, FreeRDP_SupportDynamicChannels, 1);
            freerdp_settings_set_bool(settings, FreeRDP_SupportMultitransport, 0);
            freerdp_settings_set_uint32(settings, FreeRDP_MultitransportFlags, 0);
            freerdp_settings_set_bool(settings, FreeRDP_NetworkAutoDetect, 1);
            state.quality.attach((*peer).context);
            freerdp_settings_set_uint32(settings, FreeRDP_MultifragMaxRequestSize, 0x100000);
            let credential =
                |name: &str| CString::new(format!("{}/{name}", state.config.credentials)).unwrap();
            let cert = freerdp_certificate_new_from_file(credential("certificate").as_ptr());
            let key = freerdp_key_new_from_file_enc(credential("key").as_ptr(), ptr::null());
            if cert.is_null() || key.is_null() {
                return Err("Cannot load the host TLS certificate/key".into());
            }
            if freerdp_settings_set_pointer_len(settings, FreeRDP_RdpServerCertificate, cert, 1)
                == 0
                || freerdp_settings_set_pointer_len(settings, FreeRDP_RdpServerRsaKey, key, 1) == 0
            {
                return Err("Cannot configure the TLS certificate".into());
            }
            if nla {
                freerdp_settings_set_string(
                    settings,
                    FreeRDP_NtlmSamFile,
                    credential("sam").as_ptr(),
                );
            }
            (*peer).Logon = Some(logon);
            (*peer).Capabilities = Some(capabilities);
            (*peer).ReachedState = Some(reached_state);
            (*peer).PostConnect = Some(post_connect);
            (*peer).Activate = Some(activate);
            let input = (*(*peer).context.cast::<HostContext>()).input;
            (*input).SynchronizeEvent = Some(synchronize);
            (*input).KeyboardEvent = Some(self::key);
            (*input).UnicodeKeyboardEvent = Some(unicode);
            (*input).MouseEvent = Some(mouse);
            (*input).ExtendedMouseEvent = Some(extended_mouse);
            (*input).RelMouseEvent = Some(relative_mouse);
            freerdp_settings_set_bool(settings, FreeRDP_HasExtendedMouseEvent, 1);
            freerdp_settings_set_bool(settings, FreeRDP_HasRelativeMouseEvent, 1);
            state.vcm = WTSOpenServerA((*peer).context.cast());
            if state.vcm.is_null() {
                return Err("Cannot create virtual channel manager".into());
            }
            transport = crate::transport::Session::server(
                peer, &state.config.credentials, state.config.udp_runtime.clone(),
            );
            if (*peer).Initialize.unwrap()(peer) == 0 {
                return Err("RDP initialization failed".into());
            }
            let trace_loop=std::env::var("FNRDP_HOST_LOOP_TIMING").as_deref()==Ok("1");
            let mut loop_times=[Duration::ZERO;5];let mut loop_count=0u32;let mut loop_since=Instant::now();
            let memory_started = Instant::now();
            let mut memory_measured = memory_started;
            loop {
                if memory_measured.elapsed() >= Duration::from_secs(60) {
                    if let Some(memory) = crate::memory::diagnostic() {
                        eprintln!("Session memory: age={}s {memory}", memory_started.elapsed().as_secs());
                    }
                    memory_measured = Instant::now();
                }
                if (*peer).activated == 0
                    && state.activation_started.elapsed() > Duration::from_secs(30)
                {
                    eprintln!("RDP negotiation timed out");
                    break;
                }
                if STOPPING.load(Ordering::Acquire) {
                    eprintln!("Ending the RDP connection for host shutdown");
                    end_connection(peer, &mut state, 1); // ERRINFO_RPC_INITIATED_DISCONNECT
                    break;
                }
                if state.desktop_announced {
                    if USER_SWITCH.load(Ordering::Acquire) != state.switch_generation {
                        state.session_end_reason = Some("switch-user");
                        eprintln!("Ending RDP connection for the desktop's Switch User request");
                        end_connection(peer, &mut state, 1);
                        break;
                    }
                    if state.desktop_watch.as_mut().is_some_and(|watch| watch.ended()) {
                        state.session_end_reason = Some("desktop-ended");
                        eprintln!("Captured Plasma desktop ended; logging off the RDP connection");
                        end_connection(peer, &mut state, 12); // ERRINFO_LOGOFF_BY_USER
                        break;
                    }
                }
                if state.replaced.load(Ordering::Acquire)
                    || PHYSICAL_TAKEOVER.load(Ordering::Acquire) != state.physical_generation
                {
                    eprintln!(
                        "Ending the RDP connection for authenticated remote or physical takeover"
                    );
                    end_connection(peer, &mut state, 5); // ERRINFO_DISCONNECTED_BY_OTHER_CONNECTION
                    break;
                }
                let mut handles = [ptr::null_mut(); 32];
                let capacity = 29 - state.captures.len().min(16) as u32;
                let count = (*peer).GetEventHandles.unwrap()(peer, handles.as_mut_ptr(), capacity);
                if count == 0 || count > capacity {
                    break;
                }
                handles[count as usize] = WTSVirtualChannelManagerGetEventHandle(state.vcm);
                let mut total = count + 1;
                let udp_ready=transport.as_ref().and_then(|t|t.ready());
                if let Some(ready)=&udp_ready {handles[total as usize]=ready.handle();total+=1;}
                let writable = (*peer).IsWriteBlocked.is_none_or(|blocked| blocked(peer) == 0)
                    && state.graphics.as_ref().is_none_or(|g| g.available());
                let pending_outputs = state.graphics.as_ref().is_some_and(|g| g.pending_outputs());
                let graphics_ready = if writable { state.graphics.as_ref().and_then(|g| g.completion()) } else { None };
                if let Some(ready) = &graphics_ready { handles[total as usize] = ready.handle(); total += 1; }
                let remaining = if source_paces_frames(state.graphics.as_ref().is_some_and(|g|g.active()),state.signin.is_some(),state.refresh_rate,state.captures.iter().map(|(c,_,_)|c.refresh_rate())) {
                    0.0
                } else {1000.0 / state.refresh_rate.clamp(24.0, 1000.0)
                    - state.last_frame.elapsed().as_secs_f64() * 1000.0};
                // A manual-reset capture event stays signalled until its sample
                // is pulled. Do not spin on it before the pacing deadline.
                if remaining <= 0.0 && !pending_outputs && writable {
                    for (capture, _, _) in &state.captures {
                        handles[total as usize] = capture.event();
                        total += 1;
                    }
                }
                let timeout = if !state.captures.is_empty() && remaining > 0.0 {
                    remaining.ceil().clamp(1.0, 8.0) as u32
                } else {
                    8
                };
                let waited=Instant::now();
                if WaitForMultipleObjects(total, handles.as_ptr(), 0, timeout) == u32::MAX {
                    break;
                }
                let wait_time=waited.elapsed();let received=Instant::now();
                if !receive_pending(peer)
                    || WTSVirtualChannelManagerCheckFileDescriptorEx(state.vcm, (*peer).activated)
                        == 0
                {
                    break;
                }
                let receive_time=received.elapsed();let negotiated=Instant::now();
                if let Some(started) = state.redirected {
                    if started.elapsed() >= Duration::from_secs(2)
                        || (*peer)
                            .DrainOutputBuffer
                            .is_none_or(|drain| drain(peer) < 0)
                    {
                        break;
                    }
                    continue;
                }
                // Deliver UDP channel data before consuming graphics ACKs.
                // Otherwise a newly arrived ACK remains queued until the next
                // peer-loop timeout, even though its transport event woke us.
                if transport.as_ref().is_some_and(|t| {
                    !t.poll((*peer).activated != 0 && state.graphics.as_ref().is_some_and(|g| g.migratable()))
                }) {
                    shutdown(fd, 2);
                    break;
                }
                if let Some(graphics) = &mut state.graphics {
                    match graphics.poll() {
                        Ok(true) => state.output.refresh(),
                        Ok(false) => {}
                        Err(error) => {
                            if graphics.active() {
                                eprintln!("{error}");
                                break;
                            }
                            eprintln!("{error}; using the surface codec");
                            state.graphics = None;
                        }
                    }
                }
                if let Some(signin) = &mut state.signin {
                    if !signin.alive() {
                        break;
                    }
                    if let Some(secret) = signin.submission() {
                        let settings = (*(*peer).context).settings;
                        let username = CString::new(state.config.user.as_str()).unwrap();
                        let password = CString::new(secret.0.as_slice())
                            .map_err(|_| "Invalid sign-in password")?;
                        freerdp_settings_set_string(settings, FreeRDP_Username, username.as_ptr());
                        freerdp_settings_set_string(settings, FreeRDP_Password, password.as_ptr());
                        let accepted = authenticate_account(peer) != 0;
                        let mut bytes = password.into_bytes_with_nul();
                        crate::crypto::erase(&mut bytes);
                        freerdp_settings_set_string(settings, FreeRDP_Password, c"".as_ptr());
                        if accepted {
                            state.signin.take();
                            if post_connect(peer) == 0 || activate(peer) == 0 {
                                break;
                            }
                        } else if let Some(signin) = &mut state.signin {
                            signin.rejected();
                        }
                    }
                }
                if state.authenticated
                    && state.logon_announced
                    && state.cookie_refreshed.elapsed()
                        >= reconnect::ROTATE - Duration::from_secs(120)
                {
                    if let Some(login) = &mut state.login {
                        if let Err(error) = recovery::refresh((*peer).context, login) {
                            eprintln!("Reconnect grant refresh: {error}");
                        }
                    }
                    state.cookie_refreshed = Instant::now();
                }
                let drain_graphics = transport.as_ref().is_some_and(|t| t.migration_pending())
                    && state.graphics.as_ref().is_some_and(|g| g.has_frames());
                let negotiation_time=negotiated.elapsed();let sent=Instant::now();
                if (*peer).activated != 0 { state.quality.poll((*peer).context); }
                if (*peer).activated != 0 && !drain_graphics && !send_frame(peer) {
                    break;
                }
                let send_time=sent.elapsed();let maintained=Instant::now();
                if let Some(layout) = &state.layout {
                    match layout.maintain() {
                        Ok(true) => {
                            if let Some(desktop) = &mut state.desktop {
                                desktop.pointer_regions = layout.pointer_regions(&state.topology);
                            }
                        }
                        Ok(false) => {}
                        Err(e) => {
                            eprintln!("Remote output layout recovery failed: {e}");
                            break;
                        }
                    }
                }
                if let Some(camera) = &mut state.camera {
                    camera.poll(WTSVirtualChannelManagerGetDrdynvcState(state.vcm) == 2);
                }
                if let Some(audio) = &mut state.audio {
                    audio.poll(WTSVirtualChannelManagerGetDrdynvcState(state.vcm) == 2);
                }
                if let Some(outputs) = &mut state.physical_audio { outputs.poll(); }
                if let Some(control) = &mut state.interaction {
                    if let Some(layout) = control.poll() {
                        state.refresh_preferences = Some(layout);
                        state.refresh_applied = false;
                        state.refresh_attempts = 0;
                    }
                }
                if !state.refresh_applied
                    && state.last_status.elapsed() >= Duration::from_secs(1)
                    && let (Some(layout), Some(preferences)) =
                        (&state.layout, &state.refresh_preferences)
                {
                    state.refresh_attempts += 1;
                    match layout.client_refresh(preferences) {
                        Ok(rate) => {
                            state.refresh_applied = true;
                            state.refresh_rate = rate;
                            state.refresh_monitors.clear();
                            eprintln!("Client refresh modes applied: maximum {rate:.2} Hz");
                        }
                        Err(error) => {
                            state.refresh_applied = !error.starts_with("Waiting for matching")
                                || state.refresh_attempts >= 10;
                            eprintln!("Client refresh modes unavailable: {error}");
                        }
                    }
                }
                if state.last_status.elapsed() >= Duration::from_secs(1) {
                    if let Some(rates) =
                        state.layout.as_ref().and_then(|l| l.current_refresh().ok())
                    {
                        if rates != state.refresh_monitors && !rates.is_empty() {
                            match recapture_outputs(&mut state, &rates) {
                                Ok(()) => {
                                    state.refresh_rate =
                                        rates.iter().map(|r| r.1).fold(24.0, f64::max);
                                    state.refresh_monitors = rates;
                                }
                                Err(error) => {
                                    eprintln!("Refresh-rate capture update deferred: {error}")
                                }
                            }
                        }
                    }
                    if let (Some(control), Some(graphics)) = (&mut state.interaction, &state.graphics) {
                        let mut status = graphics.status(state.refresh_rate).map();
                        status.insert("captureOutputs".into(),J::Array(state.captures.iter().map(|(c,x,y)| {
                            let (fps,total)=c.cadence();
                            J::obj([("x",(*x).into()),("y",(*y).into()),("sourceFps",fps.into()),("sourceFrames",(total as usize).into())])
                        }).collect()));
                        status.insert(
                            "monitors".into(),
                            layout::refresh_status(
                                &state.refresh_monitors,
                                state.refresh_preferences.as_ref(),
                            ),
                        );
                        status.insert(
                            "captureRate".into(),
                            state
                                .captures
                                .iter()
                                .map(|(c, _, _)| c.refresh_rate())
                                .fold(0.0, f64::max)
                                .into(),
                        );
                        control.status(&J::Object(status));
                    }
                    state.last_status = Instant::now();
                }
                if let Some(display) = &mut state.display {
                    if let Some(monitors) = display.poll((*peer).activated != 0) {
                        if let Err(e) = resize(peer, &monitors) {
                            eprintln!("Live display update failed: {e}");
                            break;
                        }
                    }
                }
                if let Some(clipboard) = &mut state.clipboard {
                    clipboard.poll();
                    if state.native_drop.is_none() {
                        if let Some((point, uris)) = clipboard.take_native_drop() {
                            match native_drop::Relay::start(point, &uris, state.width, state.height)
                            {
                                Ok(relay) => state.native_drop = Some(relay),
                                Err(e) => {
                                    eprintln!("Native file drop: {e}");
                                    if let Some(desktop) = &state.desktop {
                                        state.native_drop = native_drop::Relay::paste(point,&uris,state.width,state.height,desktop).ok();
                                    }
                                }
                            }
                        }
                    }
                }
                if let (Some(relay), Some(desktop)) = (&mut state.native_drop, &mut state.desktop) {
                    let files_current = relay.pending_paste().is_none_or(|uris| state.clipboard.as_mut().is_some_and(|clipboard| clipboard.owns_files(uris)));
                    if !relay.poll(desktop,files_current) {
                        state.native_drop = None;
                    }
                }
                if trace_loop {
                    for (total,time) in loop_times.iter_mut().zip([wait_time,receive_time,negotiation_time,send_time,maintained.elapsed()]) {*total+=time;}
                    loop_count+=1;
                    if loop_since.elapsed()>=Duration::from_secs(5) {
                        let times=loop_times.map(|v|v.as_secs_f64()*1000.0/f64::from(loop_count));
                        eprintln!("Peer loop {:.1} Hz: wait {:.2}, receive {:.2}, negotiation {:.2}, send {:.2}, maintenance {:.2} ms",f64::from(loop_count)/loop_since.elapsed().as_secs_f64(),times[0],times[1],times[2],times[3],times[4]);
                        loop_times=[Duration::ZERO;5];loop_count=0;loop_since=Instant::now();
                    }
                }
            }
            Ok(())
        })();
        // The compositor can exit while graphics/layout processing is still
        // in flight. Preserve a terminal logout even if that path failed
        // before the next loop checked the lifecycle observer.
        if state.session_end_reason.is_none() && state.desktop_announced
            && state.desktop_watch.as_mut().is_some_and(|watch| watch.ended())
        {
            state.session_end_reason = Some("desktop-ended");
            if !state.close_sent { end_connection(peer, &mut state, 12); }
        }
        // Record the received state before Close/Disconnect replaces it with
        // our own orderly shutdown reason. Client fatal codes are a different
        // namespace and must not be inferred from these protocol values.
        eprintln!("Peer ended: last_error={:#010x} disconnect={}",
            freerdp_get_last_error((*peer).context),
            freerdp_get_disconnect_ultimatum((*peer).context));
        let reason = if let Some(reason) = state.session_end_reason {
            reason
        } else if state.connection_refused {
            "refused"
        } else if STOPPING.load(Ordering::Acquire) {
            "service-stop"
        } else if state.replaced.load(Ordering::Acquire) {
            "replaced"
        } else if PHYSICAL_TAKEOVER.load(Ordering::Acquire) != state.physical_generation {
            "physical-takeover"
        } else if state.redirected.is_some() {
            "redirected"
        } else {
            "peer-ended"
        };
        eprintln!("Connection event=ended connection={}-{} account={} authenticated={} desktop_ready={} duration_ms={} reason={} last_error={:#010x} disconnect={} detail={:?}",
            std::process::id(), state.connection_id, state.config.user, state.authenticated,
            state.desktop_announced, state.connected_at.elapsed().as_millis(), reason,
            freerdp_get_last_error((*peer).context),
            freerdp_get_disconnect_ultimatum((*peer).context), result.as_ref().err());
        if let Some(memory) = crate::memory::diagnostic() { eprintln!("Peer memory at end: {memory}"); }
        // Preserve an account/startup refusal through Close and drain it before TLS is
        // destroyed, so clients receive a terminal error instead of a silent end.
        if state.connection_refused && !state.close_sent {
            end_connection(peer, &mut state, 7);
        } else if STOPPING.load(Ordering::Acquire) && !state.close_sent {
            end_connection(peer, &mut state, 1);
        }
        state.physical_audio.take();
        if let Some(login) = &mut state.login {
            let recover = state.authenticated
                && state.logon_announced
                && !state.close_sent
                && freerdp_get_disconnect_ultimatum((*peer).context)
                    != Disconnect_Ultimatum_user_requested as i32;
            eprintln!(
                "Transport ended; reconnect window {}",
                if recover { "opened" } else { "revoked" }
            );
            login.disconnected(recover);
        }
        state.active.take();
        state.desktop_watch.take();
        if let (Some(mut relay), Some(desktop)) = (state.native_drop.take(), &state.desktop) {
            relay.cancel(desktop);
        }
        state.clipboard.take();
        state.interaction.take();
        state.signin.take();
        state.graphics.take();
        transport.take();
        state.camera.take();
        state.audio.take();
        state.devices.take();
        state.display.take();
        if let Some(close) = (*peer).Close.filter(|_| !state.close_sent) {
            close(peer);
            // Close queues DeactivateAll, ErrorInfo and MCS disconnect. Flush
            // FreeRDP's nonblocking BIO before Disconnect destroys TLS, or the
            // client sees a broken link and automatically reconnects.
            let started = Instant::now();
            while (*peer)
                .IsWriteBlocked
                .is_some_and(|blocked| blocked(peer) != 0)
                && started.elapsed() < Duration::from_secs(1)
            {
                if (*peer)
                    .DrainOutputBuffer
                    .is_none_or(|drain| drain(peer) < 0)
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if let Some(disconnect) = (*peer).Disconnect {
            disconnect(peer);
        }
        state.captures.clear();
        state.layout.take();
        state.desktop.take();
        state.login.take();
        if !state.vcm.is_null() {
            WTSCloseServer(state.vcm);
        }
        freerdp_peer_context_free(peer);
        freerdp_peer_free(peer);
        // Layout, devices, input and PAM cleanup must finish before the next
        // authenticated connection is allowed to prepare this user's desktop.
        state.ownership.take();
        eprintln!("Connection event=cleanup-complete connection={}-{} account={}", std::process::id(), state.connection_id, state.config.user);
        eprintln!("Session ended; desktop capture and held keys released");
        result
    }
}
pub fn run() -> Result<(), String> {
    if std::env::args()
        .next()
        .is_some_and(|p| p.ends_with("/cups/backend/fnrdp"))
        || std::env::var("DEVICE_URI").is_ok_and(|uri| uri.starts_with("fnrdp://"))
    {
        return devices::printing::backend(&std::env::args().skip(1).collect::<Vec<_>>());
    }
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|a| a == "--check-removable-storage") {
        return storage::check(&args[1..]);
    }
    if unsafe { winpr_InitializeSSL(0) } == 0 {
        return Err("Cannot initialize TLS".into());
    }
    if args.first().is_some_and(|a| a == "--read-host-mode") {
        println!("{}", manager::own_mode().name());
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--save-host-mode") {
        if auth::uid() < 1000 {
            return Err("Save host preferences as the desktop account".into());
        }
        return crate::settings::save_host(args.get(1).ok_or("Missing authentication mode")?);
    }
    if args.first().is_some_and(|a| a == "--cleanup-printers") {
        return devices::printing::cleanup(args.get(1).ok_or("Missing printer account")?);
    }
    if args.first().is_some_and(|a| a == "--cleanup-physical-cameras") {
        return camera::access::cleanup(args.get(1).ok_or("Missing camera account")?);
    }
    if args.first().is_some_and(|a| a == "--cleanup-physical-audio") {
        return audio::physical::cleanup(args.get(1).ok_or("Missing audio account")?);
    }
    if args.first().is_some_and(|a| a == "--physical-wallet-login") {
        return wallet_login::physical(args.get(1).ok_or("Missing physical account")?);
    }
    if args.first().is_some_and(|a| a == "--pam-session") {
        return wallet_login::run(
            args.get(1).ok_or("Missing desktop account")?,
            args.get(2).and_then(|s| s.parse().ok()).ok_or("Missing account UID")?,
        );
    }
    if args.first().is_some_and(|a| a == "--physical-seat") {
        return seat::run();
    }
    if args.first().is_some_and(|a| a == "--network-session") {
        return crate::network_focus::service::serve();
    }
    if args.first().is_some_and(|a| a == "--restore-network-scans") {
        return crate::network_focus::service::restore();
    }
    if args.first().is_some_and(|a| a == "--router") {
        return router::run();
    }
    if args.first().is_some_and(|a| a == "--accounts") {
        return manager::run();
    }
    if args.first().is_some_and(|a| a == "--settings") {
        return manager::settings(&std::env::var("USER").map_err(|_| "Unknown account")?);
    }
    if args.first().is_some_and(|a| a == "--udp-router") {
        return crate::transport::broker::run(listener_settings::DEFAULT_PORT).map_err(|e| e.to_string());
    }
    if args.first().is_some_and(|a| a == "--mount-clipboard") {
        return file_view::run(std::path::Path::new(
            args.get(1).ok_or("Missing clipboard root")?,
        ));
    }
    if args.first().is_some_and(|a| a == "--unmount-clipboard") {
        return file_view::cleanup(std::path::Path::new(
            args.get(1).ok_or("Missing clipboard root")?,
        ));
    }
    if args.first().is_some_and(|a| a == "--mount-drives") {
        return devices::mount::run(args.get(1).ok_or("Missing device socket")?);
    }
    if args.first().is_some_and(|a| a == "--unmount-drives") {
        return devices::mount::cleanup();
    }
    if args.first().is_some_and(|a| a == "--physical-login") {
        return seat::physical_login();
    }
    if args.first().is_some_and(|a| a == "--recover-local-audio") {
        return audio::local::run();
    }
    if args.first().is_some_and(|a| a == "--sync-login-hook") {
        return seat::sync_login_hook(true);
    }
    if args.first().is_some_and(|a| a == "--sync-host-identity") {
        return auth::sync_identity();
    }
    if args.first().is_some_and(|a| a == "--remove-login-hook") {
        return seat::sync_login_hook(false);
    }
    if args.first().is_some_and(|a| a == "--computer-name") {
        println!(
            "{}",
            std::fs::read_to_string("/proc/sys/kernel/hostname")
                .map_err(|e| e.to_string())?
                .trim()
        );
        return Ok(());
    }
    if args.first().is_some_and(|a| a == "--name-service") {
        return names::run();
    }
    if args.first().is_some_and(|a| a == "--seat-guard") {
        return guard::run(args.get(1).ok_or("Missing desktop account")?);
    }
    if args.first().is_some_and(|a| a == "--desktop-session") {
        return session::run_desktop();
    }
    if args.first().is_some_and(|a| a == "--remote-login-session") {
        return remote_login::run();
    }
    if args.first().is_some_and(|a| a == "--desktop-ended") {
        return session::desktop_ended(
            args.get(1).ok_or("Missing desktop account")?,
            args.get(2)
                .and_then(|v| v.parse().ok())
                .ok_or("Missing desktop terminal")?,
        );
    }
    if args.first().is_some_and(|a| a == "--version") {
        println!("FNRDP Host - development");
        return Ok(());
    }
    if args.first().is_some_and(|a| {
        matches!(
            a.as_str(),
            "--enable" | "--enable-tls" | "--enable-nla" | "--enable-legacy" | "--disable" | "--set-port"
        )
    }) {
        return auth::configure(&args);
    }
    if args.first().is_some_and(|a| a == "--status") {
        let user = std::env::var("USER").map_err(|_| "Unknown account")?;
        if !auth::valid_user(&user) {
            return Err("Invalid account".into());
        }
        let status = Command::new("/usr/bin/systemctl")
            .args(["is-active", &format!("fnrdp-host@{user}.service")])
            .status()
            .map_err(|e| e.to_string())?;
        let frontend = Command::new("/usr/bin/systemctl")
            .args(["is-active", "--quiet", "fnrdp-router.service"])
            .status()
            .map_err(|e| e.to_string())?;
        return if status.success() && frontend.success() {
            Ok(())
        } else {
            Err("Remote Desktop is off".into())
        };
    }
    if auth::uid() == 0 {
        return Err(
            "Run the host as the desktop account, through fnrdp-host@ACCOUNT.service".into(),
        );
    }
    if unsafe { WTSRegisterWtsApiFunctionTable(FreeRDP_InitWtsApi()) } == 0 {
        return Err("Cannot initialize server channels".into());
    }
    let runtime = format!("/run/user/{}", auth::uid());
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        std::env::set_var(
            "DBUS_SESSION_BUS_ADDRESS",
            format!("unix:path={runtime}/bus"),
        );
        std::env::set_var("QT_QPA_PLATFORM", "wayland");
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
    }
    if args.first().is_some_and(|a| a == "--recover-desktop-icons") {
        return plasma::recover_positions(std::path::Path::new(
            args.get(1).ok_or("Missing icon recovery state")?,
        ));
    }
    if args.first().is_some_and(|a| a == "--sync-panels") {
        let token = args.get(1).ok_or("Missing mirror identity")?;
        let value = crate::json::J::parse(args.get(2).ok_or("Missing remote outputs")?.as_bytes())?;
        let names = value
            .arr()
            .iter()
            .map(|n| n.str().to_owned())
            .collect::<Vec<_>>();
        return panels::sync(&names, token);
    }
    if args.first().is_some_and(|a| a == "--restore-local-desktop") {
        return session::restore_local_desktop();
    }
    if args
        .first()
        .is_some_and(|a| matches!(a.as_str(), "--restore" | "--lock-and-restore"))
    {
        if args[0] == "--lock-and-restore" {
            let active =
                std::path::Path::new(&std::env::var("FNRDP_HOST_RUNTIME").unwrap_or_default())
                    .join("active")
                    .exists();
            let locked = if active || !session::owns_physical_console(auth::uid()) {
                session::lock_current_desktop()
            } else {
                Ok(())
            };
            if let Err(e) = locked {
                eprintln!("Desktop shutdown lock: {e}");
                // Keep recovery state if no desktop currently exists. Never
                // activate physical outputs after an unconfirmed lock.
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(
            std::path::Path::new(&std::env::var("FNRDP_HOST_RUNTIME").unwrap_or_default())
                .join("active"),
        );
        // A physical layout handoff must not depend on the audio server.
        // Recover media separately, after the desktop owns the physical seat.
        if args[0] == "--lock-and-restore" {
            if let Err(e) = audio::recover() {
                eprintln!("Audio cleanup deferred: {e}");
            }
        }
        return layout::restore();
    }
    layout::restore()?;
    let user = std::env::var("USER").map_err(|_| "Missing desktop account")?;
    if !auth::valid_user(&user) {
        return Err("Invalid account".into());
    }
    let credentials = std::env::var("CREDENTIALS_DIRECTORY")
        .map_err(|_| "Start the host using its system service")?;
    let routed = std::env::var("FNRDP_HOST_ROUTED").as_deref() == Ok("1");
    let port = std::env::var("FNRDP_HOST_PORT")
        .unwrap_or(if routed { "0" } else { "3389" }.into())
        .parse::<u16>()
        .map_err(|_| "Invalid listening port")?;
    let mut config = Config {
        authentication: manager::mode(&user),
        user,
        credentials,
        port,
        virtual_outputs: true,
        udp_runtime: std::env::var_os("FNRDP_HOST_RUNTIME").map(std::path::PathBuf::from),
    };
    if unsafe { winpr_InitializeSSL(0) } == 0 {
        return Err("Cannot initialize TLS".into());
    }
    let dedicated = if routed {
        std::env::var("FNRDP_ACCOUNT_PORT").ok()
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|port| *port >= 1024 && *port != listener_settings::DEFAULT_PORT)
            .map(listener_settings::bind).transpose()
            .map_err(|error| format!("Cannot open this account's RDP port: {error}"))?
    } else {
        None
    };
    let listener = TcpListener::bind((if routed { "127.0.0.1" } else { "0.0.0.0" }, config.port))
        .map_err(|e| e.to_string())?;
    config.port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let dedicated_runtime = if let Some(socket) = &dedicated {
        let port = socket.local_addr().map_err(|error| error.to_string())?.port();
        let runtime = config.udp_runtime.as_ref().ok_or("Missing private host runtime")?.join("dedicated-udp");
        std::fs::create_dir_all(&runtime).map_err(|error| error.to_string())?;
        let udp = crate::transport::broker::bind(port).map_err(|error| format!("Cannot open this account's UDP port: {error}"))?;
        let broker_runtime = runtime.clone();
        std::thread::spawn(move || {
            if let Err(error) = crate::transport::broker::serve(udp, Some(&broker_runtime)) {
                eprintln!("Account UDP listener unavailable; using TCP: {error}");
            }
        });
        Some(runtime)
    } else {
        None
    };
    if routed {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let root = std::path::PathBuf::from(
            std::env::var("FNRDP_HOST_RUNTIME").map_err(|_| "Missing private host runtime")?,
        );
        let tmp = root.join("listener.tmp");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .custom_flags(0x20000)
            .open(&tmp)
            .map_err(|e| e.to_string())?;
        writeln!(file, "{}", config.port).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        std::fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .map_err(|e| e.to_string())?;
        std::fs::rename(tmp, root.join("listener")).map_err(|e| e.to_string())?;
    }
    unsafe {
        signal(10, takeover_signal);
        signal(12, switch_user_signal);
        signal(15, stop_signal);
        signal(2, stop_signal);
    }
    eprintln!(
        "FNRDP Host listening on {} - {} + PAM, account {}",
        config.port,
        config.authentication.name().to_uppercase(),
        config.user
    );
    let admissions = Arc::new(ownership::Admissions::default());
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    if let Some(socket) = &dedicated {
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
    }
    listener_settings::notify_ready()?;
    let mut listeners = [(Some(&listener), false), (dedicated.as_ref(), true)].into_iter().cycle();
    while !STOPPING.load(Ordering::Acquire) {
        let (socket, is_dedicated) = listeners.next().unwrap();
        let Some(socket) = socket else { continue };
        let socket = match socket.accept() {
            Ok((socket, _)) => socket,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.to_string()),
        };
        if STOPPING.load(Ordering::Acquire) {
            break;
        }
        if let Err(error) = connection::configure(&socket) {
            eprintln!("{error}");
            continue;
        }
        let Some(permit) = admissions.enter() else {
            continue;
        };
        socket
            .set_read_timeout(Some(Duration::from_secs(15)))
            .map_err(|e| e.to_string())?;
        socket
            .set_write_timeout(Some(Duration::from_secs(15)))
            .map_err(|e| e.to_string())?;
        let mut config = config.clone();
        if is_dedicated {
            config.udp_runtime = dedicated_runtime.clone();
        }
        let physical_generation = PHYSICAL_TAKEOVER.load(Ordering::Acquire);
        std::thread::spawn(move || {
            let _permit = permit;
            let result = handle(socket.into_raw_fd(), config, physical_generation);
            // All peer/codec/capture owners have dropped before returning arena
            // pages. Never reclaim from an active frame or periodic timer.
            crate::memory::release_unused();
            if let Err(e) = result {
                eprintln!("{e}");
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    drop(listeners);

    drop(dedicated);
    drop(listener);
    // Returning from main would kill detached peer threads before their final
    // PDUs and resource cleanup complete. Permits cover the entire peer lifetime.
    while !admissions.idle() {
        std::thread::sleep(Duration::from_millis(20));
    }
    eprintln!("Host shutdown complete; all RDP connections ended deliberately");
    Ok(())
}
